//! Session recall. The host supplies completion status and coordinates storage.
//! Suggestions and search hits are references until explicitly accepted.
use serde::{Deserialize, Serialize};
mod directories;
use bd_search::Query;
pub use directories::DirectoryHit;
use std::collections::VecDeque;

const MAX_ENTRIES: usize = 50_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// One host-supplied command and its completion metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// Submitted text before shell expansion.
    pub command: String,
    /// Working directory at submission time.
    pub directory: String,
    /// Shell exit status. Only successful commands can supply a suggestion.
    pub status: u8,
    /// Unix time in whole seconds.
    pub timestamp: u64,
    /// Host-measured elapsed milliseconds.
    pub elapsed_ms: u64,
}

impl Entry {
    /// Check storage limits and reject leading whitespace and unsafe controls.
    /// The host must still enforce private mode.
    pub fn eligible(&self) -> bool {
        !self.command.is_empty()
            && !self.command.starts_with(char::is_whitespace)
            && self.command.len() <= 65536
            && self.directory.len() <= 4096
            && !self.command.chars().any(|c| {
                c.is_control() && !matches!(c, '\n' | '\t')
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
    }
}

// Retain the compiled expression for highlighting just the visible rows.
// Recompiling here would risk treating a metadata filter as command text.
pub(crate) struct Ranking {
    pub expression: Query,
    pub hits: Vec<(usize, Option<u8>)>,
}

/// In-memory recall capped at 50,000 commands and 16 MiB of command and path bytes.
#[derive(Default)]
pub struct History {
    rows: VecDeque<Entry>,
    bytes: usize,
    now: u64,
}

impl History {
    /// Snapshot in oldest-to-newest order. Search indices refer to this sequence.
    pub fn entries(&self) -> &VecDeque<Entry> {
        &self.rows
    }

    /// Ignore ineligible input, collapse consecutive same-directory duplicates
    /// and evict old rows until both caps hold.
    pub fn remember(&mut self, entry: Entry) {
        if !entry.eligible() {
            return;
        }
        if self
            .rows
            .back()
            .is_some_and(|last| last.command == entry.command && last.directory == entry.directory)
            && let Some(old) = self.rows.pop_back()
        {
            self.bytes -= old.command.len() + old.directory.len();
        }
        self.bytes += entry.command.len() + entry.directory.len();
        self.rows.push_back(entry);
        while self.rows.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            if let Some(old) = self.rows.pop_front() {
                self.bytes -= old.command.len() + old.directory.len();
            }
        }
    }

    /// Merge a validated chronological batch using the same window and
    /// duplicate policy as interactive recall.
    pub fn append(&mut self, newer: Self) {
        for entry in newer.rows {
            self.remember(entry);
        }
    }

    /// Never ghost text from another line or from a command that failed.
    pub fn suggest<'a>(&'a self, prefix: &str, cwd: &str) -> Option<&'a str> {
        if prefix.len() < 2 || prefix.contains('\n') {
            return None;
        }
        // Newest wins within each directory tier. The first local hit
        // cannot be improved, so avoid scanning the entire history for it.
        let mut fallback = None;
        for entry in self.rows.iter().rev() {
            if entry.status != 0
                || entry.command.len() > 4096
                || entry.command.len() <= prefix.len()
            {
                continue;
            }
            let Some(suffix) = entry.command.strip_prefix(prefix) else {
                continue;
            };
            if entry.command.contains(['\n', '\t']) {
                continue;
            }
            if entry.directory == cwd {
                return Some(suffix);
            }
            fallback.get_or_insert(suffix);
        }
        fallback
    }

    /// Return matching snapshot indices by cost, breaking ties by recency.
    pub fn matches(&self, query: &str, cwd: &str) -> Vec<usize> {
        self.ranked(query, cwd)
            .map(|ranking| ranking.hits)
            .unwrap_or_default()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// The host freezes reference time at prompt entry for relative age filters.
    pub fn set_reference_time(&mut self, seconds: u64) {
        self.now = seconds;
    }

    pub(crate) fn ranked(&self, query: &str, cwd: &str) -> Result<Ranking, &'static str> {
        let mut filter = Filter::default();
        let mut words = Vec::new();
        for word in query.split_whitespace() {
            if !filter.take(word, self.now)? {
                words.push(word);
            }
        }
        let expression = Query::parse(&words.join(" "))?;
        // An empty text query has no scores to sort. Metadata-only
        // searches and the initial Ctrl+R frame stay in recency order.
        if words.is_empty() {
            let hits = self
                .rows
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, e)| filter.permits(e, cwd))
                .map(|(i, _)| (i, None))
                .collect();
            return Ok(Ranking { expression, hits });
        }
        let mut matches: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, e)| filter.permits(e, cwd))
            .filter_map(|(i, e)| expression.find(&e.command).map(|m| (i, m)))
            .collect();
        matches.sort_by_key(|(_, m)| m.cost);
        Ok(Ranking {
            expression,
            hits: matches
                .into_iter()
                .map(|(i, m)| (i, m.similarity))
                .collect(),
        })
    }
}

#[derive(Default)]
struct Filter<'a> {
    success: Option<bool>,
    cwd: bool,
    program: Option<&'a str>,
    since: Option<u64>,
}

impl<'a> Filter<'a> {
    // Metadata constrains the complete expression, including both sides of OR.
    fn take(&mut self, word: &'a str, now: u64) -> Result<bool, &'static str> {
        match word {
            ":ok" | "status:ok" => self.success = Some(true),
            ":fail" | "status:failed" => self.success = Some(false),
            ":cwd" | "cwd:here" => self.cwd = true,
            _ if word.starts_with(":cmd=") => self.program = Some(&word[5..]),
            _ if word.starts_with(":since=") => {
                self.since = Some(word[7..].parse().map_err(|_| "expected Unix time")?)
            }
            _ if word.starts_with("since:") => {
                let age = &word[6..];
                let scale = match age.as_bytes().last() {
                    Some(b'd') => 86400,
                    Some(b'h') => 3600,
                    Some(b'm') => 60,
                    _ => return Err("use since:7d, since:1h or since:30m"),
                };
                let seconds = age[..age.len() - 1]
                    .parse::<u64>()
                    .ok()
                    .and_then(|n| n.checked_mul(scale))
                    .ok_or("invalid age")?;
                if now == 0 {
                    return Err("reference time unavailable");
                }
                self.since = Some(now.saturating_sub(seconds));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    fn permits(&self, entry: &Entry, cwd: &str) -> bool {
        (!self.cwd || cwd == entry.directory)
            && self.success.is_none_or(|ok| ok == (entry.status == 0))
            && self.since.is_none_or(|t| entry.timestamp >= t)
            && self
                .program
                .is_none_or(|p| entry.command.split_whitespace().next() == Some(p))
    }
}
