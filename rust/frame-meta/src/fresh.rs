//! `_fresh` frame assembly.
//!
//! The merge order is the Python dict-literal order:
//! `{**out, marketAsOf, source: "yfinance", delayStatus: "unknown",
//! barAsOf: null, **cache}`.  The judgment itself is delegated to
//! `chart_market_calendar::judgment_metadata`; nothing about sessions,
//! confirmation or snapshot eligibility is reimplemented here.

use chart_market_calendar::judgment_metadata;
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

/// Port of `_fresh`.
///
/// `out` is the frame object, `last_t` becomes `marketAsOf` (null stays null)
/// and `cache` is merged last, exactly like `**cache`.  `now` replaces the
/// original's implicit `datetime.now(timezone.utc)`.
pub fn fresh(
    out: &Map<String, Value>,
    code: &str,
    tz: &str,
    last_t: &Value,
    tf: &str,
    cache: &Map<String, Value>,
    now: DateTime<Utc>,
) -> Value {
    let mut merged = out.clone();
    merged.insert("marketAsOf".to_owned(), last_t.clone());
    merged.insert("source".to_owned(), Value::String("yfinance".to_owned()));
    merged.insert(
        "delayStatus".to_owned(),
        Value::String("unknown".to_owned()),
    );
    merged.insert("barAsOf".to_owned(), Value::Null);
    for (key, value) in cache {
        merged.insert(key.clone(), value.clone());
    }
    judgment_metadata(&Value::Object(merged), code, tz, tf, now, None)
}
