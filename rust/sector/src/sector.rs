use crate::bars::{above_ma, index, rounded, Series};
use crate::{config::Config, numeric};
use chart_entry_core::Bar;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub struct Observation {
    pub symbol: String,
    pub state: &'static str,
    pub rel_short: Option<f64>,
    pub value: Value,
}

fn insufficient(symbol: &str, reason: &str) -> Observation {
    Observation {
        symbol: symbol.to_owned(),
        state: "insufficient",
        rel_short: None,
        value: json!({"symbol":symbol,"state":"insufficient","reason":reason,
            "drawdown":null,"returnShort":null,"returnMid":null,"returnLong":null,
            "relShort":null,"relMid":null,"relLong":null,"aboveMa":null}),
    }
}

fn observe(
    symbol: &str,
    bars: &[Bar],
    benchmark: &[Bar],
    date: &str,
    c: &Config,
) -> Result<Observation, String> {
    let t = match index(bars, date) {
        Ok(t) => t,
        Err(reason) => return Ok(insufficient(symbol, reason)),
    };
    let bt = match index(benchmark, date) {
        Ok(t) => t,
        Err(_) => return Ok(insufficient(symbol, "benchmark-date-missing")),
    };
    let windows = [c.short_window, c.mid_window, c.long_window];
    let max_return = *windows.iter().max().expect("기간 세 개는 비어 있지 않다");
    if t < max_return || bt < max_return || t + 1 < c.drawdown_window || t + 1 < c.ma_window {
        return Ok(insufficient(symbol, "window-short"));
    }
    // 같은 거래일 구간끼리만 상대 변화를 비교하며 누락 날짜를 건너뛰지 않는다.
    if bars[t - max_return..=t]
        .iter()
        .zip(&benchmark[bt - max_return..=bt])
        .any(|(a, b)| a.time != b.time)
    {
        return Ok(insufficient(symbol, "benchmark-date-missing"));
    }
    let peak = bars[t + 1 - c.drawdown_window..=t]
        .iter()
        .map(|b| b.close)
        .fold(0.0_f64, f64::max);
    let close = bars[t].close;
    let reference_close = benchmark[bt].close;
    let dd = numeric::change(close, peak);
    let ret = windows.map(|w| numeric::change(close, bars[t - w].close));
    let reference_ret = windows.map(|w| numeric::change(reference_close, benchmark[bt - w].close));
    let rel = windows.map(|w| {
        numeric::excess(
            close,
            bars[t - w].close,
            reference_close,
            benchmark[bt - w].close,
        )
    });
    if ret
        .iter()
        .chain(&reference_ret)
        .chain(&rel)
        .any(|n| !n.is_finite())
    {
        return Err(format!(
            "{symbol}: 가격 변화 계산이 유한한 숫자 범위를 넘었습니다."
        ));
    }
    let above = above_ma(bars, t, c.ma_window).expect("이동평균 창을 확인했다");
    let short_rise = close > bars[t - c.short_window].close;
    let (state, reason) =
        if dd <= c.deep_drawdown && rel[2] <= c.behind && rel[0] >= c.improve && short_rise {
            ("recovering", "회복 관찰")
        } else if rel[2] >= c.lead && above {
            ("leading", "선도")
        } else if rel[2] >= c.lead && !above {
            ("weakening", "약화")
        } else if dd <= c.deep_drawdown && rel[2] <= c.behind {
            ("lagging", "부진 지속")
        } else {
            ("neutral", "중립")
        };
    Ok(Observation {
        symbol: symbol.to_owned(),
        state,
        rel_short: Some(rel[0]),
        value: json!({"symbol":symbol,"state":state,"reason":reason,"drawdown":rounded(dd),
            "returnShort":rounded(ret[0]),"returnMid":rounded(ret[1]),"returnLong":rounded(ret[2]),
            "relShort":rounded(rel[0]),"relMid":rounded(rel[1]),"relLong":rounded(rel[2]),"aboveMa":above}),
    })
}

pub fn calculate(
    series: &Series,
    benchmark: &str,
    date: &str,
    c: &Config,
) -> Result<Vec<Observation>, String> {
    calculate_matching(series, benchmark, date, c, |_| true)
}

pub(crate) fn calculate_selected(
    series: &Series,
    benchmark: &str,
    date: &str,
    c: &Config,
    selected: &BTreeSet<String>,
) -> Result<Vec<Observation>, String> {
    calculate_matching(series, benchmark, date, c, |symbol| {
        selected.contains(symbol)
    })
}

fn calculate_matching(
    series: &Series,
    benchmark: &str,
    date: &str,
    c: &Config,
    include: impl Fn(&str) -> bool,
) -> Result<Vec<Observation>, String> {
    let reference = series
        .get(benchmark)
        .ok_or("benchmark의 일봉이 bars에 필요합니다.")?;
    if reference.is_empty() {
        return Err(format!("{benchmark}: benchmark의 일봉이 비어 있습니다."));
    }
    series
        .iter()
        .filter(|(symbol, _)| symbol.as_str() != benchmark && include(symbol))
        .map(|(symbol, bars)| observe(symbol, bars, reference, date, c))
        .collect()
}
