//! Derive jump targets from the current recall window without tracking paths separately.
use super::History;
use bd_search::Query;
use std::{cmp::Reverse, collections::BTreeMap, ops::Range};

/// One ranked working directory derived from recalled command history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryHit {
    /// Recorded working directory path.
    pub path: String,
    /// Number of recalled commands executed in this directory.
    pub visits: usize,
    /// Most recent Unix timestamp in whole seconds.
    pub last_seen: u64,
    /// Highlighted UTF-8 byte ranges inside `path` for the active query.
    pub highlights: Vec<Range<usize>>,
}

impl History {
    /// Rank unique recorded working directories by frecency and an optional
    /// search query. Higher frecency and closer matches come first.
    pub fn directories(&self, query: &str, cwd: &str, limit: usize) -> Vec<DirectoryHit> {
        if limit == 0 {
            return Vec::new();
        }
        let mut stats: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
        for entry in &self.rows {
            if entry.directory.is_empty() {
                continue;
            }
            let stat = stats.entry(entry.directory.as_str()).or_insert((0, 0));
            stat.0 += 1;
            stat.1 = stat.1.max(entry.timestamp);
        }
        let expr = (!query.trim().is_empty())
            .then(|| Query::parse(query.trim()).ok())
            .flatten();
        let now = self
            .now
            .max(self.rows.back().map_or(0, |entry| entry.timestamp));
        let mut ranked: Vec<_> = stats
            .into_iter()
            .filter_map(|(path, (visits, last_seen))| {
                let (cost, highlights) = if let Some(ref q) = expr {
                    let hit = q.find(path)?;
                    (hit.cost, q.highlights(path))
                } else if !query.trim().is_empty() {
                    let needle = query.trim().to_ascii_lowercase();
                    let hay = path.to_ascii_lowercase();
                    let pos = hay.find(&needle)?;
                    (pos, std::iter::once(pos..pos + needle.len()).collect())
                } else {
                    (0, Vec::new())
                };
                let age = now.saturating_sub(last_seen);
                let weight = if age < 3_600 {
                    4
                } else if age < 86_400 {
                    2
                } else if age < 7 * 86_400 {
                    1
                } else {
                    0
                };
                let frecency = visits.saturating_mul(weight + 1);
                Some((
                    (
                        path == cwd && query.trim().is_empty(),
                        cost,
                        Reverse(frecency),
                        Reverse(last_seen),
                    ),
                    DirectoryHit {
                        path: path.to_owned(),
                        visits,
                        last_seen,
                        highlights,
                    },
                ))
            })
            .collect();
        ranked.sort_by_key(|a| a.0);
        ranked.into_iter().take(limit).map(|(_, hit)| hit).collect()
    }
}
