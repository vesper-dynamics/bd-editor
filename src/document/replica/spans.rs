//! Compact RGA projection. Origin-relative byte intervals survive deletion.
use super::{Error, Id, Snapshot};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Run(pub Id, pub usize);
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Point(pub(super) Run, pub(super) usize);
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "persistence", derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Span(pub(super) Run, pub(super) Range<usize>);
#[derive(Clone)]
struct Piece {
    span: Span,
    visible: bool,
}
impl Piece {
    fn len(&self) -> usize {
        if self.visible { self.span.1.len() } else { 0 }
    }
}
#[derive(Clone)]
pub(super) struct Image {
    pub snapshot: Snapshot,
    pieces: Vec<Piece>,
}
impl Image {
    pub fn new(snapshot: Snapshot) -> Self {
        let span = Span(Run((0, 0), 0), 0..snapshot.bytes());
        Self {
            snapshot,
            pieces: vec![Piece {
                span,
                visible: true,
            }],
        }
    }
    // Name a byte adjacent to a valid gap. Never slice at an interior UTF-8 byte.
    pub fn byte(&self, mut n: usize) -> Option<Point> {
        for p in &self.pieces {
            if n < p.len() {
                return Some(Point(p.span.0, p.span.1.start + n));
            }
            n -= p.len();
        }
        None
    }
    pub fn offset(&self, Point(id, n): Point, after: bool) -> Option<usize> {
        let mut pos = 0;
        for p in &self.pieces {
            if p.span.0 == id && p.span.1.contains(&n) {
                return Some(
                    pos + if p.visible {
                        n - p.span.1.start + usize::from(after)
                    } else {
                        0
                    },
                );
            }
            pos += p.len();
        }
        None
    }
    pub fn targets(&self, r: Range<usize>) -> Vec<Span> {
        let mut pos = 0;
        let mut spans = vec![];
        for p in &self.pieces {
            let start = r.start.max(pos);
            let end = r.end.min(pos + p.len());
            if start < end {
                let lo = p.span.1.start + (start - pos);
                spans.push(Span(p.span.0, lo..lo + (end - start)));
            }
            pos += p.len();
            if pos >= r.end {
                break;
            }
        }
        spans
    }
    fn split(&mut self, i: usize, n: usize) {
        let p = &mut self.pieces[i];
        if n <= p.span.1.start || n >= p.span.1.end {
            return;
        }
        let mut tail = p.clone();
        p.span.1.end = n;
        tail.span.1.start = n;
        self.pieces.insert(i + 1, tail);
    }
    pub fn remove(&mut self, Span(id, r): &Span) -> Result<(), Error> {
        // A peer may have inserted into the middle. Hide only the observed ranges.
        for n in [r.start, r.end] {
            if let Some(i) = self
                .pieces
                .iter()
                .position(|p| p.span.0 == *id && p.span.1.contains(&n))
            {
                self.split(i, n)
            }
        }
        let mut pos = 0;
        for p in &mut self.pieces {
            if p.visible && p.span.0 == *id && r.contains(&p.span.1.start) {
                self.snapshot.root = self
                    .snapshot
                    .root
                    .replace(pos..pos + p.len(), "")
                    .ok_or(Error::Range)?;
                p.visible = false;
            }
            pos += p.len();
        }
        Ok(())
    }
    pub fn insert(
        &mut self,
        run: Run,
        after: Option<Point>,
        text: &str,
        visible: bool,
    ) -> Result<(), Error> {
        if text.is_empty() {
            return Ok(());
        }
        // Compute the insertion offset before splitting. A failed replace
        // must leave even the run index intact for in-place typing.
        let mut pos = 0;
        let index = if let Some(Point(id, n)) = after {
            let i = self
                .pieces
                .iter()
                .position(|p| {
                    if p.span.0 == id && p.span.1.contains(&n) {
                        if p.visible {
                            pos += n + 1 - p.span.1.start;
                        }
                        return true;
                    }
                    pos += p.len();
                    false
                })
                .ok_or(Error::Expired)?;
            i + 1
        } else {
            0
        };
        if visible {
            self.snapshot.root = self
                .snapshot
                .root
                .replace(pos..pos, text)
                .ok_or(Error::Range)?;
        }
        if let Some(Point(_, n)) = after {
            self.split(index - 1, n + 1);
        }
        self.pieces.insert(
            index,
            Piece {
                span: Span(run, 0..text.len()),
                visible,
            },
        );
        Ok(())
    }
}
