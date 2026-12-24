//! Stable, opaque CRDT anchors with explicit insertion-boundary bias.
//! Anchors name causal identities rather than byte offsets so cursors,
//! selections, diagnostics and AI proposals rebase across concurrent edits.

use super::{Atom, Buffer};
use std::ops::Range;

/// How an anchor behaves when new text is inserted at its exact boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bias {
    /// Stay to the left of text inserted at this boundary.
    Left,
    /// Stay to the right of text inserted at this boundary.
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorPoint {
    Start,
    End,
    After(Atom),
    Before(Atom),
}

/// Opaque CRDT-relative position that remains meaningful across concurrent
/// edits, deletions, merges and actor undo/redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    point: AnchorPoint,
    bias: Bias,
}

impl Anchor {
    /// Anchor pinned to the start of the buffer (left-biased).
    pub const fn start() -> Self {
        Self {
            point: AnchorPoint::Start,
            bias: Bias::Left,
        }
    }

    /// Anchor pinned to the end of the buffer (right-biased).
    pub const fn end() -> Self {
        Self {
            point: AnchorPoint::End,
            bias: Bias::Right,
        }
    }

    /// Insertion-boundary affinity chosen when this anchor was created.
    pub const fn bias(&self) -> Bias {
        self.bias
    }
}

/// Pair of CRDT anchors representing a collaborative selection, annotation,
/// diagnostic or AI proposal target span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnchorRange {
    /// Leading boundary anchor.
    pub start: Anchor,
    /// Trailing boundary anchor.
    pub end: Anchor,
}

impl AnchorRange {
    /// Build an anchor range from its two endpoint anchors.
    pub const fn new(start: Anchor, end: Anchor) -> Self {
        Self { start, end }
    }
}

pub(super) fn anchor_from_visible(
    text: &str,
    visible: &[Atom],
    offset: usize,
    bias: Bias,
) -> Option<Anchor> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return None;
    }
    let point = match bias {
        Bias::Left => {
            if offset == 0 {
                AnchorPoint::Start
            } else {
                let index = text[..offset].chars().count();
                AnchorPoint::After(*visible.get(index.checked_sub(1)?)?)
            }
        }
        Bias::Right => {
            if offset == text.len() {
                AnchorPoint::End
            } else {
                let index = text[..offset].chars().count();
                AnchorPoint::Before(*visible.get(index)?)
            }
        }
    };
    Some(Anchor { point, bias })
}

pub(super) fn resolve_in_visible(text: &str, visible: &[Atom], anchor: Anchor) -> Option<usize> {
    match anchor.point {
        AnchorPoint::Start => Some(0),
        AnchorPoint::End => Some(text.len()),
        AnchorPoint::After(target) => {
            let char_idx = visible.iter().position(|&atom| atom == target)?;
            let (byte_idx, ch) = text.char_indices().nth(char_idx)?;
            Some(byte_idx + ch.len_utf8())
        }
        AnchorPoint::Before(target) => {
            let char_idx = visible.iter().position(|&atom| atom == target)?;
            let (byte_idx, _) = text.char_indices().nth(char_idx)?;
            Some(byte_idx)
        }
    }
}

pub(super) fn resolve_in_order(order: &[(Atom, char, bool)], anchor: Anchor) -> Option<usize> {
    match anchor.point {
        AnchorPoint::Start => Some(0),
        AnchorPoint::End => {
            let len: usize = order
                .iter()
                .filter_map(|&(_, ch, vis)| vis.then_some(ch.len_utf8()))
                .sum();
            Some(len)
        }
        AnchorPoint::After(target) => {
            let mut bytes = 0usize;
            for &(atom, ch, vis) in order {
                if vis {
                    bytes += ch.len_utf8();
                }
                if atom == target {
                    return Some(bytes);
                }
            }
            None
        }
        AnchorPoint::Before(target) => {
            let mut bytes = 0usize;
            for &(atom, ch, vis) in order {
                if atom == target {
                    return Some(bytes);
                }
                if vis {
                    bytes += ch.len_utf8();
                }
            }
            None
        }
    }
}

pub(super) fn clamp_range(start: usize, end: usize) -> Range<usize> {
    start..end.max(start)
}

impl Buffer {
    /// Create a stable CRDT anchor at a UTF-8 scalar boundary in the visible text.
    /// Returns `None` if `offset` is out of bounds or splits a UTF-8 scalar.
    pub fn anchor_at(&self, offset: usize, bias: Bias) -> Option<Anchor> {
        anchor_from_visible(&self.text, &self.visible, offset, bias)
    }

    /// Create an anchored half-open span at UTF-8 scalar boundaries.
    /// Returns `None` if `range.start > range.end` or either offset is invalid.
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

    /// Resolve a CRDT anchor into a UTF-8 byte offset in the current visible text.
    /// Returns `None` if the anchor references an atom unknown to this replica.
    pub fn resolve(&self, anchor: Anchor) -> Option<usize> {
        if let Some(offset) = resolve_in_visible(&self.text, &self.visible, anchor) {
            return Some(offset);
        }
        let ordered = self.order();
        resolve_in_order(&ordered, anchor)
    }

    /// Resolve an anchor range into a non-inverted UTF-8 byte range.
    /// Returns `None` if either endpoint is unknown to this replica.
    pub fn resolve_range(&self, range: AnchorRange) -> Option<Range<usize>> {
        let start = self.resolve(range.start)?;
        let end = self.resolve(range.end)?;
        Some(clamp_range(start, end))
    }
}
