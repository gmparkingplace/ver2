//! 최종 연구 작업·가져오기 표시 회귀. 서비스 호출은 하지 않는다.
use chart_ui::research::{self, OperationState};
use serde_json::json;

#[test]
fn 연구_작업_진행은_단계와_버튼_상태를_표시한다() {
    let job = json!({"ticker":"005930.KS","status":"running","steps":[
        {"status":"done","label":"자료 확인"}, {"status":"running","label":"근거 분석"},
        {"status":"pending","label":"인용 검증"}]});
    let view = research::job_view(Some(&job), "005930.KS").unwrap();
    assert!(!view.hidden);
    assert!(view.run_disabled);
    assert_eq!(view.status, "분석 중 · 근거 분석 …");
    assert_eq!(
        view.steps
            .iter()
            .map(|step| step.text.as_str())
            .collect::<Vec<_>>(),
        vec!["완료 자료 확인", "진행 근거 분석", "대기 인용 검증"]
    );
    assert_eq!(
        view.steps[1].class_name,
        "researchJobStep researchJobStep-running"
    );
}

#[test]
fn 연구_작업_완료와_오류는_실행_성공을_새로_만들지_않는다() {
    let done = json!({"ticker":"AAPL","status":"done","runId":"run-fixed","steps":[]});
    let view = research::job_view(Some(&done), "AAPL").unwrap();
    assert!(!view.run_disabled);
    assert_eq!(view.status, "분석 완료 · run-fixed");
    for marker in ["codex-not-installed", "codex-command-missing"] {
        let failed = json!({"ticker":"AAPL","status":"failed","error":marker});
        let view = research::job_view(Some(&failed), "AAPL").unwrap();
        assert_eq!(view.status, "분석 실패: Codex CLI를 찾지 못했습니다. 터미널에서 codex --version으로 확인하거나 CHART_CODEX_COMMAND에 실행 파일 경로를 지정하세요.");
        assert!(!view.run_disabled);
    }
    let failed = json!({"ticker":"AAPL","status":"failed"});
    assert_eq!(
        research::job_view(Some(&failed), "AAPL").unwrap().status,
        "분석 실패: 알 수 없는 오류"
    );
}

#[test]
fn 연구_다른_종목_작업은_무시하고_빈_작업은_숨긴다() {
    let job = json!({"ticker":"AAPL","status":"running"});
    assert_eq!(research::job_view(Some(&job), "005930.KS"), None);
    assert!(research::job_view(None, "AAPL").unwrap().hidden);
    assert!(
        research::job_view(Some(&serde_json::Value::Null), "AAPL")
            .unwrap()
            .hidden
    );
    assert_eq!(
        research::job_view(Some(&job), "AAPL").unwrap().status,
        "분석 중 …"
    );
}

#[test]
fn 연구_가져오기_표시_문구를_그대로_보존한다() {
    assert_eq!(
        research::operation_status(OperationState::AnalysisStarting),
        "분석을 시작하는 중이에요."
    );
    assert_eq!(
        research::operation_status(OperationState::FilesReading),
        "개인 자료를 읽는 중이에요."
    );
    assert_eq!(
        research::operation_status(OperationState::PathReading),
        "기업 폴더를 확인하는 중이에요."
    );
    assert_eq!(
        research::operation_status(OperationState::FilesDone {
            documents: 2,
            excerpts: 3
        }),
        "개인 자료 2건 · 문단 3개를 불러왔습니다."
    );
    assert_eq!(
        research::operation_status(OperationState::PathDone {
            folder: "회사-AAPL",
            documents: 2,
            excerpts: 3
        }),
        "기업 폴더 회사-AAPL에서 문서 2건 · 문단 3개를 불러왔습니다."
    );
    assert_eq!(
        research::operation_status(OperationState::AnalysisError("연결 거절")),
        "분석을 시작하지 못했습니다: 연결 거절"
    );
    assert_eq!(
        research::operation_status(OperationState::FilesError("")),
        "개인 자료를 불러오지 못했습니다: 서비스 연결 실패"
    );
    assert_eq!(
        research::operation_status(OperationState::PathError("권한 없음")),
        "기업 폴더를 불러오지 못했습니다: 권한 없음"
    );
    assert_eq!(
        research::operation_status(OperationState::TooManyFiles),
        "한 번에 100개까지만 불러올 수 있습니다."
    );
    assert_eq!(
        research::operation_status(OperationState::NoSymbol),
        "차트 종목을 먼저 선택하세요."
    );
    assert_eq!(
        research::operation_status(OperationState::Offline),
        research::OFFLINE
    );
}
