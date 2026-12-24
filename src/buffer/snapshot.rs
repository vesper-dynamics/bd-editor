//! Immutable buffer snapshots, contiguous authorship attribution, undo-impact
//! inspection and atom-level conflict detection for collaborative context and
//! proposal rebasing.

use super::{
    Actor, Anchor, AnchorRange, Atom, Bias, Buffer, Event,
    anchor::{anchor_from_visible, clamp_range, resolve_in_order, resolve_in_visible},
};
use std::{collections::BTreeSet, ops::Range, sync::Arc};

/// Contiguous visible UTF-8 span introduced by one authoring event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribution {
    /// Half-open UTF-8 byte range in the visible text.
    pub range: Range<usize>,
    /// Participant whose edit authored this span.
    pub actor: Actor,
    /// Logical Lamport timestamp of the authoring edit.
    pub clock: u64,
}

/// Dependency summary for the next undo operation of a given actor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UndoImpact {
    /// Logical Lamport timestamp of the edit that would be undone.
    pub clock: u64,
    /// Number of active edits by other actors that anchored on or removed
    /// atoms introduced by the undone edit.
    pub dependent_edits: usize,
}

impl UndoImpact {
    /// Whether undoing this edit interacts with active edits by other actors.
    pub const fn affects_other_actors(&self) -> bool {
        self.dependent_edits > 0
    }
}

/// Immutable point-in-time view of a collaborative buffer for rendering,
/// context extraction and proposal conflict checking.
#[derive(Clone, Debug)]
pub struct Snapshot {
    // Multiple proposals can share one frozen revision without copying
    // its text, visibility index or tombstone order on each clone.
    text: Arc<str>,
    visible: Arc<[Atom]>,
    order: Arc<[(Atom, char, bool)]>,
    revision: u64,
}

impl Snapshot {
    /// Visible UTF-8 text captured by this snapshot.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Local revision at the moment this snapshot was taken.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Create an anchor at a UTF-8 scalar boundary in this snapshot.
    pub fn anchor_at(&self, offset: usize, bias: Bias) -> Option<Anchor> {
        anchor_from_visible(&self.text, &self.visible, offset, bias)
    }

    /// Create an anchor range at UTF-8 scalar boundaries in this snapshot.
    pub fn anchor_range(
        &self,
        range: Range<usize>,
        start_bias: Bias,
        end_bias: Bias,
    ) -> Option<AnchorRange> {
        if range.start > range.end {
            return None;
        }
        let start = self.anchor_at(range.start, start_bias)?;
        let end = self.anchor_at(range.end, end_bias)?;
        Some(AnchorRange::new(start, end))
    }

    /// Resolve an anchor into a UTF-8 byte offset within this snapshot.
    pub fn resolve(&self, anchor: Anchor) -> Option<usize> {
        resolve_in_visible(&self.text, &self.visible, anchor)
            .or_else(|| resolve_in_order(&self.order, anchor))
    }

    /// Resolve an anchor range into a non-inverted UTF-8 byte range.
    pub fn resolve_range(&self, range: AnchorRange) -> Option<Range<usize>> {
        let start = self.resolve(range.start)?;
        let end = self.resolve(range.end)?;
        Some(clamp_range(start, end))
    }

    /// Contiguous visible spans grouped by authoring event.
    pub fn attributions(&self) -> Vec<Attribution> {
        collect_attributions(&self.text, &self.visible, |_| true)
    }

    fn atoms_in(&self, range: Range<usize>) -> Option<&[Atom]> {
        visible_atom_slice(&self.text, &self.visible, range)
    }

    pub(super) fn visible_atoms(&self) -> &[Atom] {
        &self.visible
    }
}

fn visible_atom_slice<'a>(
    text: &str,
    visible: &'a [Atom],
    range: Range<usize>,
) -> Option<&'a [Atom]> {
    if range.start > range.end || range.end > text.len() {
        return None;
    }
    if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
        return None;
    }
    let start = text[..range.start].chars().count();
    let count = text[range.clone()].chars().count();
    visible.get(start..start + count)
}

fn collect_attributions(
    text: &str,
    visible: &[Atom],
    include: impl Fn(Atom) -> bool,
) -> Vec<Attribution> {
    let mut spans: Vec<Attribution> = Vec::new();
    for (&atom, (byte_idx, ch)) in visible.iter().zip(text.char_indices()) {
        if !include(atom) {
            continue;
        }
        let end = byte_idx + ch.len_utf8();
        let clock = atom.0.0;
        let actor = atom.0.1;
        if let Some(last) = spans.last_mut()
            && last.range.end == byte_idx
            && last.actor == actor
            && last.clock == clock
        {
            last.range.end = end;
        } else {
            spans.push(Attribution {
                range: byte_idx..end,
                actor,
                clock,
            });
        }
    }
    spans
}

impl Buffer {
    /// Capture an immutable point-in-time snapshot of this buffer.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: Arc::from(self.text.as_str()),
            visible: Arc::from(self.visible.as_slice()),
            order: self.order().into(),
            revision: self.revision,
        }
    }

    /// Partition the current visible text into contiguous spans attributed to
    /// their authoring `(actor, clock)` events.
    pub fn attributions(&self) -> Vec<Attribution> {
        collect_attributions(&self.text, &self.visible, |_| true)
    }

    /// Inspect whether undoing `actor`'s most recent active edit interacts
    /// with active edits authored by any other actor.
    pub fn undo_impact(&self, actor: Actor) -> Option<UndoImpact> {
        let target = self.active_undo_target(actor, false)?;
        let enabled = self.enabled_map();
        let mut dependent_edits = 0usize;
        for (&id, event) in &self.events {
            if id.1 == actor || !*enabled.get(&id).unwrap_or(&true) {
                continue;
            }
            if let Event::Replace { after, removed, .. } = event {
                let anchored_on = after.is_some_and(|atom| atom.0 == target);
                let removed_from = removed.iter().any(|atom| atom.0 == target);
                if anchored_on || removed_from {
                    dependent_edits += 1;
                }
            }
        }
        Some(UndoImpact {
            clock: target.0,
            dependent_edits,
        })
    }

    /// Check at CRDT atom granularity whether the text inside `range` changed
    /// between `base` and the current buffer. Non-overlapping edits outside
    /// `range` return `Some(false)`; unknown anchors return `None`.
    pub fn has_edits_in(&self, base: &Snapshot, range: AnchorRange) -> Option<bool> {
        let base_bytes = base.resolve_range(range)?;
        let now_bytes = self.resolve_range(range)?;
        // A different document can reuse actor clocks. An equal atom
        // coordinate must never be enough to replace different text.
        if base.text.get(base_bytes.clone())? != self.text.get(now_bytes.clone())? {
            return Some(true);
        }
        let base_atoms = base.atoms_in(base_bytes)?;
        let now_atoms = visible_atom_slice(&self.text, &self.visible, now_bytes)?;
        Some(base_atoms != now_atoms)
    }

    /// Return contiguous visible spans present now that were not visible in
    /// `base`, preserving exact `(actor, clock)` authorship.
    pub fn changed_spans_since(&self, base: &Snapshot) -> Vec<Attribution> {
        let prior: BTreeSet<Atom> = base.visible.iter().copied().collect();
        collect_attributions(&self.text, &self.visible, |atom| !prior.contains(&atom))
    }
}
