//! Root search ranking: upstream's comparator (`docs/features/launcher.md` › The comparator).
//!
//! The first rule that separates two entries decides:
//!  1. an exact alias; 3. past three characters, an exact title or alternate title;
//!  4. an exact past search term; 5. an exact subtitle; 6. an alias prefix;
//!  7. a past search term that starts with the query; 8. a past term of 3+ characters that the
//!     query runs at most three past; 9. the best score over title, alternates and subtitle;
//! 10. frecency; 11. the title's own score; 12. a title that starts with the query;
//! 13. kind priority; 14. the name.

use super::catalog::Entry;
use crate::search::matcher::{self, Outcome, SearchText, Sensitivity};
use crate::search::ranking::RankingStore;
use std::cmp::Ordering;

#[derive(Debug, Clone)]
struct Scored {
    index: usize,
    exact_alias: bool,
    exact_title: bool,
    exact_term: bool,
    exact_subtitle: bool,
    alias_prefix: bool,
    term_prefix: bool,
    term_near: bool,
    best: i32,
    frecency: f64,
    title_score: i32,
    title_prefix: bool,
    priority: u8,
    has_alias: bool,
}

fn accepted(outcome: Option<Outcome>, sensitivity: Sensitivity, len: usize) -> Option<Outcome> {
    outcome.filter(|o| sensitivity.accepts(*o, len))
}

fn by_bool(a: bool, b: bool) -> Ordering {
    b.cmp(&a)
}

fn by_f64(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}

fn compare(a: &Scored, b: &Scored, entries: &[Entry]) -> Ordering {
    let term_strength = |s: &Scored| (s.exact_term, s.term_prefix, s.term_near);
    by_bool(a.exact_alias, b.exact_alias)
        .then_with(|| match (a.exact_title, b.exact_title) {
            (true, true) => term_strength(b).cmp(&term_strength(a)).then_with(|| by_f64(a.frecency, b.frecency)),
            (x, y) => by_bool(x, y),
        })
        .then_with(|| match (a.exact_term, b.exact_term) {
            (true, true) => by_f64(a.frecency, b.frecency),
            (x, y) => by_bool(x, y),
        })
        .then_with(|| match (a.exact_subtitle, b.exact_subtitle) {
            (true, true) => by_f64(a.frecency, b.frecency).then_with(|| b.title_score.cmp(&a.title_score)),
            (x, y) => by_bool(x, y),
        })
        .then_with(|| by_bool(a.alias_prefix, b.alias_prefix))
        .then_with(|| by_bool(a.term_prefix, b.term_prefix))
        .then_with(|| by_bool(a.term_near, b.term_near))
        .then_with(|| b.best.cmp(&a.best))
        .then_with(|| by_f64(a.frecency, b.frecency))
        .then_with(|| b.title_score.cmp(&a.title_score))
        .then_with(|| by_bool(a.title_prefix, b.title_prefix))
        .then_with(|| b.priority.cmp(&a.priority))
        .then_with(|| by_bool(a.has_alias, b.has_alias))
        .then_with(|| natural_cmp(&entries[a.index].title, &entries[b.index].title))
}

/// Case-insensitive, with digit runs compared by value ("Item 2" < "Item 10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n1 = String::new();
                while let Some(c) = x.peek().copied().filter(|c| c.is_ascii_digit()) {
                    n1.push(c);
                    x.next();
                }
                let mut n2 = String::new();
                while let Some(d) = y.peek().copied().filter(|d| d.is_ascii_digit()) {
                    n2.push(d);
                    y.next();
                }
                let (v1, v2) = (n1.parse::<u128>().unwrap_or(0), n2.parse::<u128>().unwrap_or(0));
                if v1 != v2 {
                    return v1.cmp(&v2);
                }
            }
            (Some(c), Some(d)) => {
                let (c1, d1) = (c.to_lowercase().next().unwrap_or(c), d.to_lowercase().next().unwrap_or(d));
                if c1 != d1 {
                    return c1.cmp(&d1);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Ranked indices of the entries that match `query`, hidden ones excluded.
pub fn search(
    entries: &[Entry],
    query: &str,
    ranking: &RankingStore,
    hidden: &[String],
    sensitivity: Sensitivity,
) -> Vec<usize> {
    let q = SearchText::new(query.trim());
    if q.is_empty() {
        return Vec::new();
    }
    let now = crate::search::ranking::now();
    let qs = q.as_string();
    let mut scored = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if hidden.iter().any(|h| *h == entry.id) {
            continue;
        }
        let s = &entry.search;
        let title = accepted(matcher::matches(&q, &s.title), sensitivity, q.len());
        let alts: Vec<Outcome> =
            s.alts.iter().filter_map(|a| accepted(matcher::matches(&q, a), sensitivity, q.len())).collect();
        let subtitle = s.subtitle.as_ref().and_then(|t| accepted(matcher::matches(&q, t), sensitivity, q.len()));
        let exact_alias = s.aliases.iter().any(|a| *a == q);
        let alias_prefix = !exact_alias && s.aliases.iter().any(|a| a.starts_with(&q));
        let usage = ranking.usage(&entry.id, now);
        let exact_term = usage.terms.iter().any(|t| *t == qs);
        let term_prefix = usage.terms.iter().any(|t| t.starts_with(&qs) && *t != qs);
        let term_near = usage.terms.iter().any(|t| {
            let tl = t.chars().count();
            tl >= 3 && qs.starts_with(t.as_str()) && q.len().saturating_sub(tl) <= 3 && *t != qs
        });
        if title.is_none() && alts.is_empty() && subtitle.is_none() && !exact_alias && !alias_prefix && !exact_term && !term_prefix
        {
            continue;
        }
        let best = title.iter().chain(alts.iter()).chain(subtitle.iter()).map(|o| o.value()).max().unwrap_or(0);
        let exact_title = q.len() > 3
            && (matches!(title, Some(Outcome::Exact)) || alts.iter().any(|o| matches!(o, Outcome::Exact)));
        scored.push(Scored {
            index,
            exact_alias,
            exact_title,
            exact_term,
            exact_subtitle: matches!(subtitle, Some(Outcome::Exact)),
            alias_prefix,
            term_prefix,
            term_near,
            best,
            frecency: usage.frecency,
            title_score: title.map(|o| o.value()).unwrap_or(0),
            title_prefix: s.title.starts_with(&q) || s.alts.iter().any(|a| a.starts_with(&q)),
            priority: entry.kind.priority(),
            has_alias: !s.aliases.is_empty(),
        });
    }
    scored.sort_by(|a, b| compare(a, b, entries));
    scored.into_iter().map(|s| s.index).collect()
}

/// The empty list's "Suggestions": the most-used entries right now.
pub fn suggestions(entries: &[Entry], ranking: &RankingStore, hidden: &[String], limit: usize) -> Vec<usize> {
    let now = crate::search::ranking::now();
    let mut used: Vec<(f64, usize)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| !hidden.iter().any(|h| *h == e.id))
        .map(|(i, e)| (ranking.usage(&e.id, now).frecency, i))
        .filter(|(f, _)| *f > 1.5)
        .collect();
    used.sort_by(|a, b| by_f64(a.0, b.0));
    used.truncate(limit);
    used.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::catalog::{EntryKind, EntrySearch, IconSpec, Target};

    fn entry(title: &str, kind: EntryKind) -> Entry {
        Entry {
            id: format!("test:{title}"),
            title: title.into(),
            subtitle: String::new(),
            kind,
            icon: IconSpec::None,
            target: Target::Uri(String::new()),
            search: EntrySearch { title: SearchText::new(title), alts: vec![], subtitle: None, aliases: vec![] },
        }
    }

    #[test]
    fn apps_win_ties_and_prefix_beats_skip() {
        let entries = vec![
            entry("Calculator History", EntryKind::Command),
            entry("Calculator", EntryKind::App),
            entry("AirPort Utility", EntryKind::App),
            entry("App Store", EntryKind::App),
        ];
        let store = RankingStore::default();
        let r = search(&entries, "calc", &store, &[], Sensitivity::Medium);
        assert_eq!(entries[r[0]].title, "Calculator");
        let r = search(&entries, "ap", &store, &[], Sensitivity::Medium);
        assert_eq!(entries[r[0]].title, "App Store");
    }

    #[test]
    fn learned_term_wins() {
        let entries = vec![entry("Visual Studio Code", EntryKind::App), entry("Visual Studio", EntryKind::App)];
        let mut store = RankingStore::default();
        store.visit("test:Visual Studio Code", Some("vs"));
        let r = search(&entries, "vs", &store, &[], Sensitivity::Medium);
        assert_eq!(entries[r[0]].title, "Visual Studio Code");
    }

    #[test]
    fn natural_order() {
        assert_eq!(natural_cmp("Item 2", "item 10"), Ordering::Less);
    }
}
