//! 데모 페이지 계약 시험: HTML은 직접 작성하고 JavaScript는 생성 글루 진입 호출
//! 하나뿐인지, 내장 프레임이 생성기 출력과 같은지 확인한다.

use chart_renderer::{build_scene, Frame, View};

fn manifest_dir() -> &'static str {
    env!("CARGO_MANIFEST_DIR")
}

fn read_relative(path: &str) -> String {
    let full = format!("{}/{}", manifest_dir(), path);
    std::fs::read_to_string(&full).unwrap_or_else(|error| panic!("{full} 읽기 실패: {error}"))
}

const ALLOWED_ENTRY: &str = "import init from './pkg/renderer.js'; init();";

#[test]
fn demo_page_has_only_the_generated_glue_entry() {
    let html = read_relative("web/index.html");
    let lower = html.to_lowercase();
    let mut count = 0;
    let mut cursor = 0;
    while let Some(offset) = lower[cursor..].find("<script") {
        count += 1;
        cursor += offset + "<script".len();
    }
    assert_eq!(
        count, 2,
        "script 태그는 (1) 내장 프레임 JSON (2) 생성 글루 진입 두 개만 허용한다"
    );
    assert!(
        !lower.contains("<script src"),
        "외부 스크립트를 불러오지 않는다"
    );
    let canvas_start = lower.find("<canvas id=\"chart\"").expect("canvas");
    let canvas_tag = &lower[canvas_start..lower[canvas_start..].find('>').unwrap() + canvas_start];
    assert!(canvas_tag.contains("role=\"img\""), "캔버스 역할 표시");
    assert!(canvas_tag.contains("tabindex=\"0\""), "키보드 초점 대상");

    let data_open = "<script type=\"application/json\" id=\"chart-frame\">";
    let data_start = html
        .find(data_open)
        .unwrap_or_else(|| panic!("내장 프레임 요소가 없다"))
        + data_open.len();
    let data_end = html[data_start..]
        .find("</script>")
        .map(|offset| data_start + offset)
        .expect("내장 프레임 닫는 태그");
    let frame_text = &html[data_start..data_end];

    let module_open = "<script type=\"module\">";
    let module_start = html
        .find(module_open)
        .unwrap_or_else(|| panic!("생성 글루 진입 스크립트가 없다"))
        + module_open.len();
    let module_end = html[module_start..]
        .find("</script>")
        .map(|offset| module_start + offset)
        .expect("모듈 스크립트 닫는 태그");
    assert_eq!(
        html[module_start..module_end].trim(),
        ALLOWED_ENTRY,
        "허용되는 제품 JavaScript는 생성 글루 진입 호출 한 줄뿐이다"
    );

    // 내장 프레임은 지표·판단을 다시 계산하지 않고 produce 출력 그대로다.
    let frame: Frame = Frame::from_json_str(frame_text).expect("내장 프레임 JSON");
    assert_eq!(frame.symbol.as_deref(), Some("SYNTH"));
    assert_eq!(frame.tf.as_deref(), Some("D"));
    assert_eq!(frame.candles.len(), 120);
    assert_eq!(frame.lines.len(), 2, "sma20·sma60 선");
    assert_eq!(frame.marks["A"].len(), 11, "A 전략 표식");
    assert!(frame.marks.contains_key("F"));

    // 생성기 출력 파일과 같은 값이어야 한다(사람이 손으로 고치지 않았는지).
    let disk: serde_json::Value =
        serde_json::from_str(&read_relative("verification/demo-frame.json"))
            .expect("demo-frame.json");
    let embedded: serde_json::Value = serde_json::from_str(frame_text).expect("내장 프레임");
    assert_eq!(
        disk, embedded,
        "내장 프레임은 demo-frame.json과 같아야 한다"
    );

    // 기본 화면에서 120봉이 모두 보이고 축·선·마커가 만들어진다.
    let scene = build_scene(&frame, &View::default(), 1280.0, 720.0, 1.0, |text| {
        text.chars().count() as f64 * 6.5
    });
    assert!(!scene.empty);
    assert_eq!(scene.candles.len(), 120);
    assert_eq!(scene.visible.count, 120);
    assert_eq!(scene.lines.len(), 2);
    assert!(scene
        .markers
        .as_ref()
        .is_some_and(|layout| !layout.markers.is_empty()));
    assert!(scene.price_ticks.len() >= 2);
    assert!(!scene.time_labels.is_empty());
}

#[test]
fn demo_frame_generator_contract_is_documented() {
    // 재생성 명령과 생성 입력이 문서에 남아 있는지 확인한다.
    let readme = read_relative("README.md");
    assert!(readme.contains("gen_demo_frame"));
    assert!(readme.contains("build-wasm.sh"));
    assert!(readme.contains("verification/headless.py"));
    let verification = read_relative("VERIFICATION.md");
    assert!(verification.contains("headless.py"));
    assert!(verification.contains("허용오차 0"));
}
