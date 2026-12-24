//! Persistent AVL sequence of UTF-8 lines. Each subtree counts a virtual final LF,
//! so concatenation is additive even for empty lines. Only the root hides that LF.
use std::sync::Arc;

const BLOCK: usize = 128;
type Link = Option<Arc<Node>>;
enum Body {
    Leaf(Block),
    Branch(Arc<Node>, Arc<Node>),
}
pub(super) struct Node {
    pub lines: usize,
    pub bytes: usize,
    height: u8,
    body: Body,
}

// Pack short lines together. A leaf owns its text so removing most of a document
// cannot accidentally retain a large input allocation after history is evicted.
struct Block {
    text: String,
    starts: Vec<usize>,
}
impl Block {
    fn new() -> Self {
        Self {
            text: String::new(),
            starts: Vec::new(),
        }
    }
    fn push(&mut self, line: &str) {
        self.starts.push(self.text.len());
        self.text.push_str(line);
        self.text.push('\n');
    }
    fn slice(&self, r: std::ops::Range<usize>) -> Self {
        let start = self.starts[r.start];
        let end = self.starts.get(r.end).copied().unwrap_or(self.text.len());
        Self {
            text: self.text[start..end].into(),
            starts: self.starts[r].iter().map(|n| n - start).collect(),
        }
    }
}
impl Node {
    fn leaf(mut block: Block) -> Arc<Self> {
        block.text.shrink_to_fit();
        Arc::new(Self {
            lines: block.starts.len(),
            bytes: block.text.len(),
            height: 1,
            body: Body::Leaf(block),
        })
    }
    pub fn from(text: &str) -> Arc<Self> {
        Self::rows(text.split('\n'))
    }
    pub fn rows(rows: impl IntoIterator<Item = impl AsRef<str>>) -> Arc<Self> {
        let mut leaves = vec![];
        let mut block = Block::new();
        for item in rows {
            let row = item.as_ref();
            if block.starts.len() == BLOCK
                || !block.starts.is_empty() && block.text.len() + row.len() > 8192
            {
                leaves.push(Self::leaf(block));
                block = Block::new();
            }
            block.push(row)
        }
        if block.starts.is_empty() {
            block.push("")
        }
        leaves.push(Self::leaf(block));
        Self::build(&leaves)
    }
    fn build(nodes: &[Arc<Node>]) -> Arc<Self> {
        if nodes.len() == 1 {
            return nodes[0].clone();
        }
        let (a, b) = nodes.split_at(nodes.len() / 2);
        Self::branch(Self::build(a), Self::build(b))
    }
    fn branch(a: Arc<Self>, b: Arc<Self>) -> Arc<Self> {
        Arc::new(Self {
            lines: a.lines + b.lines,
            bytes: a.bytes + b.bytes,
            height: 1 + a.height.max(b.height),
            body: Body::Branch(a, b),
        })
    }
    // Joining into the shorter side may cause one single or double rotation.
    fn balance(a: Arc<Self>, b: Arc<Self>) -> Arc<Self> {
        if a.height > b.height + 1
            && let Body::Branch(x, y) = &a.body
        {
            if x.height < y.height
                && let Body::Branch(l, r) = &y.body
            {
                return Self::branch(
                    Self::branch(x.clone(), l.clone()),
                    Self::branch(r.clone(), b),
                );
            }
            return Self::branch(x.clone(), Self::branch(y.clone(), b));
        }
        if b.height > a.height + 1
            && let Body::Branch(x, y) = &b.body
        {
            if y.height < x.height
                && let Body::Branch(l, r) = &x.body
            {
                return Self::branch(
                    Self::branch(a, l.clone()),
                    Self::branch(r.clone(), y.clone()),
                );
            }
            return Self::branch(Self::branch(a, x.clone()), y.clone());
        }
        Self::branch(a, b)
    }
    fn join(a: Link, b: Link) -> Link {
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (x, None) | (None, x) => return x,
        };
        if a.height > b.height + 1
            && let Body::Branch(l, r) = &a.body
        {
            return Some(Self::balance(
                l.clone(),
                Self::join(Some(r.clone()), Some(b))?,
            ));
        }
        if b.height > a.height + 1
            && let Body::Branch(l, r) = &b.body
        {
            return Some(Self::balance(
                Self::join(Some(a), Some(l.clone()))?,
                r.clone(),
            ));
        }
        if a.lines + b.lines <= BLOCK
            && a.bytes + b.bytes <= 8192
            && let (Body::Leaf(l), Body::Leaf(r)) = (&a.body, &b.body)
        {
            let mut block = l.slice(0..a.lines);
            block.text.push_str(&r.text);
            block.starts.extend(r.starts.iter().map(|n| n + a.bytes));
            return Some(Self::leaf(block));
        }
        Some(Self::branch(a, b))
    }
    fn split(self: &Arc<Self>, at: usize) -> (Link, Link) {
        if at == 0 {
            return (None, Some(self.clone()));
        }
        if at == self.lines {
            return (Some(self.clone()), None);
        }
        match &self.body {
            Body::Leaf(rows) => (
                Some(Self::leaf(rows.slice(0..at))),
                Some(Self::leaf(rows.slice(at..self.lines))),
            ),
            Body::Branch(a, b) if at < a.lines => {
                let (l, r) = a.split(at);
                (l, Self::join(r, Some(b.clone())))
            }
            Body::Branch(a, b) => {
                let (l, r) = b.split(at - a.lines);
                (Self::join(Some(a.clone()), l), r)
            }
        }
    }
    pub fn line(&self, i: usize) -> Option<(&str, usize)> {
        match &self.body {
            Body::Leaf(rows) => {
                let start = *rows.starts.get(i)?;
                let end = rows.starts.get(i + 1).copied().unwrap_or(self.bytes);
                Some((&rows.text[start..end - 1], start))
            }
            Body::Branch(a, _) if i < a.lines => a.line(i),
            Body::Branch(a, b) => b.line(i - a.lines).map(|(s, n)| (s, a.bytes + n)),
        }
    }
    pub fn locate(&self, offset: usize) -> Option<(usize, usize)> {
        match &self.body {
            Body::Leaf(rows) => {
                if offset >= self.bytes {
                    return None;
                }
                let i = rows.starts.partition_point(|&n| n <= offset) - 1;
                Some((i, offset - rows.starts[i]))
            }
            Body::Branch(a, _) if offset < a.bytes => a.locate(offset),
            Body::Branch(a, b) => b
                .locate(offset - a.bytes)
                .map(|(i, col)| (i + a.lines, col)),
        }
    }
    pub fn replace(self: &Arc<Self>, span: std::ops::Range<usize>, text: &str) -> Link {
        let (first, x) = self.locate(span.start)?;
        let (last, y) = self.locate(span.end)?;
        let prefix = self.line(first)?.0.get(..x)?;
        let suffix = self.line(last)?.0.get(y..)?;
        let mut line = String::with_capacity(prefix.len() + text.len() + suffix.len() + 1);
        line.push_str(prefix);
        line.push_str(text);
        line.push_str(suffix);
        // A single line is already one leaf. Move its allocation directly
        // into the new version instead of copying and rescanning it.
        let middle = if text.contains('\n') {
            Self::from(&line)
        } else {
            line.push('\n');
            Self::leaf(Block {
                text: line,
                starts: vec![0],
            })
        };
        let (left, _) = self.split(first);
        let (_, right) = self.split(last + 1);
        Self::join(Self::join(left, Some(middle)), right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(n: &Node) {
        if let Body::Branch(left, right) = &n.body {
            assert!(left.height.abs_diff(right.height) <= 1);
            assert_eq!(n.lines, left.lines + right.lines);
            assert_eq!(n.bytes, left.bytes + right.bytes);
            check(left);
            check(right);
        }
    }
    #[test]
    fn joins_stay_balanced_after_large_removals_and_repeated_edges() {
        let mut root = Node::from(&"a\n".repeat(9800));
        for i in 0..500 {
            let n = if i % 2 == 0 { 0 } else { root.bytes - 1 };
            root = root.replace(n..n, "b\nc\n").unwrap();
            check(&root);
        }
        root = root.replace(3..root.bytes - 3, &"z".repeat(20000)).unwrap();
        check(&root);
    }
}
