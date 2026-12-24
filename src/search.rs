//! Search is a separate query over a stable history snapshot. Neither moving
//! the highlight nor cancelling the search rewrites the underlying draft.
use crate::{Draft, History, Key};
use unicode_segmentation::UnicodeSegmentation;

/// A visible history result. The original command remains in the snapshot.
pub struct SearchHit<'a> {
    /// Command and completion metadata.
    pub entry: &'a crate::Entry,
    /// True only for the entry that Enter would recall.
    pub selected: bool,
    /// Lowest explicit word similarity, when requested.
    pub similarity: Option<u8>,
    /// Matched byte ranges in the original command.
    pub highlights: Vec<std::ops::Range<usize>>,
}

/// Current search, ordered from the top of the window down to the input.
pub struct SearchView<'a> {
    /// The filter being edited, independent of the parked draft.
    pub query: &'a str,
    /// Invalid filters have no selectable results.
    pub error: Option<&'static str>,
    /// All matching commands before viewport clipping.
    pub total: usize,
    /// At most the requested number of candidates.
    pub rows: Vec<SearchHit<'a>>,
}

pub(crate) struct Search {
    query: String,
    ranking: Result<crate::history::Ranking, &'static str>,
    index: usize,
    offset: usize,
    capacity: usize,
}

impl Search {
    pub fn new(prefix: &str, history: &History, cwd: &str) -> Self {
        let query: String = prefix.chars().take(256).collect();
        Self {
            ranking: history.ranked(&query, cwd),
            query,
            index: 0,
            offset: 0,
            capacity: 4,
        }
    }

    fn hits(&self) -> &[(usize, Option<u8>)] {
        self.ranking.as_ref().map_or(&[], |r| r.hits.as_slice())
    }

    // Preserve arrow direction when crossing either edge or resizing.
    fn keep_visible(&mut self) {
        let capacity = self.capacity.max(1);
        let first = (self.index + 1).saturating_sub(capacity);
        let last = self.index.min(self.hits().len().saturating_sub(capacity));
        self.offset = self.offset.clamp(first, last);
    }

    pub fn view<'a>(&'a mut self, history: &'a History, capacity: usize) -> SearchView<'a> {
        self.capacity = capacity;
        self.keep_visible();
        let mut rows = Vec::new();
        if let Ok(ranking) = &self.ranking {
            for (i, (id, similarity)) in ranking
                .hits
                .iter()
                .enumerate()
                .skip(self.offset)
                .take(capacity)
                .rev()
            {
                if let Some(entry) = history.entries().get(*id) {
                    rows.push(SearchHit {
                        entry,
                        selected: i == self.index,
                        similarity: *similarity,
                        highlights: ranking.expression.highlights(&entry.command),
                    });
                }
            }
        }
        SearchView {
            query: &self.query,
            error: self.ranking.as_ref().err().copied(),
            total: self.hits().len(),
            rows,
        }
    }

    pub fn rows(&self, history: &History) -> Vec<String> {
        if let Err(error) = self.ranking.as_ref() {
            return vec![format!("Search  {}  ·  {error}", self.query)];
        }
        // Best match at the bottom, like ordinary Up recall. Keep the
        // selected row visible while walking beyond the first window.
        let mut rows = vec![format!(
            "Search  {}  ·  {} results  ·  Enter choose  Esc cancel",
            self.query,
            self.hits().len()
        )];
        for (i, (id, percent)) in self
            .hits()
            .iter()
            .enumerate()
            .skip(self.offset)
            .take(self.capacity)
            .rev()
        {
            if let Some(item) = history.entries().get(*id) {
                rows.push(format!(
                    "{} [{}] {}{}  ·  {} ms  {}",
                    if self.index == i { "›" } else { " " },
                    item.status,
                    percent.map_or_else(String::new, |n| format!("{n}% ")),
                    item.command.replace('\n', " ↵ "),
                    item.elapsed_ms,
                    item.directory
                ));
            }
        }
        rows
    }

    // True keeps the search open. Enter never escapes this layer.
    pub fn handle(&mut self, key: Key, draft: &mut Draft, history: &History, cwd: &str) -> bool {
        match key {
            Key::Control(3 | 4 | 7) | Key::Escape => return false,
            // Resizing down to just the query must not recall an unseen hit.
            Key::Control(13) if self.capacity == 0 => return true,
            Key::Control(13) => {
                if let Some(entry) = self
                    .hits()
                    .get(self.index)
                    .and_then(|(i, _)| history.entries().get(*i))
                {
                    draft.edit(0..draft.text().len(), &entry.command);
                    return false;
                }
                return true;
            }
            Key::PageUp | Key::PageDown => {
                let jump = self.capacity.max(1);
                self.index = if key == Key::PageUp {
                    (self.index + jump).min(self.hits().len().saturating_sub(1))
                } else {
                    self.index.saturating_sub(jump)
                };
                self.keep_visible();
                return true;
            }
            Key::Up | Key::Control(18 | 16) => {
                self.index = (self.index + 1).min(self.hits().len().saturating_sub(1));
                // Scroll only on crossing the visible edge. Reversing an
                // arrow in a long list should move the highlight first.
                self.keep_visible();
                return true;
            }
            Key::Down | Key::Control(14) => {
                self.index = self.index.saturating_sub(1);
                self.keep_visible();
                return true;
            }
            Key::Control(8 | 127) => {
                if let Some((pos, _)) = self.query.grapheme_indices(true).next_back() {
                    self.query.truncate(pos);
                }
            }
            Key::Control(21) => self.query.clear(),
            Key::Text(s) | Key::Paste(s)
                if s.len() + self.query.len() <= 1024 && !s.chars().any(char::is_control) =>
            {
                self.query.push_str(&s)
            }
            Key::Overflow | Key::Text(_) | Key::Paste(_) => {
                self.ranking = Err("Use one line up to 1024 bytes · Ctrl+U clear");
                self.index = 0;
                self.offset = 0;
                return true;
            }
            _ => return true,
        }
        self.ranking = history.ranked(&self.query, cwd);
        self.index = 0;
        self.offset = 0;
        true
    }
}
