use crate::*;
pub(crate) fn defaults() -> Value {
    json!({"leftBars":2,"rightBars":2,"atrPeriod":14,"lookback":60,"minSeparation":3,"maxSeparation":30,"minSwingAtr":1,"zoneAtr":0.2,"breachAtr":0.1,"maxDepthAtr":1,"reclaimBars":3,"retestBars":8,"higherLowAtr":0.25,"testRiseAtr":0.1,"testNearAtr":0.5,"triggerAtr":0.1,"triggerBars":5,"reviewBars":3,"stopAtr":0.2,"maxAtr":0.5})
}
fn parameters(v: Option<&Value>) -> Option<Value> {
    let mut p = defaults();
    if let Some(v) = v {
        let o = v.as_object()?;
        if o.keys().any(|k| p.get(k).is_none()) {
            return None;
        }
        for (k, v) in o {
            p[k] = v.clone();
        }
    }
    for k in [
        "leftBars",
        "rightBars",
        "lookback",
        "minSeparation",
        "maxSeparation",
        "reclaimBars",
        "retestBars",
        "triggerBars",
        "reviewBars",
    ] {
        if integer(&p[k]).is_none_or(|v| !(1..=300).contains(&v)) {
            return None;
        }
    }
    for k in [
        "minSwingAtr",
        "zoneAtr",
        "breachAtr",
        "maxDepthAtr",
        "higherLowAtr",
        "testRiseAtr",
        "testNearAtr",
        "triggerAtr",
        "stopAtr",
        "maxAtr",
    ] {
        let x = n(&p[k]);
        if !x.is_finite() || x <= 0.0 || x > 10.0 {
            return None;
        }
    }
    if n(&p["minSeparation"]) > n(&p["maxSeparation"])
        || n(&p["maxSeparation"]) > n(&p["lookback"])
        || n(&p["breachAtr"]) >= n(&p["maxDepthAtr"])
    {
        return None;
    }
    Some(p)
}
fn label(phase: &str) -> &'static str {
    match phase {
        "breached" => "지지 이탈 · 회복 대기",
        "reclaimed" => "저점 회복 · 재시험 대기",
        "tested" => "지지 재확인 · 반등 대기",
        "rising" => "저점 상승 · 고점 돌파 대기",
        "ready" => "진입 검토",
        "invalidated" => "구조 실패 · 진입 보류",
        "expired" => "조건 만료",
        "superseded" => "새 구조로 전환",
        _ => "",
    }
}
fn terminal(s: &Value) -> bool {
    ["invalidated", "expired", "superseded"].contains(&crate::s(&s["phase"]))
}
fn extreme(bars: &[Value], from: usize, to: usize, high: bool) -> (f64, usize) {
    let field = if high { "high" } else { "low" };
    let mut idx = from;
    if from < bars.len() {
        for j in from + 1..=to.min(bars.len().saturating_sub(1)) {
            if if high {
                n(&bars[j][field]) > n(&bars[idx][field])
            } else {
                n(&bars[j][field]) < n(&bars[idx][field])
            } {
                idx = j;
            }
        }
    }
    (bars.get(idx).map_or(f64::NAN, |b| n(&b[field])), idx)
}
struct Engine<'a> {
    bars: &'a [Value],
    series: &'a [Value],
    pivots: &'a [Value],
    p: Value,
    history: Vec<Value>,
    events: Vec<Value>,
    r: Option<usize>,
    h: Option<usize>,
    symbol: String,
    tf: String,
}
impl Engine<'_> {
    fn stamp(&self, i: usize) -> Value {
        self.bars.get(i).map_or(Value::Null, |b| b["time"].clone())
    }
    fn mov(&mut self, idx: usize, phase: &str, i: usize, reason: Option<&str>) {
        if self.history[idx]["phase"] == phase {
            return;
        }
        let time = self.stamp(i);
        let ss = &mut self.history[idx];
        ss["phase"] = json!(phase);
        ss["reason"] = json!(reason.unwrap_or(label(phase)));
        ss["phaseAt"] = time.clone();
        ss["phaseIndex"] = json!(i);
        if terminal(ss) {
            ss["endedAt"] = time.clone();
            ss["endedIndex"] = json!(i);
        }
        self.events.push(json!({"id":js(&json!([ss["id"],phase,time])),"structureId":ss["id"],"family":ss["family"],"phase":phase,"time":time,"index":i,"reason":ss["reason"]}));
    }
    fn create(
        &mut self,
        family: &str,
        indexes: Vec<usize>,
        i: usize,
        atr: f64,
        phase: &str,
        extra: Value,
    ) -> usize {
        if let Some(prior) = if family == "R" { self.r } else { self.h } {
            if !terminal(&self.history[prior]) {
                self.mov(prior, "superseded", i, Some("새로 확인된 구조로 전환"));
            }
        }
        let times: Vec<_> = indexes.iter().map(|i| self.stamp(*i)).collect();
        let values: Vec<_> = self
            .p
            .as_object()
            .map(|o| o.values().cloned().collect())
            .unwrap_or_default();
        let mut st = json!({"id":js(&json!([VERSION,self.symbol,self.tf,family,times,values])),"family":family,"phase":null,"startedAt":self.stamp(indexes[0]),"knownAt":self.stamp(i),"knownIndex":i,"anchorTimes":times,"anchorIndexes":indexes,"atrAnchor":num(atr),"signalAt":null,"signalIndex":null,"triggerLevel":null,"invalidationLevel":null,"chaseLimit":null});
        if let Some(o) = extra.as_object() {
            for (k, v) in o {
                st[k] = v.clone();
            }
        }
        let idx = self.history.len();
        self.history.push(st);
        if family == "R" {
            self.r = Some(idx);
        } else {
            self.h = Some(idx);
        }
        self.mov(idx, phase, i, None);
        idx
    }
    fn check(&mut self, idx: Option<usize>, i: usize, allow: bool) {
        let Some(idx) = idx else {
            return;
        };
        if terminal(&self.history[idx]) {
            return;
        }
        let b = &self.bars[i];
        let a = n(&self.history[idx]["atrAnchor"]);
        if !truth(&self.series[i]["priceReady"])
            || self.series[i]["segment"] != self.history[idx]["segment"]
        {
            self.mov(idx, "invalidated", i, Some("가격 자료 단절 · 구조 종료"));
            return;
        }
        if self.history[idx]["family"] == "R"
            && !self.history[idx]["recoveredIndex"].is_null()
            && n(&b["low"]) < n(&self.history[idx]["springLow"]) - n(&self.p["testRiseAtr"]) * a
        {
            self.mov(idx, "invalidated", i, Some("회복 당시 저점 재이탈"));
            return;
        }
        if !self.history[idx]["invalidationLevel"].is_null()
            && n(&b["low"]) < n(&self.history[idx]["invalidationLevel"])
        {
            self.mov(idx, "invalidated", i, Some("고정 무효선 이탈"));
            return;
        }
        if self.history[idx]["phase"] == "breached" {
            if n(&b["low"]) < n(&self.history[idx]["springLow"]) {
                let time = self.stamp(i);
                self.history[idx]["springLow"] = b["low"].clone();
                self.history[idx]["springIndex"] = json!(i);
                self.history[idx]["springTime"] = time;
            }
            if n(&b["low"])
                < n(&self.history[idx]["supportZone"]["lower"]) - n(&self.p["maxDepthAtr"]) * a
            {
                self.mov(idx, "invalidated", i, Some("깊은 이탈 · 해당 전략 제외"));
                return;
            }
            if i as f64 - n(&self.history[idx]["breachIndex"]) >= n(&self.p["reclaimBars"]) {
                self.mov(idx, "expired", i, Some("회복 기한 초과"));
                return;
            }
            if n(&b["close"]) >= n(&self.history[idx]["supportZone"]["upper"]) {
                let time = self.stamp(i);
                self.history[idx]["recoveredIndex"] = json!(i);
                self.history[idx]["recoveredAt"] = time;
                self.history[idx]["invalidationLevel"] =
                    num(n(&self.history[idx]["springLow"]) - n(&self.p["testRiseAtr"]) * a);
                self.mov(idx, "reclaimed", i, None);
            }
        }
        if self.history[idx]["phase"] == "reclaimed" {
            if i as f64 - n(&self.history[idx]["recoveredIndex"]) > n(&self.p["retestBars"]) {
                self.mov(idx, "expired", i, Some("재시험 확인 기한 초과"));
                return;
            }
            let st = &self.history[idx];
            let pivot = self
                .pivots
                .iter()
                .find(|q| {
                    q["knownIndex"] == i
                        && q["kind"] == "low"
                        && n(&q["index"]) > n(&st["recoveredIndex"])
                        && q["segment"] == st["segment"]
                        && n(&q["price"]) >= n(&st["springLow"]) + n(&self.p["testRiseAtr"]) * a
                        && n(&q["price"]) >= n(&st["supportZone"]["lower"])
                        && n(&q["price"])
                            <= n(&st["supportZone"]["upper"]) + n(&self.p["testNearAtr"]) * a
                })
                .cloned();
            if let Some(q) = pivot {
                let qi = integer(&q["index"]).unwrap_or(0);
                let (peak, pi) = extreme(
                    self.bars,
                    integer(&st["recoveredIndex"]).unwrap_or(0),
                    qi.saturating_sub(1),
                    true,
                );
                if peak - n(&q["price"]) >= n(&self.p["minSwingAtr"]) * a {
                    let ss = &mut self.history[idx];
                    for (k, v) in [
                        ("testIndex", q["index"].clone()),
                        ("testTime", q["occurredAt"].clone()),
                        ("testPrice", q["price"].clone()),
                        ("testKnownAt", q["knownAt"].clone()),
                        ("testKnownIndex", json!(i)),
                        ("peakIndex", json!(pi)),
                        ("peakPrice", num(peak)),
                        ("triggerLevel", num(peak + n(&self.p["triggerAtr"]) * a)),
                        (
                            "invalidationLevel",
                            num(n(&q["price"]) - n(&self.p["stopAtr"]) * a),
                        ),
                    ] {
                        ss[k] = v;
                    }
                    self.mov(idx, "tested", i, None);
                    if extreme(self.bars, qi, i, false).0
                        < n(&self.history[idx]["invalidationLevel"])
                    {
                        self.mov(idx, "invalidated", i, Some("저점 확인 전에 무효선 이탈"));
                        return;
                    }
                }
            }
        }
        if ["tested", "rising"].contains(&s(&self.history[idx]["phase"])) {
            let q = if self.history[idx]["family"] == "R" {
                n(&self.history[idx]["testKnownIndex"])
            } else {
                n(&self.history[idx]["knownIndex"])
            };
            if i as f64 - q >= n(&self.p["triggerBars"]) {
                self.mov(idx, "expired", i, Some("반등 돌파 대기 기한 초과"));
                return;
            }
            if allow && n(&b["close"]) > n(&self.history[idx]["triggerLevel"]) {
                let time = self.stamp(i);
                let ss = &mut self.history[idx];
                ss["signalAt"] = time;
                ss["signalIndex"] = json!(i);
                ss["referencePrice"] = b["close"].clone();
                ss["chaseLimit"] = num(n(&b["close"]) + n(&self.p["maxAtr"]) * a);
                self.mov(idx, "ready", i, None);
            }
        }
        if self.history[idx]["phase"] == "ready" {
            if i as f64 - n(&self.history[idx]["signalIndex"]) > n(&self.p["reviewBars"]) {
                self.mov(idx, "expired", i, Some("신호 후 검토 기한 초과"));
            } else if n(&b["close"]) < n(&self.history[idx]["triggerLevel"]) {
                self.mov(idx, "invalidated", i, Some("반등 기준 아래로 종가 복귀"));
            }
        }
    }
}
/// 원본 R/H 상태 전이 및 모든 보조 근거를 계산한다.
pub fn analyze(input: &Value) -> Value {
    if !input.is_object() {
        if input.is_array() {
            return analyze(&json!({}));
        }
        return foundation(input);
    }
    let p = parameters(input.get("params"));
    let mut fi = input.clone();
    fi["version"] = json!(FOUNDATION_VERSION);
    fi["params"] = p.as_ref().map_or_else(
        || input.get("params").cloned().unwrap_or(json!({})),
        |p| json!({"leftBars":p["leftBars"],"rightBars":p["rightBars"],"atrPeriod":p["atrPeriod"]}),
    );
    let mut out = foundation(&fi);
    if p.is_none() || input.get("version").is_some_and(|v| v != VERSION) {
        out["version"] = json!(VERSION);
        out["stage"] = json!("structures");
        out["status"] = json!("invalid-data");
        out["error"] =
            json!({"code":if p.is_none(){"invalid-parameters"}else{"unsupported-version"}});
        return out;
    }
    let p = p.unwrap_or_else(defaults);
    out["version"] = json!(VERSION);
    out["stage"] = json!("structures");
    out["parameters"] = p.clone();
    out["structures"] = json!([]);
    out["events"] = json!([]);
    out["current"] = json!({"R":null,"H":null});
    out["comparison"] = Value::Null;
    if !out["error"].is_null()
        || ["unsupported", "unavailable", "unconfirmed"].contains(&s(&out["status"]))
    {
        return out;
    }
    let bars = arr(&input["candles"]);
    let series = out["series"].clone();
    let series = arr(&series);
    let pivots = out["pivots"].clone();
    let pivots = arr(&pivots);
    let Some(end) = series.iter().rposition(|b| truth(&b["confirmed"])) else {
        return out;
    };
    let mut e = Engine {
        bars,
        series,
        pivots,
        p,
        history: Vec::new(),
        events: Vec::new(),
        r: None,
        h: None,
        symbol: s(&input["symbol"]).to_uppercase(),
        tf: s(&input["timeframe"]).to_owned(),
    };
    let mut spent = std::collections::HashSet::new();
    let mut lows: Vec<Value> = Vec::new();
    let mut last_low: Option<Value> = None;
    for i in 0..=end {
        e.check(e.r, i, true);
        e.check(e.h, i, false);
        if !truth(&series[i]["priceReady"]) {
            last_low = None;
            continue;
        }
        for pivot in pivots
            .iter()
            .filter(|q| q["knownIndex"] == i && q["kind"] == "low")
        {
            let a = n(&pivot["atrBefore"]);
            lows.push(pivot.clone());
            if let Some(previous) = last_low
                .clone()
                .filter(|q| q["segment"] == pivot["segment"] && a.is_finite() && a > 0.0)
            {
                let qi = integer(&pivot["index"]).unwrap_or(0);
                let prev = integer(&previous["index"]).unwrap_or(0);
                let gap = qi - prev;
                let (peak, pi) = extreme(bars, prev + 1, qi.saturating_sub(1), true);
                if gap as f64 >= n(&e.p["minSeparation"])
                    && gap as f64 <= n(&e.p["maxSeparation"])
                    && peak - n(&previous["price"]) >= n(&e.p["minSwingAtr"]) * a
                {
                    let direction = if n(&pivot["price"]) - n(&previous["price"])
                        >= n(&e.p["higherLowAtr"]) * a
                    {
                        "higher"
                    } else if n(&pivot["price"]) < n(&previous["price"]) {
                        "lower"
                    } else {
                        "same"
                    };
                    out["comparison"] = json!({"knownAt":pivot["knownAt"],"previousLow":previous["price"],"latestLow":pivot["price"],"direction":direction});
                    if direction == "higher" {
                        let extra = json!({"segment":pivot["segment"],"previousLow":previous["price"],"low1Index":previous["index"],"testIndex":pivot["index"],"testTime":pivot["occurredAt"],"testKnownAt":pivot["knownAt"],"testPrice":pivot["price"],"peakIndex":pi,"peakPrice":num(peak),"triggerLevel":num(peak+n(&e.p["triggerAtr"])*a),"invalidationLevel":num(n(&pivot["price"])-n(&e.p["stopAtr"])*a)});
                        let idx = e.create("H", vec![prev, qi], i, a, "rising", extra);
                        if extreme(bars, qi, i, false).0 < n(&e.history[idx]["invalidationLevel"]) {
                            e.mov(idx, "invalidated", i, Some("저점 확인 전에 무효선 이탈"));
                        } else {
                            e.check(Some(idx), i, true);
                        }
                    }
                    last_low = Some(pivot.clone());
                } else if gap as f64 > n(&e.p["maxSeparation"])
                    || ((gap as f64) < n(&e.p["minSeparation"])
                        || peak - n(&previous["price"]) < n(&e.p["minSwingAtr"]) * a)
                        && n(&pivot["price"]) < n(&previous["price"])
                {
                    last_low = Some(pivot.clone());
                }
            } else {
                last_low = Some(pivot.clone());
            }
        }
        e.check(e.h, i, true);
        if i < 1
            || !truth(&series[i - 1]["priceReady"])
            || !n(&series[i - 1]["atr"]).is_finite()
            || n(&series[i - 1]["atr"]) <= 0.0
            || e.r.is_some_and(|j| !terminal(&e.history[j]))
        {
            continue;
        }
        let a = n(&series[i - 1]["atr"]);
        let support = lows
            .iter()
            .rev()
            .find(|q| {
                n(&q["knownIndex"]) < i as f64
                    && q["segment"] == series[i]["segment"]
                    && i as f64 - n(&q["index"]) <= n(&e.p["lookback"])
                    && !spent.contains(&integer(&q["index"]).unwrap_or(0))
                    && extreme(bars, integer(&q["index"]).unwrap_or(0) + 1, i - 1, true).0
                        - n(&q["price"])
                        >= n(&e.p["minSwingAtr"]) * a
            })
            .cloned();
        if let Some(q) = support {
            let lower = n(&q["price"]) - n(&e.p["zoneAtr"]) * a;
            let upper = n(&q["price"]) + n(&e.p["zoneAtr"]) * a;
            if n(&bars[i - 1]["close"]) >= lower
                && n(&bars[i]["low"]) < lower - n(&e.p["breachAtr"]) * a
            {
                let qi = integer(&q["index"]).unwrap_or(0);
                spent.insert(qi);
                let extra = json!({"segment":series[i]["segment"],"supportPrice":q["price"],"supportIndex":q["index"],"supportKnownAt":q["knownAt"],"supportZone":{"lower":num(lower),"upper":num(upper)},"breachIndex":i,"breachTime":e.stamp(i),"springLow":bars[i]["low"],"springIndex":i,"springTime":e.stamp(i)});
                let idx = e.create("R", vec![qi, i], i, a, "breached", extra);
                e.check(Some(idx), i, true);
            }
        }
    }
    for st in &mut e.history {
        st["label"] = json!(label(s(&st["phase"])));
        st["evidence"] = evidence(st, bars, series, end, pivots, &e.p);
    }
    out["price"] = bars[end].get("close").cloned().unwrap_or(Value::Null);
    out["current"] = json!({"R":e.history.iter().rev().find(|s|s["family"]=="R"),"H":e.history.iter().rev().find(|s|s["family"]=="H")});
    out["structures"] = json!(e.history);
    out["events"] = json!(e.events);
    out
}
fn evidence(
    st: &Value,
    bars: &[Value],
    series: &[Value],
    index: usize,
    pivots: &[Value],
    p: &Value,
) -> Value {
    let b = &bars[index];
    let a = n(&st["atrAnchor"]);
    let mut result = Vec::new();
    let mut add = |id: &str,
                   label: &str,
                   observed: f64,
                   reference: f64,
                   supportive: bool,
                   detail: &str| {
        result.push(json!({"id":id,"label":label,"basisTime":b["time"],"knownAt":b["time"],"observed":num(observed),"reference":num(reference),"result":if !observed.is_finite()||!reference.is_finite(){"unknown"}else if supportive{"supportive"}else{"warning"},"detail":detail}))
    };
    let mean = |from: i64, to: usize| -> f64 {
        if from < 0 || from as usize > to || to >= bars.len() {
            return f64::NAN;
        }
        let rows = &bars[from as usize..=to];
        if rows.iter().any(|r| !n(&r["volume"]).is_finite()) {
            return f64::NAN;
        }
        rows.iter()
            .enumerate()
            .fold(0.0, |v, (j, r)| v + (n(&r["volume"]) - v) / (j + 1) as f64)
    };
    let previous = mean(index as i64 - 20, index.saturating_sub(1));
    let relative = if previous.is_finite() && previous > 0.0 && n(&b["volume"]).is_finite() {
        n(&b["volume"]) / previous
    } else {
        f64::NAN
    };
    add(
        "relative-volume",
        "직전 20봉 대비 거래량",
        relative,
        1.0,
        relative >= 1.0,
        "현재 봉을 평균에서 제외",
    );
    let range = if truth(&series[index]["priceReady"]) {
        (n(&b["high"]) - n(&b["low"])) / a
    } else {
        f64::NAN
    };
    let position = if truth(&series[index]["priceReady"]) && n(&b["high"]) > n(&b["low"]) {
        (n(&b["close"]) - n(&b["low"])) / (n(&b["high"]) - n(&b["low"]))
    } else {
        f64::NAN
    };
    add(
        "range",
        "ATR 대비 봉 범위",
        range,
        1.0,
        range >= 1.0,
        "가격 변동 폭이며 방향 신호가 아님",
    );
    add(
        "close-position",
        "봉 안의 종가 위치",
        position,
        0.6,
        position >= 0.6,
        "범위0 또는 가격 누락은 미확인",
    );
    let extension = (n(&st["referencePrice"]) - n(&st["triggerLevel"])) / a;
    add(
        "initial-extension",
        "최초 돌파봉 상승 폭",
        extension,
        n(&p["maxAtr"]),
        extension <= n(&p["maxAtr"]),
        "첫 신호봉 급등은 별도 위험이며 현재 추격 상한 검사와 다름",
    );
    let upper = pivots
        .iter()
        .filter(|q| {
            q["kind"] == "high"
                && q["segment"] == st["segment"]
                && n(&q["knownIndex"]) <= index as f64
                && n(&q["price"]) >= n(&b["close"])
        })
        .map(|q| n(&q["price"]))
        .fold(f64::INFINITY, f64::min);
    let stalled = if [relative, range, position, upper]
        .iter()
        .all(|x| x.is_finite())
    {
        Some(relative >= 1.5 && range < 0.75 && position <= 0.4 && upper - n(&b["close"]) <= a)
    } else {
        None
    };
    add(
        "upward-stall",
        "저항 부근 상승 정체",
        stalled.map_or(f64::NAN, |x| u8::from(x) as f64),
        1.0,
        stalled == Some(false),
        "고거래량·좁은 범위도 위치에 따라 다른 의미, 분산 확정 아님",
    );
    let (initial, test) = if st["family"] == "R" {
        let stop = integer(&st["springIndex"]).unwrap_or(0);
        let from = integer(&st["supportIndex"]).unwrap_or(0) + 1;
        let (_, peak) = extreme(bars, from, stop.saturating_sub(1), true);
        (
            mean(peak as i64, stop),
            integer(&st["testIndex"]).map_or(f64::NAN, |i| mean(n(&st["peakIndex"]) as i64, i)),
        )
    } else {
        let low = integer(&st["low1Index"]).unwrap_or(0);
        let (_, peak) = extreme(bars, low.saturating_sub(10), low.saturating_sub(1), true);
        (
            mean(peak as i64, low),
            mean(
                n(&st["peakIndex"]) as i64,
                integer(&st["testIndex"]).unwrap_or(0),
            ),
        )
    };
    let ratio = if initial.is_finite() && initial > 0.0 && test.is_finite() {
        test / initial
    } else {
        f64::NAN
    };
    add(
        "test-volume",
        "조정 파동의 평균 거래량",
        ratio,
        1.0,
        ratio < 1.0,
        "파동 길이가 달라도 봉당 평균을 비교",
    );
    let rebound = integer(&st["testIndex"]).map_or(f64::NAN, |i| mean((i + 1) as i64, index));
    let rebound_ratio = if test.is_finite() && test > 0.0 && rebound.is_finite() {
        rebound / test
    } else {
        f64::NAN
    };
    add(
        "rebound-volume",
        "반등 파동의 평균 거래량",
        rebound_ratio,
        1.0,
        rebound_ratio >= 1.0,
        "낮은 거래량만으로 공급 약화를 확정하지 않음",
    );
    let trough = if st["family"] == "R" {
        n(&st["springLow"])
    } else {
        n(&st["previousLow"])
    };
    let top = n(&st["peakPrice"]);
    let progress =
        if top.is_finite() && trough.is_finite() && top > trough && n(&b["close"]).is_finite() {
            (n(&b["close"]) - trough) / (top - trough)
        } else {
            f64::NAN
        };
    add(
        "rebound-progress",
        "직전 하락폭 대비 회복",
        progress,
        1.0,
        progress >= 1.0,
        "보조 비율, 반등 고점 종가 돌파를 대신하지 않음",
    );
    let reference = if !st["supportPrice"].is_null() {
        n(&st["supportPrice"])
    } else {
        n(&st["testPrice"])
    };
    let near =
        reference.is_finite() && n(&b["close"]) >= reference && n(&b["close"]) - reference <= a;
    let absorption = if [relative, range, position].iter().all(|x| x.is_finite()) {
        Some(relative >= 1.5 && range < 0.75 && position >= 0.6 && near)
    } else {
        None
    };
    add(
        "price-response",
        "지지 부근 하락 둔화",
        absorption.map_or(f64::NAN, |x| u8::from(x) as f64),
        1.0,
        absorption == Some(true),
        "거래량 대비 가격 반응의 근사, 매집·흡수 확정 아님",
    );
    let mut obv = 0.0;
    let mut valid = true;
    let start = integer(&st["anchorIndexes"][0]).unwrap_or(0) + 1;
    for i in start..=index {
        if !n(&bars[i]["volume"]).is_finite()
            || !truth(&series[i]["priceReady"])
            || !truth(&series[i - 1]["priceReady"])
            || series[i]["segment"] != st["segment"]
        {
            valid = false;
            break;
        }
        let change = n(&bars[i]["close"]) - n(&bars[i - 1]["close"]);
        let sign = if change > 0.0 {
            1.0
        } else if change < 0.0 {
            -1.0
        } else {
            0.0
        };
        obv += sign * n(&bars[i]["volume"]);
    }
    add(
        "obv-change",
        "구조 시작 후 OBV 변화",
        if valid { obv } else { f64::NAN },
        0.0,
        obv >= 0.0,
        "누적값 차이, 실제 순매수 금액 아님",
    );
    let trigger = if st["triggerLevel"].is_null() {
        f64::INFINITY
    } else {
        n(&st["triggerLevel"])
    };
    let resistance = pivots
        .iter()
        .filter(|q| {
            q["kind"] == "high"
                && q["segment"] == st["segment"]
                && n(&q["price"]) > trigger.max(n(&b["close"]))
        })
        .map(|q| n(&q["price"]))
        .fold(f64::INFINITY, f64::min);
    let risk = n(&b["close"]) - n(&st["invalidationLevel"]);
    let room = if resistance.is_finite() && risk > 0.0 {
        (resistance - n(&b["close"])) / risk
    } else {
        f64::NAN
    };
    add(
        "resistance-room",
        "알려진 저항까지 가격 여유",
        room,
        1.5,
        room >= 1.5,
        "목표 수익률 아님, 미확인이나 가까운 저항으로 자동 탈락시키지 않음",
    );
    json!(result)
}
