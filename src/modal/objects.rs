//! Pending operator/motion completion, character-find and text-object spans
//! for Vi and Helix modal editing.
use super::{Pending, advance_n};
use crate::{Action, Line, keymap::Phase};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

impl Line {
    pub(super) fn finish_pending(&mut self, pending: Pending, key: &str) -> Action {
        let count = self.modal.count.take().unwrap_or(1);
        let extend = self.phase == Phase::Visual;
        let d = &mut self.draft;
        match pending {
            Pending::G => {
                if key == "g" {
                    d.move_to(0, extend);
                }
                Action::Ignore
            }
            Pending::Replace => {
                if let Some(ch) = key.graphemes(true).next() {
                    let (cur, next) = (d.cursor(), d.right());
                    if cur < next {
                        d.edit(cur..next, ch);
                        d.move_to(cur, false);
                    }
                }
                Action::Ignore
            }
            Pending::Find { forward, till, op } => {
                let Some(ch) = key.chars().next() else {
                    return Action::Ignore;
                };
                self.modal.last_find = Some((ch, forward, till));
                let Some(pos) = find_char(d.text(), d.cursor(), ch, forward, till, count) else {
                    return Action::Ignore;
                };
                if let Some(op) = op {
                    let cur = d.cursor();
                    let end = if forward {
                        d.text()[pos..]
                            .graphemes(true)
                            .next()
                            .map_or(pos, |g| pos + g.len())
                    } else {
                        cur
                    };
                    let start = if forward { cur } else { pos };
                    return self.apply_op(op, start..end);
                }
                d.move_to(pos, extend);
                Action::Ignore
            }
            Pending::Op(op) => match key {
                "i" | "a" => {
                    self.modal.pending = Some(Pending::TextObj(op, key == "i"));
                    Action::Ignore
                }
                "f" | "F" | "t" | "T" => {
                    self.modal.count = Some(count);
                    self.modal.pending = Some(Pending::Find {
                        forward: key == "f" || key == "t",
                        till: key == "t" || key == "T",
                        op: Some(op),
                    });
                    Action::Ignore
                }
                _ if key.len() == 1 && key.as_bytes()[0] == op as u8 => {
                    let range = 0..d.text().len();
                    self.apply_op(op, range)
                }
                "w" | "e" => {
                    let cur = d.cursor();
                    let mut end = cur;
                    for _ in 0..count {
                        d.move_to(end, false);
                        end = d.word_right();
                    }
                    d.move_to(cur, false);
                    self.apply_op(op, cur..end)
                }
                "b" => {
                    let cur = d.cursor();
                    let mut start = cur;
                    for _ in 0..count {
                        d.move_to(start, false);
                        start = d.word_left();
                    }
                    d.move_to(cur, false);
                    self.apply_op(op, start..cur)
                }
                "$" => {
                    let range = d.cursor()..d.text().len();
                    self.apply_op(op, range)
                }
                "0" => {
                    let range = 0..d.cursor();
                    self.apply_op(op, range)
                }
                "^" => {
                    let start = line_start(d.text(), d.cursor());
                    let lead = d.text()[start..]
                        .bytes()
                        .take_while(|b| matches!(b, b' ' | b'\t'))
                        .count();
                    let cur = d.cursor();
                    let target = start + lead;
                    self.apply_op(op, target.min(cur)..target.max(cur))
                }
                "l" => {
                    let cur = d.cursor();
                    let end = advance_n(d, count);
                    self.apply_op(op, cur..end)
                }
                _ => Action::Ignore,
            },
            Pending::TextObj(op, inner) => text_object(d.text(), d.cursor(), key, inner)
                .map_or(Action::Ignore, |range| self.apply_op(op, range)),
        }
    }

    fn apply_op(&mut self, op: char, range: Range<usize>) -> Action {
        if range.is_empty() {
            if op == 'c' {
                self.phase = Phase::Insert;
            }
            return Action::Ignore;
        }
        self.draft.select(range);
        match op {
            'c' => {
                self.phase = Phase::Insert;
                Action::Cut
            }
            'd' => Action::Cut,
            'y' => Action::Copy,
            _ => Action::Ignore,
        }
    }
}

pub(super) fn line_start(text: &str, cursor: usize) -> usize {
    text[..cursor].rfind('\n').map_or(0, |n| n + 1)
}

pub(super) fn line_end(text: &str, cursor: usize) -> usize {
    text[cursor..].find('\n').map_or(text.len(), |n| cursor + n)
}

pub(super) fn find_char(
    text: &str,
    cursor: usize,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
) -> Option<usize> {
    let mut remaining = count;
    if forward {
        let step = text[cursor..].graphemes(true).next().map_or(0, str::len);
        let mut prev = cursor;
        for (rel, ch) in text[cursor + step..].char_indices() {
            let abs = cursor + step + rel;
            if ch == target {
                remaining -= 1;
                if remaining == 0 {
                    return Some(if till { prev } else { abs });
                }
            }
            prev = abs;
        }
    } else {
        for (abs, ch) in text[..cursor].char_indices().rev() {
            if ch == target {
                remaining -= 1;
                if remaining == 0 {
                    return Some(if till { abs + ch.len_utf8() } else { abs });
                }
            }
        }
    }
    None
}

fn text_object(text: &str, cursor: usize, key: &str, inner: bool) -> Option<Range<usize>> {
    match key {
        "w" => word_object(text, cursor, inner),
        "\"" | "'" => quote_object(text, cursor, key.as_bytes()[0], inner),
        "(" | ")" | "[" | "]" | "{" | "}" => pair_object(text, cursor, key, inner),
        _ => None,
    }
}

fn word_object(text: &str, cursor: usize, inner: bool) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let at = cursor.min(bytes.len() - 1);
    let ws = bytes[at].is_ascii_whitespace();
    let mut start = at;
    while start > 0 && bytes[start - 1].is_ascii_whitespace() == ws {
        start -= 1;
    }
    let mut end = at + 1;
    while end < bytes.len() && bytes[end].is_ascii_whitespace() == ws {
        end += 1;
    }
    if !inner && !ws {
        while end < bytes.len() && bytes[end].is_ascii_whitespace() {
            end += 1;
        }
    }
    Some(start..end)
}

fn quote_object(text: &str, cursor: usize, quote: u8, inner: bool) -> Option<Range<usize>> {
    let q = quote as char;
    let open = text[..cursor].rfind(q)?;
    let close = text[cursor..].find(q)? + cursor;
    if open == close {
        return None;
    }
    Some(if inner {
        (open + 1)..close
    } else {
        open..(close + 1)
    })
}

fn pair_object(text: &str, cursor: usize, key: &str, inner: bool) -> Option<Range<usize>> {
    if text.is_empty() {
        return None;
    }
    let (open_ch, close_ch) = match key {
        "(" | ")" => ('(', ')'),
        "[" | "]" => ('[', ']'),
        _ => ('{', '}'),
    };
    let bound = cursor.min(text.len() - 1);
    let (mut depth, mut open) = (0usize, None);
    for (idx, ch) in text[..=bound].char_indices().rev() {
        if ch == close_ch && idx != cursor {
            depth += 1;
        } else if ch == open_ch {
            if depth == 0 {
                open = Some(idx);
                break;
            }
            depth -= 1;
        }
    }
    let open = open?;
    let mut depth = 0usize;
    for (rel, ch) in text[open + 1..].char_indices() {
        if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            if depth == 0 {
                let close = open + 1 + rel;
                return Some(if inner {
                    (open + 1)..close
                } else {
                    open..(close + 1)
                });
            }
            depth -= 1;
        }
    }
    None
}
