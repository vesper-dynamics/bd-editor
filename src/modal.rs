//! Shell-oriented Vi and Helix modal editing: counts, f/F/t/T character find,
//! operator+motion, inner/around text objects, and cursor shape hints.
mod objects;

use crate::{Action, Draft, Line, Mode, keymap::Phase};
use objects::{find_char, line_end, line_start};
use unicode_segmentation::UnicodeSegmentation;

/// Terminal cursor shape hint for modal editing phases.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    /// Leave the terminal's configured default cursor untouched.
    #[default]
    Default,
    /// Steady block (normal mode).
    Block,
    /// Steady bar (insert mode in Vi/Helix).
    Beam,
    /// Steady underline (visual/select mode).
    Underline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pending {
    Op(char),
    TextObj(char, bool),
    Find {
        forward: bool,
        till: bool,
        op: Option<char>,
    },
    Replace,
    G,
}

#[derive(Default)]
pub(crate) struct ModalState {
    pub(super) count: Option<usize>,
    pub(super) pending: Option<Pending>,
    pub(super) last_find: Option<(char, bool, bool)>,
}

impl ModalState {
    pub(crate) fn clear(&mut self) {
        self.count = None;
        self.pending = None;
    }
}

impl Line {
    /// Terminal cursor shape corresponding to the active mode and phase.
    pub fn cursor_shape(&self, mode: Mode) -> CursorShape {
        match (mode, self.phase) {
            (Mode::Emacs, _) => CursorShape::Default,
            (_, Phase::Insert) => CursorShape::Beam,
            (_, Phase::Normal) => CursorShape::Block,
            (_, Phase::Visual) => CursorShape::Underline,
        }
    }

    pub(crate) fn modal(&mut self, key: &str, mode: Mode) -> Action {
        use Action::*;
        if let Some(pending) = self.modal.pending.take() {
            return self.finish_pending(pending, key);
        }
        if key.len() == 1 {
            let b = key.as_bytes()[0];
            if b.is_ascii_digit() && (b != b'0' || self.modal.count.is_some()) {
                let next = self.modal.count.unwrap_or(0) * 10 + (b - b'0') as usize;
                self.modal.count = Some(next.min(99));
                return Ignore;
            }
        }
        let count = self.modal.count.take().unwrap_or(1);
        let extend = self.phase == Phase::Visual;
        let d = &mut self.draft;
        match key {
            "i" | "a" | "I" | "A" => {
                self.phase = Phase::Insert;
                d.unmark();
                match key {
                    "I" => Start,
                    "A" => End,
                    "a" => Right,
                    _ => Ignore,
                }
            }
            "o" | "O" => {
                self.phase = Phase::Insert;
                d.unmark();
                let pos = if key == "o" {
                    line_end(d.text(), d.cursor())
                } else {
                    line_start(d.text(), d.cursor())
                };
                d.move_to(pos, false);
                d.insert("\n");
                if key == "O" {
                    d.move_to(pos, false);
                }
                Ignore
            }
            "h" => repeat_move(d, count, extend, Draft::left),
            "l" => repeat_move(d, count, extend, Draft::right),
            "j" => Down,
            "k" => Up,
            "0" => Start,
            "$" => End,
            "^" => {
                let start = line_start(d.text(), d.cursor());
                let lead = d.text()[start..]
                    .bytes()
                    .take_while(|b| matches!(b, b' ' | b'\t'))
                    .count();
                d.move_to(start + lead, extend);
                Ignore
            }
            "G" => End,
            "g" => {
                self.modal.pending = Some(Pending::G);
                Ignore
            }
            "b" => repeat_move(d, count, extend, Draft::word_left),
            "w" if mode == Mode::Helix => {
                let start = d.cursor();
                let mut end = start;
                for _ in 0..count {
                    d.move_to(end, false);
                    end = d.word_right();
                }
                d.select(start..end);
                Ignore
            }
            "w" | "e" => repeat_move(d, count, extend, Draft::word_right),
            "f" | "F" | "t" | "T" => {
                self.modal.count = Some(count);
                self.modal.pending = Some(Pending::Find {
                    forward: key == "f" || key == "t",
                    till: key == "t" || key == "T",
                    op: None,
                });
                Ignore
            }
            ";" | "," => {
                if let Some((ch, forward, till)) = self.modal.last_find {
                    let dir = if key == ";" { forward } else { !forward };
                    if let Some(pos) = find_char(d.text(), d.cursor(), ch, dir, till, count) {
                        d.move_to(pos, extend);
                    }
                }
                Ignore
            }
            "r" => {
                self.modal.pending = Some(Pending::Replace);
                Ignore
            }
            "~" => {
                for _ in 0..count {
                    let (cur, next) = (d.cursor(), d.right());
                    if cur == next {
                        break;
                    }
                    let swapped: String = d.text()[cur..next]
                        .chars()
                        .map(|c| {
                            if c.is_ascii_lowercase() {
                                c.to_ascii_uppercase()
                            } else if c.is_ascii_uppercase() {
                                c.to_ascii_lowercase()
                            } else {
                                c
                            }
                        })
                        .collect();
                    d.edit(cur..next, &swapped);
                }
                Ignore
            }
            "v" => {
                if self.phase == Phase::Visual {
                    self.phase = Phase::Normal;
                    d.unmark();
                } else {
                    self.phase = Phase::Visual;
                    d.mark.get_or_insert(d.cursor);
                }
                Ignore
            }
            "x" if mode == Mode::Helix => {
                let (s, e) = (
                    line_start(d.text(), d.cursor()),
                    line_end(d.text(), d.cursor()),
                );
                d.select(s..e);
                Ignore
            }
            "D" | "C" => {
                if key == "C" {
                    self.phase = Phase::Insert;
                }
                d.select(d.cursor()..d.text().len());
                Cut
            }
            "S" => {
                self.phase = Phase::Insert;
                let (s, e) = (
                    line_start(d.text(), d.cursor()),
                    line_end(d.text(), d.cursor()),
                );
                d.select(s..e);
                Cut
            }
            "s" => {
                self.phase = Phase::Insert;
                if d.selection().is_none() {
                    let end = advance_n(d, count);
                    d.select(d.cursor()..end);
                }
                Cut
            }
            "d" | "c" | "y" if d.selection().is_none() && mode == Mode::Vi => {
                self.modal.count = Some(count);
                self.modal.pending = Some(Pending::Op(key.as_bytes()[0] as char));
                Ignore
            }
            "c" | "d" | "x" => {
                self.phase = if key == "c" {
                    Phase::Insert
                } else {
                    Phase::Normal
                };
                if d.selection().is_none() {
                    let end = advance_n(d, count);
                    d.select(d.cursor()..end);
                }
                Cut
            }
            "p" => Yank,
            "y" => {
                self.phase = Phase::Normal;
                Copy
            }
            "u" => Undo,
            "U" => Redo,
            "/" => Search,
            _ => Ignore,
        }
    }
}

fn repeat_move(d: &mut Draft, count: usize, extend: bool, step: fn(&Draft) -> usize) -> Action {
    for _ in 0..count {
        let next = step(d);
        d.move_to(next, extend);
    }
    Action::Ignore
}

pub(super) fn advance_n(d: &Draft, count: usize) -> usize {
    let mut pos = d.cursor();
    let mut rest = &d.text()[pos..];
    for _ in 0..count {
        let Some(g) = rest.graphemes(true).next() else {
            break;
        };
        pos += g.len();
        rest = &rest[g.len()..];
    }
    pos
}
