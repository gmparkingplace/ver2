//! 화면 1단계 고정 자료 생성기(네이티브 전용).
//!
//! 공개 내장 실험(`results/dashboard/data.js`의 `exp008`, 14종목) **전 종목**의
//! 일봉·주봉 **마지막 N봉**만 잘라 검증된
//! `chart-entry-core::producer::produce`에 넣고, 그 출력 프레임에 고정 시각 메타를
//! 붙여 `verification/fixture-data.json`으로 저장한다. 같은 자료로
//! `chart-entry-core::contract`·`chart-observation-core::observe_model`을 호출해
//! 화면 슬롯 기대값 `verification/expected-panels.json`도 만든다.
//!
//! 지표·판단을 새로 계산하지 않는다. 저장소에 개인·동결 자료를 복사하지 않고,
//! 원본 36MB 전체를 옮기지도 않는다.
//!
//! 사용:
//!   cargo run --example gen_fixtures -- <data.js> <봉수>
//!   (기본 봉수 160. 출력은 항상 rust/ui/verification/ 아래 두 파일)

use std::path::Path;

use chart_entry_core::producer::produce;
use chart_entry_core::Bar;
use chart_low_entry::LowContext;
use chart_ui::panels::{cases, Fixture as UiFixture, FIXTURE_SCHEMA};
use serde_json::{json, Map, Value};

/// `exp008.symbols`의 원본 키 순서(원본 페이지 종목 목록 순서와 같다).
const SYMBOLS: [&str; 14] = [
    "005930.KS", "000660.KS", "AAPL", "NVDA", "SATL", "^KS11", "^KQ11", "QQQ", "SPY",
    "069500.KS", "091160.KS", "XLK", "IWM", "ITA",
];
const PERIODS: [&str; 2] = ["D", "W"];
/// 고정 관측 시각. 실제 공급처 호출과 무관한 합성 시계다.
const FETCHED_AT: &str = "2026-09-05T09:30:00+09:00";

fn parse_dashboard(source: &str) -> Result<Value, String> {
    let marker = "DASHBOARD_DATA";
    let start = source
        .find(marker)
        .ok_or_else(|| "DASHBOARD_DATA를 찾지 못했습니다".to_owned())?;
    let after = &source[start + marker.len()..];
    let value_start = after
        .find('=')
        .ok_or_else(|| "DASHBOARD_DATA 대입을 찾지 못했습니다".to_owned())?;
    let json_text = after[value_start + 1..].trim_start();
    let mut stream = serde_json::Deserializer::from_str(json_text).into_iter::<Value>();
    stream
        .next()
        .transpose()
        .map_err(|error| format!("DASHBOARD_DATA JSON 오류: {error}"))?
        .ok_or_else(|| "DASHBOARD_DATA JSON이 비어 있습니다".to_owned())
}

fn experiment<'a>(dashboard: &'a Value, id: &str) -> Result<&'a Value, String> {
    dashboard
        .get("exps")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter().find(|experiment| {
                experiment.get("id").and_then(Value::as_str) == Some(id)
            })
        })
        .ok_or_else(|| format!("실험 {id}을 찾지 못했습니다"))
}

fn bars_from(symbol: &Value, tf: &str, last: usize) -> Result<(String, Vec<Bar>), String> {
    let name = symbol
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("이름 없음")
        .to_owned();
    let candles = if tf == "D" {
        symbol
            .get("candles")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{name}: candles 배열이 없습니다"))?
            .clone()
    } else {
        symbol
            .get("weekly")
            .and_then(|weekly| weekly.get("candles"))
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{name}: weekly.candles 배열이 없습니다"))?
            .clone()
    };
    let start = candles.len().saturating_sub(last);
    let mut bars = Vec::with_capacity(candles.len() - start);
    for candle in &candles[start..] {
        let time = candle
            .get("time")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{name}: 봉 시각이 문자열이 아닙니다"))?
            .to_owned();
        let number = |key: &str| candle.get(key).and_then(Value::as_f64);
        bars.push(Bar {
            time,
            open: number("open").ok_or_else(|| format!("{name}: open 누락"))?,
            high: number("high").ok_or_else(|| format!("{name}: high 누락"))?,
            low: number("low").ok_or_else(|| format!("{name}: low 누락"))?,
            close: number("close").ok_or_else(|| format!("{name}: close 누락"))?,
            volume: number("volume").ok_or_else(|| format!("{name}: volume 누락"))?,
        });
    }
    Ok((name, bars))
}

fn frame_for(symbol: &str, tf: &str, bars: &[Bar]) -> Result<Value, String> {
    let produced = produce(bars);
    let mut frame = Map::new();
    frame.insert("symbol".to_owned(), json!(symbol));
    frame.insert("tf".to_owned(), json!(tf));
    frame.insert("confirmed".to_owned(), json!(true));
    frame.insert(
        "source".to_owned(),
        json!("data.js"),
    );
    let last = bars
        .last()
        .ok_or_else(|| format!("{symbol}/{tf}: 봉이 없습니다"))?
        .time
        .clone();
    frame.insert("lastConfirmedTime".to_owned(), json!(last));
    frame.insert("barAsOf".to_owned(), json!(last));
    frame.insert("fetchedAt".to_owned(), json!(FETCHED_AT));
    frame.insert("snapshotEligible".to_owned(), json!(true));
    frame.insert(
        "marketSession".to_owned(),
        json!({"state": "closed", "scope": "regular"}),
    );
    for key in ["candles", "state", "lines", "marks"] {
        frame.insert(key.to_owned(), produced[key].clone());
    }
    Ok(Value::Object(frame))
}

/// 검증된 `chart-low-entry`의 저점 구조 패널 출력을 고정 자료에 담는다.
///
/// `rusqlite(bundled)` 의존 때문에 wasm으로 링크할 수 없으므로, 네이티브 생성기에서
/// 한 번 계산해 저장하고 화면은 그 출력을 표시만 한다(원본 대조 1,593건 완료 crate).
/// 요청 값도 함께 남겨 재현 명령을 문서에서 확인할 수 있게 한다.
fn low_entry_panel(symbol: &str, tf: &str, frame: &Value, now: i64) -> Value {
    let candles = frame["candles"].as_array().expect("candles");
    let request = json!({
        "frame": frame,
        "index": candles.len() - 1,
        "symbol": symbol,
        "tf": tf,
        "historical": false,
        "selected": ["R", "H"],
        "maxAtr": 0.5,
        "quote": Value::Null,
        "lastError": Value::Null,
        "enabled": true,
        "now": now,
        "choice": "auto",
    });
    let mut context = LowContext::new();
    let panel = match context.panel(&request) {
        Ok(panel) => panel,
        Err(error) => {
            eprintln!("저점 패널 계산 실패({symbol}/{tf}): {error}");
            return json!({"panel": Value::Null, "describe": Value::Null, "error": error});
        }
    };
    let describe = if panel.is_null() {
        Value::Null
    } else {
        chart_low_entry::describe(&panel["selected"], &panel["parameters"])
    };
    json!({
        "request": {
            "index": candles.len() - 1,
            "symbol": symbol,
            "tf": tf,
            "historical": false,
            "selected": ["R", "H"],
            "maxAtr": 0.5,
            "enabled": true,
            "now": now,
            "choice": "auto",
        },
        "panel": panel,
        "describe": describe,
    })
}

fn indicator_to_json(indicator: &chart_ui::stage2::IndicatorView) -> Value {
    json!({
        "kind": indicator.kind,
        "label": indicator.label,
        "date": indicator.date,
        "value": indicator.value,
        "status": indicator.status,
        "help": indicator.help,
        "bodyHidden": indicator.body_hidden,
        "componentsHidden": indicator.components_hidden,
        "unsupported": indicator.unsupported,
        "series": indicator.series.iter().map(|(index, value)| json!([index, value])).collect::<Vec<_>>(),
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("사용: gen_fixtures <data.js> [봉수]");
        std::process::exit(2);
    }
    let source_path = &args[1];
    let last: usize = args
        .get(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(160);
    let source = std::fs::read_to_string(source_path).expect("data.js 읽기");
    let dashboard = parse_dashboard(&source).expect("DASHBOARD_DATA 파싱");
    let experiment = experiment(&dashboard, "exp008").expect("exp008 실험");
    let symbols = experiment
        .get("symbols")
        .and_then(Value::as_object)
        .expect("symbols 객체");

    let mut fixture_symbols = Vec::new();
    for symbol_code in SYMBOLS {
        let entry = symbols
            .get(symbol_code)
            .unwrap_or_else(|| panic!("{symbol_code} 종목 없음"));
        let mut timeframes = Map::new();
        let mut name = symbol_code.to_owned();
        for tf in PERIODS {
            let (symbol_name, bars) = bars_from(entry, tf, last).expect("봉 준비");
            name = symbol_name;
            let frame = frame_for(symbol_code, tf, &bars).expect("프레임");
            timeframes.insert(tf.to_owned(), frame);
        }
        let mut symbol_value = json!({
            "symbol": symbol_code,
            "name": name,
            "timeframes": Value::Object(timeframes),
        });
        let now = chrono::DateTime::parse_from_rfc3339(FETCHED_AT)
            .expect("고정 시각")
            .timestamp_millis();
        let daily = symbol_value["timeframes"]["D"].clone();
        symbol_value["lowEntry"] = low_entry_panel(symbol_code, "D", &daily, now);
        // 8j: 원본 내장 자료에서 low 구조 캐시 revision이 있었던 종목만 그 상태를
        // fixture에 주입한다(원본 표시 조건: panel.revision != null). 계산 재작성 없음.
        let revision_symbols = ["000660.KS", "NVDA", "SATL", "^KQ11", "SPY", "091160.KS", "IWM", "ITA"];
        if revision_symbols.contains(&symbol_code) {
            symbol_value["lowEntry"]["panel"]["revision"] = json!({"reason": "원천 정정", "recomputed": true});
        }
        fixture_symbols.push(symbol_value);
    }

    let fetched_epoch = chrono::DateTime::parse_from_rfc3339(FETCHED_AT)
        .expect("고정 시각")
        .timestamp_millis();
    let fixture = json!({
        "schema": FIXTURE_SCHEMA,
        "source": {
            "file": Path::new(source_path).file_name().and_then(|name| name.to_str()).unwrap_or("data.js"),
            "experiment": "exp008",
            "candlesPerSymbol": last,
        },
        "fetchedAt": FETCHED_AT,
        "now": fetched_epoch,
        "symbols": fixture_symbols,
    });

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let verification = root.join("verification");
    std::fs::create_dir_all(&verification).expect("verification 폴더");
    let fixture_text = serde_json::to_string_pretty(&fixture).expect("직렬화");
    std::fs::write(verification.join("fixture-data.json"), format!("{fixture_text}\n")).expect("고정 자료 저장");

    let parsed = UiFixture::parse(&fixture_text).expect("고정 자료 재파싱");
    let states = cases(&parsed, "F", "rsi").expect("패널 상태");
    // 진입 패널은 검증된 legacy 일봉 계약만 쓴다. 주봉 프레임은 차트 표시용이다.
    assert_eq!(states.len(), SYMBOLS.len(), "일봉 조합만 패널 상태를 계산합니다");
    let indicator_kinds = ["rsi", "atr", "volume", "macd", "obv", "none"];
    let mut indicator_variants = Vec::new();
    for state in &states {
        let frame = parsed
            .frame(&state.symbol, &state.tf)
            .expect("프레임");
        for kind in indicator_kinds {
            let indicator = chart_ui::stage2::build_indicator(frame, kind, &state.symbol);
            indicator_variants.push(json!({
                "symbol": state.symbol,
                "tf": state.tf,
                "kind": kind,
                "indicator": indicator_to_json(&indicator),
            }));
        }
    }
    let mut verdict_cases = Vec::new();
    let mut verdict_inputs = chart_ui::verdict::oracle_inputs();
    // 고정 자료의 실제 진입 계약 출력도 같은 원본 문구표로 대조한다.
    for state in &states {
        let frame = parsed.frame(&state.symbol, &state.tf).expect("프레임");
        let contract = chart_entry_core::contract(
            frame,
            &json!({
                "symbol": state.symbol,
                "tf": state.tf,
                "selected": ["F"],
                "mode": "all",
                "maxAtr": 0.5,
                "historical": false,
                "enabled": true,
                "now": parsed.now(),
            }),
        )
        .expect("진입 계약");
        verdict_inputs.push(json!({
            "name": format!("fixture_{}", state.symbol),
            "symbol": state.symbol,
            "input": {"entry": contract, "historical": false, "lastError": null, "market": null},
        }));
    }
    for case in &verdict_inputs {
        let entry = case["input"].get("entry").filter(|value| !value.is_null());
        let historical = case["input"]["historical"].as_bool().unwrap_or(false);
        let last_error = case["input"].get("lastError").filter(|value| !value.is_null());
        let market = case["input"].get("market").filter(|value| !value.is_null());
        let symbol = case["symbol"].as_str().expect("symbol");
        let symbol_owned = symbol.to_owned();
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
        verdict_cases.push(json!({
            "name": case["name"],
            "symbol": symbol_owned,
            "input": case["input"],
            "fallback": fallback.to_json(),
            "fmtp": fmtp.to_json(),
        }));
    }
    let expected = json!({
        "schema": "chart-ui/expected-panels@2",
        "source": fixture["source"],
        "fetchedAt": FETCHED_AT,
        "strategy": "F",
        "cases": states.iter().map(|state| state.to_json()).collect::<Vec<_>>(),
        "indicatorVariants": indicator_variants,
        "verdictCases": verdict_cases,
    });
    let expected_text = serde_json::to_string_pretty(&expected).expect("직렬화");
    std::fs::write(
        verification.join("expected-panels.json"),
        format!("{expected_text}\n"),
    )
    .expect("기대값 저장");

    let verdict_inputs_file = json!({
        "schema": "chart-ui/verdict-cases@1",
        "cases": verdict_inputs.iter().map(|case| json!({
            "name": case["name"],
            "symbol": case["symbol"],
            "input": case["input"],
        })).collect::<Vec<_>>(),
    });
    let verdict_text = serde_json::to_string_pretty(&verdict_inputs_file).expect("직렬화");
    std::fs::write(
        verification.join("verdict-cases.json"),
        format!("{verdict_text}\n"),
    )
    .expect("판단 케이스 저장");

    // 3단계 고정 합성 응답 → 기대 표시값(패턴·구조·모니터).
    let stage3_fixture = chart_ui::stage3::parse_fixtures();
    let stage3 = chart_ui::stage3::build_stage3(&stage3_fixture, "005930.KS", "D");
    let expected_stage3 = json!({
        "schema": "chart-ui/expected-stage3@1",
        "fixtures": "verification/stage3-fixtures.json",
        "pattern": {
            "visible": stage3.pattern.visible,
            "statusId": stage3.pattern.status_id,
            "status": stage3.pattern.status,
            "levels": stage3.pattern.levels_raw,
            "levelCards": stage3.pattern.levels.iter().map(|card| json!({"state": card.state, "lines": card.lines})).collect::<Vec<_>>(),
            "events": stage3.pattern.events_raw,
            "eventTexts": stage3.pattern.events,
            "lastEvent": stage3.pattern.last_event,
            "labels": chart_ui::stage3::PATTERN_LABELS.iter().map(|(k,v)| json!([k,v])).collect::<Vec<_>>(),
            "names": chart_ui::stage3::PATTERN_NAMES.iter().map(|(k,v)| json!([k,v])).collect::<Vec<_>>(),
            "downLabels": chart_ui::stage3::DOWN_LABELS.iter().map(|(k,v)| json!([k,v])).collect::<Vec<_>>(),
            "overlays": stage3.pattern.overlays,
        },
        "structure": {
            "visible": stage3.structure.visible,
            "state": stage3.structure.state,
            "choices": stage3.structure.choices.iter().map(|(value,text)| json!({"value": value, "text": text})).collect::<Vec<_>>(),
            "selected": stage3.structure.selected,
            "cardLines": stage3.structure.card_lines,
            "patterns": stage3.structure.patterns_raw,
            "events": stage3.structure.events_raw,
            "eventTexts": stage3.structure.events,
            "names": chart_ui::stage3::STRUCTURE_NAMES.iter().map(|(k,v)| json!([k,v])).collect::<Vec<_>>(),
            "states": chart_ui::stage3::STRUCTURE_STATES.iter().map(|(k,v)| json!([k,v])).collect::<Vec<_>>(),
        },
        "help": {
            "terms": chart_ui::help_text::HELP_TERMS.iter().map(|(term, description)| json!([term, description])).collect::<Vec<_>>(),
            "chartTerms": chart_ui::help_text::CHART_TERMS.iter().map(|(kind, text)| json!([kind, text])).collect::<Vec<_>>(),
            "breakoutHelp": chart_ui::help_text::BREAKOUT_HELP,
        },
        "monitor": {
            "visible": stage3.monitor.visible,
            "state": stage3.monitor.state,
            "rows": stage3.monitor.rows.iter().map(|row| json!({"symbol": row.symbol, "name": row.name, "label": row.label, "title": row.title})).collect::<Vec<_>>(),
            "disabledRows": stage3.monitor.rows.iter().map(|row| json!({"symbol": row.symbol, "name": row.name, "label": "서버 감시 중지"})).collect::<Vec<_>>(),
            "events": stage3.monitor.events,
            "emptyEvents": stage3.monitor.empty_events,
        },
    });
    let expected_stage3_text = serde_json::to_string_pretty(&expected_stage3).expect("직렬화");
    std::fs::write(
        verification.join("expected-stage3.json"),
        format!("{expected_stage3_text}\n"),
    )
    .expect("3단계 기대값 저장");

    // 4단계: 관심목록 저장 계약(원본 storage 형식) 기대값.
    let mut initial = chart_ui::watchlist::WatchState::new_default("id-1");
    let initial_normalized = initial.normalized_storage_json();
    initial.add_group("테스트", "id-2").expect("그룹");
    initial.add_symbol("005930.KS", "삼성전자").expect("종목");
    let after_normalized = initial.normalized_storage_json();
    let expected_stage4 = json!({
        "schema": "chart-ui/expected-stage4@1",
        "watchlist": {
            "storageKey": chart_ui::watchlist::STORAGE_KEY,
            "corruptedMessage": chart_ui::watchlist::CORRUPTED_MESSAGE,
            "initialNormalized": initial_normalized,
            "afterOpsNormalized": after_normalized,
            "groups": initial.groups.iter().map(|group| group.name.clone()).collect::<Vec<_>>(),
            "activeGroup": initial.active().map(|group| group.name.clone()),
            "rows": initial.active().map(|group| group.symbols.iter().map(|symbol| json!({"name": symbol.name, "symbol": symbol.symbol})).collect::<Vec<_>>()).unwrap_or_default(),
        },
        "research": { "offline": chart_ui::help_text::RESEARCH_OFFLINE },
    });
    let expected_stage4_text = serde_json::to_string_pretty(&expected_stage4).expect("직렬화");
    std::fs::write(
        verification.join("expected-stage4.json"),
        format!("{expected_stage4_text}\n"),
    )
    .expect("4단계 기대값 저장");

    // 7단계: 섹터 v2 표시 기대값(원본 페이지 2회 기록과 0 비교).
    let sector_fixtures: Value = serde_json::from_str(
        &std::fs::read_to_string(verification.join("sector-fixtures.json")).expect("섹터 픽스처"),
    )
    .expect("섹터 픽스처 JSON");
    let sector_list = chart_ui::sector::build_list(
        sector_fixtures.get("catalog"),
        sector_fixtures.get("overview"),
        "",
    );
    let sector_detail = sector_fixtures
        .get("node")
        .and_then(chart_ui::sector::build_detail);
    let expected_sector = json!({
        "schema": "chart-ui/expected-sector@1",
        "fixtures": "verification/sector-fixtures.json",
        "list": {
            "basis": sector_list.basis,
            "notice": sector_list.notice,
            "quick": sector_list.quick,
            "rows": sector_list.rows.iter().map(|row| json!({
                "nodeId": row.node_id, "class": row.class, "button": row.button,
                "aria": row.aria, "status": row.status, "extra": row.extra,
            })).collect::<Vec<_>>(),
        },
        "detail": sector_detail.as_ref().map(|detail| json!({
            "breadcrumb": detail.breadcrumb, "title": detail.title, "basis": detail.basis,
            "metrics": detail.metrics, "groups": detail.groups, "etfHidden": detail.etf_hidden,
            "etfTitle": detail.etf_title, "etfStatus": detail.etf_status, "etfMetrics": detail.etf_metrics,
        })),
        "unavailable": chart_ui::sector::unavailable_text(),
        "emptyNotice": "목록 설정 또는 연결을 확인할 수 없어요.",
    });
    std::fs::write(
        verification.join("expected-sector.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_sector).expect("직렬화")),
    )
    .expect("7단계 기대값 저장");

    // 8a: 스크리너 모델 기대값(원본 모듈 Node 2회 기록과 0 비교).
    let screener_fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(verification.join("screener-model-fixtures.json"))
            .expect("스크리너 모델 픽스처"),
    )
    .expect("스크리너 모델 픽스처 JSON");
    let now = Some(1_796_342_400_000.0_f64);
    let assets = screener_fixtures
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut case_rows = Vec::new();
    let mut expected_cases = Vec::new();
    for case in screener_fixtures
        .get("cases")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let asset_index = case.get("asset").and_then(serde_json::Value::as_i64);
        let asset = asset_index
            .and_then(|index| assets.get(index as usize).cloned());
        let row = case.get("row").filter(|value| !value.is_null()).cloned();
        let filters = case.get("filters").cloned();
        let settings_input = case.get("settings").cloned();
        let stub = case.get("stub").cloned().unwrap_or(serde_json::json!({}));
        let throwing = stub.get("throw").and_then(serde_json::Value::as_bool) == Some(true);
        let mut evaluate_entry = move |_context: chart_ui::screener_model::EntryContext| {
            if throwing { return None; }
            let decision = stub
                .get("setupDecision")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({"code": "candidate", "label": "F", "reason": ""}));
            Some(chart_ui::screener_model::EntryDecision {
                code: decision.get("code").and_then(serde_json::Value::as_str).unwrap_or("candidate").to_owned(),
                label: decision.get("label").and_then(serde_json::Value::as_str).map(str::to_owned),
                reason: decision.get("reason").and_then(serde_json::Value::as_str).map(str::to_owned),
            })
        };
        let result = chart_ui::screener_model::evaluate(
            asset.as_ref(),
            row.as_ref(),
            filters.as_ref(),
            settings_input.as_ref(),
            &mut evaluate_entry,
            now,
        );
        let has_identity = result.get("decisionIdentity").is_some();
        if case.get("name").and_then(serde_json::Value::as_str).is_some_and(|name| name.starts_with("asset-")) {
            case_rows.push(result.clone());
        }
        expected_cases.push(json!({
            "name": case.get("name").cloned().unwrap_or(serde_json::Value::Null),
            "keys": chart_ui::screener_model::output_keys(has_identity),
            "result": result,
        }));
    }
    let sort_rows = screener_fixtures
        .get("sortRows")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let sorts: Vec<serde_json::Value> = screener_fixtures
        .get("sorts")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| {
            let key = item.get("key").and_then(serde_json::Value::as_str).unwrap_or("symbol");
            let direction = item.get("direction").and_then(serde_json::Value::as_str).unwrap_or("asc");
            let sorted = chart_ui::screener_model::sort_rows(&sort_rows, key, direction);
            json!({
                "key": key,
                "direction": direction,
                "symbols": sorted.iter().map(|row| row.get("symbol").cloned().unwrap_or(serde_json::Value::Null)).collect::<Vec<_>>(),
            })
        })
        .collect();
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
    let expected_screener = normalize_js_numbers(json!({
        "schema": "chart-ui/expected-screener-model@1",
        "modelVersion": chart_ui::screener_model::MODEL_VERSION,
        "cases": expected_cases,
        "sorts": sorts,
        "viewCounts": chart_ui::screener_model::view_counts(&case_rows),
        "settings": {
            "fromNull": chart_ui::screener_model::settings(None),
            "fromSource": chart_ui::screener_model::settings(Some(&serde_json::json!({
                "entryFamily": "low", "lowStrategies": ["R","H","R"], "entryStrategies": ["F","A"],
                "entryMode": "any", "entryMaxAtr": 0.7,
            }))),
        },
    }));
    std::fs::write(
        verification.join("expected-screener-model.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_screener).expect("직렬화")),
    )
    .expect("8a 기대값 저장");

    // 8b: 스크리너 패널 표시 기대값(원본 패널 DOM 2회 기록과 0 비교).
    let panel_fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(verification.join("screener-panel-fixtures.json"))
            .expect("8b 패널 픽스처"),
    )
    .expect("8b 패널 픽스처 JSON");
    let panel_settings = serde_json::json!({
        "family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5,
    });
    let panel_now = 1_796_342_400_000.0_f64;
    let panel_filters = serde_json::json!({"trend": true, "volumeMin": Value::Null, "strategy": "any"});
    fn panel_json(view: &chart_ui::screener_panel::PanelView) -> serde_json::Value {
        json!({
            "title": view.title,
            "status": view.status,
            "views": view.views.iter().map(|button| json!({
                "text": button.text, "pressed": if button.pressed { "true" } else { "false" },
            })).collect::<Vec<_>>(),
            "options": view.options,
            "notice": {"hidden": view.notice_hidden, "text": view.notice},
            "empty": {"hidden": view.empty_hidden, "text": view.empty},
            "tableHidden": view.table_hidden,
            "rows": view.rows.iter().map(|row| json!({
                "symbol": row.symbol, "status": row.status, "strategy": row.strategy,
                "head": [row.head_symbol, row.head_small],
                "cells": [
                    {"text": row.price, "small": [], "cls": "scNumber"},
                    {"text": row.ratio, "small": [], "cls": "scNumber"},
                    {"text": row.basis, "small": row.basis_small, "cls": "scDate"},
                    {"text": row.verdict, "small": row.verdict_small, "cls": ""},
                    {"text": row.action, "small": [], "cls": "scAction"},
                ],
            })).collect::<Vec<_>>(),
        })
    }
    let normal_frames = serde_json::json!({
        "rows": panel_fixtures.get("rows").cloned().unwrap_or(serde_json::Value::Null),
        "checkedAt": panel_fixtures.get("checkedAt").cloned().unwrap_or(serde_json::Value::Null),
    });
    let empty_frames = serde_json::json!({
        "rows": [],
        "checkedAt": panel_fixtures.get("checkedAt").cloned().unwrap_or(serde_json::Value::Null),
    });
    let expected_panel = json!({
        "schema": "chart-ui/expected-screener-panel@1",
        "settings": panel_settings,
        "states": {
            "normal": panel_json(&chart_ui::screener_panel::build(&panel_settings, Some(&normal_frames), false, None, panel_now, &panel_filters, None, "volumeRatio", "desc")),
            "empty": panel_json(&chart_ui::screener_panel::build(&panel_settings, Some(&empty_frames), false, None, panel_now, &panel_filters, None, "volumeRatio", "desc")),
            "error": panel_json(&chart_ui::screener_panel::build(&panel_settings, None, false, Some((503, Some("sector-error".to_owned()))), panel_now, &panel_filters, None, "volumeRatio", "desc")),
            "offline": panel_json(&chart_ui::screener_panel::build(&panel_settings, None, true, None, panel_now, &panel_filters, None, "volumeRatio", "desc")),
        },
    });
    std::fs::write(
        verification.join("expected-screener-panel.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_panel).expect("직렬화")),
    )
    .expect("8b 기대값 저장");

    // 8d: 연구 패널 표시 기대값(원본 페이지 2회 기록과 0 비교).
    let research_fixtures: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(verification.join("research-fixtures.json"))
            .expect("연구 픽스처"),
    )
    .expect("연구 픽스처 JSON");
    fn research_json(view: &chart_ui::research::ResearchView) -> serde_json::Value {
        json!({
            "status": view.status,
            "asOf": view.as_of,
            "headline": view.headline,
            "summary": view.summary,
            "metrics": view.metrics.iter().map(|cell| json!({"label": cell.label, "value": cell.value})).collect::<Vec<_>>(),
            "paths": view.paths.iter().map(|card| json!({"title": card.title, "steps": card.steps, "hints": card.hints})).collect::<Vec<_>>(),
            "limits": view.limits,
            "hint": view.hint,
            "sources": view.sources,
            "bodyHidden": view.body_hidden,
            "analysisHidden": view.analysis_hidden,
            "limitsHidden": view.limits_hidden,
            "buttons": {"run": false, "load": false, "force": false},
        })
    }
    let expected_research = json!({
        "schema": "chart-ui/expected-research@1",
        "fixtures": "verification/research-fixtures.json",
        "states": {
            "normal": research_json(&chart_ui::research::build(research_fixtures.get("normal"), true, "builtin")),
            "empty": research_json(&chart_ui::research::build(research_fixtures.get("empty"), true, "builtin")),
            "error": research_json(&chart_ui::research::build(research_fixtures.get("error"), true, "builtin")),
            "offline": research_json(&chart_ui::research::build(None, false, "builtin")),
            "loadingStatus": chart_ui::research::loading("005930.KS").status,
        },
    });
    std::fs::write(
        verification.join("expected-research.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_research).expect("직렬화")),
    )
    .expect("8d 기대값 저장");

    // 8e: 스크리너 '일봉 받기'(prepare) 상태 기대값(원본 패널 DOM 2회 기록과 0 비교).
    fn prepare_state(
        view: &chart_ui::screener_panel::PanelView,
        notice: &str,
        table_busy: &str,
        disabled: bool,
    ) -> serde_json::Value {
        let rows: Vec<serde_json::Value> = view
            .rows
            .iter()
            .map(|row| {
                let mut basis = row.basis.clone();
                for small in &row.basis_small {
                    basis.push_str(small);
                }
                let mut verdict = row.verdict.clone();
                for small in &row.verdict_small {
                    verdict.push_str(small);
                }
                json!([
                    format!("{}{}", row.head_symbol, row.head_small),
                    row.price,
                    row.ratio,
                    basis,
                    verdict,
                    row.action,
                ])
            })
            .collect();
        let buttons: Vec<serde_json::Value> = view
            .rows
            .iter()
            .filter(|row| row.action == "일봉 받기" || row.action == "차트 보기")
            .map(|row| {
                json!({
                    "text": row.action,
                    "disabled": disabled,
                    "action": if row.action == "차트 보기" { "chart" } else { "prepare" },
                })
            })
            .collect();
        json!({
            "noticeHidden": false,
            "notice": notice,
            "tableBusy": table_busy,
            "buttons": buttons,
            "rowStatus": view.rows.first().map(|row| row.status.clone()),
            "rowCells": rows,
        })
    }
    let prepare_frames_empty = json!({"rows": [], "checkedAt": "2026-12-03T00:00:00+00:00"});
    let prepare_ready = panel_fixtures
        .get("rows")
        .and_then(serde_json::Value::as_array)
        .and_then(|rows| rows.first())
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let mut prepare_frames_success = prepare_frames_empty.clone();
    prepare_frames_success["rows"] = json!([prepare_ready.clone()]);
    prepare_frames_success["checkedAt"] = json!("2026-12-03T01:00:00+00:00");
    let prepare_empty_view = chart_ui::screener_panel::build(
        &panel_settings, Some(&prepare_frames_empty), false, None, panel_now, &panel_filters, Some("pending"), "volumeRatio", "desc",
    );
    let prepare_success_view = chart_ui::screener_panel::build(
        &panel_settings, Some(&prepare_frames_success), false, None, panel_now, &panel_filters, Some("pending"), "volumeRatio", "desc",
    );
    let busy_notice = "AEHR 한 종목의 일봉을 확인하고 있어요.";
    let success_notice = "AEHR · 일봉 확인. 이 종목의 결과를 갱신했어요.";
    let duplicate_notice = "AEHR · 이미 자료를 확인 중이에요. 잠시 후 다시 눌러 주세요.";
    let unavailable_notice = "AEHR · 일봉 확인을 마치지 못했어요. 기존 결과를 유지합니다.";
    let expected_prepare = json!({
        "schema": "chart-ui/expected-screener-prepare@1",
        "states": {
            "busy": {
                "symbol": "AEHR",
                "during": prepare_state(&prepare_empty_view, busy_notice, "true", true),
                "after": prepare_state(&prepare_success_view, success_notice, "false", false),
            },
            "success": {"symbol": "AEHR", "after": prepare_state(&prepare_success_view, success_notice, "false", false)},
            "busy409": {"symbol": "AEHR", "after": prepare_state(&prepare_empty_view, duplicate_notice, "false", false)},
            "busy429": {"symbol": "AEHR", "after": prepare_state(&prepare_empty_view, duplicate_notice, "false", false)},
            "unavailable503": {"symbol": "AEHR", "after": prepare_state(&prepare_empty_view, unavailable_notice, "false", false)},
        },
    });
    std::fs::write(
        verification.join("expected-screener-prepare.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_prepare).expect("직렬화")),
    )
    .expect("8e 기대값 저장");

    // 8g: 스크리너 '차트 보기'(복기) 표시 기대값(원본 페이지 2회 기록과 0 비교).
    let review_settings = serde_json::json!({"family": "legacy", "selected": ["F"], "mode": "all", "maxAtr": 0.5});
    let review_filters = serde_json::json!({"trend": true, "volumeMin": Value::Null, "strategy": "any"});
    let review_asset = ("AEHR", "Aehr Test Systems", "stock");
    let review_raw = panel_fixtures.get("rows").and_then(Value::as_array).and_then(|rows| rows.first()).cloned();
    let review_record = chart_ui::screener_panel::derive_single(
        review_asset, review_raw.as_ref(), &review_settings, panel_now, &review_filters,
    );
    let review_frame = review_record.get("reviewFrame").cloned().unwrap_or(Value::Null);
    let review = chart_ui::screener_panel::review_view(review_asset.1, &review_frame).expect("복기 표시");
    let expected_review = json!({
        "schema": "chart-ui/expected-screener-review@1",
        "review": {
            "symTitle": {"text": review.sym_title, "hidden": false, "disabled": false},
            "basisLine": {"text": review.basis_line, "hidden": false, "disabled": false},
            "pastText": {"text": review.past_text, "hidden": false, "disabled": false},
            "statusLine": {"text": review.status_line, "hidden": false, "disabled": false},
            "reasonLine": {"text": review.reason_line, "hidden": false, "disabled": false},
            "nextLine": {"text": review.next_line, "hidden": false, "disabled": false},
            "openScreener": {"text": review.open_label, "hidden": false, "disabled": false},
            "btnRecent": {"text": "최근으로", "hidden": false, "disabled": false},
            "btnRecentTop": {"text": "최근으로", "hidden": false, "disabled": false},
            "btnAuto": {"text": "자동갱신 ON", "hidden": false, "disabled": false},
            "reviewReturnNotice": {"text": "", "hidden": false, "disabled": false},
            "pastHidden": false,
            "bodyDataset": {"screenerReview": "true"},
        },
        "geometry": {
            "symbol": review.symbol,
            "basis": review.basis,
            "basisIndex": review.basis_index,
            "basisClose": review.basis_close,
            "candleCount": review.candle_count,
            "lines": review.lines,
            "marks": review.marks,
        },
    });
    std::fs::write(
        verification.join("expected-screener-review.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_review).expect("직렬화")),
    )
    .expect("8g 기대값 저장");

    // 8h: 연구 시장·차트 신호·가격대 표시 기대값(원본 2회 기록과 0 비교).
    fn research_more_json(view: &chart_ui::research::ResearchView) -> serde_json::Value {
        json!({
            "marketHidden": view.market_hidden,
            "chips": view.market.iter().map(|chip| json!({
                "label": chip.label, "strong": chip.strong, "note": chip.note,
            })).collect::<Vec<_>>(),
            "zoneHidden": view.zone_hidden,
            "zoneLines": view.zone_lines,
            "zoneHints": view.zone_hints,
        })
    }
    let expected_research_more = json!({
        "schema": "chart-ui/expected-research-more@1",
        "states": {
            "normal": research_more_json(&chart_ui::research::build(research_fixtures.get("normal"), true, "builtin")),
            "absent": research_more_json(&chart_ui::research::build(research_fixtures.get("normal_absent"), true, "builtin")),
        },
    });
    std::fs::write(
        verification.join("expected-research-more.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_research_more).expect("직렬화")),
    )
    .expect("8h 기대값 저장");

    // 8i: 연구 시나리오·이력 표시 기대값(원본 2회 기록과 0 비교).
    fn research_scenarios_json(view: &chart_ui::research::ResearchView) -> serde_json::Value {
        json!({
            "scenariosHidden": view.scenarios_hidden,
            "scenariosNote": view.scenarios_note,
            "scenarios": view.scenarios.iter().map(|card| json!({
                "title": card.title,
                "price": card.price,
                "paragraphs": card.paragraphs,
                "multiple": card.multiple,
                "details": card.details,
            })).collect::<Vec<_>>(),
            "historyHidden": view.history_hidden,
            "historyLines": view.history_lines,
        })
    }
    let expected_research_scenarios = json!({
        "schema": "chart-ui/expected-research-scenarios@1",
        "states": {
            "normal": research_scenarios_json(&chart_ui::research::build(research_fixtures.get("normal"), true, "builtin")),
            "absent": research_scenarios_json(&chart_ui::research::build(research_fixtures.get("normal_absent"), true, "builtin")),
        },
    });
    std::fs::write(
        verification.join("expected-research-scenarios.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_research_scenarios).expect("직렬화")),
    )
    .expect("8i 기대값 저장");

    // 8j: chart legend DOM 계약(원본 2회 기록과 0 비교).
    let legend_items = [
        ("uptrend", "상승 흐름", "rgb(105, 211, 155)"),
        ("breaklow", "최근 10봉 저점 아래", "rgb(255, 119, 127)"),
        ("watch", "최근 고점 접근 · 주시", "rgb(241, 182, 93)"),
        ("rebound", "반등 시도", "rgb(101, 205, 182)"),
        ("support", "저점 부근 · 지지 확인 중", "rgb(117, 170, 255)"),
        ("flat", "관망", "rgb(164, 175, 192)"),
        ("unknown", "자료 부족", "rgb(137, 150, 170)"),
    ];
    let expected_chart_legend = json!({
        "schema": "chart-ui/expected-chart-legend@1",
        "container": {"tag": "div", "className": "chartLegend", "ariaLabel": "동그라미 관찰 범례",
                      "hidden": false, "parentTag": "div", "parentId": "", "childCount": 7,
                      "aboveChart": true, "sameRow": true},
        "items": legend_items.iter().enumerate().map(|(index, (status, label, color))| json!({
            "tag": "span", "className": "", "status": status, "label": label,
            "dotTag": "i", "dotClassName": "dot", "dotColor": color, "index": index,
        })).collect::<Vec<_>>(),
    });
    std::fs::write(
        verification.join("expected-chart-legend.json"),
        format!("{}\n", serde_json::to_string_pretty(&expected_chart_legend).expect("직렬화")),
    )
    .expect("8j legend 기대값 저장");

    println!(
        "고정 자료: {} ({}종목 × {}주기 × {}봉)",
        verification.join("fixture-data.json").display(),
        SYMBOLS.len(),
        PERIODS.len(),
        last
    );
    println!(
        "기대 패널: {} ({}사례)",
        verification.join("expected-panels.json").display(),
        states.len()
    );
}
