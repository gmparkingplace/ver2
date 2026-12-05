//! 프레임 입력 JSON 시험. produce 출력 계약 가운데 렌더러가 읽는 부분만 다룬다.

use std::collections::BTreeMap;

use chart_renderer::frame::{Frame, Side, TimeValue};

const FRAME: &str = r#"{
  "symbol": "TEST",
  "tf": "D",
  "confirmed": false,
  "candles": [
    {"time": "2024-01-02", "open": 100.0, "high": 101.0, "low": 99.0, "close": 100.5, "volume": 1000},
    {"time": "2024-01-03", "open": 100.5, "high": 102.0, "low": 100.0, "close": 101.5, "volume": 1200},
    {"time": "2024-01-04", "open": 101.5, "high": 103.0, "low": 101.0, "close": 102.5, "volume": 900}
  ],
  "state": [{"rsi14": 50.0}],
  "lines": {
    "sma20": [
      {"time": "2024-01-02", "value": 100.1},
      {"time": "2024-01-03", "value": 100.6},
      {"time": "2024-01-04", "value": 101.2}
    ],
    "sma60": [{"time": "2024-01-02", "value": null}]
  },
  "marks": {
    "A": [
      {"time": "2024-01-02", "side": "entry", "info": ""},
      {"time": "2024-01-04", "side": "exit", "info": ""}
    ],
    "F": [{"time": "2024-01-03", "side": "entry", "info": ""}]
  }
}"#;

#[test]
fn produce_frame_is_parsed() {
    let frame = Frame::from_json_str(FRAME).expect("프레임");
    assert_eq!(frame.symbol.as_deref(), Some("TEST"));
    assert_eq!(frame.tf.as_deref(), Some("D"));
    assert_eq!(frame.confirmed, Some(false));
    assert_eq!(frame.candles.len(), 3);
    let ohlc = frame.candles[1].ohlc.as_ref().expect("두 번째 봉");
    assert_eq!(
        (ohlc.open, ohlc.high, ohlc.low, ohlc.close),
        (100.5, 102.0, 100.0, 101.5)
    );
    assert_eq!(frame.lines.len(), 2);
    assert_eq!(frame.lines[0].key, "sma20");
    assert_eq!(frame.lines[0].points.len(), 3);
    assert_eq!(frame.lines[1].key, "sma60");
    assert!(frame.lines[1].points.is_empty(), "null 값 점은 생략한다");
    assert_eq!(frame.marks["A"].len(), 2);
    assert_eq!(frame.marks["A"][0].side, Side::Entry);
    assert_eq!(frame.marks["A"][1].side, Side::Exit);
    assert_eq!(frame.marks["F"].len(), 1);
    assert_eq!(
        frame.last_time(),
        Some(&TimeValue::Text("2024-01-04".to_owned()))
    );
    let summary = frame.summary_json();
    assert_eq!(summary["candles"], 3);
    assert_eq!(summary["drawableCandles"], 3);
    assert_eq!(summary["lines"], serde_json::json!(["sma20", "sma60"]));
    assert_eq!(summary["linePoints"], 3);
    assert_eq!(summary["marks"]["A"], 2);
}

#[test]
fn empty_frame_shapes_are_accepted() {
    for text in [
        "{}",
        r#"{"candles":[]}"#,
        r#"{"candles":null,"lines":null,"marks":null}"#,
    ] {
        let frame = Frame::from_json_str(text).expect(text);
        assert!(frame.candles.is_empty());
        assert!(frame.lines.is_empty());
        assert!(frame.marks.is_empty());
        assert_eq!(frame.last_time(), None);
    }
}

#[test]
fn malformed_frames_are_rejected() {
    assert!(Frame::from_json_str("not json").is_err());
    assert!(Frame::from_json_str("[]").is_err());
    assert!(Frame::from_json_str(r#"{"candles":{}}"#).is_err());
    assert!(Frame::from_json_str(r#"{"candles":[],"lines":[]}"#).is_err());
    assert!(Frame::from_json_str(r#"{"candles":[],"marks":[]}"#).is_err());
}

#[test]
fn empty_candle_slots_keep_their_index() {
    let frame = Frame::from_json_str(
        r#"{"candles":[{"time":"2024-01-02","open":1,"high":1,"low":1,"close":1},{},"x",{"time":"2024-01-05","open":2,"high":2,"low":2,"close":2}]}"#,
    )
    .expect("프레임");
    assert_eq!(frame.candles.len(), 4, "빈 봉도 자리를 지킨다");
    assert!(frame.candles[1].time.is_none());
    assert!(frame.candles[1].ohlc.is_none());
    assert!(frame.candles[2].time.is_none());
    assert_eq!(
        frame.candles[3].time,
        Some(TimeValue::Text("2024-01-05".to_owned()))
    );
}

#[test]
fn duplicate_times_map_to_the_first_index() {
    let frame = Frame::from_json_str(
        r#"{"candles":[
            {"time":"2024-01-02","open":1,"high":1,"low":1,"close":1},
            {"time":"2024-01-02","open":2,"high":2,"low":2,"close":2},
            {"time":"2024-01-03","open":3,"high":3,"low":3,"close":3}
        ]}"#,
    )
    .expect("프레임");
    let map = frame.first_index_by_time();
    let key = TimeValue::Text("2024-01-02".to_owned()).key();
    assert_eq!(map[&key], 0);
    assert_eq!(map.len(), 2);
}

#[test]
fn number_and_text_times_are_distinct_but_signed_zero_is_not() {
    let frame = Frame::from_json_str(
        r#"{"candles":[
            {"time":1704067200,"open":1,"high":1,"low":1,"close":1},
            {"time":"1704067200","open":2,"high":2,"low":2,"close":2},
            {"time":-0.0,"open":3,"high":3,"low":3,"close":3},
            {"time":0,"open":4,"high":4,"low":4,"close":4}
        ]}"#,
    )
    .expect("프레임");
    let map = frame.first_index_by_time();
    let number_key = TimeValue::Number(1_704_067_200.0).key();
    let text_key = TimeValue::Text("1704067200".to_owned()).key();
    assert_eq!(map[&number_key], 0);
    assert_eq!(map[&text_key], 1);
    assert_eq!(map.len(), 3, "0과 -0은 같은 시각으로 본다");
}

#[test]
fn lines_are_sorted_by_key_regardless_of_json_order() {
    let frame = Frame::from_json_str(
        r#"{"candles":[],"lines":{
            "sma60":[{"time":"2024-01-03","value":1.0}],
            "sma20":[{"time":"2024-01-02","value":2.0}]
        }}"#,
    )
    .expect("프레임");
    let keys: Vec<&str> = frame.lines.iter().map(|line| line.key.as_str()).collect();
    assert_eq!(keys, vec!["sma20", "sma60"]);
}

#[test]
fn side_mapping_keeps_unknown_values() {
    let frame = Frame::from_json_str(
        r#"{"candles":[{"time":"2024-01-02","open":1,"high":1,"low":1,"close":1}],
            "marks":{"A":[{"time":"2024-01-02","side":"entry"},{"time":"2024-01-02","side":"exit"},{"time":"2024-01-02","side":"watch"}]}}"#,
    )
    .expect("프레임");
    let marks = &frame.marks["A"];
    assert_eq!(marks[0].side, Side::Entry);
    assert_eq!(marks[1].side, Side::Exit);
    assert_eq!(marks[2].side, Side::Other("watch".to_owned()));
}

#[test]
fn first_index_map_is_stable() {
    let frame = Frame::from_json_str(FRAME).expect("프레임");
    let first: BTreeMap<chart_renderer::TimeKey, usize> = frame.first_index_by_time();
    let second = frame.first_index_by_time();
    assert_eq!(first, second);
}
