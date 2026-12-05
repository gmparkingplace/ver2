//! `results/dashboard/obs-model.js`의 `judgeObs` 이식.
//!
//! 판정 우선순위는 원본 그대로다: 저점 이탈 → 반등 시도 → 상승 흐름 →
//! 기준선 접근 주시 → 저점 부근 지지 → 관망(fallback). 각 분기의 근거 행,
//! 근거 순서, `matchedRule.conditionIds`, 문구를 바꾸지 않는다.

use crate::format::FormatContext;
use crate::js::{
    field, gt, gte, is_nullish, lt, lte, math_round, number_text, number_value, to_number, truthy,
};
use crate::model::{Evidence, EvidenceShape, MatchedRule, ObsModel, ObsTime};
use crate::{OBS, RULE_VERSION};
use serde_json::Value;

const UNIT_PRICE: &str = "price";
const UNIT_RSI: &str = "rsi";
const UNIT_RATIO: &str = "ratio";
const UNIT_ATR: &str = "atr";

/// `judgeObs(st, ctx)`의 `ctx`. 콜백 대신 Rust 표시 문맥을 쓴다.
#[derive(Clone, Debug)]
pub struct ObsContext {
    pub symbol: Value,
    pub timeframe: Value,
    pub source_version: Value,
    pub confirmed: bool,
    pub format: FormatContext,
}

impl Default for ObsContext {
    fn default() -> Self {
        Self {
            symbol: Value::Null,
            timeframe: Value::Null,
            source_version: Value::Null,
            confirmed: false,
            format: FormatContext::model(),
        }
    }
}

impl ObsContext {
    /// `judgeObs(st, {})`와 같은 기본 문맥.
    pub fn model() -> Self {
        Self::default()
    }

    /// `chart-first.html`의 `obsCtx(confirmed)`와 같은 화면 문맥.
    pub fn chart(
        symbol: impl Into<String>,
        timeframe: impl Into<String>,
        source_version: impl Into<String>,
        confirmed: bool,
    ) -> Self {
        Self {
            symbol: Value::String(symbol.into()),
            timeframe: Value::String(timeframe.into()),
            source_version: Value::String(source_version.into()),
            confirmed,
            format: FormatContext::chart(),
        }
    }
}

struct Base<'a> {
    symbol: &'a Value,
    timeframe: &'a Value,
    source_version: &'a Value,
    basis: ObsTime,
    confirmed: bool,
    format: &'a FormatContext,
}

impl Base<'_> {
    fn model(
        &self,
        status_id: &'static str,
        label: &str,
        reason: String,
        next: String,
        matched_rule: MatchedRule,
        evidence: Vec<Evidence>,
    ) -> ObsModel {
        ObsModel {
            symbol: self.symbol.clone(),
            timeframe: self.timeframe.clone(),
            source_version: self.source_version.clone(),
            rule_version: RULE_VERSION,
            bar_time: self.basis.clone(),
            observation_as_of: self.basis.clone(),
            confirmed: self.confirmed,
            status_id,
            label: label.to_owned(),
            reason,
            next,
            matched_rule,
            evidence,
        }
    }
}

fn resolved(value: &Value, default: &str) -> Value {
    if truthy(Some(value)) {
        value.clone()
    } else {
        Value::String(default.to_owned())
    }
}

fn known(value: Option<&Value>) -> Option<&Value> {
    value.filter(|item| !is_nullish(Some(item)))
}

fn rule(id: &'static str, operator: &'static str, condition_ids: &[&'static str]) -> MatchedRule {
    MatchedRule {
        id,
        operator,
        condition_ids: condition_ids.to_vec(),
    }
}

fn comp(
    base: &Base,
    id: &'static str,
    label: String,
    observed: &Value,
    reference: &Value,
    operator: &'static str,
    source: &'static str,
) -> Evidence {
    let is_known = !is_nullish(Some(observed)) && !is_nullish(Some(reference));
    let result = if is_known {
        let pass = match operator {
            "<" => lt(observed, reference),
            ">" => gt(observed, reference),
            "<=" => lte(observed, reference),
            ">=" => gte(observed, reference),
            _ => false,
        };
        if pass {
            "pass"
        } else {
            "fail"
        }
    } else {
        "unknown"
    };
    Evidence {
        id,
        role: "decisive",
        label,
        observed: observed.clone(),
        reference: reference.clone(),
        operator: Some(operator),
        result,
        unit: UNIT_PRICE,
        basis_time: base.basis.clone(),
        source_field: source,
        missing_reason: if is_known {
            None
        } else {
            Some("입력 부족")
        },
        shape: EvidenceShape::LiteralRoleFirst,
    }
}

fn comp_context(
    base: &Base,
    id: &'static str,
    label: String,
    observed: &Value,
    reference: &Value,
    operator: &'static str,
    source: &'static str,
) -> Evidence {
    let mut row = comp(base, id, label, observed, reference, operator, source);
    row.role = "context";
    row
}

fn within(
    base: &Base,
    id: &'static str,
    label: &'static str,
    observed: &Value,
    range: (f64, f64),
    source: &'static str,
    unit: &'static str,
) -> Evidence {
    let (low, high) = range;
    let is_known = !is_nullish(Some(observed));
    let result = if !is_known {
        "unknown"
    } else if gt(observed, &number_value(low)) && lt(observed, &number_value(high)) {
        "pass"
    } else {
        "fail"
    };
    Evidence {
        id,
        role: "decisive",
        label: label.to_owned(),
        observed: observed.clone(),
        reference: Value::String(format!("{}~{}", number_text(low), number_text(high))),
        operator: Some("within"),
        result,
        unit,
        basis_time: base.basis.clone(),
        source_field: source,
        missing_reason: if is_known {
            None
        } else {
            Some("입력 부족")
        },
        shape: EvidenceShape::LiteralRoleFirst,
    }
}

fn fact(
    base: &Base,
    id: &'static str,
    label: &str,
    observed: &Value,
    source: &'static str,
    unit: &'static str,
) -> Evidence {
    let is_known = !is_nullish(Some(observed));
    Evidence {
        id,
        role: "context",
        label: label.to_owned(),
        observed: observed.clone(),
        reference: Value::Null,
        operator: None,
        result: if is_known { "pass" } else { "unknown" },
        unit,
        basis_time: base.basis.clone(),
        source_field: source,
        missing_reason: if is_known {
            None
        } else {
            Some("입력 부족")
        },
        shape: EvidenceShape::LiteralRoleFirst,
    }
}

/// 거래량 보조 행. 값이 있으면 사실, 없으면 원본 else 리터럴(role 마지막).
fn volume_row(base: &Base, id: &'static str, label: &str, volume: Option<&Value>) -> Evidence {
    match known(volume) {
        Some(value) => fact(base, id, label, value, "vol_ratio", UNIT_RATIO),
        None => Evidence {
            id,
            role: "context",
            label: label.to_owned(),
            observed: Value::Null,
            reference: Value::Null,
            operator: None,
            result: "unknown",
            unit: UNIT_RATIO,
            basis_time: base.basis.clone(),
            source_field: "vol_ratio",
            missing_reason: Some("거래량 입력 부족"),
            shape: EvidenceShape::LiteralRoleLast,
        },
    }
}

fn missing_row(
    base: &Base,
    id: &'static str,
    label: String,
    operator: Option<&'static str>,
    source: &'static str,
    missing: &'static str,
) -> Evidence {
    Evidence {
        id,
        role: "context",
        label,
        observed: Value::Null,
        reference: Value::Null,
        operator,
        result: "unknown",
        unit: UNIT_PRICE,
        basis_time: base.basis.clone(),
        source_field: source,
        missing_reason: Some(missing),
        shape: EvidenceShape::LiteralRoleFirst,
    }
}

fn unknown_without_price(base: &Base) -> ObsModel {
    let evidence = vec![Evidence {
        id: "close",
        role: "decisive",
        label: "종가".to_owned(),
        observed: Value::Null,
        reference: Value::Null,
        operator: None,
        result: "unknown",
        unit: UNIT_PRICE,
        basis_time: base.basis.clone(),
        source_field: "close",
        missing_reason: Some("가격 자료 없음"),
        shape: EvidenceShape::DefaultsFirst,
    }];
    base.model(
        "unknown",
        "확인 불가",
        "가격 자료가 부족해 관찰 상태를 판정하지 못했어요.".to_owned(),
        "자료가 들어오면 장기 평균과 거래량을 확인해요.".to_owned(),
        rule("unknown", "FALLBACK", &[]),
        evidence,
    )
}

/// `judgeObs(st, ctx)`.
pub fn judge_obs(st: Option<&Value>, ctx: &ObsContext) -> ObsModel {
    let symbol = resolved(&ctx.symbol, "");
    let timeframe = resolved(&ctx.timeframe, "D");
    let source_version = resolved(&ctx.source_version, "");
    let format = ctx.format.bind(&symbol, &timeframe);
    let basis = ObsTime::from_state(st);
    let base = Base {
        symbol: &symbol,
        timeframe: &timeframe,
        source_version: &source_version,
        basis,
        confirmed: ctx.confirmed,
        format: &format,
    };
    let mut evidence: Vec<Evidence> = Vec::new();

    let close = match field(st, "close") {
        Some(value) if !is_nullish(Some(value)) => value,
        _ => return unknown_without_price(&base),
    };
    let sma60 = field(st, "sma60");
    let sma20 = field(st, "sma20");
    let don_hi = field(st, "don_hi");
    let don_lo = field(st, "don_lo");
    let rsi14 = field(st, "rsi14");
    let vol_ratio = field(st, "vol_ratio");
    let atr14 = field(st, "atr14");

    let has_any = !is_nullish(sma60)
        || !is_nullish(sma20)
        || !is_nullish(don_hi)
        || !is_nullish(don_lo)
        || !is_nullish(rsi14)
        || !is_nullish(vol_ratio)
        || !is_nullish(atr14);
    if !has_any {
        let mut rows = vec![Evidence {
            id: "close",
            role: "decisive",
            label: "종가".to_owned(),
            observed: close.clone(),
            reference: Value::Null,
            operator: None,
            result: "pass",
            unit: UNIT_PRICE,
            basis_time: base.basis.clone(),
            source_field: "close",
            missing_reason: None,
            shape: EvidenceShape::DefaultsFirst,
        }];
        for (id, label, value) in [
            ("sma60", "장기 평균", sma60),
            ("sma20", "단기 평균", sma20),
            ("don_hi", "최근 고점", don_hi),
            ("don_lo", "직전 저점", don_lo),
            ("rsi14", "RSI", rsi14),
            ("vol_ratio", "거래량 비율", vol_ratio),
            ("atr14", "ATR", atr14),
        ] {
            if is_nullish(value) {
                rows.push(Evidence {
                    id,
                    role: "context",
                    label: label.to_owned(),
                    observed: Value::Null,
                    reference: Value::Null,
                    operator: None,
                    result: "unknown",
                    unit: UNIT_PRICE,
                    basis_time: base.basis.clone(),
                    source_field: id,
                    missing_reason: Some("판단 입력 없음"),
                    shape: EvidenceShape::DefaultsFirst,
                });
            }
        }
        evidence = rows;
        return base.model(
            "unknown",
            "확인 불가",
            format!(
                "종가 {}는 보이지만 판단 입력이 부족해요.",
                base.format.price(Some(close))
            ),
            "평균·고점·거래량 입력이 들어오는지 확인해요.".to_owned(),
            rule("unknown", "FALLBACK", &[]),
            evidence,
        );
    }

    let atr = match known(atr14) {
        Some(value) if gt(value, &number_value(0.0)) => Some(value),
        _ => None,
    };

    // 1. 저점 이탈 확인 (종가 < 직전 저점)
    if let Some(floor) = known(don_lo) {
        if lt(close, floor) {
            evidence.push(comp(
                &base,
                "breaklow_low",
                "종가 < 직전 저점".to_owned(),
                close,
                floor,
                "<",
                "don_lo",
            ));
            let distance = (to_number(Some(floor)) - to_number(Some(close))) / to_number(atr);
            match atr {
                Some(_) => evidence.push(Evidence {
                    id: "breaklow_dist",
                    role: "context",
                    label: "이탈 거리".to_owned(),
                    observed: number_value(distance),
                    reference: Value::Null,
                    operator: None,
                    result: "pass",
                    unit: UNIT_ATR,
                    basis_time: base.basis.clone(),
                    source_field: "atr14",
                    missing_reason: None,
                    shape: EvidenceShape::LiteralRoleFirst,
                }),
                None => evidence.push(Evidence {
                    id: "breaklow_dist",
                    role: "context",
                    label: "이탈 거리".to_owned(),
                    observed: Value::Null,
                    reference: Value::Null,
                    operator: None,
                    result: "unknown",
                    unit: UNIT_ATR,
                    basis_time: base.basis.clone(),
                    source_field: "atr14",
                    missing_reason: Some("ATR 입력 부족"),
                    shape: EvidenceShape::LiteralRoleFirst,
                }),
            }
            evidence.push(volume_row(&base, "breaklow_vol", "거래량 비율", vol_ratio));
            let distance_text = atr.map(|_| format.atr(distance));
            let reason = format!(
                "{}{}가 앞선 10개 봉의 최저가 {} 아래예요{}{}",
                if base.confirmed {
                    "종가 "
                } else {
                    "현재 봉 가격 "
                },
                format.price(Some(close)),
                format.price(Some(floor)),
                distance_text
                    .map(|distance| format!(" · 이탈 {distance}"))
                    .unwrap_or_default(),
                "."
            );
            return base.model(
                "breaklow",
                "최근 10봉 최저가 아래",
                reason,
                format!(
                    "기준 가격 {} 위로 돌아오는지 확인해요. 이 표시만으로 바닥이나 반등을 판단하지 않아요.",
                    format.price(Some(floor))
                ),
                rule("breaklow", "AND", &["breaklow_low"]),
                evidence,
            );
        }
    }

    // 2. 반등 시도 (RSI 30~50 + 종가 > 단기 평균)
    if let (Some(rsi), Some(short)) = (known(rsi14), known(sma20)) {
        if gt(rsi, &number_value(OBS.rsi_lo))
            && lt(rsi, &number_value(OBS.rsi_hi))
            && gt(close, short)
        {
            evidence.push(within(
                &base,
                "rebound_rsi",
                "RSI 범위",
                rsi,
                (OBS.rsi_lo, OBS.rsi_hi),
                "rsi14",
                UNIT_RSI,
            ));
            evidence.push(comp(
                &base,
                "rebound_close_sma20",
                format!("종가 > {}", format.average_word(20)),
                close,
                short,
                ">",
                "sma20",
            ));
            match known(sma60) {
                Some(long) => evidence.push(comp_context(
                    &base,
                    "rebound_close_sma60",
                    "장기 평균 회복 여부".to_owned(),
                    close,
                    long,
                    ">",
                    "sma60",
                )),
                None => evidence.push(missing_row(
                    &base,
                    "rebound_close_sma60",
                    "장기 평균 회복 여부".to_owned(),
                    Some(">"),
                    "sma60",
                    "장기 평균 입력 부족",
                )),
            }
            let rsi_text = if is_nullish(Some(rsi)) {
                "-".to_owned()
            } else {
                number_text(math_round(to_number(Some(rsi)) * 10.0) / 10.0)
            };
            return base.model(
                "rebound",
                "반등 시도",
                format!(
                    "RSI {}가 침체권 위, 종가가 {} 위예요.",
                    rsi_text,
                    format.average_word(20)
                ),
                format!(
                    "{} 회복과 거래량 증가 여부를 확인해요.",
                    format.average_word(60)
                ),
                rule("rebound", "AND", &["rebound_rsi", "rebound_close_sma20"]),
                evidence,
            );
        }
    }

    // 3. 상승 흐름 (종가 > 장기 평균 + 단기 > 장기)
    if let (Some(long), Some(short)) = (known(sma60), known(sma20)) {
        if gt(close, long) && gt(short, long) {
            evidence.push(comp(
                &base,
                "uptrend_close_sma60",
                format!("종가 > {}", format.average_word(60)),
                close,
                long,
                ">",
                "sma60",
            ));
            evidence.push(comp(
                &base,
                "uptrend_sma20_sma60",
                format!("{} > {}", format.average_word(20), format.average_word(60)),
                short,
                long,
                ">",
                "sma60",
            ));
            evidence.push(volume_row(
                &base,
                "uptrend_vol",
                "거래량 비율(추가 맥락)",
                vol_ratio,
            ));
            let calm = known(vol_ratio).is_some_and(|volume| lt(volume, &number_value(OBS.vol_ok)));
            return base.model(
                "uptrend",
                "상승 흐름",
                format!(
                    "종가가 {} 위, {}도 {} 위예요.{}",
                    format.average_word(60),
                    format.average_word(20),
                    format.average_word(60),
                    if calm {
                        " 거래량은 평균보다 적어 눌림인지 봐요."
                    } else {
                        ""
                    }
                ),
                "평균 배열 유지와 거래량 되살아남 여부를 확인해요.".to_owned(),
                rule(
                    "uptrend",
                    "AND",
                    &["uptrend_close_sma60", "uptrend_sma20_sma60"],
                ),
                evidence,
            );
        }
    }

    // 4. 기준선 접근 주시 (고점까지 거리 ATR proxATR 이내, 위쪽)
    if let (Some(high), Some(atr_value)) = (known(don_hi), atr) {
        let distance =
            (to_number(Some(high)) - to_number(Some(close))) / to_number(Some(atr_value));
        if distance > 0.0 && distance <= OBS.prox_atr {
            evidence.push(comp(
                &base,
                "watch_close_hi",
                "종가 < 최근 고점".to_owned(),
                close,
                high,
                "<",
                "don_hi",
            ));
            evidence.push(Evidence {
                id: "watch_dist_hi",
                role: "decisive",
                label: "고점까지 거리".to_owned(),
                observed: number_value(distance),
                reference: number_value(OBS.prox_atr),
                operator: Some("<="),
                result: "pass",
                unit: UNIT_ATR,
                basis_time: base.basis.clone(),
                source_field: "don_hi",
                missing_reason: None,
                shape: EvidenceShape::LiteralRoleFirst,
            });
            evidence.push(volume_row(
                &base,
                "watch_vol",
                "거래량 비율(보조)",
                vol_ratio,
            ));
            return base.model(
                "watch",
                "기준선 접근 주시",
                format!("종가가 최근 고점 {} 근처예요.", format.price(Some(high))),
                "기준선 돌파와 거래량 동반 여부를 확인해요.".to_owned(),
                rule("watch", "AND", &["watch_close_hi", "watch_dist_hi"]),
                evidence,
            );
        }
    }

    // 5. 저점 부근·지지 확인 중 (저점 위 거리 ATR nearLowATR 이내)
    if let (Some(floor), Some(atr_value)) = (known(don_lo), atr) {
        let distance =
            (to_number(Some(close)) - to_number(Some(floor))) / to_number(Some(atr_value));
        if (0.0..=OBS.near_low_atr).contains(&distance) {
            evidence.push(comp(
                &base,
                "support_close_lo",
                "종가 >= 직전 저점".to_owned(),
                close,
                floor,
                ">=",
                "don_lo",
            ));
            evidence.push(Evidence {
                id: "support_dist_lo",
                role: "decisive",
                label: "저점 위 거리".to_owned(),
                observed: number_value(distance),
                reference: number_value(OBS.near_low_atr),
                operator: Some("<="),
                result: "pass",
                unit: UNIT_ATR,
                basis_time: base.basis.clone(),
                source_field: "don_lo",
                missing_reason: None,
                shape: EvidenceShape::LiteralRoleFirst,
            });
            evidence.push(volume_row(
                &base,
                "support_vol",
                "거래량 비율(보조)",
                vol_ratio,
            ));
            return base.model(
                "support",
                "저점 부근·지지 확인 중",
                format!(
                    "종가가 직전 저점 {} 부근에 머물러요.",
                    format.price(Some(floor))
                ),
                "저점 지지 유지와 이탈 여부를 확인해요.".to_owned(),
                rule("support", "AND", &["support_close_lo", "support_dist_lo"]),
                evidence,
            );
        }
    }

    // 6. 관망 (fallback) — 약세 증거가 없으면 중립 문구
    let under_text = match known(sma60) {
        Some(long) => format!(
            "{} · ",
            if lt(close, long) {
                "장기 평균 아래"
            } else {
                "장기 평균 위"
            }
        ),
        None => String::new(),
    };
    let volume_text = match known(vol_ratio) {
        Some(volume) => format!(
            "거래량 평균의 {}배",
            number_text(math_round(to_number(Some(volume)) * 100.0) / 100.0)
        ),
        None => "거래량 확인 불가".to_owned(),
    };
    let weak = known(sma60).is_some_and(|long| lt(close, long));
    let label = if weak {
        "관망 · 장기 평균 아래"
    } else {
        "관망 · 추가 조건 확인 중"
    };
    evidence.push(fact(
        &base,
        "flat_close",
        "종가",
        close,
        "close",
        UNIT_PRICE,
    ));
    match known(sma60) {
        Some(long) => evidence.push(comp_context(
            &base,
            "flat_sma60",
            format!("종가 > {}", format.average_word(60)),
            close,
            long,
            ">",
            "sma60",
        )),
        None => evidence.push(missing_row(
            &base,
            "flat_sma60",
            format!("종가 > {}", format.average_word(60)),
            Some(">"),
            "sma60",
            "장기 평균 입력 부족",
        )),
    }
    match known(sma20) {
        Some(short) => evidence.push(comp_context(
            &base,
            "flat_sma20",
            format!("종가 > {}", format.average_word(20)),
            close,
            short,
            ">",
            "sma20",
        )),
        None => evidence.push(missing_row(
            &base,
            "flat_sma20",
            format!("종가 > {}", format.average_word(20)),
            Some(">"),
            "sma20",
            "단기 평균 입력 부족",
        )),
    }
    match (known(sma20), known(sma60)) {
        (Some(short), Some(long)) => evidence.push(comp_context(
            &base,
            "flat_sma20_sma60",
            format!("{} > {}", format.average_word(20), format.average_word(60)),
            short,
            long,
            ">",
            "sma60",
        )),
        _ => evidence.push(missing_row(
            &base,
            "flat_sma20_sma60",
            format!("{} > {}", format.average_word(20), format.average_word(60)),
            Some(">"),
            "sma60",
            "평균 입력 부족",
        )),
    }
    evidence.push(volume_row(&base, "flat_vol", "거래량 비율", vol_ratio));

    let next = if weak {
        format!(
            "{} 위 복귀와 거래량 증가를 확인해요.",
            format.average_word(60)
        )
    } else if let (Some(short), Some(long)) = (known(sma20), known(sma60)) {
        if lte(short, long) {
            format!(
                "{}이 {} 위로 오르는지와 거래량을 확인해요.",
                format.average_word(20),
                format.average_word(60)
            )
        } else {
            "평균 배열과 거래량 변화를 확인해요.".to_owned()
        }
    } else {
        "평균 배열과 거래량 변화를 확인해요.".to_owned()
    };

    base.model(
        "flat",
        label,
        format!(
            "종가 {} · {}{}.",
            format.price(Some(close)),
            under_text,
            volume_text
        ),
        next,
        rule("flat", "FALLBACK", &[]),
        evidence,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(state: Value) -> ObsModel {
        judge_obs(Some(&state), &ObsContext::default())
    }

    fn ids(model: &ObsModel) -> Vec<&'static str> {
        model.evidence.iter().map(|row| row.id).collect()
    }

    #[test]
    fn each_branch_keeps_the_original_evidence_order() {
        let breaklow = run(json!({
            "close": 90, "don_lo": 95, "atr14": 5, "vol_ratio": 1.2,
            "sma20": 92, "sma60": 100, "rsi14": 25, "don_hi": 120
        }));
        assert_eq!(breaklow.status_id, "breaklow");
        assert_eq!(
            ids(&breaklow),
            ["breaklow_low", "breaklow_dist", "breaklow_vol"]
        );

        let rebound = run(json!({
            "close": 105, "sma20": 100, "sma60": 110, "rsi14": 40,
            "vol_ratio": 1.0, "don_hi": 140, "don_lo": 95, "atr14": 8
        }));
        assert_eq!(rebound.status_id, "rebound");
        assert_eq!(
            ids(&rebound),
            ["rebound_rsi", "rebound_close_sma20", "rebound_close_sma60"]
        );

        let uptrend = run(json!({
            "close": 120, "sma20": 115, "sma60": 100, "vol_ratio": 0.8,
            "rsi14": 55, "don_hi": 122, "don_lo": 105, "atr14": 6
        }));
        assert_eq!(uptrend.status_id, "uptrend");
        assert_eq!(
            ids(&uptrend),
            ["uptrend_close_sma60", "uptrend_sma20_sma60", "uptrend_vol"]
        );

        let watch = run(json!({
            "close": 198, "don_hi": 200, "atr14": 5, "vol_ratio": 1.1,
            "sma20": 185, "sma60": 190, "rsi14": 60, "don_lo": 180
        }));
        assert_eq!(watch.status_id, "watch");
        assert_eq!(
            ids(&watch),
            ["watch_close_hi", "watch_dist_hi", "watch_vol"]
        );

        let support = run(json!({
            "close": 98, "don_lo": 95, "atr14": 5, "don_hi": 150,
            "sma20": 100, "sma60": 102, "rsi14": 45, "vol_ratio": 0.9
        }));
        assert_eq!(support.status_id, "support");
        assert_eq!(
            ids(&support),
            ["support_close_lo", "support_dist_lo", "support_vol"]
        );

        let flat = run(json!({
            "close": 110, "sma60": 100, "sma20": 95, "rsi14": 60,
            "don_hi": 200, "don_lo": 80, "atr14": 20, "vol_ratio": 0.9
        }));
        assert_eq!(flat.status_id, "flat");
        assert_eq!(
            ids(&flat),
            [
                "flat_close",
                "flat_sma60",
                "flat_sma20",
                "flat_sma20_sma60",
                "flat_vol"
            ]
        );
    }

    #[test]
    fn branch_precedence_matches_the_original() {
        assert_eq!(
            run(json!({
                "close": 90, "don_lo": 95, "sma20": 85, "sma60": 120,
                "rsi14": 40, "atr14": 5, "vol_ratio": 1, "don_hi": 140
            }))
            .status_id,
            "breaklow"
        );
        assert_eq!(
            run(json!({
                "close": 105, "sma20": 100, "sma60": 90, "rsi14": 40,
                "atr14": 8, "vol_ratio": 1, "don_hi": 140, "don_lo": 95
            }))
            .status_id,
            "rebound"
        );
        assert_eq!(
            run(json!({
                "close": 120, "sma20": 115, "sma60": 100, "don_hi": 120.4,
                "atr14": 1, "rsi14": 55, "vol_ratio": 1, "don_lo": 105
            }))
            .status_id,
            "uptrend"
        );
        assert_eq!(
            run(json!({
                "close": 98, "don_hi": 98.4, "don_lo": 95, "atr14": 1,
                "sma20": 100, "sma60": 102, "rsi14": 45, "vol_ratio": 0.9
            }))
            .status_id,
            "watch"
        );
    }

    #[test]
    fn fallback_labels_only_mention_weakness_with_evidence() {
        let weak = run(json!({"close": 100, "sma60": 105, "sma20": 98, "vol_ratio": 1}));
        assert_eq!(weak.label, "관망 · 장기 평균 아래");
        assert!(weak.next.contains("60기간 평균"));

        let neutral = run(json!({"close": 110, "sma60": 100, "sma20": 95, "vol_ratio": 0.9}));
        assert_eq!(neutral.label, "관망 · 추가 조건 확인 중");
        assert!(neutral.next.contains("20기간 평균"));
        assert!(neutral.next.contains("60기간 평균"));
        assert!(!neutral.label.contains("흐름 약세"));
    }

    #[test]
    fn unknown_paths_explain_every_missing_input() {
        let empty = run(json!({}));
        assert_eq!(empty.status_id, "unknown");
        assert_eq!(empty.label, "확인 불가");
        assert_eq!(empty.matched_rule.operator, "FALLBACK");
        assert_eq!(ids(&empty), ["close"]);

        let close_only = run(json!({"close": 100}));
        assert_eq!(close_only.status_id, "unknown");
        assert_eq!(close_only.evidence.len(), 8);
        assert_eq!(close_only.evidence[0].result, "pass");
        assert_eq!(
            close_only.evidence[1].missing_reason,
            Some("판단 입력 없음")
        );
        assert!(close_only.reason.contains("종가 100"));
    }

    #[test]
    fn absent_time_removes_time_keys_like_json_stringify() {
        let model = run(json!({"close": 90, "don_lo": 95, "atr14": 5}));
        let text = model.to_js_json();
        assert!(!text.contains("barTime"));
        assert!(!text.contains("observationAsOf"));
        assert!(!text.contains("basisTime"));

        let model = run(json!({"close": 90, "don_lo": 95, "atr14": 5, "time": null}));
        let text = model.to_js_json();
        assert!(text.contains("\"barTime\":null"));
        assert!(text.contains("\"basisTime\":null"));
    }

    #[test]
    fn confirmed_selects_the_reason_prefix() {
        let provisional = judge_obs(
            Some(&json!({"close": 90, "don_lo": 95, "atr14": 5})),
            &ObsContext::default(),
        );
        assert!(provisional.reason.starts_with("현재 봉 가격 90"));

        let confirmed = judge_obs(
            Some(&json!({"close": 90, "don_lo": 95, "atr14": 5})),
            &ObsContext {
                confirmed: true,
                ..ObsContext::default()
            },
        );
        assert!(confirmed.reason.starts_with("종가 90"));
    }
}
