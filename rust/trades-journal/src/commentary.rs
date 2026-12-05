use crate::{field, float, text, truth, Result};
use serde_json::Value;

pub const DISCLAIMER: &str = "본 해설은 매수·매도 추천이 아닙니다 (개인 연구용 기록 해설).";
pub const BANNED: &[&str] = &[
    "매수하세요",
    "매도하세요",
    "사세요",
    "파세요",
    "반드시 오릅니다",
    "반드시 내립니다",
    "확실한 수익",
    "무조건",
];

fn grouped(n: f64, digits: usize) -> String {
    if !n.is_finite() {
        return if n.is_nan() {
            "nan"
        } else if n.is_sign_positive() {
            "inf"
        } else {
            "-inf"
        }
        .into();
    }
    let raw = format!("{n:.digits$}");
    let (whole, fraction) = raw.split_once('.').unwrap_or((&raw, ""));
    let (sign, whole) = if let Some(w) = whole.strip_prefix('-') {
        ("-", w)
    } else {
        ("", whole)
    };
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if digits > 0 {
        out.push('.');
        out.push_str(fraction);
    }
    out
}
/// 원본 삽입 순서와 숫자형 여부를 유지한다. 문자열 숫자는 숫자로 재해석하지 않는다.
pub fn fmt_ind(ind: &Value) -> Result<String> {
    let map = ind.as_object().ok_or("TypeError: 지표 객체가 필요합니다")?;
    let mut parts = Vec::new();
    for (k, v) in map {
        let label = match k.as_str() {
            "don_hi20" => "돈치안상단20",
            "don_lo10" => "돈치안하단10",
            "sma20" => "SMA20",
            "sma60" => "SMA60",
            "atr14" => "ATR14",
            "rsi14" => "RSI14",
            "vol_ratio" => "거래량비율",
            _ => k,
        };
        let numeric = v.is_number() || v.is_boolean() || v.get("__float__").is_some();
        let formatted = if numeric {
            let n = float(v)?;
            grouped(n, if n.abs() >= 1000.0 { 0 } else { 2 })
        } else {
            text(v)
        };
        parts.push(format!("{label} {formatted}"));
    }
    Ok(parts.join("·"))
}
/// 근거 이벤트만 이용하는 결정적 한국어 해설. 외부 모델을 호출하지 않는다.
pub fn template(ev: &Value) -> Result<String> {
    let side = field(ev, "side")?;
    let m = field(ev, "market_ref")?;
    let s = field(ev, "sector_ref")?;
    let pos = if field(ev, "position_before")? == 0 && side == "entry" {
        "신규 진입"
    } else if ev.get("repeated_signal").is_some_and(truth) && side == "entry" {
        "보유 중 중복매수(거래 제외)"
    } else if ev.get("repeated_signal").is_some_and(truth) {
        "미보유 청산(거래 제외)"
    } else if side == "exit" {
        "전량 청산"
    } else {
        "상태 유지"
    };
    Ok(format!("{} {} 전략{} {} 신호. 근거: {} (지표 {}, 체결 참고가 {}). 당시 시장 {} 추세 {}·베타 {}, 섹터 {} 추세 {}·베타 {}, 종목-시장 상대 {}%p. 포지션: {}. {}",text(field(ev,"signal_bar_close")?).chars().take(10).collect::<String>(),text(field(ev,"symbol")?),text(field(ev,"strategy")?),if side=="entry"{"매수"}else{"청산"},text(field(ev,"reason_desc")?),fmt_ind(field(ev,"indicator_now")?)?,text(field(ev,"signal_price")?),text(field(m,"id")?),text(field(m,"trend")?),text(field(m,"beta_60")?),text(field(s,"id")?),text(field(s,"trend")?),text(field(s,"beta_60")?),text(field(field(ev,"rel_pp")?,"stock_mkt")?),pos,DISCLAIMER))
}
/// 생성 시각은 호출자가 이미 선택한 문자열을 주입한다.
pub fn record(event: &Value, generated_at: &str) -> Result<Value> {
    Ok(
        serde_json::json!({"event_id":field(event,"event_id")?,"backend":"template","model":"","commentary":template(event)?,"generated_at":generated_at}),
    )
}
