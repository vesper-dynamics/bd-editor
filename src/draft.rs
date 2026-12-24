//! Translate user gestures into CRDT edits. Cursor positions use UTF-8 byte
//! offsets at grapheme boundaries, matching Brush's completion protocol.
use crate::buffer::{Actor, Anchor, AnchorRange, Attribution, Bias, Buffer, Snapshot, UndoImpact};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// One authoritative buffer with local cursor and selection state.
#[derive(Default)]
pub struct Draft {
    // A capability shared with transient offers. Two empty prompts both
    // start at revision zero, so a revision alone cannot identify a draft.
    pub(crate) identity: Arc<()>,
    pub(crate) buffer: Buffer,
    pub(crate) cursor: usize,
    pub(crate) mark: Option<usize>,
    /// Transient feedback for the renderer. Excluded from submitted text.
    pub hint: String,
}

impl Draft {
    /// Current command without decorations or unaccepted suggestions.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }
    /// UTF-8 byte offset at a grapheme boundary, possibly the end of the command.
    pub fn cursor(&self) -> usize {
        self.cursor
    }
    /// Buffer revision for checking an offer against this draft.
    pub fn revision(&self) -> u64 {
        self.buffer.revision()
    }
    /// Create a CRDT anchor at the current cursor with the requested insertion bias.
    pub fn cursor_anchor(&self, bias: Bias) -> Anchor {
        self.buffer
            .anchor_at(self.cursor, bias)
            .unwrap_or_else(Anchor::start)
    }
    /// Create an anchor range covering the active selection, if any.
    pub fn selection_anchors(&self, start_bias: Bias, end_bias: Bias) -> Option<AnchorRange> {
        self.buffer
            .anchor_range(self.selection()?, start_bias, end_bias)
    }
    /// Resolve a CRDT anchor into a grapheme-aligned byte offset in this draft.
    pub fn resolve_anchor(&self, anchor: Anchor) -> Option<usize> {
        let raw = self.buffer.resolve(anchor)?;
        Some(self.clamp_grapheme(raw))
    }
    /// Capture an immutable point-in-time snapshot of the underlying CRDT buffer.
    pub fn snapshot(&self) -> Snapshot {
        self.buffer.snapshot()
    }
    /// Contiguous visible spans attributed to their authoring `(actor, clock)` events.
    pub fn attributions(&self) -> Vec<Attribution> {
        self.buffer.attributions()
    }
    /// Inspect whether undoing `actor`'s latest edit affects active edits by another actor.
    pub fn undo_impact(&self, actor: Actor) -> Option<UndoImpact> {
        self.buffer.undo_impact(actor)
    }
    /// Selection offsets are half-open UTF-8 byte ranges. A zero-width
    /// mark lets a later motion start selecting without mutating the draft.
    pub fn selection(&self) -> Option<Range<usize>> {
        let mark = self.mark.filter(|&m| m != self.cursor)?;
        Some(mark.min(self.cursor)..mark.max(self.cursor))
    }
    /// Whether a selection anchor is active, including a zero-width mark.
    pub fn marked(&self) -> bool {
        self.mark.is_some()
    }
    /// Clear only the selection anchor.
    pub fn unmark(&mut self) {
        self.mark = None;
    }
    /// Set anchor and cursor to valid grapheme boundaries. Return false without
    /// moving either endpoint if the range is invalid.
    pub fn select(&mut self, range: Range<usize>) -> bool {
        if self.text().get(range.clone()).is_none()
            || !self.boundary(range.start)
            || !self.boundary(range.end)
        {
            return false;
        }
        self.mark = Some(range.start);
        self.cursor = range.end;
        true
    }
    fn boundary(&self, position: usize) -> bool {
        position == self.text().len()
            || self
                .text()
                .grapheme_indices(true)
                .any(|(i, _)| i == position)
    }
    /// Ignore invalid offsets. Extending preserves or establishes the anchor.
    pub fn move_to(&mut self, position: usize, extend: bool) {
        if !self.boundary(position) {
            return;
        }
        if extend {
            self.mark.get_or_insert(self.cursor);
        } else {
            self.unmark();
        }
        self.cursor = position;
    }
    /// Previous grapheme boundary, clamped at zero.
    pub fn left(&self) -> usize {
        self.text()[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }
    /// Next grapheme boundary, clamped at the text length.
    pub fn right(&self) -> usize {
        self.cursor
            + self.text()[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }
    /// Replace a grapheme-aligned range as one human edit. Rejection leaves
    /// the command intact and sets the feedback hint.
    pub fn edit(&mut self, span: Range<usize>, text: &str) {
        if self.text().get(span.clone()).is_none()
            || !self.boundary(span.start)
            || !self.boundary(span.end)
        {
            self.hint = "Edit rejected at invalid character boundary".into();
            return;
        }
        let target = span.start + text.len();
        if let Err(reason) = self
            .buffer
            .replace(Actor::Human, self.buffer.revision(), span, text)
        {
            self.hint = format!("Edit rejected: {reason:?}");
            return;
        }
        self.finish_edit(target);
    }
    pub(crate) fn finish_edit(&mut self, target: usize) {
        self.mark = None;
        self.cursor = self.clamp_grapheme(target);
    }
    fn clamp_grapheme(&self, target: usize) -> usize {
        if target >= self.text().len() {
            return self.text().len();
        }
        self.text()
            .grapheme_indices(true)
            .find(|(i, _)| *i >= target)
            .map_or(self.text().len(), |(i, _)| i)
    }
    /// Replace the selection or insert at the cursor as a human edit.
    pub fn insert(&mut self, text: &str) {
        self.edit(self.selection().unwrap_or(self.cursor..self.cursor), text)
    }
    /// Undo or redo one edit for the specified actor, preserving cursor position
    /// through a CRDT anchor clamped to a valid grapheme boundary.
    pub fn undo(&mut self, actor: Actor, redo: bool) {
        let anchor = self.buffer.anchor_at(self.cursor, Bias::Left);
        match self.buffer.history(actor, redo) {
            Ok(true) => {
                let target = anchor
                    .and_then(|a| self.buffer.resolve(a))
                    .unwrap_or_else(|| self.text().len());
                self.finish_edit(target);
            }
            Ok(false) => self.hint = "Nothing to undo or redo".into(),
            Err(_) => self.hint = "Draft history full".into(),
        }
    }
}

#[test]
fn deletion_is_grapheme_aware() {
    let mut d = Draft::default();
    d.insert("a👩‍💻");
    d.edit(d.left()..d.cursor, "");
    assert_eq!(d.text(), "a");
}

#[test]
fn word_motion_uses_byte_positions() {
    let mut d = Draft::default();
    d.insert("a  界 👩‍💻");
    d.cursor = d.word_left();
    assert_eq!(&d.text()[d.cursor..], "👩‍💻");
    d.cursor = d.word_left();
    assert_eq!(d.cursor, 3);
    assert_eq!(d.word_right(), 6);
}
