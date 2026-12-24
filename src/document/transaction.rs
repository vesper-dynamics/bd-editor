//! Optimistic document proposals. Rebase disjoint changes through a bounded journal;
//! commit all hunks as one undo step only after every target passes validation.
use super::{Node, Snapshot};
use crate::buffer::{Actor, Bias};
use std::{collections::VecDeque, ops::Range, sync::Arc};

/// Failure leaves the current root, history and revision unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Different document identity.
    Unrelated,
    /// Base revision fell outside the rebase window.
    Expired,
    /// Concurrent edit intersects the proposed change.
    Conflict,
    /// Empty transaction, overlapping spans or split grapheme.
    Range,
    /// Unsupported controls or directional overrides.
    Text,
    /// Exhausted revision or document capacity.
    Capacity,
}
type Hunk = (Range<usize>, String);
/// An immutable, document-bound set of edits. Review before applying.
#[derive(Clone)]
pub struct Proposal {
    base: Snapshot,
    actor: Actor,
    hunks: Vec<Hunk>,
}
impl Proposal {
    /// Source of the proposed text.
    pub fn actor(&self) -> Actor {
        self.actor
    }
    /// Original revision and text for review.
    pub fn base(&self) -> &Snapshot {
        &self.base
    }
    /// Ordered, non-overlapping replacements in base coordinates.
    pub fn edits(&self) -> &[(Range<usize>, String)] {
        &self.hunks
    }
}
pub(super) fn validate(text: &str) -> Result<(), Error> {
    if text.chars().any(|c| {
        c.is_control() && !matches!(c, '\n' | '\t')
            || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    }) {
        return Err(Error::Text);
    }
    Ok(())
}
impl Snapshot {
    /// Stage edits from either writer. Bounds are in this snapshot, never the live draft.
    pub fn propose(&self, actor: Actor, mut hunks: Vec<Hunk>) -> Result<Proposal, Error> {
        if hunks.is_empty() {
            return Err(Error::Range);
        }
        hunks.sort_by_key(|(r, _)| r.start);
        let mut prev: Option<&Range<usize>> = None;
        for (r, text) in &hunks {
            if r.end < r.start
                || r.end > self.bytes()
                || prev.is_some_and(|p| p.end > r.start || p.start == r.start)
                || self.snap(r.start, Bias::Left) != r.start
                || self.snap(r.end, Bias::Left) != r.end
            {
                return Err(Error::Range);
            }
            validate(text)?;
            prev = Some(r);
        }
        Ok(Proposal {
            base: self.clone(),
            actor,
            hunks,
        })
    }
}

#[derive(Clone)]
struct Change {
    before: Range<usize>,
    after: Range<usize>,
}
/// One atomic transition. Apply to each view exactly once, in revision order.
#[derive(Clone)]
pub struct Delta {
    actor: Actor,
    changes: Arc<[Change]>,
    snapshot: Snapshot,
}
impl Delta {
    /// Original author, including during history traversal.
    pub fn actor(&self) -> Actor {
        self.actor
    }
    /// Destination revision.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    /// Changed byte ranges before and after the transaction.
    pub fn spans(&self) -> impl Iterator<Item = (Range<usize>, Range<usize>)> + '_ {
        self.changes
            .iter()
            .map(|c| (c.before.clone(), c.after.clone()))
    }
    fn raw(&self, n: usize, bias: Bias) -> usize {
        let mut mapped = n;
        for c in self.changes.iter() {
            if n < c.before.start {
                break;
            }
            // Multiple adjacent deletions undo as insertions at one boundary.
            if n == c.before.start && c.before.is_empty() && bias == Bias::Right {
                mapped = c.after.end;
                continue;
            }
            if n < c.before.end || n == c.before.start && c.before.is_empty() {
                return if bias == Bias::Left {
                    c.after.start
                } else {
                    c.after.end
                };
            }
            mapped = c.after.end.saturating_add(n - c.before.end);
        }
        mapped
    }
    /// Translate a view position through this edit. Snap to a valid grapheme boundary.
    pub fn map(&self, n: usize, bias: Bias) -> usize {
        self.snapshot.snap(self.raw(n, bias), bias)
    }
    fn translate(&self, r: &Range<usize>) -> Result<Range<usize>, Error> {
        for c in self.changes.iter() {
            let old = &c.before;
            if old.start < r.end && r.start < old.end || r.is_empty() && old.start == r.start {
                return Err(Error::Conflict);
            }
        }
        let start = self.raw(r.start, Bias::Right);
        let end = self.raw(r.end, Bias::Left);
        if start > end
            || self.snapshot.snap(start, Bias::Left) != start
            || self.snapshot.snap(end, Bias::Right) != end
        {
            return Err(Error::Conflict);
        }
        Ok(start..end)
    }
}
struct Step {
    before: Arc<Node>,
    after: Arc<Node>,
    actor: Actor,
    changes: Arc<[Change]>,
}
/// The sole writer of a document. Snapshots and proposals can travel between threads.
/// History is global and chronological. Use the command Buffer for peer replication.
pub struct Document {
    state: Snapshot,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    journal: VecDeque<Delta>,
    limit: usize,
}
impl Document {
    /// Load LF-separated text with 256 undo and rebase steps.
    pub fn new(text: &str) -> Result<Self, Error> {
        Self::with_history(text, 256)
    }
    /// Bound retained transactions. Zero disables history and stale proposal rebasing.
    pub fn with_history(text: &str, limit: usize) -> Result<Self, Error> {
        validate(text)?;
        Ok(Self::from_root(Node::from(text), limit))
    }
    pub(super) fn from_root(root: Arc<Node>, limit: usize) -> Self {
        Self {
            state: Snapshot {
                root,
                identity: Arc::new(()),
                revision: 0,
            },
            undo: VecDeque::new(),
            redo: vec![],
            journal: VecDeque::new(),
            limit,
        }
    }
    /// Share the immutable tree.
    pub fn snapshot(&self) -> Snapshot {
        self.state.clone()
    }
    /// One edit against the live document.
    pub fn edit(&mut self, actor: Actor, range: Range<usize>, text: &str) -> Result<Delta, Error> {
        self.apply(self.state.propose(actor, vec![(range, text.into())])?)
    }
    /// Inspect translated targets without mutating the document.
    pub fn review(&self, p: &Proposal) -> Result<Vec<Range<usize>>, Error> {
        if !Arc::ptr_eq(&self.state.identity, &p.base.identity) {
            return Err(Error::Unrelated);
        }
        let distance = self.state.revision - p.base.revision;
        if distance > self.journal.len() as u64 {
            return Err(Error::Expired);
        }
        let mut spans: Vec<_> = p.hunks.iter().map(|(r, _)| r.clone()).collect();
        for d in self
            .journal
            .iter()
            .skip(self.journal.len() - distance as usize)
        {
            for span in &mut spans {
                *span = d.translate(span)?;
            }
        }
        if spans
            .windows(2)
            .any(|w| w[0].start == w[1].start || w[0].end > w[1].start)
        {
            return Err(Error::Conflict);
        }
        Ok(spans)
    }
    /// Commit a reviewed proposal. No execution or persistence occurs here.
    pub fn apply(&mut self, p: Proposal) -> Result<Delta, Error> {
        let spans = self.review(&p)?;
        if self.state.revision == u64::MAX {
            return Err(Error::Capacity);
        }
        let mut root = self.state.root.clone();
        let mut changes = vec![];
        let (mut old, mut new) = (0, 0usize);
        for (r, (_, text)) in spans.iter().zip(&p.hunks) {
            let start = new.checked_add(r.start - old).ok_or(Error::Capacity)?;
            new = start.checked_add(text.len()).ok_or(Error::Capacity)?;
            old = r.end;
            changes.push(Change {
                before: r.clone(),
                after: start..new,
            });
        }
        for (r, (_, text)) in spans.into_iter().zip(p.hunks).rev() {
            root = root.replace(r, &text).ok_or(Error::Range)?;
        }
        let changes: Arc<[Change]> = changes.into();
        self.redo.clear();
        self.undo.push_back(Step {
            before: self.state.root.clone(),
            after: root.clone(),
            actor: p.actor,
            changes: changes.clone(),
        });
        if self.undo.len() > self.limit {
            self.undo.pop_front();
        }
        Ok(self.publish(root, p.actor, changes))
    }
    fn publish(&mut self, root: Arc<Node>, actor: Actor, changes: Arc<[Change]>) -> Delta {
        self.state.root = root;
        self.state.revision += 1;
        let delta = Delta {
            actor,
            changes,
            snapshot: self.snapshot(),
        };
        self.journal.push_back(delta.clone());
        if self.journal.len() > self.limit {
            self.journal.pop_front();
        }
        delta
    }
    /// Undo one full transaction, retaining a monotonic revision.
    pub fn undo(&mut self) -> Option<Delta> {
        self.state.revision.checked_add(1)?;
        let step = self.undo.pop_back()?;
        let inverse = step
            .changes
            .iter()
            .map(|c| Change {
                before: c.after.clone(),
                after: c.before.clone(),
            })
            .collect();
        let d = self.publish(step.before.clone(), step.actor, inverse);
        self.redo.push(step);
        Some(d)
    }
    /// Restore the last undone transaction unless a new branch was started.
    pub fn redo(&mut self) -> Option<Delta> {
        self.state.revision.checked_add(1)?;
        let step = self.redo.pop()?;
        let d = self.publish(step.after.clone(), step.actor, step.changes.clone());
        self.undo.push_back(step);
        Some(d)
    }
}
