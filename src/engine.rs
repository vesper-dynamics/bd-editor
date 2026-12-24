//! The only boundary between editing decisions and host effects. Explicit
//! Enter is the sole source of Submit. Search consumes its own Enter first.
mod actions;

use crate::{
    Action, History, Key, Line, MenuStyle, Mode, Preferences,
    keymap::{Phase, action},
};
use std::collections::VecDeque;

const MAX_KILL_RING: usize = 16;

/// Session controller for prompts sharing preferences, recall and a kill ring.
#[derive(Default)]
pub struct Editor {
    /// Active keymap and presentation settings.
    pub preferences: Preferences,
    /// Host-supplied recall snapshot. Keep it stable while browsing.
    pub history: History,
    ring: VecDeque<String>,
}

/// Effect requested from the host after a single input event.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// Paint the updated line without running a host action.
    #[default]
    Redraw,
    /// Route an explicit Enter. The host still checks controls and syntax.
    Submit,
    /// Cancel input or return to the parked command.
    Interrupt,
    /// Leave an empty prompt or dismiss the instruction line.
    Eof,
    /// Request assistance for the active draft or selection.
    Assist,
    /// Apply a valid proposal for review, leaving the command editable.
    Stage,
    /// Detach a staged operation or stale offer from the draft.
    Dismiss,
    /// Request candidates. True starts at the last choice.
    Complete(bool),
    /// Reset the viewport while keeping the line.
    ClearScreen,
    /// Show shortcuts without changing any overlay.
    Help,
    /// Ask the host to locate the current shell token.
    SelectToken,
    /// Insert a literal argument from recall via the host lexer.
    InsertLastArg,
    /// Ask the host to locate the current pipeline stage.
    SelectPipeline,
    /// Ask the host to toggle quoting on the current shell token.
    ToggleQuote,
    /// Open the inline frecency directory picker without executing.
    JumpDirectory,
    /// Open the inline saved command snippets picker without executing.
    Snippets,
    /// Hand the terminal to a configured editor for this command.
    ExternalEditor,
    /// Copy selected text through the host clipboard.
    ClipboardCopy,
    /// Insert clipboard text as data.
    ClipboardPaste,
}

impl Editor {
    /// Call with the same working directory and history snapshot while a
    /// search is active. Parked AI instructions have no history or proposals.
    pub fn handle(&mut self, line: &mut Line, key: Key, cwd: &str, instruction: bool) -> Intent {
        // Reading help must not commit a menu, dismiss a search or alter a
        // proposal belonging to the current draft.
        if key == Key::F1 {
            return Intent::Help;
        }
        line.draft.hint.clear();
        if line.searching() {
            let revision = line.draft.revision();
            line.search_key(key, &self.history, cwd);
            // Opening and cancelling search must preserve a staged receipt.
            return if line.draft.revision() == revision {
                Intent::Redraw
            } else {
                Intent::Dismiss
            };
        }
        let mut op = action(&key, &self.preferences);
        if op != Action::InsertLastArg {
            line.argument = None;
        }
        if op != Action::YankPop {
            line.last_yank = None;
        }
        if let Some(mut menu) = line.menu.take() {
            if matches!(key, Key::Control(3) | Key::Escape) {
                menu.dismiss(&mut line.draft);
                return Intent::Redraw;
            }
            if key == Key::Control(6) && menu.multiple() && !menu.filtering() {
                menu.start_filter();
                line.menu = Some(menu);
                return Intent::Redraw;
            }
            // A visible picker owns Enter regardless of its layout. A unique
            // inline replacement has no picker, so Enter remains submission.
            if key == Key::Control(13) && (menu.multiple() || menu.filtering()) {
                if menu.pending_prefix() && !menu.cycle(&mut line.draft, false) {
                    // A filter with no matches must not accept a stale preview.
                    menu.dismiss(&mut line.draft);
                }
                return Intent::Redraw;
            }
            if menu.filtering() {
                match key {
                    Key::Control(8 | 127) => {
                        if menu.update_filter(&mut line.draft, None, false) {
                            line.menu = Some(menu);
                        }
                        return Intent::Redraw;
                    }
                    Key::Control(21) => {
                        if menu.update_filter(&mut line.draft, None, true) {
                            line.menu = Some(menu);
                        }
                        return Intent::Redraw;
                    }
                    Key::Text(ref text) => {
                        if menu.update_filter(&mut line.draft, Some(text), false) {
                            line.menu = Some(menu);
                        }
                        return Intent::Redraw;
                    }
                    Key::Up | Key::BackTab => {
                        if menu.cycle(&mut line.draft, true) {
                            line.menu = Some(menu);
                        }
                        return Intent::Redraw;
                    }
                    Key::Down | Key::Control(9) => {
                        if menu.cycle(&mut line.draft, false) {
                            line.menu = Some(menu);
                        }
                        return Intent::Redraw;
                    }
                    _ => {}
                }
            }
            if self.preferences.menu == MenuStyle::Ide && menu.multiple() {
                op = match op {
                    Action::Up => Action::Previous,
                    Action::Down => Action::Next,
                    other => other,
                };
            }
            if matches!(op, Action::Next | Action::Previous) {
                if menu.cycle(&mut line.draft, op == Action::Previous) {
                    line.menu = Some(menu);
                }
                return Intent::Redraw;
            }
        }
        let mode = self.preferences.mode;
        if !matches!(key, Key::Text(_)) {
            line.modal.clear();
        }
        match key {
            Key::Control(13) => return Intent::Submit,
            Key::Control(3) => return Intent::Interrupt,
            Key::Control(4) if instruction || line.draft.text().is_empty() => return Intent::Eof,
            Key::Control(7) => return Intent::Assist,
            Key::Control(24) if !instruction => return Intent::Stage,
            Key::Alt('e') if !instruction => return Intent::ExternalEditor,
            Key::Alt('c') => return Intent::ClipboardCopy,
            Key::Alt('v') => return Intent::ClipboardPaste,
            Key::Escape => {
                line.phase = if mode == Mode::Emacs {
                    Phase::Insert
                } else {
                    Phase::Normal
                };
                line.draft.unmark();
                return Intent::Redraw;
            }
            Key::Overflow => line.draft.hint = "Paste rejected · 64 KiB limit".into(),
            Key::Paste(text) => {
                // Even a one-character paste is literal in every keymap.
                line.draft.insert(&text);
                line.reset_recall();
                line.preferred = None;
                return Intent::Redraw;
            }
            Key::Text(ref text) if line.phase != Phase::Insert => op = line.modal(text, mode),
            Key::Text(text) => {
                line.draft.insert_typed(
                    &text,
                    self.preferences.pairs && !instruction && !(line.literal_quotes && text == "'"),
                );
                line.reset_recall();
                line.preferred = None;
                return Intent::Redraw;
            }
            _ => {}
        }
        if instruction
            && matches!(
                op,
                Action::Search
                    | Action::InsertLastArg
                    | Action::UndoAssistant
                    | Action::Next
                    | Action::Previous
                    | Action::Expand
                    | Action::SaveDraft
                    | Action::SwitchDraft
                    | Action::ToggleQuote
                    | Action::JumpDirectory
                    | Action::Snippets
            )
        {
            return Intent::Redraw;
        }
        self.perform(line, op, cwd, instruction)
    }
}
