//! 마커 생성 시험: 호가 색, 휩소 강조(원본 renderMarkers의 19봉 규칙), 잠정 접두.

mod common;

use chart_renderer::frame::Side;
use chart_renderer::markers::{
    build_specs, MARKER_DOWN_COLOR, MARKER_UP_COLOR, TENTATIVE_PREFIX, WHIP_COLOR,
};

fn marks_frame(indices: &[usize], side: Side, count: usize) -> chart_renderer::Frame {
    let mut frame = common::daily_frame(count, 100.0);
    let mut marks = Vec::new();
    for &index in indices {
        let mut mark = common::mark("", side.clone());
        mark.time = frame.candles[index].time.clone().unwrap();
        marks.push(mark);
    }
    frame.marks.insert("A".to_owned(), marks);
    frame
}

#[test]
fn marker_colors_follow_side_without_whip() {
    let frame = marks_frame(&[3], Side::Entry, 10);
    let specs = build_specs(&frame, "A");
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].color, MARKER_UP_COLOR);
    assert_eq!(specs[0].position, "belowBar");
    assert_eq!(specs[0].shape, "arrowUp");
    assert!(!specs[0].text.starts_with(TENTATIVE_PREFIX));

    let frame = marks_frame(&[3], Side::Exit, 10);
    let specs = build_specs(&frame, "A");
    assert_eq!(specs[0].color, MARKER_DOWN_COLOR);
    assert_eq!(specs[0].position, "aboveBar");
    assert_eq!(specs[0].shape, "arrowDown");
}

#[test]
fn whip_window_matches_original_nineteen_bar_rule() {
    // 0,1,2,3번 봉 진입 표식: 4번째(3번)만 최근 19봉 안에 4개가 모여 강조색.
    let frame = marks_frame(&[0, 1, 2, 3], Side::Entry, 40);
    let specs = build_specs(&frame, "A");
    let colors: Vec<&str> = specs.iter().map(|spec| spec.color.as_str()).collect();
    assert_eq!(
        colors,
        vec![
            MARKER_UP_COLOR,
            MARKER_UP_COLOR,
            MARKER_UP_COLOR,
            WHIP_COLOR
        ]
    );

    // 19봉보다 떨어지면 창 밖이므로 강조되지 않는다.
    let frame = marks_frame(&[0, 1, 2, 25], Side::Entry, 60);
    let specs = build_specs(&frame, "A");
    assert_eq!(specs[3].color, MARKER_UP_COLOR);

    // 창 경계(정확히 19봉 전)는 포함된다: 3, 10, 17, 22번 봉 중 22번은 3번이
    // 19봉 전이므로 포함, 10·17도 포함되어 4개가 된다.
    let frame = marks_frame(&[3, 10, 17, 22], Side::Entry, 60);
    let specs = build_specs(&frame, "A");
    assert_eq!(specs[3].color, WHIP_COLOR);
}

#[test]
fn whip_only_counts_same_strategy_and_known_candle_times() {
    let mut frame = common::daily_frame(40, 100.0);
    let mut entry_marks = Vec::new();
    for &index in &[0, 1, 2] {
        let mut mark = common::mark("", Side::Entry);
        mark.time = frame.candles[index].time.clone().unwrap();
        entry_marks.push(mark);
    }
    // 시각이 봉에 없는 표식은 휩소 개수에 들어가지 않지만 목록에는 남는다.
    let mut unknown = common::mark("", Side::Entry);
    unknown.time = chart_renderer::TimeValue::Text("2099-01-01".to_owned());
    entry_marks.push(unknown);
    frame.marks.insert("A".to_owned(), entry_marks.clone());
    frame.marks.insert("B".to_owned(), entry_marks);
    let specs_a = build_specs(&frame, "A");
    assert_eq!(specs_a.len(), 4);
    assert_eq!(
        specs_a[3].color, MARKER_UP_COLOR,
        "시각 없는 표식은 휩소에 안 들어간다"
    );
    // 같은 전략 목록만 센다. B도 같은 4개 목록이므로 4번째에서 4개가 되지만
    // 봉을 찾는 표식이 3개뿐이라 조건(>=4)을 만족하지 않는다.
    let specs_b = build_specs(&frame, "B");
    assert_eq!(specs_b[3].color, MARKER_UP_COLOR);
}

#[test]
fn tentative_marker_prefix_uses_last_candle_time() {
    let mut frame = marks_frame(&[9], Side::Entry, 10);
    frame.confirmed = Some(false);
    let specs = build_specs(&frame, "A");
    assert!(
        specs[0].text.starts_with(TENTATIVE_PREFIX),
        "{}",
        specs[0].text
    );
    frame.confirmed = Some(true);
    let specs = build_specs(&frame, "A");
    assert!(!specs[0].text.starts_with(TENTATIVE_PREFIX));
}

#[test]
fn missing_strategy_has_no_specs() {
    let frame = common::daily_frame(5, 100.0);
    assert!(build_specs(&frame, "A").is_empty());
}
