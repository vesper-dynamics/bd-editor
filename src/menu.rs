//! Completion candidates remain host-owned facts. Cycling makes ordinary
//! human edits so a prior AI proposal cannot outlive the changed revision.
use crate::{Draft, MenuStyle, matching::fuzzy_cost};
use std::{ops::Range, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// One host-supplied replacement with a separate display label.
#[derive(Clone)]
pub struct Candidate {
    /// Literal insertion, including any necessary shell quoting.
    pub text: String,
    /// Optional explanatory text for display only.
    pub description: String,
}
impl Candidate {
    /// Pair the insertion with its description before ranking.
    pub fn new(text: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            description: description.into(),
        }
    }
}

/// Bounded completion cycle scoped to a specific draft and original range.
pub struct Menu {
    identity: Arc<()>,
    span: Range<usize>,
    all: Vec<Candidate>,
    items: Vec<Candidate>,
    index: Option<usize>,
    common: Option<String>,
    filter: Option<String>,
    original: (String, usize),
    revision: u64,
}

impl Menu {
    /// Rank a bounded prefix of candidates against the specified byte range.
    /// Return no menu for an invalid range or no usable text.
    pub fn offer(
        d: &Draft,
        span: Range<usize>,
        items: impl IntoIterator<Item = Candidate>,
    ) -> Option<Self> {
        let prefix = d.text().get(span.clone())?;
        let mut size = 0;
        let mut items: Vec<_> = items
            .into_iter()
            .take(512)
            .filter(|c| !c.text.is_empty() && !c.text.chars().any(char::is_control))
            .take_while(|c| {
                size += c.text.len() + c.description.len();
                size <= 262144
            })
            .collect();
        if !prefix.is_empty() {
            let low = prefix.to_ascii_lowercase();
            items.sort_by_cached_key(|c| {
                let c_low = c.text.to_ascii_lowercase();
                (
                    !c.text.starts_with(prefix),
                    !c_low.starts_with(&low),
                    fuzzy_cost(&low, &c_low).unwrap_or(usize::MAX),
                )
            });
        }
        let common = if items.len() > 1 {
            let first = &items[0].text;
            // Stop before a differing grapheme, even when its first scalar
            // is common. A fuzzy match must never erase the typed prefix.
            let mut length = first.len();
            for other in &items[1..] {
                length = first[..length]
                    .graphemes(true)
                    .zip(other.text.graphemes(true))
                    .take_while(|(a, b)| a == b)
                    .map(|(g, _)| g.len())
                    .sum();
                if length <= prefix.len() {
                    break;
                }
            }
            (length > prefix.len() && first.starts_with(prefix)).then(|| first[..length].to_owned())
        } else {
            None
        };
        (!items.is_empty()).then(|| Self {
            common,
            identity: Arc::clone(&d.identity),
            span,
            all: items.clone(),
            items,
            index: None,
            filter: None,
            original: (d.text().into(), d.cursor()),
            revision: d.revision(),
        })
    }

    /// Whether the menu is currently accepting interactive filter text.
    pub(crate) fn filtering(&self) -> bool {
        self.filter.is_some()
    }

    /// Enter live filter mode on a multi-candidate menu.
    pub(crate) fn start_filter(&mut self) {
        if self.all.len() > 1 && self.filter.is_none() {
            self.filter = Some(String::new());
        }
    }

    /// Update the live filter query and apply the top match to the draft.
    pub(crate) fn update_filter(&mut self, d: &mut Draft, ch: Option<&str>, clear: bool) -> bool {
        if !Arc::ptr_eq(&self.identity, &d.identity) || self.revision != d.revision() {
            return false;
        }
        let Some(query) = &mut self.filter else {
            return false;
        };
        if clear {
            query.clear();
        } else if let Some(text) = ch {
            if query.len() + text.len() <= 64 {
                query.push_str(text);
            }
        } else {
            query.pop();
        }
        let low = query.to_ascii_lowercase();
        if low.is_empty() {
            self.items = self.all.clone();
        } else {
            let mut scored: Vec<_> = self
                .all
                .iter()
                .filter_map(|c| {
                    let hay = format!("{} {}", c.text, c.description).to_ascii_lowercase();
                    fuzzy_cost(&low, &hay).map(|cost| (cost, c.clone()))
                })
                .collect();
            scored.sort_by_key(|(cost, _)| *cost);
            self.items = scored.into_iter().map(|(_, c)| c).collect();
        }
        self.common = None;
        if let Some(first) = self.items.first() {
            d.edit(self.span.clone(), &first.text);
            let end = self.span.start + first.text.len();
            if d.text().get(self.span.start..end) == Some(first.text.as_str()) {
                self.span.end = end;
                self.index = Some(0);
                self.revision = d.revision();
            }
        } else {
            self.index = None;
        }
        true
    }
    /// Try to restore the original text and cursor only on the same revision.
    pub fn dismiss(self, d: &mut Draft) {
        if !Arc::ptr_eq(&self.identity, &d.identity) || self.revision != d.revision() {
            return;
        }
        d.edit(0..d.text().len(), &self.original.0);
        if d.text() == self.original.0 {
            d.move_to(self.original.1, false);
        }
    }
    /// Return false on a stale menu or rejected edit. Never continue cycling
    /// on a stale byte range after the editor runs out of CRDT capacity.
    pub fn cycle(&mut self, d: &mut Draft, reverse: bool) -> bool {
        if !Arc::ptr_eq(&self.identity, &d.identity)
            || self.revision != d.revision()
            || self.items.is_empty()
        {
            return false;
        }
        let n = self.items.len();
        let i = match self.index {
            Some(i) => (i + if reverse { n - 1 } else { 1 }) % n,
            None if reverse => n - 1,
            None => 0,
        };
        let common = self.common.take().filter(|_| !reverse);
        let value = common.as_ref().unwrap_or(&self.items[i].text);
        d.edit(self.span.clone(), value);
        let end = self.span.start + value.len();
        if d.text().get(self.span.start..end) != Some(value.as_str()) || d.cursor() != end {
            return false;
        }
        self.span.end = end;
        self.index = common.is_none().then_some(i);
        self.revision = d.revision();
        true
    }
    pub(crate) fn pending_prefix(&self) -> bool {
        self.index.is_none()
    }
    pub(crate) fn multiple(&self) -> bool {
        self.items.len() > 1
    }

    /// Anchor a short list below the token. Leave enough space for the
    /// selected item even when completing near the right edge.
    pub(crate) fn popup(&self, prompt: &str, text: &str, width: usize) -> Vec<String> {
        if !self.multiple() && self.filter.is_none() {
            return vec![];
        }
        let left = crate::layout::layout(prompt, text, self.span.start, width, &[]).x;
        let offset = left.min(width.saturating_sub(38));
        let margin = " ".repeat(offset);
        let mut rows = Vec::new();
        if let Some(query) = &self.filter {
            rows.push(format!(
                "{margin}╭ Filter: {query}_ ({}/{})",
                self.items.len(),
                self.all.len()
            ));
        }
        let index = self.index.unwrap_or(0);
        let start = index
            .saturating_sub(1)
            .min(self.items.len().saturating_sub(4));
        for (i, item) in self.items.iter().enumerate().skip(start).take(4) {
            let mark = if i == index { "›" } else { " " };
            rows.push(format!("{margin}│{mark} {}", item.text.trim_end()));
        }
        let desc = self
            .items
            .get(index)
            .map_or("no matches", |item| item.description.as_str());
        rows.push(format!(
            "{margin}╰ {}/{} · Enter choose · {desc}",
            if self.items.is_empty() { 0 } else { index + 1 },
            self.items.len(),
        ));
        rows
    }

    /// Show choices only while cycling multiple candidates. The host must
    /// sanitize descriptions before rendering these rows.
    pub fn rows(&self, style: MenuStyle, width: usize) -> Vec<String> {
        if style == MenuStyle::Ide {
            return self.popup("", &self.original.0, width);
        }
        let index = self.index.unwrap_or(0);
        let n = self.items.len();
        if n < 2 && self.filter.is_none() {
            return vec![];
        }
        let header = if let Some(query) = &self.filter {
            format!(
                "Filter: {query}_  ·  {n}/{}  ·  Enter choose  ·  Esc cancel",
                self.all.len()
            )
        } else {
            format!(
                "{}/{}  ·  Enter choose  ·  Tab cycle  ·  Ctrl+F filter  ·  Esc restore",
                index + 1,
                n
            )
        };
        let mut rows = vec![header];
        let count = if style == MenuStyle::Columns {
            (width / 22).clamp(1, 4)
        } else {
            1
        };
        let cells = width / count;
        let offset = index / (4 * count) * (4 * count);
        for (row, chunk) in self.items[offset..].chunks(count).take(4).enumerate() {
            let mut line = String::new();
            for (col, candidate) in chunk.iter().enumerate() {
                let marker = if index == offset + row * count + col {
                    "› "
                } else {
                    "  "
                };
                let mut label = format!("{marker}{}", candidate.text.trim_end());
                if style == MenuStyle::Description && !candidate.description.is_empty() {
                    label.push_str("  ·  ");
                    label.push_str(&candidate.description);
                }
                let mut used = 0;
                for g in label.graphemes(true) {
                    if used + g.width() >= cells {
                        break;
                    }
                    line.push_str(g);
                    used += g.width();
                }
                line.push_str(&" ".repeat(cells.saturating_sub(used)));
            }
            rows.push(line.trim_end().to_owned());
        }
        rows
    }
}
