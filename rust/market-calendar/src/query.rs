//! JSON-lines-free query protocol used by the CLI and the cross-check tests.
//!
//! Each entry is an object with an `op`.  The response is always an object with
//! `ok`; failures carry the contract error name.  This is the exact surface the
//! independent Python reference runs are compared against.

use chrono::Utc;
use serde_json::{Map, Value};

use crate::contract::{
    bar_confirmed, calendar_days, confirmation_at, judgment_metadata, market_session, CandleTime,
};
use crate::error::CalendarError;
use crate::model::{iso_date, parse_aware, parse_date, Market};
use crate::screener::{expected_date, sector_sessions};

pub fn execute_queries(queries: &[Value]) -> Vec<Value> {
    queries.iter().map(execute_query).collect()
}

pub fn execute_query(query: &Value) -> Value {
    let Some(op) = query.get("op").and_then(Value::as_str) else {
        return error(CalendarError::InvalidQuery);
    };
    match op {
        "calendar_days" => calendar_days_query(query),
        "market_session" => market_session_query(query),
        "expected_date" => expected_date_query(query),
        "confirmation_at" => confirmation_at_query(query),
        "bar_confirmed" => bar_confirmed_query(query),
        "judgment_metadata" => judgment_query(query),
        "sector_sessions" => sector_sessions_query(query),
        _ => error(CalendarError::InvalidQuery),
    }
}

fn calendar_days_query(query: &Value) -> Value {
    let result = (|| {
        let market = market_arg(query)?;
        let date = date_arg(query, "date")?;
        calendar_days(market, date)
    })();
    match result {
        Ok(days) => ok("days", days.to_json()),
        Err(err) => error(err),
    }
}

fn market_session_query(query: &Value) -> Value {
    let result = (|| {
        let code = string_arg(query, "code")?;
        let now = timestamp_arg(query, "now")?;
        let source = query.get("source").and_then(Value::as_str);
        Ok::<Value, CalendarError>(market_session(code, now, source).to_json())
    })();
    match result {
        Ok(session) => ok("session", session),
        Err(err) => error(err),
    }
}

fn expected_date_query(query: &Value) -> Value {
    let result = (|| {
        let code = string_arg(query, "code")?;
        let now = timestamp_arg(query, "now")?;
        expected_date(code, now)
    })();
    match result {
        Ok(date) => ok("date", Value::String(iso_date(date))),
        Err(err) => error(err),
    }
}

fn confirmation_at_query(query: &Value) -> Value {
    let result = (|| {
        let code = string_arg(query, "code")?;
        let tz = string_arg(query, "tz")?;
        let tf = string_arg(query, "tf")?;
        let candle_value = query
            .get("candle_time")
            .ok_or(CalendarError::InvalidQuery)?;
        let candle_time = CandleTime::from_json(candle_value)?;
        let source = query.get("source").and_then(Value::as_str);
        confirmation_at(code, tz, &candle_time, tf, source)
    })();
    match result {
        Ok(at) => ok("at", Value::String(crate::model::iso_ts(at))),
        Err(err) => error(err),
    }
}

fn bar_confirmed_query(query: &Value) -> Value {
    let result = (|| {
        let code = string_arg(query, "code")?;
        let tz = string_arg(query, "tz")?;
        let tf = string_arg(query, "tf")?;
        let candle_value = query
            .get("candle_time")
            .ok_or(CalendarError::InvalidQuery)?;
        let candle_time = CandleTime::from_json(candle_value)?;
        let source = query.get("source").and_then(Value::as_str);
        let now = timestamp_arg(query, "now")?;
        Ok::<bool, CalendarError>(bar_confirmed(code, tz, &candle_time, tf, now, source))
    })();
    match result {
        Ok(value) => ok("value", Value::Bool(value)),
        Err(err) => error(err),
    }
}

fn judgment_query(query: &Value) -> Value {
    let result = (|| {
        let out = query.get("out").ok_or(CalendarError::InvalidQuery)?;
        let code = string_arg(query, "code")?;
        let tz = string_arg(query, "tz")?;
        let tf = string_arg(query, "tf")?;
        let now = timestamp_arg(query, "now")?;
        let session = query.get("session");
        Ok::<Value, CalendarError>(judgment_metadata(out, code, tz, tf, now, session))
    })();
    match result {
        Ok(out) => ok("out", out),
        Err(err) => error(err),
    }
}

fn sector_sessions_query(query: &Value) -> Value {
    let result = (|| {
        let as_of = date_arg(query, "as_of")?;
        sector_sessions(as_of)
    })();
    match result {
        Ok(days) => {
            let values = days
                .into_iter()
                .map(|date| Value::String(iso_date(date)))
                .collect();
            ok("days", Value::Array(values))
        }
        Err(err) => error(err),
    }
}

fn market_arg(query: &Value) -> Result<Market, CalendarError> {
    match string_arg(query, "market")? {
        "US" => Ok(Market::Us),
        "KR" => Ok(Market::Kr),
        _ => Err(CalendarError::UnsupportedMarket),
    }
}

fn string_arg<'a>(query: &'a Value, key: &str) -> Result<&'a str, CalendarError> {
    query
        .get(key)
        .and_then(Value::as_str)
        .ok_or(CalendarError::InvalidQuery)
}

fn date_arg(query: &Value, key: &str) -> Result<chrono::NaiveDate, CalendarError> {
    parse_date(string_arg(query, key)?)
}

fn timestamp_arg(query: &Value, key: &str) -> Result<chrono::DateTime<Utc>, CalendarError> {
    let value = query.get(key).ok_or(CalendarError::InvalidQuery)?;
    parse_aware(value)
}

fn ok(key: &str, value: Value) -> Value {
    let mut object = Map::new();
    object.insert("ok".into(), Value::Bool(true));
    object.insert(key.into(), value);
    Value::Object(object)
}

fn error(error: CalendarError) -> Value {
    let mut object = Map::new();
    object.insert("ok".into(), Value::Bool(false));
    object.insert("error".into(), Value::String(error.as_str().into()));
    Value::Object(object)
}
