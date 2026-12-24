//! Independent, single-writer replicas of one immutable document seed.
//! Optional checkpoints preserve causal identities. The host owns storage and transport.
#[cfg(feature = "persistence")]
mod checkpoint;
mod cutover;
pub use cutover::LateReview;
mod identity;
use identity::Token;
mod exchange;
mod spans;
use super::{Error, Proposal, Snapshot};
use crate::buffer::Bias;
use spans::{Image, Point, Run, Span};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const LIMIT: usize = 8192;
// Total Lamport order with writer as the deterministic tie breaker.
type Id = (u64, u64);
type Heads = BTreeMap<u64, (Id, Token)>;
type Log = BTreeMap<Id, Arc<Op>>;
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
struct Hunk {
    after: Option<Point>,
    removed: Vec<Span>,
    text: String,
}
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
enum Change {
    Edit(Vec<Hunk>),
    Enable(Id, bool),
}
#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
struct Op {
    token: Token,
    deps: Heads,
    change: Change,
}

/// Opaque causal frontier. Equality compares lineage and writer heads,
/// independent of delivery order, batching and local snapshot counters.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
pub struct Version {
    lineage: Token,
    heads: Heads,
}
/// Immutable incremental exchange, safe to deliver repeatedly.
#[derive(Clone)]
pub struct Batch {
    lineage: Token,
    events: Log,
}
impl Batch {
    /// Number of operations, excluding shared dependencies.
    pub fn count(&self) -> usize {
        self.events.len()
    }
}
/// A durable position within the retained history. Use two for a selection.
#[derive(Clone)]
pub struct Anchor {
    lineage: Token,
    point: Option<Point>,
    origin: Option<Token>,
    bias: Bias,
}
/// Indexed text plus causal history. Allocate a fresh writer for each fork.
pub struct Replica {
    parent: Option<Version>,
    lineage: Token,
    writer: u64,
    seed: Snapshot,
    image: Image,
    heads: Heads,
    events: Log,
    undo: Vec<Id>,
    redo: Vec<Id>,
}
impl Replica {
    /// Begin a new lineage, even if another replica has identical seed text.
    pub fn new(mut seed: Snapshot, writer: u64) -> Self {
        seed.identity = Arc::new(());
        seed.revision = 0;
        Self {
            lineage: Token::default(),
            parent: None,
            writer,
            image: Image::new(seed.clone()),
            seed,
            heads: Heads::new(),
            events: Log::new(),
            undo: vec![],
            redo: vec![],
        }
    }
    /// Join this exact state. The host assigns unique writer numbers.
    pub fn fork(&self, writer: u64) -> Result<Self, Error> {
        if writer == self.writer || self.heads.contains_key(&writer) {
            return Err(Error::Conflict);
        }
        Ok(Self {
            lineage: self.lineage.clone(),
            writer,
            parent: self.parent.clone(),
            image: self.image.clone(),
            seed: self.seed.clone(),
            heads: self.heads.clone(),
            events: self.events.clone(),
            undo: vec![],
            redo: vec![],
        })
    }
    /// Start a fresh lineage after a coordinated stop. Supply all other writers,
    /// including silent peers. Every known writer must acknowledge the same log.
    /// The old replicas remain usable for recovery. Old anchors, batches, reviews
    /// and undo stacks belong to that lineage only. Use fork to join the new one.
    pub fn compact(&self, peers: &[&Self]) -> Result<Self, Error> {
        let mut writers = BTreeSet::from([self.writer]);
        for peer in peers {
            self.check(&peer.lineage)?;
            if !writers.insert(peer.writer)
                || self.heads != peer.heads
                || self.events != peer.events
            {
                return Err(Error::Conflict);
            }
        }
        if self.heads.keys().any(|id| !writers.contains(id)) {
            return Err(Error::Expired);
        }
        let mut next = Self::new(self.snapshot(), self.writer);
        next.parent = Some(self.version());
        Ok(next)
    }

    /// Local headroom including toggles. Reserve room for in-flight peer operations.
    pub fn remaining_capacity(&self) -> usize {
        LIMIT - self.events.len()
    }

    /// Constant-time indexed read snapshot. Proposals expire on any new operation.
    pub fn snapshot(&self) -> Snapshot {
        self.image.snapshot.clone()
    }
    /// Remember the current delivery frontier.
    pub fn version(&self) -> Version {
        Version {
            lineage: self.lineage.clone(),
            heads: self.heads.clone(),
        }
    }
    /// Full history for recovery after missed batches.
    pub fn history(&self) -> Batch {
        Batch {
            lineage: self.lineage.clone(),
            events: self.events.clone(),
        }
    }
    /// Operations absent from the receiving frontier. Unknown writers may be concurrent.
    pub fn since(&self, v: &Version) -> Result<Batch, Error> {
        self.check(&v.lineage)?;
        let mut events = Log::new();
        for (&id, op) in &self.events {
            if v.heads.get(&id.1).is_none_or(|(head, _)| *head < id) {
                events.insert(id, op.clone());
            } else if let Some((head, token)) = v.heads.get(&id.1)
                && *head == id
                && *token != op.token
            {
                return Err(Error::Conflict);
            }
        }
        Ok(Batch {
            lineage: self.lineage.clone(),
            events,
        })
    }
    fn check(&self, lineage: &Token) -> Result<(), Error> {
        if lineage == &self.lineage {
            Ok(())
        } else {
            Err(Error::Unrelated)
        }
    }
    /// Bind a cursor or viewport to the neighboring run. Reject split graphemes.
    pub fn anchor(&self, n: usize, bias: Bias) -> Result<Anchor, Error> {
        if self.image.snapshot.snap(n, bias) != n {
            return Err(Error::Range);
        }
        let point = match bias {
            Bias::Left => n.checked_sub(1).and_then(|i| self.image.byte(i)),
            Bias::Right => self.image.byte(n),
        };
        self.bind(point, bias)
    }

    fn origin(&self, point: Option<Point>) -> Result<Option<Token>, Error> {
        match point {
            None | Some(Point(Run((0, 0), 0), _)) => Ok(None),
            Some(Point(Run(id, _), _)) => Ok(Some(
                self.events.get(&id).ok_or(Error::Expired)?.token.clone(),
            )),
        }
    }

    fn bind(&self, point: Option<Point>, bias: Bias) -> Result<Anchor, Error> {
        Ok(Anchor {
            origin: self.origin(point)?,
            lineage: self.lineage.clone(),
            point,
            bias,
        })
    }
    /// Resolve after delivery. Missing origin runs require synchronization.
    pub fn resolve(&self, a: &Anchor) -> Result<usize, Error> {
        self.check(&a.lineage)?;
        if self.origin(a.point)? != a.origin {
            return Err(Error::Conflict);
        }
        let n = match a.point {
            None if a.bias == Bias::Left => 0,
            None => self.image.snapshot.bytes(),
            Some(p) => self
                .image
                .offset(p, a.bias == Bias::Left)
                .ok_or(Error::Expired)?,
        };
        Ok(self.image.snapshot.snap(n, a.bias))
    }
    /// Publish a reviewed transaction only against the precise state shown.
    pub fn apply(&mut self, p: Proposal) -> Result<(), Error> {
        if !Arc::ptr_eq(&p.base().identity, &self.image.snapshot.identity) {
            return Err(Error::Conflict);
        }
        let hunks = p
            .edits()
            .iter()
            .map(|(r, text)| Hunk {
                // A descendant follows the restored span when a replacement is undone.
                after: r.end.checked_sub(1).and_then(|i| self.image.byte(i)),
                removed: self.image.targets(r.clone()),
                text: text.clone(),
            })
            .collect();
        let id = self.local(Change::Edit(hunks))?;
        self.undo.push(id);
        self.redo.clear();
        Ok(())
    }
    /// Reverse the last enabled local transaction, retaining peer insertions.
    pub fn undo(&mut self) -> Result<bool, Error> {
        self.toggle(false)
    }
    /// Replay the most recently undone local transaction.
    pub fn redo(&mut self) -> Result<bool, Error> {
        self.toggle(true)
    }
    fn toggle(&mut self, on: bool) -> Result<bool, Error> {
        let Some(&target) = (if on { &self.redo } else { &self.undo }).last() else {
            return Ok(false);
        };
        self.local(Change::Enable(target, on))?;
        let (from, to) = if on {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        from.pop();
        to.push(target);
        Ok(true)
    }
}
