//! Per-command replicated growable array. Edits name atoms, never remote offsets.
//! Each actor has one writer. Replicas merge immutable events by set union and
//! replay in Lamport order. A later sibling sits nearer its parent. Invisible
//! atoms remain anchors, even when their creator's insertion has been undone.

mod anchor;
mod proposal;
mod snapshot;

pub use anchor::{Anchor, AnchorRange, Bias};
pub use proposal::{AnchoredHunk, AnchoredProposal, Change, ProposalError, RebaseOutcome};
pub use snapshot::{Attribution, Snapshot, UndoImpact};

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const MAX_EVENTS: usize = 8192;
const MAX_ATOMS: usize = 65536;
const MAX_REFERENCES: usize = MAX_ATOMS * 4;

/// Independent undo tracks. Each actor must have one writer per lineage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Actor {
    /// Direct edits and edits requested through the local editor.
    Human,
    /// Proposed edits explicitly staged into this draft.
    Assistant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Stamp(pub(super) u64, pub(super) Actor);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Atom(pub(super) Stamp, pub(super) usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Event {
    Replace {
        after: Option<Atom>,
        removed: Vec<Atom>,
        added: String,
    },
    Enable(Stamp, bool),
}

/// A rejected change leaves the visible text and local revision untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The supplied revision no longer describes this replica.
    Stale,
    /// The half-open byte range is out of bounds or splits a scalar.
    InvalidRange,
    /// The text contains unsupported controls or directional overrides.
    InvalidText,
    /// The change would exceed the event, atom or reference budget.
    Full,
    /// Different events share one actor and logical timestamp.
    WriterConflict,
}

/// Local revision, deliberately distinct from a replicated event timestamp.
#[derive(Clone, Debug, Default)]
pub struct Buffer {
    events: BTreeMap<Stamp, Event>,
    revision: u64,
    text: String,
    visible: Vec<Atom>,
    atoms: usize,
    references: usize,
}

impl Buffer {
    /// Visible UTF-8 text after replaying the enabled edits.
    pub fn text(&self) -> &str {
        &self.text
    }
    /// Local change counter. Compare it only within the same draft.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Byte offsets must be scalar boundaries. The UI further restricts motion
    /// to grapheme boundaries. An edit is all-or-nothing, including capacity.
    pub fn replace(
        &mut self,
        actor: Actor,
        revision: u64,
        range: Range<usize>,
        added: &str,
    ) -> Result<(), EditError> {
        if revision != self.revision {
            return Err(EditError::Stale);
        }
        let old = self
            .text
            .get(range.clone())
            .ok_or(EditError::InvalidRange)?;
        if old == added {
            return Ok(());
        }
        if added.chars().any(|c| {
            c.is_control() && !matches!(c, '\n' | '\t')
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }) {
            return Err(EditError::InvalidText);
        }
        let count = added.chars().count();
        let deleted = old.chars().count();
        self.check_capacity(1, count, deleted)?;
        let start = self.text[..range.start].chars().count();
        let span = start..start + deleted;
        let id = self.next(actor);
        // Anchor a replacement to the *end* of its tombstoned span. If an
        // actor later appends to it and the replacement is undone, the suffix
        // follows the restored text instead of jumping in front of it.
        let after = span.end.checked_sub(1).map(|i| self.visible[i]);
        let removed = self
            .visible
            .splice(span, (0..count).map(|i| Atom(id, i)))
            .collect();
        self.events.insert(
            id,
            Event::Replace {
                after,
                removed,
                added: added.into(),
            },
        );
        self.atoms += count;
        self.references += deleted;
        self.text.replace_range(range, added);
        self.revision += 1;
        Ok(())
    }

    fn check_capacity(
        &self,
        events: usize,
        atoms: usize,
        references: usize,
    ) -> Result<(), EditError> {
        if self.events.len() + events > MAX_EVENTS
            || self.atoms + atoms > MAX_ATOMS
            || self.references + references > MAX_REFERENCES
        {
            return Err(EditError::Full);
        }
        Ok(())
    }

    fn next(&self, actor: Actor) -> Stamp {
        Stamp(
            self.events.last_key_value().map_or(1, |(id, _)| id.0 + 1),
            actor,
        )
    }

    pub(super) fn active_undo_target(&self, actor: Actor, redo: bool) -> Option<Stamp> {
        let mut done = Vec::new();
        let mut undone = Vec::new();
        for (&id, event) in &self.events {
            if id.1 != actor {
                continue;
            }
            match event {
                Event::Replace { .. } => {
                    done.push(id);
                    undone.clear();
                }
                Event::Enable(target, true) => {
                    undone.retain(|x| x != target);
                    done.push(*target);
                }
                Event::Enable(target, false) => {
                    done.retain(|x| x != target);
                    undone.push(*target);
                }
            }
        }
        if redo { undone } else { done }.pop()
    }

    /// Undo or redo one actor's edit. A new edit retires that actor's redo stack.
    pub fn history(&mut self, actor: Actor, redo: bool) -> Result<bool, EditError> {
        let Some(target) = self.active_undo_target(actor, redo) else {
            return Ok(false);
        };
        self.check_capacity(1, 0, 0)?;
        self.events
            .insert(self.next(actor), Event::Enable(target, redo));
        self.rebuild();
        Ok(true)
    }

    /// Merge replicas forked from this command. Never use this path to accept
    /// a stale model response. Staging always uses replace with a base revision.
    pub fn merge(&mut self, peer: &Self) -> Result<(), EditError> {
        let mut pending = Vec::new();
        let (mut atoms, mut references) = (0, 0);
        for (&id, event) in &peer.events {
            if let Some(local) = self.events.get(&id) {
                if local != event {
                    return Err(EditError::WriterConflict);
                }
                continue;
            }
            if let Event::Replace { removed, added, .. } = event {
                atoms += added.chars().count();
                references += removed.len();
            }
            pending.push((id, event));
        }
        if pending.is_empty() {
            return Ok(());
        }
        self.check_capacity(pending.len(), atoms, references)?;
        self.events
            .extend(pending.into_iter().map(|(id, e)| (id, e.clone())));
        self.atoms += atoms;
        self.references += references;
        self.rebuild();
        Ok(())
    }

    pub(super) fn enabled_map(&self) -> BTreeMap<Stamp, bool> {
        let mut enabled = BTreeMap::new();
        for event in self.events.values() {
            if let Event::Enable(target, on) = event {
                enabled.insert(*target, *on);
            }
        }
        enabled
    }

    pub(super) fn order(&self) -> Vec<(Atom, char, bool)> {
        let enabled = self.enabled_map();
        let mut children = BTreeMap::<Option<Atom>, Vec<(Atom, char)>>::new();
        let mut hidden = BTreeSet::new();
        for (&id, event) in &self.events {
            let Event::Replace {
                after,
                removed,
                added,
            } = event
            else {
                continue;
            };
            let active = *enabled.get(&id).unwrap_or(&true);
            if active {
                hidden.extend(removed.iter().copied())
            }
            let mut parent = *after;
            for (index, ch) in added.chars().enumerate() {
                let atom = Atom(id, index);
                children.entry(parent).or_default().push((atom, ch));
                if !active {
                    hidden.insert(atom);
                }
                parent = Some(atom);
            }
        }
        let mut ordered = Vec::with_capacity(self.atoms);
        // Stack traversal avoids recursion even for a 64K paste.
        let mut stack = children.remove(&None).unwrap_or_default();
        while let Some((atom, ch)) = stack.pop() {
            ordered.push((atom, ch, !hidden.contains(&atom)));
            if let Some(descendants) = children.remove(&Some(atom)) {
                stack.extend(descendants)
            }
        }
        ordered
    }

    fn rebuild(&mut self) {
        self.visible.clear();
        self.text.clear();
        for (atom, ch, visible) in self.order() {
            if visible {
                self.visible.push(atom);
                self.text.push(ch);
            }
        }
        self.revision += 1;
    }
}
