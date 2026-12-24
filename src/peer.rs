//! One trusted assistant-side writer for an already authorized command lineage.
//! Model responses still require Proposal::stage against the exact live revision.
use crate::{
    Bias, Line,
    buffer::{Actor, Buffer, EditError},
};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// Independent replica for reviewed collaborative edits. Never submits a command.
pub struct Peer {
    identity: Arc<()>,
    buffer: Buffer,
}
impl Peer {
    /// Inspect the peer before accepting changes into the live editor.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }
    /// Current local revision for a reviewed edit.
    pub fn revision(&self) -> u64 {
        self.buffer.revision()
    }
    /// Record a peer edit using UTF-8 byte positions at complete grapheme boundaries.
    pub fn edit(&mut self, revision: u64, r: Range<usize>, text: &str) -> Result<(), EditError> {
        if revision != self.revision() {
            return Err(EditError::Stale);
        }
        for n in [r.start, r.end] {
            if n != self.text().len() && !self.text().grapheme_indices(true).any(|(i, _)| i == n) {
                return Err(EditError::InvalidRange);
            }
        }
        self.buffer.replace(Actor::Assistant, revision, r, text)
    }
    /// Toggle the assistant's own history.
    pub fn history(&mut self, redo: bool) -> Result<bool, EditError> {
        self.buffer.history(Actor::Assistant, redo)
    }
    fn check(&self, line: &Line) -> Result<(), EditError> {
        if Arc::ptr_eq(&self.identity, &line.draft.identity) {
            Ok(())
        } else {
            Err(EditError::WriterConflict)
        }
    }
    /// Receive human edits without modifying the live command.
    pub fn receive(&mut self, line: &Line) -> Result<(), EditError> {
        self.check(line)?;
        self.buffer.merge(&line.draft.buffer)
    }
}
impl Line {
    /// Fork once. While connected reserve all assistant writes for this peer.
    pub fn peer(&self) -> Peer {
        Peer {
            identity: self.draft.identity.clone(),
            buffer: self.draft.buffer.clone(),
        }
    }
    /// Merge trusted peer events and discard transient state tied to the old revision.
    /// An explicit human submission is still necessary.
    pub fn merge_peer(&mut self, peer: &Peer) -> Result<bool, EditError> {
        peer.check(self)?;
        let d = &mut self.draft;
        let revision = d.revision();
        let cursor = d.cursor_anchor(Bias::Left);
        let mark = d.mark.and_then(|n| d.buffer.anchor_at(n, Bias::Left));
        d.buffer.merge(&peer.buffer)?;
        if revision == d.revision() {
            return Ok(false);
        }
        d.cursor = d.resolve_anchor(cursor).unwrap_or_default();
        d.mark = mark.and_then(|p| d.resolve_anchor(p));
        d.hint = "Peer edits · review before submitting".into();
        self.menu = None;
        self.last_yank = None;
        self.preferred = None;
        self.forget_recall();
        self.enter_insert();
        Ok(true)
    }
}
