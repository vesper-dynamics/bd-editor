//! Keep the original editor imports available to downstream hosts.
pub use bd_search::{fuzzy_cost, fuzzy_match};

/// Suggest a short label without editing the draft. Similar words rank
/// above abbreviated subsequences. This never implies execution authority.
pub fn suggest_label<'a>(word: &str, labels: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    if !(2..=32).contains(&word.len()) || !word.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let similar = bd_search::Query::parse(&format!("~50 {word}")).ok()?;
    labels
        .filter_map(|label| {
            let score = similar
                .find(label)
                .and_then(|m| m.similarity)
                .or_else(|| fuzzy_cost(word, label).map(|_| 1))?;
            Some((label, score))
        })
        .max_by_key(|(_, score)| *score)
        .map(|(label, _)| label)
}
