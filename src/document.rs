//! Indexed documents with host ordering or independent replicas. The bounded command CRDT and
//! its strict submission rules are independent. All positions are UTF-8 bytes.
pub mod bindings;
pub mod replica;
mod rope;
mod transaction;
use crate::buffer::Bias;
use rope::Node;
use std::{ops::Range, sync::Arc};
pub use transaction::{Delta, Document, Error, Proposal};
use unicode_segmentation::UnicodeSegmentation;

/// Immutable, constant-time snapshot. Lines exclude LF and indices start at zero.
#[derive(Clone)]
pub struct Snapshot {
    root: Arc<Node>,
    identity: Arc<()>,
    revision: u64,
}
impl Snapshot {
    /// Monotonic within one document, including undo and redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Count including a final empty line after LF.
    pub fn lines(&self) -> usize {
        self.root.lines
    }
    /// Number of UTF-8 bytes including line breaks.
    pub fn bytes(&self) -> usize {
        self.root.bytes - 1
    }
    /// Borrow one logical line.
    pub fn line(&self, i: usize) -> Option<&str> {
        Some(self.root.line(i)?.0)
    }
    /// Byte offset of the start of a logical line.
    pub fn offset(&self, i: usize) -> Option<usize> {
        Some(self.root.line(i)?.1)
    }
    /// Logical line and byte column. Reject interior UTF-8 offsets.
    pub fn position(&self, n: usize) -> Option<(usize, usize)> {
        let (i, col) = self.root.locate(n)?;
        self.line(i)?.is_char_boundary(col).then_some((i, col))
    }
    /// Snap to a complete grapheme after a replacement joins adjacent glyphs.
    pub fn snap(&self, n: usize, bias: Bias) -> usize {
        let Some((i, col)) = self.root.locate(n) else {
            return self.bytes();
        };
        let row = self.line(i).unwrap_or_default();
        // Start at the requested scalar. GraphemeCursor asks for earlier
        // context only when the Unicode boundary rules actually require it.
        let scalar = row.floor_char_boundary(col);
        let mut cursor = unicode_segmentation::GraphemeCursor::new(scalar, row.len(), true);
        let boundary = cursor.is_boundary(row, 0).unwrap_or(false);
        let position = if boundary && (scalar == col || bias == Bias::Left) {
            scalar
        } else if bias == Bias::Left {
            cursor.prev_boundary(row, 0).ok().flatten().unwrap_or(0)
        } else {
            cursor
                .next_boundary(row, 0)
                .ok()
                .flatten()
                .unwrap_or(row.len())
        };
        n - col + position
    }
    /// Move one extended grapheme, treating each LF as one step.
    pub fn step(&self, n: usize, back: bool) -> usize {
        let Some((i, col)) = self.position(n) else {
            return self.snap(n, Bias::Left);
        };
        let row = self.line(i).unwrap_or_default();
        if back {
            row[..col]
                .graphemes(true)
                .next_back()
                .map_or(n.saturating_sub(1), |g| n - g.len())
        } else {
            row[col..]
                .graphemes(true)
                .next()
                .map_or((n + 1).min(self.bytes()), |g| n + g.len())
        }
    }
    /// Copy only the requested span.
    pub fn read(&self, range: Range<usize>) -> Option<String> {
        if range.start > range.end {
            return None;
        }
        let (a, x) = self.position(range.start)?;
        let (b, y) = self.position(range.end)?;
        let mut out = String::new();
        for i in a..=b {
            let row = self.line(i)?;
            if i > a {
                out.push('\n')
            }
            out.push_str(&row[if i == a { x } else { 0 }..if i == b { y } else { row.len() }]);
        }
        Some(out)
    }
}

/// One view's selection. Other views can share the same document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// Fixed end.
    pub anchor: usize,
    /// Active end.
    pub head: usize,
}
impl Selection {
    /// Start with a caret.
    pub fn at(n: usize) -> Self {
        Self { anchor: n, head: n }
    }
    /// Move or extend in either direction.
    pub fn move_to(&mut self, n: usize, extend: bool) {
        self.head = n;
        if !extend {
            self.anchor = n
        }
    }
    /// Normalized selection, possibly empty.
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.head.max(self.anchor)
    }
    /// Follow existing text. Adjacent inserts stay outside nonempty selections.
    pub fn rebase(&mut self, d: &Delta) {
        let forward = self.head > self.anchor;
        let backward = self.head < self.anchor;
        self.head = d.map(self.head, if forward { Bias::Left } else { Bias::Right });
        self.anchor = d.map(self.anchor, if backward { Bias::Left } else { Bias::Right });
        if (forward && self.head < self.anchor) || (backward && self.head > self.anchor) {
            self.anchor = self.head
        }
    }
}

impl Snapshot {
    /// Visual column of a grapheme boundary, before wrapping. Tabs span 1–32 cells.
    pub fn column(&self, n: usize, tab: usize) -> Option<usize> {
        let (line, offset) = self.position(n)?;
        let mut x = 0;
        for g in self.line(line)?.get(..offset)?.graphemes(true) {
            x += width(g, x, tab);
        }
        Some(x)
    }
    /// Closest boundary at or before a requested visual column.
    pub fn at_column(&self, line: usize, column: usize, tab: usize) -> Option<usize> {
        let (s, start) = self.root.line(line)?;
        let mut x = 0;
        for (i, g) in s.grapheme_indices(true) {
            x += width(g, x, tab);
            if x > column {
                return Some(start + i);
            }
        }
        Some(start + s.len())
    }
}
fn width(g: &str, x: usize, tab: usize) -> usize {
    let tab = tab.clamp(1, 32);
    if g == "\t" {
        tab - x % tab
    } else {
        unicode_width::UnicodeWidthStr::width(g).max(1)
    }
}

impl Document {
    /// Load logical lines from a streaming source with no intermediate whole string.
    /// Omit the LF on each line. Supply a final empty item for a trailing LF.
    pub fn from_lines(
        lines: impl IntoIterator<Item = impl AsRef<str>>,
        history: usize,
    ) -> Result<Self, Error> {
        let mut invalid = false;
        let rows = lines.into_iter().take_while(|row| {
            let s = row.as_ref();
            invalid = s.contains('\n') || transaction::validate(s).is_err();
            !invalid
        });
        let root = Node::rows(rows);
        if invalid {
            return Err(Error::Text);
        }
        Ok(Self::from_root(root, history))
    }
}
