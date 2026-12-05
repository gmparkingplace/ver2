//! 오프라인 내장 자료·오프라인 HTML 계약 시험.

use chart_renderer::{build_scene, Frame, View};

fn manifest_dir() -> &'static str {
    env!("CARGO_MANIFEST_DIR")
}

fn read_relative(path: &str) -> String {
    let full = format!("{}/{}", manifest_dir(), path);
    std::fs::read_to_string(&full).unwrap_or_else(|error| panic!("{full} 읽기 실패: {error}"))
}

#[test]
fn builtin_data_has_fourteen_symbols_with_produce_output() {
    let text = read_relative("verification/builtin-data.json");
    let value: serde_json::Value = serde_json::from_str(&text).expect("내장 자료 JSON");
    assert_eq!(value["source"]["file"], "data.js");
    assert_eq!(value["source"]["candlesPerSymbol"], 160);
    let symbols = value["symbols"].as_array().expect("symbols 배열");
    assert_eq!(symbols.len(), 14, "공개 내장 14종목");
    let mut names = Vec::new();
    for symbol in symbols {
        let frame = Frame::from_json(symbol).expect("프레임");
        assert_eq!(frame.candles.len(), 160);
        assert_eq!(frame.tf.as_deref(), Some("D"));
        assert!(frame.lines.iter().any(|line| line.key == "sma20"));
        assert!(frame.lines.iter().any(|line| line.key == "sma60"));
        assert!(frame.marks.contains_key("A") && frame.marks.contains_key("F"));
        names.push(frame.symbol.clone().unwrap_or_default());
    }
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 14);
    assert!(names.contains(&"AAPL".to_owned()));
    assert!(names.contains(&"005930.KS".to_owned()));

    // 첫 심볼을 기본 화면으로 그리면 160봉·거래량·선택 강조가 만들어진다.
    let frame = Frame::from_json(&symbols[0]).expect("첫 프레임");
    let scene = build_scene(&frame, &View::default(), 1280.0, 720.0, 1.0, |text| {
        text.chars().count() as f64 * 6.5
    });
    assert_eq!(scene.candles.len(), 160);
    assert_eq!(scene.visible.count, 160);
    assert!(scene.has_volume);
    assert_eq!(scene.volume_bars.len(), 160);
    assert_eq!(scene.selection.as_ref().map(|item| item.index), Some(159));
    assert!(!scene.empty);
}

#[test]
fn offline_template_has_only_generated_glue_and_loader() {
    let template = read_relative("web/offline.template.html");
    assert!(template.contains(r#"id="wasm-b64""#));
    assert!(template.contains(r#"id="builtin-data""#));
    assert!(template.contains(r#"id="chart""#));
    assert!(template.contains(r#"role="img""#));
    assert!(template.contains(r#"tabindex="0""#));
    assert!(
        !template.contains("<script src"),
        "외부 스크립트를 불러오지 않는다"
    );
    let script_count = template.matches("<script").count();
    assert_eq!(
        script_count, 4,
        "JSON 2개 + 생성 글루 + 빌드 생성 로더 자리"
    );
    assert!(template.contains("__WASM_BASE64__"));
    assert!(template.contains("__BUILTIN_DATA__"));
    assert!(template.contains("__GLUE_JS__"));
    assert!(
        template.contains("<script>__LOADER_JS__</script>"),
        "로더는 빌드가 주입한다"
    );
    assert!(
        !template.contains("atob("),
        "로더 본문은 템플릿에 손으로 쓰지 않는다"
    );
    assert!(
        !template.contains("new Uint8Array"),
        "wasm 디코딩 코드도 빌드가 주입한다"
    );
    // 업무 로직 흔적(차트 계산·지표)이 템플릿에 없어야 한다.
    assert!(!template.contains("candles.map"));
    assert!(!template.contains("sma20"));
}

#[test]
fn offline_build_uses_pinned_bindgen_and_inlined_wasm() {
    let builder = read_relative("verification/build-offline.py");
    assert!(builder.contains("WASM_BINDGEN_VERSION = \"0.2.130\""));
    assert!(
        builder.contains("LOADER_JS ="),
        "로더는 빌드가 생성해야 한다"
    );
    assert!(
        builder.contains("BUILD_BANNER"),
        "산출물에 빌드 생성 표시가 있어야 한다"
    );
    assert!(builder.contains("wasm_bindgen(bytes)"));
    assert!(
        builder.contains("WebAssembly.instantiate"),
        "fetch 없이 직접 컴파일한다"
    );
    assert!(builder.contains("--target"));
    assert!(builder.contains("no-modules"));
    assert!(builder.contains("base64"));
    let readme = read_relative("README.md");
    assert!(readme.contains("offline.html"));
    assert!(readme.contains("?server="));
    assert!(readme.contains("?demo=1"));
    assert!(readme.contains("gen_builtin_data"));
    assert!(readme.contains("--single-file"));
    assert!(readme.contains("오버레이 스키마"));
    assert!(readme.contains("polyline") && readme.contains("polygon"));
    let verification = read_relative("VERIFICATION.md");
    assert!(verification.contains("CORS"));
    assert!(verification.contains("file://"));
    assert!(verification.contains("headless.py"));
    assert!(verification.contains("42"));

    // verify.sh가 시험 전에 오프라인 산출물을 만든다(시험이 산출물을 검사).
    let verify = read_relative("verification/verify.sh");
    let offline_build = verify.find("build-wasm.sh").expect("build-wasm 호출");
    let tests = verify.find("cargo test").expect("cargo test 호출");
    assert!(
        offline_build < tests,
        "오프라인 빌드가 시험보다 먼저여야 한다"
    );
    assert!(verify.contains("--single-file"));

    // 생성된 오프라인 페이지가 있으면 빌드 생성 표시·로더 주입을 확인한다.
    let offline_path = format!("{}/web/offline.html", manifest_dir());
    if let Ok(html) = std::fs::read_to_string(&offline_path) {
        assert!(
            html.starts_with("<!--\n  빌드 생성 파일"),
            "산출물 헤더에 빌드 생성 표시"
        );
        assert!(html.contains("빌드 생성 로더"), "로더 주석");
        assert!(
            html.contains("wasm_bindgen(bytes)"),
            "생성 로더가 생성 글루 진입 호출"
        );
        assert!(!html.contains("__LOADER_JS__") && !html.contains("__WASM_BASE64__"));
        assert!(!html.contains("<script src"), "외부 스크립트 없음");
        assert_eq!(html.matches("<script").count(), 4);
    }
}
