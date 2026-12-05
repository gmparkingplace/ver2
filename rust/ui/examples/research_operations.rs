//! 원본 표시 계약과 대조할 순수 Rust 출력. 서비스 요청 없음.
use chart_ui::research::{self, OperationState};
use serde_json::{json, Value};
use std::io::{self, Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut source = String::new();
    io::stdin().read_to_string(&mut source)?;
    let input: Value = serde_json::from_str(&source)?;
    let mut output = serde_json::Map::new();
    for (name, job) in input["jobs"].as_object().ok_or("작업 객체 없음")? {
        let view = research::job_view(Some(job), "005930.KS").ok_or("종목 불일치")?;
        output.insert(name.clone(), json!({
            "hidden":view.hidden,"status":view.status,"runDisabled":view.run_disabled,
            "steps":view.steps.iter().map(|step|json!({"className":step.class_name,"mark":step.mark,"text":step.text})).collect::<Vec<_>>()
        }));
    }
    let statuses = json!({
        "offline":research::operation_status(OperationState::Offline),
        "analysis_starting":research::operation_status(OperationState::AnalysisStarting),
        "analysis_offline":research::operation_status(OperationState::AnalysisError("service offline")),
        "files_reading":research::operation_status(OperationState::FilesReading),
        "files_offline":research::operation_status(OperationState::FilesError("service offline")),
        "path_reading":research::operation_status(OperationState::PathReading),
        "path_offline":research::operation_status(OperationState::PathError("service offline")),
    });
    println!(
        "{}",
        json!({"jobs":output,"statuses":statuses,"pathOffline":research::PATH_OFFLINE,"runHint":research::RUN_HINT})
    );
    Ok(())
}
