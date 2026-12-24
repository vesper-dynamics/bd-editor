//! Small document keymaps. The host owns clipboard access and applies edits to the
//! same snapshot used to resolve the command. Offsets are UTF-8 grapheme boundaries.
use super::{Selection, Snapshot};
use unicode_segmentation::UnicodeSegmentation;

/// Basic keyboard conventions for an interactive document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keymap {
    /// Ordinary text entry with host shortcuts.
    #[default]
    Code,
    /// Motion after operator.
    Vim,
    /// Selection before operator.
    Helix,
}

/// State local to a document view. Create a fresh state when changing maps.
#[derive(Default)]
pub struct Bindings {
    map: Keymap,
    insert: bool,
    extend: bool,
    pending: Option<char>,
}

/// Effects requested after updating the supplied selection.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Delegate text entry and non-modal navigation to the host.
    Native,
    /// Consume without changing text.
    Handled,
    /// Copy the selected bytes.
    Copy,
    /// Copy and remove the selected bytes.
    Cut,
    /// Insert clipboard text at the resulting caret.
    Paste,
    /// Undo one local edit.
    Undo,
    /// Redo one local edit.
    Redo,
}

impl Bindings {
    /// Start in normal mode for both modal maps.
    pub fn new(map: Keymap) -> Self {
        Self {
            map,
            ..Self::default()
        }
    }

    /// Whether to register an input method.
    pub fn typing(&self) -> bool {
        self.map == Keymap::Code || self.insert
    }

    /// Status label including pending operators.
    pub fn label(&self) -> &'static str {
        match (self.map, self.insert, self.extend, self.pending) {
            (Keymap::Code, ..) => "Code",
            (_, true, ..) => "Insert",
            (Keymap::Vim, _, true, _) => "Visual",
            (_, _, true, _) => "Select",
            (_, _, _, Some('d')) => "Delete …",
            (_, _, _, Some('y')) => "Yank …",
            _ => "Normal",
        }
    }

    /// Handle a logical key (case sensitive, or `escape`, `left`, `right`,
    /// `up`, `down`, `ctrl-r`). Unknown normal-mode keys are consumed.
    /// Supply a selection valid for this snapshot.
    pub fn press(&mut self, key: &str, doc: &Snapshot, s: &mut Selection) -> Command {
        use Command::*;
        if self.map == Keymap::Code {
            return Native;
        }
        if key == "escape" {
            *self = Self::new(self.map);
            *s = Selection::at(s.head);
            return Handled;
        }
        if self.insert {
            return Native;
        }
        let vim = self.map == Keymap::Vim;
        let op = self.pending.take();
        let pos = s.head;
        let Some((line, column)) = doc.position(pos) else {
            return Handled;
        };
        let start = pos - column;
        let end = start + doc.line(line).unwrap_or_default().len();
        let next = doc.offset(line + 1).unwrap_or(doc.bytes());
        let range = s.range();
        let extend = self.extend || op.is_some();
        let line_selection = Selection {
            anchor: start,
            head: next,
        };
        if let Some(operator) = op {
            if key == operator.to_string() {
                *s = line_selection;
                return if operator == 'd' { Cut } else { Copy };
            }
            if !matches!(key, "w" | "b" | "$" | "0" | "h" | "l" | "j" | "k") {
                return Handled;
            }
        }

        match key {
            "i" | "a" | "I" | "A" => {
                let target = match key {
                    "I" => start,
                    "A" => end,
                    "a" if range.is_empty() => doc.step(pos, false).min(end),
                    "a" => range.end,
                    _ => range.start,
                };
                *s = Selection::at(target);
                self.insert = true;
                self.extend = false;
            }
            "v" => {
                self.extend = !self.extend;
                if !self.extend {
                    *s = Selection::at(pos);
                }
            }
            "x" if !vim => *s = line_selection,
            "d" | "y" if vim && range.is_empty() && !self.extend => {
                self.pending = key.chars().next()
            }
            "x" | "d" | "y" | "c" => {
                if range.is_empty() {
                    s.head = doc.step(pos, false);
                }
                self.extend = false;
                self.insert = key == "c";
                return if key == "y" { Copy } else { Cut };
            }
            "p" | "P" => {
                let at = if key == "P" {
                    range.start
                } else if range.is_empty() && vim {
                    doc.step(pos, false).min(end)
                } else {
                    range.end
                };
                *s = Selection::at(at);
                self.extend = false;
                return Paste;
            }
            "u" => return Undo,
            "ctrl-r" if vim => return Redo,
            "U" if !vim => return Redo,
            "h" | "left" => s.move_to(doc.step(pos, true), extend),
            "l" | "right" => s.move_to(doc.step(pos, false), extend),
            "0" | "home" => s.move_to(start, extend),
            "$" | "end" => s.move_to(end, extend),
            "j" | "k" | "up" | "down" => {
                let down = matches!(key, "j" | "down");
                let to = if down {
                    (line + 1).min(doc.lines() - 1)
                } else {
                    line.saturating_sub(1)
                };
                if op.is_some() {
                    s.anchor = doc.offset(line.min(to)).unwrap_or(start);
                    s.head = doc.offset(line.max(to) + 1).unwrap_or(doc.bytes());
                } else if let Some(target) =
                    doc.column(pos, 4).and_then(|col| doc.at_column(to, col, 4))
                {
                    s.move_to(target, extend);
                }
            }
            "w" | "b" => {
                let text = doc.read(0..doc.bytes()).unwrap_or_default();
                let mut words = text.unicode_word_indices();
                let target = if key == "w" {
                    words
                        .find(|(i, _)| *i > pos)
                        .map_or(doc.bytes(), |(i, _)| i)
                } else {
                    words.rfind(|(i, _)| *i < pos).map_or(0, |(i, _)| i)
                };
                s.move_to(doc.snap(target, super::Bias::Left), extend || !vim);
            }
            _ => {}
        }
        match op {
            Some('d') => Cut,
            Some('y') => Copy,
            _ => Handled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    #[test]
    fn operators_and_selections_use_the_same_unicode_ranges() {
        let doc = Document::new("a\u{301} word\nnext").unwrap().snapshot();
        for (map, keys) in [(Keymap::Vim, ["d", "w"]), (Keymap::Helix, ["w", "d"])] {
            let mut b = Bindings::new(map);
            let mut s = Selection::at(0);
            assert_eq!(b.press(keys[0], &doc, &mut s), Command::Handled);
            assert_eq!(s.range().is_empty(), map == Keymap::Vim);
            assert_eq!(b.press(keys[1], &doc, &mut s), Command::Cut);
            assert_eq!(doc.read(s.range()).unwrap(), "a\u{301} ");
            b.press("i", &doc, &mut s);
            assert_eq!(b.press("j", &doc, &mut s), Command::Native);
            b.press("escape", &doc, &mut s);
            assert!(!b.typing());
        }
    }
    #[test]
    fn pending_delete_cancels_and_line_commands_include_newline() {
        let doc = Document::new("🐉\nx").unwrap().snapshot();
        let mut s = Selection::at(0);
        let mut b = Bindings::new(Keymap::Vim);
        b.press("d", &doc, &mut s);
        b.press("escape", &doc, &mut s);
        assert_eq!(b.press("l", &doc, &mut s), Command::Handled);
        assert_eq!(s.head, 4);
        b.press("d", &doc, &mut s);
        assert_eq!(b.press("d", &doc, &mut s), Command::Cut);
        assert_eq!(s.range(), 0..5);
        assert!(Bindings::default().typing());
    }
}
