use crate::*;
use chart_market_calendar::{calendar_days, market_of, Market};
use chrono::TimeDelta;
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub fn trim_first_session(chart: &ParsedChart, symbol: &str) -> Result<(ParsedChart, Vec<Value>)> {
    let mut result = chart.clone();
    if market_of(symbol) == Market::Continuous || chart.bars.is_empty() {
        return Ok((result, vec![]));
    }
    let zone: Tz = timezone(symbol)
        .parse()
        .map_err(|_| Error::new("timezone", "시간대 오류"))?;
    let first = DateTime::from_timestamp(chart.bars[0].timestamp, 0)
        .ok_or_else(|| Error::new("timestamp", "시각 오류"))?;
    let day = first.with_timezone(&zone).date_naive();
    let days =
        calendar_days(market_of(symbol), day).map_err(|e| Error::new("calendar", e.to_string()))?;
    let intervals = days.get(day).unwrap_or_default();
    if intervals.is_empty() || intervals.iter().map(|v| v.start).min() == Some(first) {
        return Ok((result, vec![]));
    }
    result.bars.retain(|b| {
        DateTime::from_timestamp(b.timestamp, 0)
            .is_some_and(|at| at.with_timezone(&zone).date_naive() != day)
    });
    let excluded = chart.bars.len() - result.bars.len();
    if result.bars.is_empty() {
        return Err(Error::new(
            "partial-session",
            "완전한 거래일의 4시간봉 자료 부족",
        ));
    }
    Ok((
        result,
        vec![
            json!({"code":"partial-first-yahoo-session","sessionDate":day.to_string(),"excludedSourceBars":excluded}),
        ],
    ))
}
pub fn annotate(candles: &mut Value, symbol: &str, minutes: i64) -> Result<()> {
    if market_of(symbol) == Market::Continuous {
        return Ok(());
    }
    let Some(rows) = candles.as_array_mut() else {
        return Err(Error::new("candles", "봉 배열 오류"));
    };
    if rows.is_empty() {
        return Ok(());
    }
    let wording = match minutes {
        5 => "5분봉",
        15 => "15분봉",
        30 => "30분봉",
        60 => "1시간봉",
        120 => "2시간봉",
        240 => "4시간봉",
        _ => return Err(Error::new("minutes", "unsupported-intraday-minutes")),
    };
    let zone: Tz = timezone(symbol)
        .parse()
        .map_err(|_| Error::new("timezone", "시간대 오류"))?;
    let day_of = |v: &Value| -> Result<chrono::NaiveDate> {
        v["time"]
            .as_i64()
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .map(|at| at.with_timezone(&zone).date_naive())
            .ok_or_else(|| Error::new("timestamp", "시각 오류"))
    };
    let mut day = day_of(&rows[0])?;
    let final_day = day_of(&rows[rows.len() - 1])?;
    let mut expected = BTreeSet::new();
    while day <= final_day {
        let days = calendar_days(market_of(symbol), day)
            .map_err(|e| Error::new("calendar", e.to_string()))?;
        for offset in 0..2 {
            let current = day + TimeDelta::days(offset);
            if current > final_day {
                break;
            }
            let intervals = days.get(current).unwrap_or_default();
            if let (Some(mut start), Some(end)) = (
                intervals.iter().map(|v| v.start).min(),
                intervals.iter().map(|v| v.end).max(),
            ) {
                while start < end {
                    if intervals.iter().any(|v| v.start <= start && start < v.end) {
                        expected.insert(start.timestamp());
                    }
                    start += TimeDelta::minutes(minutes);
                }
            }
        }
        day += TimeDelta::days(2);
    }
    let ordered: Vec<_> = expected.into_iter().collect();
    let mut previous: Option<i64> = None;
    for row in rows {
        let stamp = row["time"]
            .as_i64()
            .ok_or_else(|| Error::new("timestamp", "시각 오류"))?;
        let position = ordered
            .iter()
            .position(|t| *t == stamp)
            .or_else(|| {
                ordered
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, t)| t.abs_diff(stamp))
                    .filter(|(_, t)| t.abs_diff(stamp) <= 120)
                    .map(|(i, _)| i)
            })
            .ok_or_else(|| {
                Error::new(
                    "quality",
                    format!("{wording} 시작 시각이 거래 세션과 다릅니다"),
                )
            })? as i64;
        row["missingBarsBefore"] = json!(previous.map_or(0, |p| position - p - 1));
        previous = Some(position);
    }
    Ok(())
}
/// 원본 frame의 모든 필드와 수집 메타를 만든다. 화면·앱 연결은 하지 않는다.
pub fn build_frame(
    chart: &ParsedChart,
    symbol: &str,
    tf: Timeframe,
    fetched_at: &str,
    now: DateTime<Utc>,
    minimum: usize,
) -> Result<Value> {
    if chart.bars.len() < minimum {
        let label = match tf {
            Timeframe::M5 => "5분봉 ",
            Timeframe::M15 => "15분봉 ",
            Timeframe::M30 => "30분봉 ",
            Timeframe::H1 => "1시간봉 ",
            Timeframe::H2 => "2시간봉 ",
            Timeframe::H4 => "4시간봉 ",
            _ => "",
        };
        return Err(Error::new(
            "quality",
            format!("{label}데이터 부족: {symbol} ({}행)", chart.bars.len()),
        ));
    }
    let (rows, mut warnings, monthly) = if let Some(minutes) = tf.minutes() {
        let (source, partial) = trim_first_session(chart, symbol)?;
        let aggregate = to_intraday(&source_bars(&source), timezone(symbol), minutes)?;
        let (mut bars, warnings) = latest_valid_segment(&aggregate, minimum)?;
        if bars.len() > tf.tail() {
            bars = bars[bars.len() - tf.tail()..].to_vec();
        }
        let mut all = partial;
        all.extend(warnings);
        (bars, all, None)
    } else {
        let (daily, warnings) = latest_valid_segment(&daily_bars(chart)?, minimum)?;
        match tf {
            Timeframe::W => (to_weekly(&daily)?, warnings, None),
            Timeframe::M => {
                let (bars, meta) = to_monthly(&daily)?;
                (bars, warnings, Some(meta))
            }
            _ => (daily, warnings, None),
        }
    };
    let mut out = indicator_frame(&rows);
    out["symbol"] = json!(symbol);
    out["tf"] = json!(tf.as_str());
    out["source"] = json!("yfinance");
    out["fetchedAt"] = json!(fetched_at);
    out["dataWarnings"] = json!(std::mem::take(&mut warnings));
    out["sourceDate"] = daily_bars(chart)?
        .last()
        .map(|b| b.t.clone())
        .unwrap_or(Value::Null);
    out["marketAsOf"] = rows.last().map(|b| b.t.clone()).unwrap_or(Value::Null);
    out["delayStatus"] = json!("unknown");
    out["barAsOf"] = Value::Null;
    if let Some(meta) = monthly {
        for (key, value) in meta.as_object().into_iter().flatten() {
            out[key] = value.clone();
        }
    }
    if let Some(minutes) = tf.minutes() {
        annotate(&mut out["candles"], symbol, minutes)?;
        out["sourceInterval"] = json!(tf.spec().0);
        out["aggregation"] = json!(format!("exchange-date-first-minute-{minutes}min"));
    }
    out = judgment_metadata(&out, symbol, tf, now)?;
    if tf == Timeframe::D && market_of(symbol) != Market::Continuous {
        let factors = if chart.factor_known {
            json!(chart.bars.iter().map(|b| b.adj_factor).collect::<Vec<_>>())
        } else {
            Value::Null
        };
        let zone: Tz = timezone(symbol)
            .parse()
            .map_err(|_| Error::new("timezone", "시간대 오류"))?;
        let mut actions = vec![];
        for b in &chart.bars {
            if let Some(at) = DateTime::from_timestamp(b.timestamp, 0) {
                let day = at.with_timezone(&zone).date_naive().to_string();
                if b.dividends != 0.0 && !b.dividends.is_nan() {
                    actions.push(json!([day, "dividend"]));
                }
                if b.split != 0.0 && !b.split.is_nan() {
                    actions.push(json!([day, "split"]));
                }
            }
        }
        out["dailyBasisMeta"] = chart_frame_meta::daily_basis_meta(
            symbol,
            timezone(symbol),
            out.get("candles"),
            Some(&factors),
            Some(&json!(actions)),
            out.get("marketSession"),
            Some("yfinance"),
        );
    }
    Ok(out)
}

/// VIX 원본 종가와 조회 시각으로 만드는 순수 시장 맥락. 이 함수 자체는 요청하지 않는다.
pub fn market_context(
    symbol: &str,
    closes: &[f64],
    as_of: &str,
    fetched_at: &str,
    provider_failed: bool,
) -> Value {
    let market = match market_of(symbol) {
        Market::Continuous => "CRYPTO",
        Market::Kr => "KR",
        Market::Us => "US",
    };
    let mut base = json!({"source":"yfinance","symbol":"^VIX","market":market});
    let reason = if market != "US" {
        Some("not-applicable")
    } else if provider_failed {
        Some("provider-error")
    } else {
        None
    };
    let clean: Vec<f64> = closes.iter().copied().filter(|n| !n.is_nan()).collect();
    let reason = reason.or_else(|| (clean.len() < 2).then_some("no-data"));
    if let Some(reason) = reason {
        base["available"] = json!(false);
        base["applicable"] = json!(market == "US");
        base["reason"] = json!(reason);
        return base;
    }
    let value = clean[clean.len() - 1];
    let previous = clean[clean.len() - 2];
    let change = if previous != 0.0 {
        Some((value - previous) / previous * 100.0)
    } else {
        None
    };
    let mut level = if value >= 30.0 {
        "high"
    } else if value >= 20.0 {
        "elevated"
    } else {
        "normal"
    };
    if change.is_some_and(|n| n >= 20.0) {
        level = "high";
    }
    let age = chrono::NaiveDate::parse_from_str(as_of, "%Y-%m-%d")
        .ok()
        .zip(DateTime::parse_from_rfc3339(fetched_at).ok())
        .map(|(day, fetched)| fetched.date_naive().signed_duration_since(day).num_days());
    base["available"] = json!(true);
    base["applicable"] = json!(true);
    base["value"] = json!(super::round(value, 2));
    base["previousClose"] = json!(super::round(previous, 2));
    base["changePercent"] = json!(change.map(|n| super::round(n, 2)));
    base["level"] = json!(level);
    base["asOf"] = json!(as_of);
    base["fetchedAt"] = json!(fetched_at);
    base["stale"] = json!(age.is_some_and(|n| n > 5));
    base
}
pub fn intraday_status(symbol: &str, tf: Timeframe) -> Result<Value> {
    if tf.minutes().is_none() {
        return Err(Error::new("timeframe", "unsupported-intraday-timeframe"));
    }
    let symbol = normalize_symbol(symbol)?;
    Ok(
        json!({"symbol":symbol,"timeframe":tf.as_str(),"status":"unknown","pages":0,"rows":0,"bars":0,"targetBars":260,"updatedAt":null,"cacheAvailable":false}),
    )
}
