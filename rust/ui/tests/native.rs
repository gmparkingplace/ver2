//! 네이티브 시험: 화면 슬롯이 검증된 계산기 출력과 같은지, 고정 자산이 낡지 않았는지.
//!
//! 여기서는 wasm·DOM을 쓰지 않는다. `panels`·`fmt`가 만든 문자열을 같은 crate의
//! 검증된 입력(`chart-entry-core::contract`, `chart-observation-core::observe_model`)과
//! 다시 대조하고, `verification/expected-panels.json`이 생성물과 같은지 확인한다.

use std::collections::BTreeMap;

use chart_ui::fmt;
use chart_ui::panels::{
    build_panel, cases, unavailable_slots, unsupported_slots, Fixture, AVAILABLE_PERIODS,
};
use serde_json::{json, Value};

fn fixture() -> Fixture {
    Fixture::parse(chart_ui::FIXTURE).expect("고정 자료 파싱")
}

fn symbols(fixture: &Fixture) -> Vec<(String, String)> {
    fixture
        .symbol_list()
        .into_iter()
        .map(|(symbol, name, _)| (symbol, name))
        .collect()
}

#[test]
fn fixture_is_public_builtin_data() {
    let fixture = fixture();
    let value: Value = serde_json::from_str(chart_ui::FIXTURE).expect("JSON");
    assert_eq!(value["source"]["file"], json!("data.js"));
    assert_eq!(value["source"]["experiment"], json!("exp008"));
    assert_eq!(value["source"]["candlesPerSymbol"], json!(160));
    assert!(value["now"].as_i64().expect("now") > 0);
    assert!(fixture.fetched_at().starts_with("2026-"));
    let symbols = symbols(&fixture);
    assert_eq!(symbols.len(), 14);
    for (symbol, name) in &symbols {
        assert!(!name.is_empty());
        assert!(fixture.frame(symbol, "D").is_some(), "{symbol} D 프레임");
        assert!(fixture.frame(symbol, "W").is_some(), "{symbol} W 프레임");
        let frame = fixture.frame(symbol, "D").expect("D");
        assert_eq!(frame["candles"].as_array().expect("candles").len(), 160);
        assert_eq!(frame["state"].as_array().expect("state").len(), 160);
        assert_eq!(frame["tf"], json!("D"));
        assert_eq!(frame["confirmed"], json!(true));
        assert_eq!(frame["marketSession"]["state"], json!("closed"));
    }
    // 개인 홈 경로·동결 자료 경로를 고정 자산에 넣지 않는다.
    let text = chart_ui::FIXTURE;
    assert!(!text.contains("/home/"));
    assert!(!text.contains("EXTERNAL_VOLUME_ID"));
    assert!(!text.contains("~"));
}

#[test]
fn daily_entry_slots_are_the_contract_output_verbatim() {
    let fixture = fixture();
    for (symbol, _) in symbols(&fixture) {
        let frame = fixture.frame(&symbol, "D").expect("D");
        let state = build_panel(&fixture, &symbol, "D", "F", "rsi")
            .expect("빌드")
            .expect("일봉 패널");
        let slots: BTreeMap<String, String> = state.slots().into_iter().collect();
        let contract = chart_entry_core::contract(
            frame,
            &json!({
                "symbol": symbol,
                "tf": "D",
                "selected": ["F"],
                "mode": "all",
                "maxAtr": 0.5,
                "historical": false,
                "enabled": true,
                "now": fixture.now(),
            }),
        )
        .expect("계약");
        for (slot, key) in [
            ("entryTitle", "label"),
            ("entryReason", "reason"),
            ("entrySetup", "setup"),
            ("entryDataDetails", "modeMessage"),
        ] {
            assert_eq!(
                slots.get(slot),
                contract[key].as_str().map(str::to_owned).as_ref(),
                "{symbol} {slot}는 contract.{key} 그대로여야 합니다"
            );
        }
        assert_eq!(slots["entryBasis"], contract["basis"].as_str().expect("basis"));
        // 종합판단 라벨은 원본 verdict.js 매핑(검증된 계약 출력 위의 규칙)에서 온다.
        let mapped = chart_ui::verdict::verdict_for(
            Some(&contract),
            false,
            None,
            None,
            chart_ui::verdict::PriceFormat::FmtP { symbol: &symbol },
        );
        assert_eq!(slots["verdictLabel"], mapped.label);
        assert_eq!(slots["verdictReason"], mapped.reason);
        assert_eq!(slots["verdictEvidence"], mapped.evidence_text);
        // 추격 주의선 숫자는 계약의 chaseLimit을 fmtP로만 표기한다.
        match contract["chaseLimit"].as_f64() {
            Some(limit) => {
                let expected = format!(
                    "추격 주의선 {} · 신호 {}봉 경과",
                    fmt::price(&symbol, Some(&json!(limit))),
                    contract["signalAge"].as_i64().expect("signalAge")
                );
                assert_eq!(slots["entryRisk"], expected);
            }
            None => assert_eq!(slots["entryRisk"], "추격 주의선 — 조건 대기"),
        }
    }
}

#[test]
fn observation_cards_are_the_observation_model_evidence() {
    let fixture = fixture();
    for (symbol, _) in symbols(&fixture) {
        let state = build_panel(&fixture, &symbol, "D", "F", "rsi")
            .expect("빌드")
            .expect("일봉 패널");
        let slots: BTreeMap<String, String> = state.slots().into_iter().collect();
        let model = chart_observation_core::observe_model(&json!({
            "st": observation_state(fixture.frame(&symbol, "D").expect("D")),
            "ctx": {
                "symbol": symbol,
                "timeframe": "D",
                "sourceVersion": chart_observation_core::source_version(false),
                "confirmed": true,
                "format": "chart",
            },
        }))
        .expect("관찰 모델");
        assert_eq!(slots["cardsHead"], format!("{} — 판단 근거", model.label));
        assert_eq!(slots["statusLine"], model.label);
        assert_eq!(slots["reasonLine"], model.reason);
        assert_eq!(slots["nextLine"], model.next);
        assert_eq!(slots["obsT"], model.label);
        assert_eq!(slots["obsR"], model.reason);
        assert_eq!(slots["obsN"], model.next);
        assert_eq!(state.cards.len(), model.evidence.len());
        let titles: Vec<&str> = state.cards.iter().map(|card| card.title.as_str()).collect();
        let expected: Vec<&str> = model.evidence.iter().map(|evidence| evidence.label.as_str()).collect();
        assert_eq!(titles, expected, "{symbol} 카드 순서·제목은 evidence 순서 그대로");
        for card in &state.cards {
            assert_eq!(
                card.rows.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(),
                vec!["관측값", "기준값", "연산", "결과", "기준봉", "역할"],
                "카드 상세 행 순서는 원본 evidenceCard와 같다"
            );
        }
        for evidence in &model.evidence {
            let card = state.cards.iter().find(|card| card.id == evidence.id).expect("카드");
            assert_eq!(card.badge, match (evidence.role, evidence.result) {
                ("decisive", "pass") => "충족",
                ("decisive", "fail") => "미충족",
                ("decisive", _) => "확인 불가",
                (_, "unknown") => "확인 불가",
                _ => "맥락",
            });
        }
    }
}

/// 원본 `buildObservationSeries`의 state 조립과 같은 순서. 테스트 입력 재현용.
fn observation_state(frame: &Value) -> Value {
    let candles = frame["candles"].as_array().expect("candles");
    let states = frame["state"].as_array().expect("state");
    let index = candles.len() - 1;
    let time = candles[index]["time"].clone();
    let mut state = states[index].as_object().cloned().expect("state 객체");
    state.insert("close".to_owned(), candles[index]["close"].clone());
    state.insert("volume".to_owned(), candles[index]["volume"].clone());
    state.insert("time".to_owned(), time.clone());
    for line in ["sma20", "sma60"] {
        let value = frame["lines"][line]
            .as_array()
            .and_then(|points| points.iter().find(|point| point["time"] == time))
            .and_then(|point| point.get("value"))
            .cloned()
            .unwrap_or(Value::Null);
        state.insert(line.to_owned(), value);
    }
    Value::Object(state)
}

#[test]
fn every_daily_case_is_deterministic() {
    let fixture = fixture();
    let first = cases(&fixture, "F", "rsi").expect("사례");
    let second = cases(&fixture, "F", "rsi").expect("사례");
    assert_eq!(first.len(), 14, "일봉 14종목");
    let first_json: Vec<String> = first.iter().map(|state| state.to_json().to_string()).collect();
    let second_json: Vec<String> = second.iter().map(|state| state.to_json().to_string()).collect();
    assert_eq!(first_json, second_json, "같은 입력 두 번 → 같은 패널 텍스트");
    for state in &first {
        assert_eq!(state.tf, "D");
        assert_eq!(AVAILABLE_PERIODS.contains(&"D"), true);
    }
}

#[test]
fn expected_panels_file_is_not_stale() {
    let fixture = fixture();
    let states = cases(&fixture, "F", "rsi").expect("사례");
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-panels.json"))
            .expect("기대 패널 파일"),
    )
    .expect("기대 패널 JSON");
    let cases_json: Vec<Value> = states.iter().map(|state| state.to_json()).collect();
    assert_eq!(expected["cases"], Value::Array(cases_json.clone()));
    assert_eq!(expected["schema"], json!("chart-ui/expected-panels@2"));
    for (case, state) in expected["cases"].as_array().expect("cases").iter().zip(states.iter()) {
        assert_eq!(case["symbol"], json!(state.symbol));
        assert_eq!(case["tf"], json!(state.tf));
    }
}

#[test]
fn unsupported_and_missing_periods_do_not_substitute_other_period_decisions() {
    let fixture = fixture();
    let (symbol, name) = symbols(&fixture).into_iter().next().expect("종목");
    // 주봉: 프레임은 있지만 검증된 legacy 일봉 진입 계약 범위 밖 → 미이식 표시.
    assert!(build_panel(&fixture, &symbol, "W", "F", "rsi").expect("빌드").is_none());
    let weekly: BTreeMap<String, String> = unsupported_slots(&symbol, &name, "W").into_iter().collect();
    assert_eq!(weekly["entryTitle"], "진입 판정 미이식 · 이 주기");
    assert!(weekly["entryReason"].contains("주봉 차트는 표시하지만"));
    for slot in weekly.values() {
        assert!(!slot.contains("추격 주의선 $"));
    }
    // 자료 없는 주기: 다른 주기 문구로 대신하지 않는다.
    let missing: BTreeMap<String, String> = unavailable_slots(&symbol, &name, "H", "F").into_iter().collect();
    assert_eq!(missing["entryTitle"], "자료 없음 · 판단 보류");
    assert_eq!(missing["reasonLine"], "다른 주기의 자료로 대신 판단하지 않아요.");
    for slot in missing.values() {
        assert!(!slot.contains("추격 주의선"));
        assert!(!slot.contains("판단 근거"));
    }
}

#[test]
fn slot_ids_are_unique_and_match_page_slots() {
    let fixture = fixture();
    let state = cases(&fixture, "F", "rsi").expect("사례").into_iter().next().expect("사례");
    let slots = state.slots();
    assert_eq!(slots.len(), 33);
    let mut ids: Vec<&str> = slots.iter().map(|(id, _)| id.as_str()).collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count, "슬롯 id 중복 없음");
    // web/index.html에 실제 슬롯이 있는지(정적 껍데기와 계약 일치).
    let page = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/index.html"))
        .expect("페이지");
    for (id, _) in slots {
        assert!(page.contains(&format!("id=\"{id}\"")), "페이지에 #{id} 슬롯이 있어야 합니다");
    }
}

#[test]
fn timeframe_words_and_period_notes_are_honest() {
    assert_eq!(fmt::price("AAPL", Some(&json!(326.18))), "$326.18");
    let note = chart_ui::panels::period_note("H");
    assert!(note.starts_with("4시간봉 자료 없음"));
    assert!(note.contains("일봉·주봉"));
    let (pressed, disabled) = chart_ui::panels::period_state("D", "W");
    assert_eq!((pressed.as_str(), disabled.as_str()), ("false", "false"));
    assert_eq!(chart_ui::panels::period_state("H", "D").1, "true");
}

#[test]
fn indicator_variants_match_expected_file() {
    let fixture = fixture();
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-panels.json"))
            .expect("기대 패널"),
    )
    .expect("JSON");
    let variants = expected["indicatorVariants"].as_array().expect("variants");
    assert_eq!(variants.len(), 14 * 6, "14종목 × 6지표");
    for variant in variants {
        let symbol = variant["symbol"].as_str().expect("symbol");
        let kind = variant["kind"].as_str().expect("kind");
        let frame = fixture.frame(symbol, "D").expect("프레임");
        let indicator = chart_ui::stage2::build_indicator(frame, kind, symbol);
        assert_eq!(
            serde_json::to_value(indicator.to_json()).expect("json"),
            variant["indicator"],
            "{symbol}/{kind}"
        );
    }
}

#[test]
fn verdict_cases_match_expected_file() {
    let cases: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/verdict-cases.json"))
            .expect("판단 케이스"),
    )
    .expect("JSON");
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-panels.json"))
            .expect("기대 패널"),
    )
    .expect("JSON");
    let mut by_name = BTreeMap::new();
    for case in expected["verdictCases"].as_array().expect("cases") {
        by_name.insert(case["name"].as_str().expect("name").to_owned(), case.clone());
    }
    let inputs = cases["cases"].as_array().expect("inputs");
    assert_eq!(inputs.len(), by_name.len(), "판단 케이스 수");
    for case in inputs {
        let name = case["name"].as_str().expect("name");
        let symbol = case["symbol"].as_str().expect("symbol");
        let input = &case["input"];
        let entry = input.get("entry").filter(|value| !value.is_null());
        let historical = input["historical"].as_bool().unwrap_or(false);
        let last_error = input.get("lastError").filter(|value| !value.is_null());
        let market = input.get("market").filter(|value| !value.is_null());
        let fallback = chart_ui::verdict::verdict_for(
            entry,
            historical,
            last_error,
            market,
            chart_ui::verdict::PriceFormat::Fallback,
        );
        let fmtp = chart_ui::verdict::verdict_for(
            entry,
            historical,
            last_error,
            market,
            chart_ui::verdict::PriceFormat::FmtP { symbol },
        );
        let expected_case = by_name.get(name).expect("케이스");
        assert_eq!(fallback.to_json(), expected_case["fallback"], "{name} fallback");
        assert_eq!(fmtp.to_json(), expected_case["fmtp"], "{name} fmtp");
    }
}

#[test]
fn stage2_uses_verified_crate_outputs() {
    let fixture = fixture();
    let value: Value = serde_json::from_str(chart_ui::FIXTURE).expect("JSON");
    for symbol in value["symbols"].as_array().expect("symbols") {
        let code = symbol["symbol"].as_str().expect("symbol");
        let low = &symbol["lowEntry"];
        assert!(!low["panel"].is_null(), "{code}: low-entry 패널 출력이 있어야 합니다");
        let request = &low["request"];
        assert_eq!(request["selected"], json!(["R", "H"]));
        assert_eq!(request["maxAtr"], json!(0.5));
        assert_eq!(request["enabled"], json!(true));
        assert_eq!(request["choice"], json!("auto"));
        assert!(request["now"].as_i64().expect("now") > 0);
        let state = build_panel(&fixture, code, "D", "F", "rsi").expect("빌드").expect("일봉");
        let stage2 = state.stage2.expect("2단계 패널");
        assert!(stage2.low.has_model);
        assert_eq!(stage2.low.facts.len(), 4);
        assert_eq!(stage2.low.evidence.len(), 11);
        assert_eq!(stage2.volume.rows.len(), 12);
        assert!(stage2.volume.summary.contains("거래 집중 추정 구간"));
        assert_eq!(stage2.verdict.evidence_text, "");
    }
}

/// `chart-calc-core`(2,623/2,623 원본 대조)의 P5 지표표와 `produce` state를
/// 같은 고정 자료 입력으로 교차 검산한다.
///
/// 두 crate는 **반올림 규칙이 다르다**: produce는 CPython `round(float, n)`(Rust
/// 10진 서식 후 재해석)을, calc-core P5는 numpy `np_round`(`x*10^n` 이진 곱 후
/// round_ties_even)를 원본 대조로 고정했다. 따라서 **수치 필드의 교차 0 비교는
/// 두 crate의 계약상 성립하지 않는다**. 대신 반올림이 없는 신호 문자열
/// (`sigA`·`sigB`·`sigC`·`sigF`)과 날짜·평가 구간을 허용오차 0으로 단언하고,
/// 수치 필드의 차이 건수는 출력해 기록한다(규칙이 다른 값을 0으로 맞추지 않는다).
#[test]
fn calc_core_p5_cross_checks_rounding_contract() {
    let fixture = fixture();
    let mut differences = BTreeMap::new();
    for (symbol, _) in symbols(&fixture) {
        let frame = fixture.frame(&symbol, "D").expect("D");
        let candles = frame["candles"].as_array().expect("candles");
        let values = |key: &str| -> Vec<Value> {
            candles.iter().map(|candle| candle[key].clone()).collect()
        };
        let request = json!({
            "op": "p5",
            "dates": candles.iter().map(|candle| candle["time"].clone()).collect::<Vec<_>>(),
            "close": values("close"),
            "high": values("high"),
            "low": values("low"),
            "volume": values("volume"),
            "gate": true,
            "evalStart": "2022-09-01",
        });
        let table = chart_calc_core::execute(&request).expect("calc-core P5");
        let rows = table.as_array().expect("rows");
        assert_eq!(rows.len(), candles.len(), "{symbol}: 행 수");
        let produced = chart_entry_core::producer::produce(
            &candles
                .iter()
                .map(|candle| chart_entry_core::Bar {
                    time: candle["time"].as_str().expect("time").to_owned(),
                    open: candle["open"].as_f64().expect("open"),
                    high: candle["high"].as_f64().expect("high"),
                    low: candle["low"].as_f64().expect("low"),
                    close: candle["close"].as_f64().expect("close"),
                    volume: candle["volume"].as_f64().expect("volume"),
                })
                .collect::<Vec<_>>(),
        );
        assert_eq!(produced["candles"], Value::Array(candles.clone()), "{symbol}: produce 반복 실행");
        let state = produced["state"].as_array().expect("state");
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(row["date"], candles[index]["time"], "{symbol}/{index}: 날짜");
            // 반올림 없는 신호 문자열은 두 crate가 같은 계약으로 계산해야 한다.
            for key in ["sigA", "sigB", "sigC", "sigF"] {
                assert_eq!(
                    row[key], state[index][key],
                    "{symbol}/{index}: {key} 신호가 다릅니다"
                );
            }
            assert_eq!(
                row["in_eval"],
                json!(candles[index]["time"].as_str().expect("date") >= "2022-09-01"),
                "{symbol}/{index}: in_eval"
            );
            for (table_key, state_key) in [
                ("rsi14", "rsi14"),
                ("atr14", "atr14"),
                ("vol_ratio", "vol_ratio"),
                ("don_hi20", "don_hi"),
                ("don_lo10", "don_lo"),
            ] {
                let left = chart_calc_core::number(&row[table_key]).expect("calc-core 수");
                let right = state[index][state_key].as_f64();
                let counts = differences.entry(state_key.to_owned()).or_insert(0usize);
                if left.is_nan() || right.is_none() {
                    if !(left.is_nan() && right.is_none()) {
                        *counts += 1;
                    }
                    continue;
                }
                if left != right.expect("finite") {
                    *counts += 1;
                }
            }
        }
    }
    let total: usize = differences.values().sum();
    println!(
        "calc-core P5 vs produce state np_round 차이(건): {differences:?} / 합계 {total} (반올림 규칙 차이, 통과 판정 아님)"
    );
}


#[test]
fn stage3_expected_file_is_not_stale() {
    let fixtures = chart_ui::stage3::parse_fixtures();
    let state = chart_ui::stage3::build_stage3(&fixtures, "005930.KS", "D");
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-stage3.json"))
            .expect("3단계 기대값"),
    )
    .expect("JSON");
    assert_eq!(expected["pattern"]["status"], json!(state.pattern.status));
    assert_eq!(expected["pattern"]["levels"], Value::Array(state.pattern.levels_raw.clone()));
    assert_eq!(expected["pattern"]["events"], Value::Array(state.pattern.events_raw.clone()));
    assert_eq!(expected["pattern"]["eventTexts"], serde_json::to_value(&state.pattern.events).expect("json"));
    assert_eq!(expected["pattern"]["overlays"], Value::Array(state.pattern.overlays.clone()));
    assert_eq!(expected["structure"]["cardLines"], serde_json::to_value(&state.structure.card_lines).expect("json"));
    assert_eq!(expected["structure"]["patterns"], Value::Array(state.structure.patterns_raw.clone()));
    assert_eq!(expected["monitor"]["rows"], Value::Array(state.monitor.rows.iter().map(|row| json!({"symbol": row.symbol, "name": row.name, "label": row.label, "title": row.title})).collect()));
    assert_eq!(expected["help"]["terms"], serde_json::to_value(chart_ui::help_text::HELP_TERMS.iter().map(|(term, description)| json!([term, description])).collect::<Vec<_>>()).expect("json"));
    assert_eq!(expected["help"]["chartTerms"], serde_json::to_value(chart_ui::help_text::CHART_TERMS.iter().map(|(kind, text)| json!([kind, text])).collect::<Vec<_>>()).expect("json"));
    assert_eq!(expected["help"]["breakoutHelp"], json!(chart_ui::help_text::BREAKOUT_HELP));
}

#[test]
fn stage3_overlay_schema_is_public_frame_input_only() {
    let fixtures = chart_ui::stage3::parse_fixtures();
    let overlays = chart_ui::stage3::build_overlays(&fixtures);
    assert_eq!(overlays.len(), 5);
    for overlay in &overlays {
        let body = overlay.as_object().expect("도형 객체");
        let kind = body.get("type").and_then(Value::as_str).expect("type");
        assert!(matches!(kind, "polyline" | "polygon"), "지원 도형만: {kind}");
        if kind == "polygon" {
            assert!(body.get("hatch").is_some(), "패턴 폴리곤은 hatch를 가진다");
        }
        let points = body.get("points").and_then(Value::as_array).expect("points");
        assert!(!points.is_empty());
        assert!(points.len() <= 512);
    }
}

#[test]
fn stage4_watchlist_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-stage4.json"))
            .expect("4단계 기대값"),
    )
    .expect("JSON");
    let mut state = chart_ui::watchlist::WatchState::new_default("id-1");
    assert_eq!(expected["watchlist"]["initialNormalized"], json!(state.normalized_storage_json()));
    state.add_group("테스트", "id-2").expect("그룹");
    state.add_symbol("005930.KS", "삼성전자").expect("종목");
    assert_eq!(expected["watchlist"]["afterOpsNormalized"], json!(state.normalized_storage_json()));
    assert_eq!(expected["watchlist"]["storageKey"], json!(chart_ui::watchlist::STORAGE_KEY));
    assert_eq!(expected["watchlist"]["corruptedMessage"], json!(chart_ui::watchlist::CORRUPTED_MESSAGE));
    assert_eq!(expected["research"]["offline"], json!(chart_ui::help_text::RESEARCH_OFFLINE));
    assert_eq!(expected["watchlist"]["groups"], json!(["관심 종목", "테스트"]));
    assert_eq!(expected["watchlist"]["rows"], json!([{"name": "삼성전자", "symbol": "005930.KS"}]));
}

#[test]
fn stage7_sector_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-sector.json"))
            .expect("7단계 기대값"),
    )
    .expect("JSON");
    let fixtures: Value = serde_json::from_str(chart_ui::sector::SECTOR_FIXTURES).expect("섹터 픽스처");
    let list = chart_ui::sector::build_list(fixtures.get("catalog"), fixtures.get("overview"), "");
    assert_eq!(expected["list"]["basis"], json!(list.basis));
    assert_eq!(expected["list"]["quick"], json!(list.quick));
    assert_eq!(expected["list"]["notice"], json!(list.notice));
    assert_eq!(
        expected["list"]["rows"],
        json!(list.rows.iter().map(|row| json!({
            "nodeId": row.node_id, "class": row.class, "button": row.button,
            "aria": row.aria, "status": row.status, "extra": row.extra,
        })).collect::<Vec<_>>())
    );
    let detail = chart_ui::sector::build_detail(fixtures.get("node").expect("node")).expect("상세");
    assert_eq!(expected["detail"]["title"], json!(detail.title));
    assert_eq!(expected["detail"]["breadcrumb"], json!(detail.breadcrumb));
    assert_eq!(expected["detail"]["basis"], json!(detail.basis));
    assert_eq!(expected["detail"]["metrics"], json!(detail.metrics));
    assert_eq!(expected["detail"]["etfStatus"], json!(detail.etf_status));
    assert_eq!(expected["detail"]["etfMetrics"], json!(detail.etf_metrics));
    assert_eq!(expected["detail"]["etfTitle"], json!(detail.etf_title));
    assert_eq!(expected["detail"]["etfHidden"], json!(detail.etf_hidden));
    assert_eq!(expected["detail"]["groups"], json!(detail.groups));
    assert_eq!(expected["unavailable"], json!(chart_ui::sector::unavailable_text()));
}

#[test]
fn stage8a_screener_model_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-screener-model.json"))
            .expect("8a 기대값"),
    )
    .expect("JSON");
    assert_eq!(expected["modelVersion"], json!(chart_ui::screener_model::MODEL_VERSION));
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/screener-model-fixtures.json"))
            .expect("8a 픽스처"),
    )
    .expect("JSON");
    let assets = fixtures["assets"].as_array().cloned().unwrap_or_default();
    let mut case_rows = Vec::new();
    let mut expected_cases = Vec::new();
    for case in fixtures["cases"].as_array().cloned().unwrap_or_default() {
        let asset = case
            .get("asset")
            .and_then(Value::as_i64)
            .and_then(|index| assets.get(index as usize).cloned());
        let row = case.get("row").filter(|value| !value.is_null()).cloned();
        let filters = case.get("filters").cloned();
        let settings = case.get("settings").cloned();
        let stub = case.get("stub").cloned().unwrap_or(json!({}));
        let throwing = stub.get("throw").and_then(Value::as_bool) == Some(true);
        let mut evaluate_entry = move |_context: chart_ui::screener_model::EntryContext| {
            if throwing {
                return None;
            }
            let decision = stub.get("setupDecision").cloned().unwrap_or(json!({"code": "candidate"}));
            Some(chart_ui::screener_model::EntryDecision {
                code: decision.get("code").and_then(Value::as_str).unwrap_or("candidate").to_owned(),
                label: decision.get("label").and_then(Value::as_str).map(str::to_owned),
                reason: decision.get("reason").and_then(Value::as_str).map(str::to_owned),
            })
        };
        let result = chart_ui::screener_model::evaluate(
            asset.as_ref(), row.as_ref(), filters.as_ref(), settings.as_ref(), &mut evaluate_entry,
            Some(1_796_342_400_000.0),
        );
        let has_identity = result.get("decisionIdentity").is_some();
        if case.get("name").and_then(Value::as_str).is_some_and(|name| name.starts_with("asset-")) {
            case_rows.push(result.clone());
        }
        expected_cases.push(json!({
            "name": case.get("name"),
            "keys": chart_ui::screener_model::output_keys(has_identity),
            "result": result,
        }));
    }
    fn normalize_js_numbers(value: Value) -> Value {
        match value {
            Value::Array(items) => Value::Array(items.into_iter().map(normalize_js_numbers).collect()),
            Value::Object(map) => Value::Object(map.into_iter().map(|(key, value)| (key, normalize_js_numbers(value))).collect()),
            Value::Number(number) => match number.as_f64() {
                Some(float) if float.is_finite() && float.fract() == 0.0 && float.abs() < 1e15 => json!(float as i64),
                _ => Value::Number(number),
            },
            other => other,
        }
    }
    assert_eq!(
        expected["cases"],
        normalize_js_numbers(json!(expected_cases)),
        "스크리너 모델 기대값이 낡았습니다"
    );
    let sort_rows = fixtures["sortRows"].as_array().cloned().unwrap_or_default();
    let sorts: Vec<Value> = fixtures["sorts"].as_array().cloned().unwrap_or_default().iter().map(|item| {
        let key = item.get("key").and_then(Value::as_str).unwrap_or("symbol");
        let direction = item.get("direction").and_then(Value::as_str).unwrap_or("asc");
        json!({
            "key": key, "direction": direction,
            "symbols": chart_ui::screener_model::sort_rows(&sort_rows, key, direction).iter().map(|row| row.get("symbol").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(),
        })
    }).collect();
    assert_eq!(expected["sorts"], normalize_js_numbers(json!(sorts)));
    assert_eq!(
        expected["viewCounts"],
        normalize_js_numbers(chart_ui::screener_model::view_counts(&case_rows))
    );
}

#[test]
fn stage8b_screener_panel_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-screener-panel.json"))
            .expect("8b 기대값"),
    )
    .expect("JSON");
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/screener-panel-fixtures.json"))
            .expect("8b 픽스처"),
    )
    .expect("JSON");
    let settings = json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
    let filters = json!({"trend": true, "volumeMin": Value::Null, "strategy": "any"});
    let now = 1_796_342_400_000.0_f64;
    let normal_frames = json!({"rows": fixtures["rows"], "checkedAt": fixtures["checkedAt"]});
    let empty_frames = json!({"rows": [], "checkedAt": fixtures["checkedAt"]});
    let normal = chart_ui::screener_panel::build(
        &settings, Some(&normal_frames), false, None, now, &filters, None, "volumeRatio", "desc",
    );
    let empty = chart_ui::screener_panel::build(
        &settings, Some(&empty_frames), false, None, now, &filters, None, "volumeRatio", "desc",
    );
    let offline = chart_ui::screener_panel::build(&settings, None, true, None, now, &filters, None, "volumeRatio", "desc");
    assert_eq!(expected["states"]["normal"]["status"], json!(normal.status));
    assert_eq!(expected["states"]["normal"]["options"], json!(normal.options));
    assert_eq!(expected["states"]["normal"]["tableHidden"], json!(false));
    assert_eq!(expected["states"]["normal"]["rows"].as_array().map(Vec::len), Some(normal.rows.len()));
    assert_eq!(expected["states"]["normal"]["rows"][0]["cells"][0]["text"], json!(normal.rows[0].price));
    assert_eq!(expected["states"]["normal"]["rows"][0]["cells"][3]["small"], json!(normal.rows[0].verdict_small));
    assert_eq!(expected["states"]["empty"]["status"], json!(empty.status));
    assert_eq!(expected["states"]["empty"]["rows"].as_array().map(Vec::len), Some(empty.rows.len()));
    assert_eq!(expected["states"]["offline"]["notice"]["text"], json!(offline.notice));
    assert_eq!(expected["states"]["offline"]["tableHidden"], json!(offline.table_hidden));
}

#[test]
fn stage8d_research_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-research.json"))
            .expect("8d 기대값"),
    )
    .expect("JSON");
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/research-fixtures.json"))
            .expect("8d 픽스처"),
    )
    .expect("JSON");
    let normal = chart_ui::research::build(fixtures.get("normal"), true, "builtin");
    assert_eq!(expected["states"]["normal"]["status"], json!(normal.status));
    assert_eq!(expected["states"]["normal"]["asOf"], json!(normal.as_of));
    assert_eq!(expected["states"]["normal"]["metrics"].as_array().map(Vec::len), Some(normal.metrics.len()));
    assert_eq!(expected["states"]["normal"]["paths"].as_array().map(Vec::len), Some(normal.paths.len()));
    assert_eq!(expected["states"]["normal"]["hint"], json!(normal.hint));
    assert_eq!(expected["states"]["normal"]["sources"], json!(normal.sources));
    let empty = chart_ui::research::build(fixtures.get("empty"), true, "builtin");
    assert_eq!(expected["states"]["empty"]["status"], json!(empty.status));
    let offline = chart_ui::research::build(None, false, "builtin");
    assert_eq!(expected["states"]["offline"]["status"], json!(offline.status));
    assert_eq!(expected["states"]["loadingStatus"], json!(chart_ui::research::loading("005930.KS").status));
}

#[test]
fn stage8e_prepare_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-screener-prepare.json"))
            .expect("8e 기대값"),
    )
    .expect("JSON");
    let settings = json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
    let filters = json!({"trend": true, "volumeMin": Value::Null, "strategy": "any"});
    let empty_frames = json!({"rows": [], "checkedAt": "2026-12-03T00:00:00+00:00"});
    let view = chart_ui::screener_panel::build(
        &settings, Some(&empty_frames), false, None, 1_796_342_400_000.0, &filters, Some("pending"), "volumeRatio", "desc",
    );
    assert_eq!(expected["states"]["busy409"]["after"]["rowCells"].as_array().map(Vec::len), Some(view.rows.len()));
    assert_eq!(expected["states"]["success"]["after"]["rowCells"].as_array().map(Vec::len), Some(view.rows.len() - 1));
    assert_eq!(expected["states"]["busy409"]["after"]["notice"], json!("AEHR · 이미 자료를 확인 중이에요. 잠시 후 다시 눌러 주세요."));
    assert_eq!(expected["states"]["unavailable503"]["after"]["notice"], json!("AEHR · 일봉 확인을 마치지 못했어요. 기존 결과를 유지합니다."));
    assert_eq!(expected["states"]["busy"]["during"]["tableBusy"], json!("true"));
}

#[test]
fn stage8g_screener_review_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-screener-review.json"))
            .expect("8g 기대값"),
    )
    .expect("JSON");
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/screener-panel-fixtures.json"))
            .expect("8g 픽스처"),
    )
    .expect("JSON");
    let settings = json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
    let filters = json!({"trend": true, "volumeMin": Value::Null, "strategy": "any"});
    let raw = fixtures["rows"].as_array().and_then(|rows| rows.first()).cloned();
    let record = chart_ui::screener_panel::derive_single(
        ("AEHR", "Aehr Test Systems", "stock"), raw.as_ref(), &settings, 1_796_342_400_000.0, &filters,
    );
    let frame = record.get("reviewFrame").cloned().expect("reviewFrame");
    let view = chart_ui::screener_panel::review_view("Aehr Test Systems", &frame).expect("복기 표시");
    assert_eq!(expected["review"]["basisLine"]["text"], json!(view.basis_line));
    assert_eq!(expected["review"]["pastText"]["text"], json!(view.past_text));
    assert_eq!(expected["review"]["statusLine"]["text"], json!(view.status_line));
    assert_eq!(expected["review"]["reasonLine"]["text"], json!(view.reason_line));
    assert_eq!(expected["review"]["nextLine"]["text"], json!(view.next_line));
    assert_eq!(expected["review"]["openScreener"]["text"], json!(view.open_label));
    assert_eq!(expected["geometry"]["basis"], json!(view.basis));
    assert_eq!(expected["geometry"]["basisIndex"], json!(view.basis_index));
    assert_eq!(expected["geometry"]["basisClose"], json!(view.basis_close));
    assert_eq!(expected["geometry"]["candleCount"], json!(view.candle_count));
    assert_eq!(expected["geometry"]["lines"], json!(view.lines));
    assert_eq!(expected["geometry"]["marks"], json!(view.marks));
}

#[test]
fn stage8h_research_more_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-research-more.json"))
            .expect("8h 기대값"),
    )
    .expect("JSON");
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/research-fixtures.json"))
            .expect("8h 픽스처"),
    )
    .expect("JSON");
    let normal = chart_ui::research::build(fixtures.get("normal"), true, "builtin");
    let absent = chart_ui::research::build(fixtures.get("normal_absent"), true, "builtin");
    assert_eq!(expected["states"]["normal"]["marketHidden"], json!(normal.market_hidden));
    assert_eq!(expected["states"]["normal"]["chips"].as_array().map(Vec::len), Some(normal.market.len()));
    assert_eq!(expected["states"]["normal"]["zoneHidden"], json!(normal.zone_hidden));
    assert_eq!(expected["states"]["normal"]["zoneLines"], json!(normal.zone_lines));
    assert_eq!(expected["states"]["normal"]["zoneHints"], json!(normal.zone_hints));
    assert_eq!(expected["states"]["absent"]["marketHidden"], json!(absent.market_hidden));
    assert_eq!(expected["states"]["absent"]["zoneHidden"], json!(absent.zone_hidden));
}

#[test]
fn stage8i_research_scenarios_expected_is_not_stale() {
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/expected-research-scenarios.json"))
            .expect("8i 기대값"),
    )
    .expect("JSON");
    let fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/verification/research-fixtures.json"))
            .expect("8i 픽스처"),
    )
    .expect("JSON");
    let normal = chart_ui::research::build(fixtures.get("normal"), true, "builtin");
    let absent = chart_ui::research::build(fixtures.get("normal_absent"), true, "builtin");
    assert_eq!(expected["states"]["normal"]["scenariosHidden"], json!(normal.scenarios_hidden));
    assert_eq!(expected["states"]["normal"]["scenariosNote"], json!(normal.scenarios_note));
    assert_eq!(expected["states"]["normal"]["scenarios"].as_array().map(Vec::len), Some(normal.scenarios.len()));
    assert_eq!(expected["states"]["normal"]["scenarios"][0]["details"], json!(normal.scenarios[0].details));
    assert_eq!(expected["states"]["normal"]["historyHidden"], json!(normal.history_hidden));
    assert_eq!(expected["states"]["normal"]["historyLines"], json!(normal.history_lines));
    assert_eq!(expected["states"]["absent"]["historyHidden"], json!(absent.history_hidden));
}
