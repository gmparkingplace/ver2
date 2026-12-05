use chart_yahoo_fetch::*;
use serde_json::json;
use std::time::Duration;

// arbitrary_precision은 같은 f64를 1과 1.0, 짧은 왕복 표기 차이로 구별한다.
// Python 원본과 같은 JSON 수치 의미로 비교하며 허용오차는 정확히 0이다.
fn numeric_equal(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    use serde_json::Value;
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            if let (Some(a), Some(b)) = (a.as_i64(), b.as_i64()) {
                a == b
            } else {
                a.as_f64() == b.as_f64()
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| numeric_equal(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, a)| b.get(k).is_some_and(|b| numeric_equal(a, b)))
        }
        _ => a == b,
    }
}

#[test]
fn 조회_주기와_정규화_계약() {
    assert_eq!(normalize_symbol(" btc ").unwrap(), "BTC-USD");
    assert_eq!(normalize_symbol("005930").unwrap(), "005930.KS");
    assert!(normalize_symbol("").is_err());
    for (tf, interval, range) in [
        ("D", "1d", "3y"),
        ("W", "1d", "3y"),
        ("M", "1d", "3y"),
        ("M5", "5m", "60d"),
        ("M15", "15m", "60d"),
        ("M30", "30m", "60d"),
        ("H1", "60m", "6mo"),
        ("H2", "60m", "6mo"),
        ("H4", "60m", "6mo"),
    ] {
        let tf = Timeframe::parse(tf).unwrap();
        assert_eq!(tf.spec(), (interval, range));
        let url = Client::chart_url("^GSPC", tf).unwrap();
        assert!(url.contains("%5EGSPC"));
        assert!(url.contains("includeAdjustedClose=true"));
    }
    assert!(Timeframe::parse("H3").is_err());
}
#[test]
fn 빈응답_깨진본문_비정상시각_배열길이_거부() {
    assert_eq!(parse_chart(b"", "AAPL").unwrap_err().code, "empty-body");
    assert_eq!(parse_chart(b"{broken", "AAPL").unwrap_err().code, "json");
    for stamp in [
        json!(1e25),
        json!("2024-01-01"),
        json!(null),
        json!(i64::MAX),
    ] {
        let raw = json!({"chart":{"result":[{"timestamp":[stamp],"indicators":{"quote":[{"open":[1],"high":[2],"low":[1],"close":[1],"volume":[1]}]}}],"error":null}});
        assert_eq!(
            parse_chart(&serde_json::to_vec(&raw).unwrap(), "AAPL")
                .unwrap_err()
                .code,
            "timestamp"
        );
    }
    let raw = json!({"chart":{"result":[{"timestamp":[1700000000],"indicators":{"quote":[{"open":[],"high":[2],"low":[1],"close":[1],"volume":[1]}]}}],"error":null}});
    assert_eq!(
        parse_chart(&serde_json::to_vec(&raw).unwrap(), "AAPL")
            .unwrap_err()
            .code,
        "array-length"
    );
}
#[test]
fn 정렬_중복_결측을_감추지_않는다() {
    let raw = json!({"chart":{"result":[{"timestamp":[1700000060,1700000000,1700000000],"indicators":{"quote":[{"open":[1,null,1],"high":[2,2,2],"low":[1,1,1],"close":[1,1,1],"volume":[1,1,1]}]}}],"error":null}});
    let parsed = parse_chart(&serde_json::to_vec(&raw).unwrap(), "AAPL").unwrap();
    assert!(parsed.reordered);
    assert_eq!(parsed.duplicate_timestamps, 1);
    assert!(parsed.bars[0].open.is_nan());
    assert!(latest_valid_segment(&source_bars(&parsed), 1).is_err());
}
#[test]
fn 주소_차단은_요청보다_먼저다() {
    let mut client = Client::new(ClientOptions {
        timeout: Duration::from_millis(20),
        ..ClientOptions::default()
    })
    .unwrap();
    for url in [
        "http://127.0.0.1:8734/",
        "http://127.0.0.1:8735/",
        "https://openapi.tossinvest.com/api/v1/prices",
        "http://query1.finance.yahoo.com/",
        "https://example.org/",
    ] {
        assert_eq!(client.fetch_url(url).unwrap_err().code, "url-policy");
    }
    assert!(client.attempts.is_empty());
}
#[test]
fn 저장원문_해시와_전체_원본_기록_회귀() {
    use sha2::{Digest, Sha256};
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("verification");
    let calls: serde_json::Value =
        serde_json::from_slice(&std::fs::read(base.join("live-calls.json")).unwrap()).unwrap();
    for call in calls.as_array().unwrap() {
        let bytes = std::fs::read(base.join(call["response"].as_str().unwrap())).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), call["sha256"]);
        assert!(parse_chart(&bytes, call["symbol"].as_str().unwrap()).is_ok());
    }
    let cases = std::fs::read_to_string(base.join("cases.jsonl")).unwrap();
    let expected = std::fs::read_to_string(base.join("expected-1.jsonl")).unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_yahoo-fetch"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let input = cases.into_bytes();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        use std::io::Write;
        stdin.write_all(&input).unwrap();
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success());
    let actual = String::from_utf8(output.stdout).unwrap();
    assert_eq!(actual.lines().count(), expected.lines().count());
    for (i, (a, b)) in actual.lines().zip(expected.lines()).enumerate() {
        let a: serde_json::Value = serde_json::from_str(a).unwrap();
        let b: serde_json::Value = serde_json::from_str(b).unwrap();
        assert!(numeric_equal(&a, &b), "원본 대조 사례 {i}");
    }
    assert_eq!(
        std::fs::read(base.join("expected-1.jsonl")).unwrap(),
        std::fs::read(base.join("expected-2.jsonl")).unwrap()
    );
}
