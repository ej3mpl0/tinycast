//! Learned ranking, ported from upstream `LauncherRankingStore`: a decaying frecency score per
//! entry plus the last few queries it was opened by.
//!
//! Instead of a score and a timestamp, each visit stores an *anchor*: the moment the decayed score
//! falls back to 1. `frecency = max(1, e^(decay·(anchor − now)))`, and a visit moves the anchor so
//! the score becomes `score + 100`. Half-life is 10 days.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const HALF_LIFE: f64 = 10.0 * 86_400.0;
const VISIT_WEIGHT: f64 = 100.0;
const TERM_WINDOW: f64 = 408.0 * 3_600.0;
const TERM_LIMIT: usize = 3;
const QUERY_LIMIT: usize = 64;

fn decay() -> f64 {
    std::f64::consts::LN_2 / HALF_LIFE
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Visit {
    pub anchor: f64,
    pub opened: f64,
    #[serde(default)]
    pub terms: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub frecency: f64,
    pub terms: Vec<String>,
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RankingStore {
    visits: HashMap<String, Visit>,
}

impl RankingStore {
    pub fn frecency_at(anchor: f64, at: f64) -> f64 {
        let exponent = decay() * (anchor - at);
        exponent.min(709.78).exp().max(1.0)
    }

    pub fn visit(&mut self, key: &str, query: Option<&str>) {
        if key.is_empty() {
            return;
        }
        let at = now();
        let previous = self.visits.get(key);
        let score = previous.map(|v| Self::frecency_at(v.anchor, at)).unwrap_or(1.0);
        let mut terms = previous.map(|v| v.terms.clone()).unwrap_or_default();
        if let Some(term) = query.map(|q| super::matcher::fold(q.trim())) {
            if !term.is_empty() && term.chars().count() <= QUERY_LIMIT {
                terms.retain(|t| *t != term);
                terms.push(term);
                if terms.len() > TERM_LIMIT {
                    terms.drain(..terms.len() - TERM_LIMIT);
                }
            }
        }
        let anchor = at + (score + VISIT_WEIGHT).ln() / decay();
        self.visits.insert(key.to_string(), Visit { anchor, opened: at, terms });
    }

    pub fn usage(&self, key: &str, at: f64) -> Usage {
        match self.visits.get(key) {
            None => Usage { frecency: 1.0, terms: Vec::new() },
            Some(v) => {
                let frecency = Self::frecency_at(v.anchor, at);
                let recent = frecency > 1.0 && at - v.opened < TERM_WINDOW;
                Usage { frecency, terms: if recent { v.terms.clone() } else { Vec::new() } }
            }
        }
    }

    pub fn has(&self, key: &str) -> bool {
        self.visits.contains_key(key)
    }

    pub fn reset(&mut self, key: &str) -> bool {
        self.visits.remove(key).is_some()
    }

    /// Drops visits whose score has decayed back to nothing.
    pub fn prune(&mut self) {
        let at = now();
        self.visits.retain(|_, v| v.anchor > at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_raise_frecency_and_learn_terms() {
        let mut store = RankingStore::default();
        store.visit("app:code", Some("vs"));
        store.visit("app:code", Some("Code"));
        let usage = store.usage("app:code", now());
        assert!(usage.frecency > 150.0);
        assert_eq!(usage.terms, vec!["vs".to_string(), "code".to_string()]);
        assert_eq!(store.usage("app:other", now()).frecency, 1.0);
    }

    #[test]
    fn decays_by_half_life() {
        let f0 = RankingStore::frecency_at(1_000_000.0, 0.0);
        let f1 = RankingStore::frecency_at(1_000_000.0, HALF_LIFE);
        assert!((f0 / f1 - 2.0).abs() < 1e-6);
    }
}
