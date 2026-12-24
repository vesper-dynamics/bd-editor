//! Deletion-aware diffs between snapshots and multi-hunk anchored proposals
//! that rebase across non-overlapping concurrent edits and apply atomically.

use super::{Actor, AnchorRange, Atom, Bias, Buffer, EditError, Snapshot};
use std::{collections::BTreeMap, ops::Range};

/// One contiguous difference hunk between a base [Snapshot] and a newer [Buffer].
/// Represents pure insertions, pure deletions and replacements uniformly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Half-open UTF-8 byte range in `base.text()` that was removed or replaced.
    pub base_range: Range<usize>,
    /// Half-open UTF-8 byte range in the current `text()` that was inserted or
    /// where a pure deletion occurred (`now_range.is_empty()` for pure deletions).
    pub now_range: Range<usize>,
    /// Text removed from `base.text()`. Empty for pure insertions.
    pub removed: String,
    /// Text present in `now.text()`. Empty for pure deletions.
    pub inserted: String,
    /// Distinct actors that authored the inserted characters, in document order.
    pub actors: Vec<Actor>,
}

/// One anchored replacement hunk inside an [AnchoredProposal].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnchoredHunk {
    /// Target span anchored in the proposal's base snapshot.
    pub target: AnchorRange,
    /// Original text captured when the proposal was created.
    pub before: String,
    /// Proposed replacement text for `target`.
    pub after: String,
}

/// Result of rebasing an [AnchoredProposal] against a newer buffer state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RebaseOutcome {
    /// No concurrent edit touched any target span; every hunk rebased cleanly.
    Clean(Vec<Range<usize>>),
    /// At least one hunk's target span was modified or crossed concurrently.
    Conflict {
        /// Rebased byte ranges for every hunk in the current buffer.
        ranges: Vec<Range<usize>>,
        /// Zero-based indices of conflicting hunks.
        conflicts: Vec<usize>,
    },
    /// The buffer does not contain all anchors required to rebase this proposal.
    Unrelated,
}

/// Reason applying an [AnchoredProposal] was rejected without mutating the buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalError {
    /// Target spans conflicted with concurrent edits (indices of conflicting hunks).
    Conflict(Vec<usize>),
    /// Buffer does not share the snapshot's causal anchors.
    Unrelated,
    /// Underlying CRDT rejected the edit (invalid text or capacity exhausted).
    Edit(EditError),
}

/// Multi-hunk collaborative proposal anchored to an immutable base [Snapshot].
/// Unlike strict revision-locked shell [crate::Proposal], non-overlapping edits
/// elsewhere in the document rebase cleanly; overlapping edits are reported as
/// explicit conflicts and never silently overwritten.
#[derive(Clone, Debug)]
pub struct AnchoredProposal {
    base: Snapshot,
    actor: Actor,
    hunks: Vec<AnchoredHunk>,
}

impl AnchoredProposal {
    /// Build a proposal from non-overlapping UTF-8 ranges in `base`.
    /// Returns `None` if `edits` is empty, out of bounds, splits a scalar, or overlaps.
    pub fn new(
        base: Snapshot,
        actor: Actor,
        mut edits: Vec<(Range<usize>, String)>,
    ) -> Option<Self> {
        if edits.is_empty() {
            return None;
        }
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let mut prev_end = 0usize;
        let mut hunks = Vec::with_capacity(edits.len());
        for (i, (range, after)) in edits.into_iter().enumerate() {
            let before = base.text().get(range.clone())?.to_owned();
            if i > 0 && range.start < prev_end {
                return None;
            }
            let (start_bias, end_bias) = if range.is_empty() {
                (Bias::Left, Bias::Right)
            } else {
                (Bias::Right, Bias::Left)
            };
            let target = base.anchor_range(range.clone(), start_bias, end_bias)?;
            prev_end = range.end;
            hunks.push(AnchoredHunk {
                target,
                before,
                after,
            });
        }
        Some(Self { base, actor, hunks })
    }

    /// Snapshot on which this proposal was authored.
    pub fn base(&self) -> &Snapshot {
        &self.base
    }

    /// Participant that authored this proposal.
    pub const fn actor(&self) -> Actor {
        self.actor
    }

    /// Ordered non-overlapping hunks in this proposal.
    pub fn hunks(&self) -> &[AnchoredHunk] {
        &self.hunks
    }

    /// Rebase every hunk against `buffer` without mutating `buffer`.
    pub fn rebase(&self, buffer: &Buffer) -> RebaseOutcome {
        let mut ranges = Vec::with_capacity(self.hunks.len());
        let mut conflicts = Vec::new();
        for (idx, hunk) in self.hunks.iter().enumerate() {
            let Some(range) = buffer.resolve_range(hunk.target) else {
                return RebaseOutcome::Unrelated;
            };
            let Some(changed) = buffer.has_edits_in(&self.base, hunk.target) else {
                return RebaseOutcome::Unrelated;
            };
            if changed {
                conflicts.push(idx);
            }
            ranges.push(range);
        }
        for i in 1..ranges.len() {
            if ranges[i].start < ranges[i - 1].end {
                if !conflicts.contains(&(i - 1)) {
                    conflicts.push(i - 1);
                }
                if !conflicts.contains(&i) {
                    conflicts.push(i);
                }
            }
        }
        conflicts.sort_unstable();
        if conflicts.is_empty() {
            RebaseOutcome::Clean(ranges)
        } else {
            RebaseOutcome::Conflict { ranges, conflicts }
        }
    }

    /// Atomically apply all hunks to `buffer` when rebasing is conflict-free.
    /// Any conflict or CRDT error leaves `buffer` completely untouched.
    pub fn apply(&self, buffer: &mut Buffer) -> Result<(), ProposalError> {
        let ranges = match self.rebase(buffer) {
            RebaseOutcome::Clean(ranges) => ranges,
            RebaseOutcome::Conflict { conflicts, .. } => {
                return Err(ProposalError::Conflict(conflicts));
            }
            RebaseOutcome::Unrelated => return Err(ProposalError::Unrelated),
        };
        let mut staged = buffer.clone();
        for (hunk, range) in self.hunks.iter().zip(ranges).rev() {
            staged
                .replace(self.actor, staged.revision(), range, &hunk.after)
                .map_err(ProposalError::Edit)?;
        }
        *buffer = staged;
        Ok(())
    }
}

impl Buffer {
    /// Compute exact ordered differences (insertions, deletions and replacements)
    /// between `base` and the current buffer. Returns `None` if `base` contains
    /// visible atoms unknown to this replica.
    pub fn diff_since(&self, base: &Snapshot) -> Option<Vec<Change>> {
        let base_vis: BTreeMap<Atom, char> = base
            .visible_atoms()
            .iter()
            .copied()
            .zip(base.text().chars())
            .collect();
        let ordered = self.order();
        let mut matched_base = 0usize;
        let mut base_offset = 0usize;
        let mut now_offset = 0usize;
        let mut changes: Vec<Change> = Vec::new();
        let mut open: Option<Change> = None;

        for (atom, ch, is_now) in ordered {
            let was_base = match base_vis.get(&atom) {
                Some(&base_ch) if base_ch == ch => {
                    matched_base += 1;
                    true
                }
                Some(_) => return None,
                None => false,
            };
            let len = ch.len_utf8();
            match (was_base, is_now) {
                (true, true) => {
                    if let Some(hunk) = open.take() {
                        changes.push(hunk);
                    }
                    base_offset += len;
                    now_offset += len;
                }
                (true, false) => {
                    let hunk = open.get_or_insert_with(|| Change {
                        base_range: base_offset..base_offset,
                        now_range: now_offset..now_offset,
                        removed: String::new(),
                        inserted: String::new(),
                        actors: Vec::new(),
                    });
                    hunk.base_range.end = base_offset + len;
                    hunk.removed.push(ch);
                    base_offset += len;
                }
                (false, true) => {
                    let hunk = open.get_or_insert_with(|| Change {
                        base_range: base_offset..base_offset,
                        now_range: now_offset..now_offset,
                        removed: String::new(),
                        inserted: String::new(),
                        actors: Vec::new(),
                    });
                    hunk.now_range.end = now_offset + len;
                    hunk.inserted.push(ch);
                    let actor = atom.0.1;
                    if !hunk.actors.contains(&actor) {
                        hunk.actors.push(actor);
                    }
                    now_offset += len;
                }
                (false, false) => {}
            }
        }
        if matched_base != base_vis.len() {
            return None;
        }
        if let Some(hunk) = open.take() {
            changes.push(hunk);
        }
        Some(changes)
    }
}
