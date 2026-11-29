//! Exchange rates for the calculator (upstream `CurrencyRateStore`).
//!
//! Same CC0 source upstream reshapes on its own Worker (fawazahmed0/exchange-api), read directly
//! from its public CDN. One daily snapshot, cached on disk; age is measured from the snapshot's
//! fetch time, so relaunching never refetches a fresh table. The calculator never fetches: it is
//! handed whatever snapshot is in hand.

use super::calculator::CurrencyRates;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_AGE_SECS: i64 = 24 * 3600;
const FEEDS: &[&str] = &[
    "https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@latest/v1/currencies/eur.json",
    "https://latest.currency-api.pages.dev/v1/currencies/eur.json",
];

#[derive(Serialize, Deserialize)]
struct Cached {
    base: String,
    rates: HashMap<String, f64>,
    fetched_unix: i64,
    #[serde(default)]
    date: String,
}

pub struct Snapshot {
    pub rates: CurrencyRates,
    pub date: String,
}

fn to_snapshot(c: Cached) -> Snapshot {
    Snapshot { rates: CurrencyRates { base: c.base, rates: c.rates, fetched_unix: c.fetched_unix }, date: c.date }
}

pub fn load_cached() -> Option<(Snapshot, bool)> {
    let bytes = std::fs::read(crate::paths::currency_cache_file()).ok()?;
    let cached: Cached = serde_json::from_slice(&bytes).ok()?;
    let fresh = super::clipboard_history::unix_now() - cached.fetched_unix < MAX_AGE_SECS;
    Some((to_snapshot(cached), fresh))
}

pub fn fetch() -> Result<Snapshot, String> {
    let mut last_error = String::new();
    for url in FEEDS {
        match crate::platform::http::get(url).and_then(|body| parse(&body)) {
            Ok(cached) => {
                if let Ok(bytes) = serde_json::to_vec(&cached) {
                    let _ = crate::paths::write_atomic(&crate::paths::currency_cache_file(), &bytes);
                }
                return Ok(to_snapshot(cached));
            }
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

fn parse(body: &[u8]) -> Result<Cached, String> {
    let value: serde_json::Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let date = value.get("date").and_then(|d| d.as_str()).unwrap_or_default().to_string();
    let table = value.get("eur").and_then(|t| t.as_object()).ok_or("unexpected feed shape")?;
    let rates: HashMap<String, f64> =
        table.iter().filter_map(|(k, v)| v.as_f64().filter(|r| *r > 0.0).map(|r| (k.to_ascii_lowercase(), r))).collect();
    if rates.len() < 30 {
        return Err("feed returned too few rates".into());
    }
    Ok(Cached { base: "eur".into(), rates, fetched_unix: super::clipboard_history::unix_now(), date })
}
