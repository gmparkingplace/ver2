//! 검증용 명령. 경로는 JSON의 dir 명시 인자로만 받는다.
use chart_ledger_export as export;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::Path;

fn run(v: &Value) -> Result<Value, Box<dyn std::error::Error>> {
    let dir = Path::new(v["dir"].as_str().ok_or("dir 인자가 필요합니다")?);
    let rows = || {
        v["rows"]
            .as_array()
            .map(Vec::as_slice)
            .ok_or("rows 배열이 필요합니다")
    };
    match v["op"].as_str().unwrap_or("") {
        "ledger" => {
            let calculated;
            let events = if let Some(input) = v.get("journal_input") {
                calculated = chart_trades_journal::journal::build(input)?;
                calculated["events"]
                    .as_array()
                    .ok_or("events 배열이 필요합니다")?
                    .as_slice()
            } else {
                rows()?
            };
            Ok(json!({"appended":export::write_ledger(dir, events)?}))
        }
        "summary" => {
            let calculated;
            let stats = if let Some(input) = v.get("trade_rows") {
                let mut summaries = Vec::new();
                for strategy in ["A", "B", "C"] {
                    let result = chart_trades_journal::trades::build(
                        input.as_array().ok_or("trade_rows 배열이 필요합니다")?,
                        &format!("sig{strategy}"),
                        &Default::default(),
                        false,
                    )?;
                    summaries.push(json!({"strategy":strategy,"stats":result[1]}));
                }
                calculated = summaries;
                calculated.as_slice()
            } else {
                rows()?
            };
            export::write_trades_summary(dir, stats)?;
            Ok(Value::Null)
        }
        "commentary" => {
            let mut records = Vec::new();
            for event in rows()? {
                records.push(chart_trades_journal::commentary::record(
                    event,
                    v["generated_at"]
                        .as_str()
                        .ok_or("generated_at 인자가 필요합니다")?,
                )?);
            }
            let path = export::write_commentary(
                dir,
                v["filename"].as_str().ok_or("filename 인자가 필요합니다")?,
                &records,
            )?;
            Ok(json!({"filename":path.file_name().and_then(|x|x.to_str())}))
        }
        "prompt" => {
            let prompt = export::render_commentary_prompt(&v["event"])?;
            let path = export::write_prompt_file(
                dir,
                v["token"].as_str().ok_or("token 인자가 필요합니다")?,
                &prompt,
            )?;
            Ok(json!({"filename":path.file_name().and_then(|x|x.to_str())}))
        }
        "files" => Ok(json!(export::ledger_files(dir)?
            .iter()
            .map(|p| p.file_name().and_then(|n| n.to_str()).unwrap_or(""))
            .collect::<Vec<_>>())),
        _ => Err("알 수 없는 검증 명령".into()),
    }
}
fn main() -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let result = serde_json::from_str::<Value>(&line)
            .map_err(|e| e.to_string())
            .and_then(|v| {
                run(&v).map_err(|e| {
                    if let Some(e) = e.downcast_ref::<io::Error>() {
                        format!("{:?}", e.kind())
                    } else {
                        e.to_string()
                    }
                })
            });
        let value = match result {
            Ok(value) => json!({"ok":value}),
            Err(error) => json!({"error":error}),
        };
        writeln!(stdout, "{value}")?;
    }
    Ok(())
}
