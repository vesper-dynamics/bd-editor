//! A proposal names one draft and one revision. The preview and the
//! replacement remain immutable together from review through staging.
//! This module has no API that can submit to Brush.
use crate::buffer::Actor;
use crate::draft::Draft;
use std::{ops::Range, sync::Arc};

/// Immutable preview tied to one draft identity and one base revision.
pub struct Proposal {
    identity: Arc<()>,
    command: String,
    revision: u64,
    original: String,
    range: Range<usize>,
    replacement: String,
}

impl Proposal {
    /// A whole-command replacement. Selection edits must use for_selection.
    pub fn new(command: String, draft: &Draft) -> Self {
        Self::build(command, draft, 0..draft.text().len())
    }

    /// Replace only the marked span. A zero-width mark yields no proposal.
    pub fn for_selection(replacement: String, draft: &Draft) -> Option<Self> {
        Some(Self::build(replacement, draft, draft.selection()?))
    }

    fn build(replacement: String, draft: &Draft, range: Range<usize>) -> Self {
        let mut command = draft.text().to_owned();
        command.replace_range(range.clone(), &replacement);
        Self {
            identity: Arc::clone(&draft.identity),
            command,
            revision: draft.revision(),
            original: draft.text().to_owned(),
            range,
            replacement,
        }
    }

    /// Full locally reassembled command for parsing and review.
    pub fn command(&self) -> &str {
        &self.command
    }

    /// Original text within the proposed replacement range.
    pub fn before(&self) -> &str {
        &self.original[self.range.clone()]
    }
    /// Replacement text for the same range, excluding unchanged surroundings.
    pub fn after(&self) -> &str {
        &self.replacement
    }

    /// Apply one assistant edit without submitting the result. Reject a different
    /// draft, stale revision, invalid text or exhausted buffer without partial edits.
    pub fn stage(&self, draft: &mut Draft) -> Result<(), &'static str> {
        if !Arc::ptr_eq(&self.identity, &draft.identity) || self.revision != draft.revision() {
            return Err("draft changed · request a new proposal");
        }
        draft
            .buffer
            .replace(
                Actor::Assistant,
                self.revision,
                self.range.clone(),
                &self.replacement,
            )
            .map_err(|_| "cannot stage proposal · invalid text or full draft")?;
        draft.finish_edit(self.range.start + self.replacement.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn even_a_reverted_human_change_invalidates_the_offer() {
        let mut draft = Draft::default();
        draft.insert("ls");
        let p = Proposal::new("ls -la".into(), &draft);
        draft.insert("!");
        draft.undo(Actor::Human, false);
        assert!(p.stage(&mut draft).is_err());
        assert_eq!(draft.text(), "ls");
    }

    #[test]
    fn actor_undo_restores_original_and_keeps_human_suffix() {
        let mut draft = Draft::default();
        draft.insert("ls");
        let p = Proposal::new("ls -l".into(), &draft);
        p.stage(&mut draft).unwrap();
        draft.insert(" /tmp");
        draft.undo(Actor::Assistant, false);
        assert_eq!(draft.text(), "ls /tmp");
    }
}
