use crate::*;
fn copy(label: &str, reason: &str, row: &str) -> Value {
    json!({"label":label,"reason":reason,"rowLabel":row})
}
pub fn describe(st: &Value, params: &Value) -> Value {
    if st.is_null() {
        return copy(
            "저점 확인을 기다리세요",
            "선택한 방식에 맞는 저점과 반등이 아직 확인되지 않았어요.",
            "확인된 저점 없음",
        );
    }
    let mut p = rules::defaults();
    if let Some(o) = params.as_object() {
        for (k, v) in o {
            p[k] = v.clone();
        }
    }
    match s(&st["phase"]) {
        "breached" => copy(
            "지지 가격 회복을 기다리세요",
            "이전 저점 아래로 내려왔어요. 종가가 지지 구간 위로 돌아오는지 확인하세요.",
            "지지 가격 회복 대기",
        ),
        "reclaimed" => copy(
            "다시 눌릴 때 지지를 확인하세요",
            "지지 가격을 회복했어요. 다시 내려올 때 회복 당시 저점을 지키는지 확인하세요.",
            "다시 눌려도 저점을 지키는지 확인",
        ),
        "tested" => copy(
            "반등 고점 돌파를 기다리세요",
            "다시 눌린 저점을 확인했어요. 종가가 반등 기준 위에서 마감하는지 확인하세요.",
            "저점 지지 확인 · 반등 돌파 대기",
        ),
        "rising" => copy(
            "저점은 높아졌어요 · 돌파 대기",
            "새 저점이 이전보다 높아요. 두 저점 사이의 반등 고점을 종가가 넘는지 확인하세요.",
            "높아진 저점 확인 · 반등 돌파 대기",
        ),
        "ready" => copy(
            "진입 검토",
            "저점 확인 후 반등 기준을 종가가 넘었어요.",
            "저점 확인 · 반등 돌파 충족",
        ),
        "superseded" => copy(
            "새 저점을 확인하고 있어요",
            "더 최근에 확인된 저점을 기준으로 다시 살펴봅니다.",
            "새 저점으로 기준 변경",
        ),
        "invalidated" => {
            let raw = s(&st["reason"]);
            let (label, reason, row) = match raw {
                "고정 무효선 이탈" => (
                    "지지선 이탈 · 매수 대기",
                    "확정봉의 저가가 정해 둔 지지 하한선 아래로 내려왔어요.",
                    "지지 하한선 아래로 하락",
                ),
                "회복 당시 저점 재이탈" => (
                    "저점 재이탈 · 매수 대기",
                    "확정봉의 저가가 회복 당시 저점 아래로 다시 내려왔어요.",
                    "회복했던 저점을 다시 이탈",
                ),
                "깊은 이탈 · 해당 전략 제외" => (
                    "하락 폭이 큼 · 매수 대기",
                    "지지 가격 아래로 내려간 폭이 허용 범위를 넘었어요.",
                    "지지 아래 하락 폭이 큼",
                ),
                "저점 확인 전에 무효선 이탈" => (
                    "지지선 이탈 · 매수 대기",
                    "저점을 확인하는 동안 가격이 지지 하한선 아래로 내려왔어요.",
                    "저점 확인 중 지지선 이탈",
                ),
                "반등 기준 아래로 종가 복귀" => (
                    "반등 약해짐 · 매수 대기",
                    "확정 종가가 돌파했던 반등 기준 아래로 돌아왔어요.",
                    "돌파 기준 아래로 다시 마감",
                ),
                "가격 자료 단절 · 구조 종료" => (
                    "가격 자료를 다시 확인하세요",
                    "봉 자료가 끊겨 저점과 반등을 이어서 확인할 수 없어요.",
                    "가격 자료 연결 끊김",
                ),
                _ => (
                    "매수 근거가 사라졌어요",
                    "이전 저점의 지지가 유지되지 않았어요.",
                    "저점 지지 확인 중단",
                ),
            };
            copy(
                label,
                &format!(
                    "{reason}{}",
                    if raw == "가격 자료 단절 · 구조 종료" {
                        ""
                    } else {
                        " 새 저점과 반등을 기다리세요."
                    }
                ),
                row,
            )
        }
        "expired" => {
            let (reason, row) = match s(&st["reason"]) {
                "회복 기한 초과" => (
                    format!(
                        "이탈 봉부터 {}봉 안에 지지 가격을 회복하지 못했어요.",
                        js(&p["reclaimBars"])
                    ),
                    "지지 회복 시간 경과",
                ),
                "재시험 확인 기한 초과" => (
                    format!(
                        "회복 후 {}봉 안에 저점을 다시 지키는 모습이 확인되지 않았어요.",
                        js(&p["retestBars"])
                    ),
                    "다시 눌린 저점 확인 안 됨",
                ),
                "반등 돌파 대기 기한 초과" => (
                    format!(
                        "저점 확인 봉부터 {}봉 안에 반등 고점을 넘지 못했어요.",
                        js(&p["triggerBars"])
                    ),
                    "반등 고점 돌파 안 됨",
                ),
                "신호 후 검토 기한 초과" => (
                    format!(
                        "이전 매수 신호의 확인 기간(발생봉과 이후 {}봉)이 끝났어요.",
                        js(&p["reviewBars"])
                    ),
                    "이전 매수 신호 확인 기간 종료",
                ),
                _ => (
                    "이전 저점에서 기다리던 매수 확인 기간이 끝났어요.".into(),
                    "이전 확인 기간 종료",
                ),
            };
            copy("새 매수 신호를 기다리세요", &reason, row)
        }
        _ => copy(
            "저점 확인을 기다리세요",
            "저점과 반등을 확인하고 있어요.",
            "저점 확인 대기",
        ),
    }
}
fn confirmed_index(a: &Value) -> f64 {
    a.get("confirmedIndex")
        .filter(|x| !x.is_null())
        .map_or_else(
            || {
                arr(&a["series"])
                    .iter()
                    .rposition(|b| truth(&b["confirmed"]))
                    .map_or(-1.0, |i| i as f64)
            },
            n,
        )
}
fn waiting(row: &Value) -> bool {
    row["code"] == "wait"
        && !row["structure"].is_null()
        && !["expired", "superseded"].contains(&s(&row["structure"]["phase"]))
}
///  선택 순서와 독립 OR, 추격 상한, 시각 차단을 보존한다.
pub fn evaluate(input: &Value) -> Value {
    let a = &input["analysis"];
    let timing = &input["timing"];
    let selected = input.get("selected").cloned().unwrap_or(json!(["R", "H"]));
    let selected_items = match &selected {
        Value::Array(v) => v.clone(),
        Value::String(v) => v.chars().map(|c| json!(c.to_string())).collect(),
        Value::Null => Vec::new(),
        Value::Number(_) => {
            return json!({"error":format!("number {} is not iterable (cannot read property Symbol(Symbol.iterator))",js(&selected))})
        }
        Value::Bool(v) => {
            return json!({"error":format!("boolean {v} is not iterable (cannot read property Symbol(Symbol.iterator))")})
        }
        Value::Object(_) => {
            return json!({"error":"object is not iterable (cannot read property Symbol(Symbol.iterator))"})
        }
    };
    let mut ids = Vec::new();
    for id in &selected_items {
        if (id == "R" || id == "H") && !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    let mut rows = Vec::new();
    for id in &ids {
        let st = &a["current"][s(id)];
        let desc = describe(st, &a["parameters"]);
        let mut code = "wait";
        let mut label = desc["rowLabel"].clone();
        if a.is_null() || !["ready", "insufficient-data"].contains(&s(&a["status"])) {
            code = "blocked";
            label = json!(if a["status"] == "unsupported" {
                "저점 매수는 일·주·월봉과 4시간봉을 지원해요."
            } else {
                "자료 확인 필요"
            });
        } else if st["phase"] == "invalidated" {
            code = "avoid";
        } else if st["phase"] == "ready" {
            code = if n(&a["price"]).is_finite() && n(&a["price"]) > n(&st["chaseLimit"]) {
                "chase"
            } else {
                "candidate"
            };
            label = json!(if code == "chase" {
                "추격 주의"
            } else {
                "진입 검토"
            });
            if confirmed_index(a) - n(&st["signalIndex"]) > n(&a["parameters"]["reviewBars"]) {
                code = "wait";
                label = json!("이전 매수 신호 확인 기간 종료");
            }
        }
        if a["status"] == "insufficient-data" {
            code = "blocked";
            label = json!("가격/ATR 준비 중");
        }
        rows.push(json!({"id":id,"name":if id=="R"{"저점 회복"}else{"저점 상승"},"signal":if code=="candidate"{"entry"}else if code=="avoid"{"exit"}else{"none"},"phase":if truth(&st["phase"]){st["phase"].clone()}else{json!("wait")},"code":code,"label":label,"rule":if id=="R"{"이전 저점 위로 회복 → 다시 눌려도 저점 유지 → 반등 고점 위 마감"}else{"이전보다 높은 저점 → 중간 반등 고점 위 마감"},"structure":st,"description":desc}));
    }
    let has_wait = rows.iter().any(waiting);
    let rank = |r: &Value| {
        if r["code"] == "candidate" {
            0.0
        } else if waiting(r) {
            1.0
        } else if r["code"] == "chase" {
            if has_wait {
                2.0
            } else {
                1.0
            }
        } else if r["code"] == "avoid" {
            3.0
        } else if r["code"] == "wait" {
            3.5
        } else {
            4.0
        }
    };
    let recency = |r: &Value| {
        r["structure"]
            .get("testKnownIndex")
            .filter(|v| !v.is_null())
            .or_else(|| r["structure"].get("knownIndex").filter(|v| !v.is_null()))
            .map_or(-1.0, n)
    };
    let mut ordered: Vec<_> = rows.iter().collect();
    ordered.sort_by(|a, b| {
        rank(a)
            .partial_cmp(&rank(b))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                recency(b)
                    .partial_cmp(&recency(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                if a["id"] == "H" {
                    std::cmp::Ordering::Less
                } else if b["id"] == "H" {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });
    let empty = Value::Null;
    let best = ordered.first().copied().unwrap_or(&empty);
    let st = &best["structure"];
    let mut code = best["code"].as_str().unwrap_or("blocked");
    let mut label = if code == "candidate" {
        json!(format!("{} · 진입 검토", s(&best["name"])))
    } else if code == "chase" {
        json!("가격이 많이 올랐어요 · 매수 대기")
    } else if code == "blocked" {
        best.get("label")
            .cloned()
            .unwrap_or(json!("전략을 선택하세요"))
    } else {
        best["description"]["label"].clone()
    };
    let mut reason = if code == "candidate" {
        best["description"]["reason"].clone()
    } else if code == "chase" {
        json!("최초 신호에서 정한 매수 상한을 넘었어요. 가격을 따라가기보다 새 신호를 기다리세요.")
    } else if code == "blocked" {
        best.get("label")
            .cloned()
            .unwrap_or(json!("저점 매수 방식을 하나 이상 선택하세요."))
    } else {
        best["description"]["reason"].clone()
    };
    let exit = if code == "avoid" && !st.is_null() {
        json!([{"strategy":best["id"],"id":"structure-invalidated","label":if truth(&st["reason"]){st["reason"].clone()}else{json!("저점 구조 무효")},"operator":"source-exit","observed":null,"reference":null,"previousObserved":null,"previousReference":null,"status":"unavailable","met":null,"basis":st.get("endedAt").filter(|v|!v.is_null()).or_else(||st.get("phaseAt")).cloned().unwrap_or(Value::Null),"previousBasis":null,"source":"structure","structureId":st["id"]}])
    } else {
        json!([])
    };
    let setup = json!({"code":code,"label":label,"reason":reason});
    let provisional = truth(&input["provisional"]);
    if truth(&input["historical"]) {
        code = "historical";
        label = json!("당시 조건 비교");
        reason = json!("선택한 과거 봉의 결과예요. 현재 진입 안내가 아니에요.");
    } else if !truth(&timing["judgmentReady"]) {
        code = "blocked";
        label = json!("진입 판단 보류");
        reason = if truth(&timing["message"]) {
            timing["message"].clone()
        } else {
            json!("자료 시각을 확인하지 못했습니다.")
        };
    } else if provisional && code == "candidate" {
        code = "wait";
        label = json!("봉 확정 대기");
        reason = json!("현재 봉은 잠정입니다. 확정된 가격을 확인하세요.");
    }
    json!({"version":VERSION,"code":code,"label":label,"reason":reason,"setupDecision":setup,"rows":rows,"selected":ids,"structureId":st.get("id").cloned().unwrap_or(Value::Null),"exitEvidence":exit,"basis":a.get("basis").cloned().unwrap_or(Value::Null),"setup":best.get("label").cloned().unwrap_or(json!("조건 대기")),"anchorTime":st.get("signalAt").cloned().unwrap_or(Value::Null),"signalAge":if st["signalIndex"].is_null(){Value::Null}else{num(confirmed_index(a)-n(&st["signalIndex"]))},"chaseLimit":st.get("chaseLimit").cloned().unwrap_or(Value::Null),"maxAtr":a["parameters"].get("maxAtr").cloned().unwrap_or(json!(0.5)),"referenceType":"signal-close","provisional":provisional,"family":"low","modeMessage":timing.get("message").cloned().unwrap_or(json!("")),"matched":best["code"]=="candidate","combinationNote":"선택한 저점 매수 방식 중 하나만 충족해도 검토합니다. 같은 저점의 신호가 겹쳐도 확인 횟수를 더하지 않아요."})
}
