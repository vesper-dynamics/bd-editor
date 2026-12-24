//! Apply an editing action after overlay and reserved-key handling.
//! A visible suggestion takes precedence over ordinary rightward motion.
use super::{Editor, Intent};
use crate::{Action, Line, buffer::Actor, keymap::Phase, search::Search as HistorySearch};

impl Editor {
    pub(super) fn perform(
        &mut self,
        line: &mut Line,
        op: Action,
        cwd: &str,
        instruction: bool,
    ) -> Intent {
        use Action::*;
        if !matches!(op, Up | Down | SelectUp | SelectDown) {
            line.preferred = None;
        }
        if !matches!(op, Up | Down) {
            line.reset_recall();
        }
        if !instruction && self.accept_hint(line, op, cwd) {
            return Intent::Redraw;
        }
        let d = &mut line.draft;
        let cursor = d.cursor();
        let extend = line.phase == Phase::Visual || d.marked();
        match op {
            Left | SelectLeft => d.move_to(d.left(), extend || op == SelectLeft),
            Right | SelectRight => d.move_to(d.right(), extend || op == SelectRight),
            InsertLastArg => return Intent::InsertLastArg,
            Transpose => d.transpose(),
            PageUp | PageDown => {
                for _ in 0..10 {
                    let Some(pos) = d.vertical(op == PageUp, &mut line.preferred) else {
                        break;
                    };
                    d.move_to(pos, extend);
                }
            }
            WordLeft => d.move_to(d.word_left(), extend),
            WordRight => d.move_to(d.word_right(), extend),
            Start => d.move_to(0, extend),
            End => d.move_to(d.text().len(), extend),
            Up | Down | SelectUp | SelectDown => {
                let up = matches!(op, Up | SelectUp);
                let select = extend || matches!(op, SelectUp | SelectDown);
                if let Some(pos) = d.vertical(up, &mut line.preferred) {
                    d.move_to(pos, select);
                } else if !select && !instruction {
                    line.preferred = None;
                    line.recall(&self.history, up);
                    return Intent::Dismiss;
                }
            }
            Mark => {
                if d.marked() {
                    d.unmark()
                } else {
                    d.select(cursor..cursor);
                }
            }
            SelectAll => {
                d.select(0..d.text().len());
            }
            SelectToken => return Intent::SelectToken,
            SelectPipeline => return Intent::SelectPipeline,
            ToggleQuote => return Intent::ToggleQuote,
            JumpDirectory => return Intent::JumpDirectory,
            Snippets => return Intent::Snippets,
            Backspace | Delete | KillLeft | KillRight | KillWord | KillWordForward | Copy | Cut => {
                let span = d.selection().unwrap_or_else(|| match op {
                    Backspace => d.left()..cursor,
                    Delete => cursor..d.right(),
                    KillLeft => 0..cursor,
                    KillRight => cursor..d.text().len(),
                    KillWord => d.word_left()..cursor,
                    KillWordForward => cursor..d.word_right(),
                    _ => cursor..cursor,
                });
                if !span.is_empty() && !matches!(op, Backspace | Delete) {
                    self.remember_kill(d.text()[span.clone()].to_owned());
                }
                if op == Copy {
                    d.unmark();
                } else if !span.is_empty() {
                    d.edit(span, "");
                }
            }
            Yank => {
                if let Some(text) = self.ring.front() {
                    let start = d.selection().map_or(d.cursor(), |r| r.start);
                    d.insert(text);
                    let end = d.cursor();
                    if end >= start && d.text().get(start..end) == Some(text.as_str()) {
                        line.last_yank = Some((start..end, 0, d.revision()));
                    }
                }
            }
            YankPop => {
                if let Some((range, index, rev)) = line.last_yank.take()
                    && rev == d.revision()
                    && range.end == d.cursor()
                    && self.ring.len() > 1
                {
                    let next = (index + 1) % self.ring.len();
                    let text = &self.ring[next];
                    d.edit(range.clone(), text);
                    let end = range.start + text.len();
                    if d.cursor() == end && d.text().get(range.start..end) == Some(text.as_str()) {
                        line.last_yank = Some((range.start..end, next, d.revision()));
                    }
                } else {
                    d.hint = "Yank first, then Alt+O cycles older kills".into();
                }
            }
            Undo | Redo => d.undo(Actor::Human, op == Redo),
            UndoAssistant => {
                d.undo(Actor::Assistant, false);
                return Intent::Dismiss;
            }
            Newline => d.insert("\n"),
            Clear => return Intent::ClearScreen,
            Next | Previous => return Intent::Complete(op == Previous),
            Search => {
                line.search = Some(HistorySearch::new(d.text(), &self.history, cwd));
            }
            SaveDraft | SwitchDraft => {
                line.branch(op == SaveDraft);
                if op == SwitchDraft {
                    return Intent::Dismiss;
                }
            }
            Expand => {
                let start = d.word_left();
                if let Some(value) = self.preferences.abbreviations.get(&d.text()[start..cursor]) {
                    d.edit(start..cursor, value);
                } else {
                    d.hint = "No matching abbreviation".into();
                }
            }
            Accept | AcceptWord | Ignore => {}
        }
        Intent::Redraw
    }

    fn remember_kill(&mut self, text: String) {
        if self.ring.front().is_some_and(|top| top == &text) {
            return;
        }
        self.ring.push_front(text);
        while self.ring.len() > super::MAX_KILL_RING {
            self.ring.pop_back();
        }
    }

    fn accept_hint(&self, line: &mut Line, op: Action, cwd: &str) -> bool {
        use Action::*;
        // Accept only the suffix the host could actually display. With no
        // visible suggestion, Right still performs ordinary cursor motion.
        if matches!(op, Right | WordRight | Accept | AcceptWord)
            && let Some(suffix) = line.ghost(&self.preferences, &self.history, cwd)
        {
            let length = if matches!(op, WordRight | AcceptWord) {
                let word = suffix.trim_start();
                suffix.len() - word.trim_start_matches(|c: char| !c.is_whitespace()).len()
            } else {
                suffix.len()
            };
            line.draft.insert(&suffix[..length]);
            return true;
        }
        false
    }
}
