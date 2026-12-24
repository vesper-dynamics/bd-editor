//! Verify dependency chains before publishing an indexed projection.
use super::*;
impl Replica {
    pub(super) fn local(&mut self, change: Change) -> Result<Id, Error> {
        let id = (
            self.events.last_key_value().map_or(1, |(k, _)| k.0 + 1),
            self.writer,
        );
        let op = Op {
            token: Token::default(),
            change,
            deps: self.heads.clone(),
        };
        self.accept(&BTreeMap::from([(id, Arc::new(op))]), true)?;
        Ok(id)
    }
    /// Atomic union. Expired means missing predecessors. Fetch history and retry.
    /// Conflicting writer chains and unrelated seeds never mutate the replica.
    pub fn merge(&mut self, b: &Batch) -> Result<bool, Error> {
        self.check(&b.lineage)?;
        self.accept(&b.events, false)
    }
    pub(super) fn validate_batch(&self, b: &Log, local: bool) -> Result<(Heads, Log), Error> {
        let mut heads = self.heads.clone();
        let mut fresh = Log::new();
        for (&id, op) in b {
            if let Some(old) = self.events.get(&id) {
                if !Arc::ptr_eq(old, op) && old != op {
                    return Err(Error::Conflict);
                }
                continue;
            }
            if !local && id.1 == self.writer {
                return Err(Error::Conflict);
            }
            for (dep, token) in op.deps.values() {
                let parent = self
                    .events
                    .get(dep)
                    .or_else(|| fresh.get(dep))
                    .ok_or(Error::Expired)?;
                if parent.token != *token {
                    return Err(Error::Conflict);
                }
            }
            if heads.get(&id.1).map(|h| h.0) != op.deps.get(&id.1).map(|h| h.0) {
                return Err(Error::Conflict);
            }
            heads.insert(id.1, (id, op.token.clone()));
            fresh.insert(id, op.clone());
        }
        if fresh.len() > self.remaining_capacity() {
            return Err(Error::Capacity);
        }
        Ok((heads, fresh))
    }

    pub(super) fn accept(&mut self, b: &Log, local: bool) -> Result<bool, Error> {
        let (heads, mut fresh) = self.validate_batch(b, local)?;
        if fresh.is_empty() {
            return Ok(false);
        }
        let revision = self.image.snapshot.revision + 1;
        // A single insertion at the end of the causal order has one
        // fallible tree splice. Avoid cloning the span index on every key.
        if fresh.len() == 1
            && let Some((&id, op)) = fresh.first_key_value()
            && self.events.keys().next_back() < Some(&id)
            && let Change::Edit(hunks) = &op.change
            && let [hunk] = hunks.as_slice()
            && hunk.removed.is_empty()
        {
            self.image
                .insert(Run(id, 0), hunk.after, &hunk.text, true)?;
        } else {
            self.image = self.project(&fresh)?;
        }
        self.image.snapshot.identity = Arc::new(());
        self.image.snapshot.revision = revision;
        self.events.append(&mut fresh);
        self.heads = heads;
        Ok(true)
    }
    // Append ordinary edits directly. Late siblings and history operations need
    // deterministic replay so hidden parents still position their descendants.
    pub(super) fn project(&self, fresh: &Log) -> Result<Image, Error> {
        let append = self.events.keys().next_back() < fresh.keys().next()
            && fresh.values().all(|e| matches!(e.change, Change::Edit(_)));
        let mut image = if append {
            self.image.clone()
        } else {
            Image::new(self.seed.clone())
        };
        let mut work: BTreeMap<_, _> = fresh.iter().collect();
        if !append {
            work.extend(&self.events)
        }
        let mut disabled = BTreeSet::new();
        for op in work.values() {
            if let Change::Enable(target, on) = op.change {
                if on {
                    disabled.remove(&target);
                } else {
                    disabled.insert(target);
                }
            }
        }
        for (&id, op) in work {
            let Change::Edit(hunks) = &op.change else {
                continue;
            };
            let enabled = !disabled.contains(&id);
            for (i, h) in hunks.iter().enumerate().rev() {
                if enabled {
                    for span in &h.removed {
                        image.remove(span)?
                    }
                }
                image.insert(Run(id, i), h.after, &h.text, enabled)?;
            }
        }
        Ok(image)
    }
}
