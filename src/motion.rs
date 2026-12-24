//! Motion and selection operate on graphemes. Vertical navigation preserves
//! the desired display column even across a short or double-width line.
use crate::Draft;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn cells(g: &str) -> usize {
    if g == "\t" { 4 } else { g.width() }
}

// Only classify whole graphemes. A combining mark may attach to a space.
fn whitespace(g: &str) -> bool {
    g.starts_with(char::is_whitespace)
}

impl Draft {
    pub(crate) fn transpose(&mut self) {
        if self.marked() || self.cursor() == 0 {
            return;
        }
        let end = self.right();
        let mut chars = self.text()[..end].grapheme_indices(true).rev();
        if let (Some((_, right)), Some((start, left))) = (chars.next(), chars.next()) {
            self.edit(start..end, &format!("{right}{left}"));
        }
    }
    /// Byte offset at the start of the preceding non-whitespace run.
    pub fn word_left(&self) -> usize {
        let mut word = false;
        for (index, g) in self.text()[..self.cursor].grapheme_indices(true).rev() {
            if word && whitespace(g) {
                return index + g.len();
            }
            word |= !whitespace(g);
        }
        0
    }

    /// Byte offset after the next non-whitespace run.
    pub fn word_right(&self) -> usize {
        let mut word = false;
        for (index, g) in self.text()[self.cursor..].grapheme_indices(true) {
            if word && whitespace(g) {
                return self.cursor + index;
            }
            word |= !whitespace(g);
        }
        self.text().len()
    }

    pub(crate) fn vertical(&self, up: bool, preferred: &mut Option<usize>) -> Option<usize> {
        let text = self.text();
        let start = text[..self.cursor].rfind('\n').map_or(0, |p| p + 1);
        let column = *preferred
            .get_or_insert_with(|| text[start..self.cursor].graphemes(true).map(cells).sum());
        let target = if up {
            let end = start.checked_sub(1)?;
            text[..end].rfind('\n').map_or(0, |p| p + 1)
        } else {
            self.cursor + text[self.cursor..].find('\n')? + 1
        };
        let mut x = 0;
        let mut at = target;
        for g in text[target..].graphemes(true) {
            x += cells(g);
            if g == "\n" || x > column {
                break;
            }
            at += g.len();
        }
        Some(at)
    }

    pub(crate) fn insert_typed(&mut self, text: &str, pairs: bool) {
        if pairs
            && let Some(close) = match text {
                "(" => Some(")"),
                "[" => Some("]"),
                "{" => Some("}"),
                "'" | "\"" => Some(text),
                _ => None,
            }
        {
            let selected = self.selection().unwrap_or(self.cursor..self.cursor);
            let middle = &self.text()[selected.clone()];
            let tail = &self.text()[selected.end..];
            if !middle.is_empty() || tail.is_empty() || tail.starts_with(char::is_whitespace) {
                let value = format!("{text}{middle}{close}");
                let rev = self.revision();
                self.edit(selected, &value);
                if rev != self.revision() {
                    self.move_to(self.left(), false);
                }
                return;
            }
        }
        if pairs
            && self.selection().is_none()
            && matches!(text, ")" | "]" | "}" | "'" | "\"")
            && self.text()[self.cursor..].starts_with(text)
        {
            self.move_to(self.right(), false);
        } else {
            self.insert(text);
        }
    }
}
