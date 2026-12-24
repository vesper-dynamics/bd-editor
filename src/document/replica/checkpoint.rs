//! Versioned, bounded local recovery for a trusted host. Replay before publishing.
use super::*;
use crate::document::{Document, transaction::validate};
use std::io::{self, Write};

const BYTE_LIMIT: usize = 64 * 1024 * 1024;
const ORIGINAL: &[u8; 8] = b"BDREPL01";
const EXTENDED: &[u8; 8] = b"BDREPL02";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record<T> {
    seed: String,
    lineage: Token,
    writer: u64,
    revision: u64,
    events: Vec<(Id, T)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<Version>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    anchors: Vec<SavedAnchor>,
}

// The enclosing history supplies the lineage and origin token.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedAnchor {
    point: Option<Point>,
    left: bool,
}

const MAX_ANCHORS: usize = 1024;

struct Limited(Vec<u8>);
impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > BYTE_LIMIT - 8 - self.0.len() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Detect accidental corruption, including a torn write. No authenticity claim.
fn checksum(input: &[u8]) -> [u8; 8] {
    input
        .iter()
        .fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        })
        .to_le_bytes()
}

impl Replica {
    /// Serialize the seed, writer, revision and complete causal history (64 MiB maximum).
    /// Includes deleted text. Store privately and atomically. Never resume two copies
    /// of the same writer. The host is responsible for durable publication.
    pub fn checkpoint(&self) -> io::Result<Vec<u8>> {
        self.checkpoint_with_anchors(&[])
    }

    /// Store up to 1,024 ordered cursor, selection or viewport anchors in
    /// the same atomic payload. The host assigns meaning to each slot.
    pub fn checkpoint_with_anchors(&self, anchors: &[Anchor]) -> io::Result<Vec<u8>> {
        if anchors.len() > MAX_ANCHORS {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut saved = Vec::with_capacity(anchors.len());
        for anchor in anchors {
            self.resolve(anchor)
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            saved.push(SavedAnchor {
                point: anchor.point,
                left: anchor.bias == Bias::Left,
            });
        }
        if self.seed.bytes() > BYTE_LIMIT {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let record = Record {
            anchors: saved,
            parent: self.parent.clone(),
            seed: self
                .seed
                .read(0..self.seed.bytes())
                .ok_or(io::ErrorKind::InvalidData)?,
            lineage: self.lineage.clone(),
            writer: self.writer,
            revision: self.snapshot().revision(),
            events: self
                .events
                .iter()
                .map(|(id, op)| (*id, op.as_ref()))
                .collect(),
        };
        let magic = if record.parent.is_some() || !record.anchors.is_empty() {
            EXTENDED
        } else {
            ORIGINAL
        };
        let mut output = Limited(magic.to_vec());
        serde_json::to_writer(&mut output, &record).map_err(io::Error::other)?;
        let digest = checksum(&output.0);
        output.0.extend(digest);
        Ok(output.0)
    }

    /// Rebuild from a trusted local checkpoint. Reject bad framing, corrupt
    /// history or inconsistent undo chains before exposing any state.
    /// This is not a network decoder or an authorization mechanism.
    pub fn recover(bytes: &[u8]) -> io::Result<Self> {
        Self::recover_with_anchors(bytes).map(|(replica, _)| replica)
    }

    /// Recover a document and its ordered positions together. Checkpoints
    /// written without view state return an empty vector.
    pub fn recover_with_anchors(bytes: &[u8]) -> io::Result<(Self, Vec<Anchor>)> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        if !(16..=BYTE_LIMIT).contains(&bytes.len())
            || (!bytes.starts_with(ORIGINAL) && !bytes.starts_with(EXTENDED))
        {
            return Err(invalid());
        }
        let (body, hash) = bytes.split_at(bytes.len() - 8);
        if checksum(body) != hash {
            return Err(invalid());
        }
        let data: Record<Op> = serde_json::from_slice(&body[8..]).map_err(|_| invalid())?;
        if bytes.starts_with(ORIGINAL) && (!data.anchors.is_empty() || data.parent.is_some()) {
            return Err(invalid());
        }
        data.replay().map_err(|_| invalid())
    }
}

#[derive(Default)]
struct History {
    undo: Vec<Id>,
    redo: Vec<Id>,
}
impl History {
    fn record(&mut self, id: Id, change: &Change) -> Result<(), Error> {
        match change {
            Change::Edit(_) => {
                self.undo.push(id);
                self.redo.clear();
            }
            Change::Enable(target, on) => {
                let (from, to) = if *on {
                    (&mut self.redo, &mut self.undo)
                } else {
                    (&mut self.undo, &mut self.redo)
                };
                if from.pop() != Some(*target) {
                    return Err(Error::Conflict);
                }
                to.push(*target);
            }
        }
        Ok(())
    }
}

impl Record<Op> {
    fn replay(self) -> Result<(Replica, Vec<Anchor>), Error> {
        if self.anchors.len() > MAX_ANCHORS
            || self.events.len() > LIMIT
            || self.revision > self.events.len() as u64
            || (self.revision == 0) != self.events.is_empty()
        {
            return Err(Error::Capacity);
        }
        let seed = Document::new(&self.seed)?.snapshot();
        let mut result = Replica::new(seed, self.writer);
        result.lineage = self.lineage;
        result.parent = self.parent;
        let mut log = Log::new();
        let mut histories = BTreeMap::<u64, History>::new();
        for (id, op) in self.events {
            if log.keys().next_back().is_some_and(|old| *old >= id)
                || op.deps.iter().any(|(writer, (dep, _))| *writer != dep.1)
                || op
                    .deps
                    .values()
                    .map(|(dep, _)| dep.0)
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    != Some(id.0)
            {
                return Err(Error::Conflict);
            }
            if let Change::Edit(hunks) = &op.change {
                if hunks.is_empty() {
                    return Err(Error::Range);
                }
                for hunk in hunks {
                    validate(&hunk.text)?;
                    if let Some(Point(run, n)) = hunk.after {
                        let origin = op.origin(run, &self.seed, &log)?;
                        if n >= origin.len() || !origin.is_char_boundary(n + 1) {
                            return Err(Error::Range);
                        }
                    }
                    for Span(run, range) in &hunk.removed {
                        let origin = op.origin(*run, &self.seed, &log)?;
                        if range.is_empty() || origin.get(range.clone()).is_none() {
                            return Err(Error::Range);
                        }
                    }
                }
            }
            histories.entry(id.1).or_default().record(id, &op.change)?;
            log.insert(id, Arc::new(op));
        }
        result.accept(&log, true)?;
        result.image.snapshot.revision = self.revision;
        if let Some(history) = histories.remove(&self.writer) {
            result.undo = history.undo;
            result.redo = history.redo;
        }
        let mut anchors = Vec::with_capacity(self.anchors.len());
        for position in self.anchors {
            let bias = if position.left {
                Bias::Left
            } else {
                Bias::Right
            };
            let anchor = result.bind(position.point, bias)?;
            result.resolve(&anchor)?;
            anchors.push(anchor);
        }
        Ok((result, anchors))
    }
}

impl Op {
    fn origin<'a>(&self, run: Run, seed: &'a str, log: &'a Log) -> Result<&'a str, Error> {
        if run == Run((0, 0), 0) {
            return Ok(seed);
        }
        let Run(id, i) = run;
        if self.deps.get(&id.1).is_none_or(|(head, _)| *head < id) {
            return Err(Error::Expired);
        }
        let Change::Edit(hunks) = &log.get(&id).ok_or(Error::Expired)?.change else {
            return Err(Error::Conflict);
        };
        Ok(&hunks.get(i).ok_or(Error::Range)?.text)
    }
}

#[test]
fn semantic_errors_are_rejected_even_with_valid_framing() {
    use crate::buffer::Actor;
    let seed = Document::new("abc").unwrap().snapshot();
    let mut r = Replica::new(seed, 1);
    r.apply(
        r.snapshot()
            .propose(Actor::Human, vec![(0..1, "x".into())])
            .unwrap(),
    )
    .unwrap();
    r.undo().unwrap();
    let bytes = r.checkpoint().unwrap();
    let data = || serde_json::from_slice::<Record<Op>>(&bytes[8..bytes.len() - 8]).unwrap();
    let mut bad = data();
    bad.events[1].1.change = Change::Enable((1, 99), false);
    assert!(bad.replay().is_err());
    let mut bad = data();
    bad.anchors.push(SavedAnchor {
        point: Some(Point(Run((0, 0), 0), 99)),
        left: false,
    });
    assert!(bad.replay().is_err());
    let mut bad = data();
    bad.events[1].1.deps.clear();
    assert!(bad.replay().is_err());
    let mut bad = data();
    let Change::Edit(hunks) = &mut bad.events[0].1.change else {
        unreachable!()
    };
    hunks[0].removed[0].1 = 0..20;
    assert!(bad.replay().is_err());
}
