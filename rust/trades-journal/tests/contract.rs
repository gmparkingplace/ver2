use chart_trades_journal::{calculate, commentary, journal, number, round};
use serde_json::{json, Value};

fn exact(a: &Value, b: &Value, path: &str) -> std::result::Result<(), String> {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            if !a.keys().eq(b.keys()) {
                return Err(format!("{path}: 키 순서 불일치"));
            }
            for (k, v) in a {
                exact(v, &b[k], &format!("{path}.{k}"))?;
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Err(format!("{path}: 배열 길이 불일치"));
            }
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                exact(a, b, &format!("{path}[{i}]"))?;
            }
        }
        (Value::Number(a), Value::Number(b)) => {
            let af = a.as_str().contains(['.', 'e', 'E']);
            let bf = b.as_str().contains(['.', 'e', 'E']);
            if af != bf
                || if af {
                    a.as_f64().map(f64::to_bits) != b.as_f64().map(f64::to_bits)
                } else {
                    a.as_str() != b.as_str()
                }
            {
                return Err(format!("{path}: 숫자 불일치 {a} / {b}"));
            }
        }
        _ if a == b => {}
        _ => return Err(format!("{path}: 값 불일치 {a} / {b}")),
    }
    Ok(())
}
fn check(op: &str, expected_count: usize) {
    let mut n = 0;
    for line in include_str!("../verification/cases.jsonl").lines() {
        let case: Value = serde_json::from_str(line).expect("검증된 합성 JSON");
        if case["request"]["op"] != op {
            continue;
        }
        let actual = match calculate(&case["request"]) {
            Ok(v) => json!({"ok":v}),
            Err(e) => json!({"error":e}),
        };
        if let Err(e) = exact(&case["expected"], &actual, "$") {
            panic!("{}: {e}", case["label"]);
        }
        n += 1;
    }
    assert_eq!(
        n, expected_count,
        "사례 수가 변경되면 원본 재기록 근거도 검토해야 합니다"
    );
}
#[test]
fn 위험_사이징_원본_전체_대조() {
    check("build_sized", 149);
}
#[test]
fn 전액_거래_원본_전체_대조() {
    check("build", 204);
}
#[test]
fn 실제_api_원본_전체_대조() {
    check("backtest", 22);
}
#[test]
fn 원장_원본_전체_대조() {
    check("journal", 8);
}
#[test]
fn 포트폴리오_원본_전체_대조() {
    check("portfolio", 23);
}
#[test]
fn 해설_원본_전체_대조() {
    check("template", 5);
    check("fmt_ind", 1);
}
#[test]
fn 반올림_원본_전체_대조() {
    check("round", 78);
}
#[test]
fn 비유한수_정리_계약() {
    assert_eq!(
        journal::clean(&json!([number(f64::NAN), number(f64::INFINITY), -0.0])),
        json!([null, number(f64::INFINITY), -0.0])
    );
}
#[test]
fn 반올림_이진_동점_음수영() {
    assert_eq!(round(2.675, 2).to_bits(), 2.67_f64.to_bits());
    assert_eq!(round(-0.0001, 2).to_bits(), (-0.0_f64).to_bits());
}
#[test]
fn 생성시각은_주입만_사용() {
    let event = json!({"event_id":"가","side":"entry","position_before":0,"signal_bar_close":"2024-01-01","symbol":"합성","strategy":"A","reason_desc":"합성","indicator_now":{},"signal_price":1.0,"market_ref":{"id":"IWM","trend":"up","beta_60":null},"sector_ref":{"id":"ITA","trend":"up","beta_60":null},"rel_pp":{"stock_mkt":null}});
    let r = commentary::record(&event, "고정시각").expect("합성 근거");
    assert_eq!(r["generated_at"], "고정시각");
    assert!(r["commentary"]
        .as_str()
        .is_some_and(|s| s.ends_with(commentary::DISCLAIMER)));
}
#[test]
fn producer_빈봉_오류경계() {
    let r = calculate(&json!({"op":"produce_backtest","bars":[],"symbol":"가","name":"나"}));
    assert_eq!(
        r.unwrap_err(),
        "IndexError: single positional indexer is out-of-bounds"
    );
}
