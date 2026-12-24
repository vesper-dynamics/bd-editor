//! Translate physical keys to editing actions. The few keys that can leave
//! the editor are intercepted by the controller before consulting bindings.
use crate::{Action, Key, Mode, Preferences};

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Phase {
    #[default]
    Insert,
    Normal,
    Visual,
}

impl Phase {
    pub(crate) fn label(self, mode: Mode) -> &'static str {
        match (mode, self) {
            (Mode::Emacs, _) => "",
            (Mode::Vi, Self::Insert) => "VI INSERT",
            (Mode::Vi, Self::Normal) => "VI NORMAL",
            (Mode::Vi, Self::Visual) => "VI VISUAL",
            (Mode::Helix, Self::Insert) => "HELIX INSERT",
            (Mode::Helix, Self::Normal) => "HELIX NORMAL",
            (Mode::Helix, Self::Visual) => "HELIX SELECT",
        }
    }
}

/// Resolve an ordinary editing key using the active bindings. Reserved
/// host actions and modal text are handled separately by the controller.
pub fn action(key: &Key, prefs: &Preferences) -> Action {
    use Action::*;
    if let Some(action) = key.binding().and_then(|name| prefs.bindings.get(&name)) {
        return *action;
    }
    match key {
        Key::Left | Key::Control(2) => Left,
        Key::Right | Key::Control(6) => Right,
        Key::Up | Key::Control(16) => Up,
        Key::Down | Key::Control(14) => Down,
        Key::WordLeft | Key::Alt('b') => WordLeft,
        Key::WordRight | Key::Alt('f') => WordRight,
        Key::ShiftLeft => SelectLeft,
        Key::ShiftRight => SelectRight,
        Key::ShiftUp => SelectUp,
        Key::ShiftDown => SelectDown,
        Key::Control(1) => Start,
        Key::Control(5) => End,
        Key::Control(8 | 127) => Backspace,
        Key::Delete | Key::Control(4) => Delete,
        Key::Control(9) => Next,
        Key::BackTab => Previous,
        Key::Control(10) => Newline,
        Key::Control(12) => Clear,
        Key::Control(21) => KillLeft,
        Key::Control(11) => KillRight,
        Key::Control(23) => KillWord,
        Key::CtrlDelete => KillWordForward,
        Key::Control(20) => Transpose,
        Key::Alt('.') => InsertLastArg,
        Key::PageUp => PageUp,
        Key::PageDown => PageDown,
        Key::Control(18) => Search,
        Key::Control(26 | 31) => Undo,
        Key::Control(25) => Redo,
        Key::Control(15) => UndoAssistant,
        Key::Control(0) => Mark,
        Key::Alt('a') => SelectAll,
        Key::Alt('d') => Cut,
        Key::Alt('y') => Copy,
        Key::Alt('p') => Yank,
        Key::Alt('o') => YankPop,
        Key::Alt('t') => SelectToken,
        Key::Alt('l') => SelectPipeline,
        Key::Alt('q') => ToggleQuote,
        Key::Alt('j') => JumpDirectory,
        Key::Alt('k') => Snippets,
        Key::Alt('s') => SaveDraft,
        Key::Alt('n') => SwitchDraft,
        Key::Alt(' ') => Expand,
        _ => Ignore,
    }
}
