//! Physical inputs, declarative preferences and named, non-executing actions.
//! Bindings cannot synthesize Enter, EOF, a paste, or provider requests.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A decoded input event supplied by the host. Preserve paste boundaries.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    /// Typed text, subject to modal interpretation.
    Text(String),
    /// Literal text including any newlines, even in normal mode.
    Paste(String),
    /// Control byte. Carriage return and line feed are distinct events.
    Control(u8),
    /// Decoded Alt chord with a printable character.
    Alt(char),
    /// Leave an overlay or return to the mode’s base state.
    Escape,
    /// Show local help while retaining the current editing state.
    F1,
    /// Open the host command palette without consuming a draft.
    F2,
    /// Left arrow, normally one grapheme.
    Left,
    /// Right arrow, also used for visible suggestions.
    Right,
    /// Backward word motion, typically Ctrl+Left.
    WordLeft,
    /// Forward word motion, typically Ctrl+Right.
    WordRight,
    /// Up arrow for vertical motion or recall.
    Up,
    /// Down arrow for vertical motion or recall.
    Down,
    /// Extend selection toward the previous grapheme.
    ShiftLeft,
    /// Extend selection toward the next grapheme.
    ShiftRight,
    /// Extend selection to the preceding line.
    ShiftUp,
    /// Extend selection to the following line.
    ShiftDown,
    /// Forward delete key, distinct from backspace.
    Delete,
    /// Delete forward by one word.
    CtrlDelete,
    /// Page toward earlier lines or matches.
    PageUp,
    /// Page toward later lines or matches.
    PageDown,
    /// Reverse completion chord, typically Shift+Tab.
    BackTab,
    /// Consumed terminal input without an editor binding.
    Ignore,
    /// A rejected oversized paste. No partial payload is inserted.
    Overflow,
}

/// Configured editing conventions. Modal modes implement shell-oriented subsets.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Non-modal editing with control chords.
    #[default]
    Emacs,
    /// Insert, normal and visual phases with Vi bindings.
    Vi,
    /// Modal editing with selection-oriented commands.
    Helix,
}

/// Completion layout and associated navigation behavior.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MenuStyle {
    /// Pack short candidates across the available width.
    #[default]
    Columns,
    /// Present one candidate per row.
    List,
    /// Anchor a popup at the token. Arrow keys cycle choices.
    Ide,
    /// Include candidate descriptions alongside their insertion text.
    Description,
}

/// Remappable editing operations. Reserved host actions are separate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Move back one grapheme, extending an active mark.
    Left,
    /// Accept a visible hint or advance one grapheme.
    Right,
    /// Move back to a word start.
    WordLeft,
    /// Accept one suggested word or move to a word end.
    WordRight,
    /// Move to the beginning of the entire draft.
    Start,
    /// Move to the end of the entire draft.
    End,
    /// Move up a line, then toward older commands.
    Up,
    /// Move down a line, then toward the saved draft.
    Down,
    /// Extend backward one grapheme.
    SelectLeft,
    /// Extend forward one grapheme.
    SelectRight,
    /// Extend upward without entering recall.
    SelectUp,
    /// Extend downward without entering recall.
    SelectDown,
    /// Mark the whole draft, including newlines.
    SelectAll,
    /// Toggle a selection anchor at the cursor.
    Mark,
    /// Remove the selection or preceding grapheme.
    Backspace,
    /// Remove the selection or following grapheme.
    Delete,
    /// Cut the selection or prefix into the local register.
    KillLeft,
    /// Cut the selection or suffix into the local register.
    KillRight,
    /// Cut the selection or preceding word into the local register.
    KillWord,
    /// Cut the next word.
    KillWordForward,
    /// Transpose two adjacent graphemes.
    Transpose,
    /// Ask the shell lexer for the final argument in history.
    InsertLastArg,
    /// Move ten logical lines toward the start.
    PageUp,
    /// Move ten logical lines toward the end.
    PageDown,
    /// Insert the local register at the active range.
    Yank,
    /// Replace the immediately preceding yank with an older kill-ring entry.
    YankPop,
    /// Copy the selection to the local register and clear the mark.
    Copy,
    /// Move the selection into the local register.
    Cut,
    /// Undo one human edit.
    Undo,
    /// Reapply one undone human edit.
    Redo,
    /// Undo an assistant edit and dismiss outstanding review state.
    UndoAssistant,
    /// Request a screen clear while retaining the command.
    Clear,
    /// Insert a line break without requesting submission.
    Newline,
    /// Open history search using the draft as the initial query.
    Search,
    /// Request or cycle completions forward.
    Next,
    /// Request or cycle completions in reverse.
    Previous,
    /// Insert the full visible suggestion if present.
    Accept,
    /// Insert one word of a visible suggestion if present.
    AcceptWord,
    /// Request shell-aware token selection from the host.
    SelectToken,
    /// Request selection of the active pipeline stage.
    SelectPipeline,
    /// Toggle single, double or bare quoting on the shell token under the cursor.
    ToggleQuote,
    /// Open the host frecency directory jumper overlay.
    JumpDirectory,
    /// Open the host saved command snippets overlay.
    Snippets,
    /// Keep a bounded snapshot of the current text and cursor.
    SaveDraft,
    /// Cycle snapshots through the active draft as edits.
    SwitchDraft,
    /// Expand an exact abbreviation immediately before the cursor.
    Expand,
    /// Consume the binding without an edit.
    Ignore,
}

/// Declarative settings shared across prompts. Validate after deserialization.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    /// Active editing conventions.
    pub mode: Mode,
    /// Presentation and navigation for completion candidates.
    pub menu: MenuStyle,
    /// Allow visible suffixes from successful history entries.
    pub suggestions: bool,
    /// Enable matching delimiters for typed input.
    pub pairs: bool,
    /// Map canonical chord names to editing operations.
    pub bindings: BTreeMap<String, Action>,
    /// Exact replacements applied only by the expand action.
    pub abbreviations: BTreeMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: Mode::Emacs,
            menu: MenuStyle::Columns,
            suggestions: true,
            pairs: false,
            bindings: BTreeMap::new(),
            abbreviations: BTreeMap::new(),
        }
    }
}

impl Preferences {
    /// Reject excessive entries, invalid abbreviations and reserved or unknown bindings.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.bindings.len() > 64 || self.abbreviations.len() > 128 {
            return Err("too many bindings or abbreviations");
        }
        for name in self.bindings.keys() {
            if !bindable(name) {
                return Err("unknown or reserved binding");
            }
        }
        for (key, value) in &self.abbreviations {
            if key.is_empty()
                || key.len() > 48
                || key.chars().any(char::is_whitespace)
                || value.is_empty()
                || value.len() > 1024
                || value.chars().any(char::is_control)
            {
                return Err("invalid abbreviation");
            }
        }
        Ok(())
    }
}

fn bindable(name: &str) -> bool {
    if name == "alt-." {
        return true;
    }
    if let Some(s) = name.strip_prefix("ctrl-") {
        return s.len() == 1
            && s.as_bytes()[0].is_ascii_lowercase()
            && !matches!(s, "c" | "d" | "g" | "m" | "x");
    }
    name.strip_prefix("alt-").is_some_and(|s| {
        s.len() == 1 && s.as_bytes()[0].is_ascii_lowercase() && !matches!(s, "e" | "c" | "v")
    })
}

impl Key {
    /// Return the configuration spelling for a physical chord.
    pub fn binding(&self) -> Option<String> {
        match self {
            Self::Control(n @ 1..=26) => Some(format!("ctrl-{}", (b'a' - 1 + *n) as char)),
            Self::Alt(c) => Some(format!("alt-{c}")),
            _ => None,
        }
    }
}
