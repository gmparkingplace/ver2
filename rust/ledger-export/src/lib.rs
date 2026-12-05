//! 계산하지 않고 호출자가 지정한 디렉터리에서만 원본 파일 형식을 재현한다.
use chart_json_compat::{dumps, Layout};
use chart_trades_journal::{repr, text};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

fn invalid(message: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}
fn field<'a>(row: &'a Value, key: &str) -> io::Result<&'a Value> {
    row.get(key)
        .ok_or_else(|| invalid(format!("KeyError: '{key}'")))
}

/// `json.dumps(ensure_ascii=False)`의 공백·키 순서·숫자·비유한수 수송 태그.
/// NaN 정리는 계산 계층의 `journal::clean` 책임이다.
pub fn render_json(value: &Value) -> io::Result<String> {
    match value {
        Value::Object(m) if m.len() == 1 && m.contains_key("__float__") => {
            match m["__float__"].as_str() {
                Some(s @ ("NaN" | "Infinity" | "-Infinity")) => Ok(s.into()),
                _ => Err(invalid("비유한수 태그가 잘못되었습니다")),
            }
        }
        Value::Object(m) => {
            let parts = m
                .iter()
                .map(|(k, v)| {
                    Ok(format!(
                        "{}: {}",
                        render_json(&Value::from(k.as_str()))?,
                        render_json(v)?
                    ))
                })
                .collect::<io::Result<Vec<_>>>()?;
            Ok(format!("{{{}}}", parts.join(", ")))
        }
        Value::Array(a) => Ok(format!(
            "[{}]",
            a.iter()
                .map(render_json)
                .collect::<io::Result<Vec<_>>>()?
                .join(", ")
        )),
        _ => dumps(value, Layout::Body).map_err(invalid),
    }
}

/// 입력 행의 순서를 유지한다. 파이프·개행을 이스케이프하지 않는 원본 표 형식이다.
pub fn render_ledger_table(rows: &[Value]) -> io::Result<String> {
    let mut out = String::from("# P2c 근거 열람표 (저장값, 재계산값 아님)\n\n| 봉 | 전략 | 방향 | 근거 | 지표값 | 시장/섹터 추세 | 베타m60/s60 |\n| --- | --- | --- | --- | --- | --- | ---: |\n");
    for row in rows {
        let m = field(row, "market_ref")?;
        let s = field(row, "sector_ref")?;
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {}/{} | {}/{} |\n",
            text(field(row, "signal_bar_close")?)
                .chars()
                .take(10)
                .collect::<String>(),
            text(field(row, "strategy")?),
            if field(row, "side")? == "entry" {
                "매수"
            } else {
                "청산"
            },
            text(field(row, "reason_desc")?),
            repr(field(row, "indicator_now")?),
            text(field(m, "trend")?),
            text(field(s, "trend")?),
            text(field(m, "beta_60")?),
            text(field(s, "beta_60")?)
        ));
    }
    Ok(out)
}

/// 기존 파일의 ID만 제외하고 append한 다음 표를 덮어쓴다. 디렉터리는 생성하지 않는다.
/// 같은 입력 내부의 중복 ID와 기존 마지막 행의 개행 부재도 원본 그대로 유지한다.
pub fn write_ledger(dir: &Path, rows: &[Value]) -> io::Result<usize> {
    let ledger = dir.join("ledger.jsonl");
    let mut seen = HashSet::new();
    if ledger.try_exists()? {
        // Python read_text의 범용 개행 처리와 splitlines의 빈 줄을 보존한다.
        for line in fs::read_to_string(&ledger)?.split([
            '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}',
            '\u{2029}',
        ]) {
            if !line.trim().is_empty() {
                let row: Value = serde_json::from_str(line).map_err(invalid)?;
                seen.insert(render_json(field(&row, "event_id")?)?);
            }
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).open(ledger)?;
    let mut appended = 0;
    for row in rows {
        if !seen.contains(&render_json(field(row, "event_id")?)?) {
            writeln!(file, "{}", render_json(row)?)?;
            appended += 1;
        }
    }
    fs::write(dir.join("ledger_table.md"), render_ledger_table(rows)?)?;
    Ok(appended)
}

/// `rows`는 `{strategy, stats}` 목록이며 stats는 기존 trades 계산 결과 그대로다.
pub fn render_trades_summary(rows: &[Value]) -> io::Result<String> {
    let mut out = String::from("# P3 거래 요약 (exp002, 평가구간, t+1 시가·전액/전량·비용 0)\n\n- 초기자본 10,000 USD, 소수점 주식 허용(연구용), 분할·배당 조정가격 기준.\n\n");
    for row in rows {
        let st = field(row, "stats")?;
        out.push_str(&format!("## 전략 {}\n- 완료 {}건, 미청산(평가) {}건, 미체결(마지막봉) {}건\n- 무시: 중복매수 {}건, 미보유청산 {}건\n\n",
            text(field(row,"strategy")?), text(field(st,"completed")?), text(field(st,"open")?),
            text(field(st,"unfilled")?), text(field(st,"skip_dup_entry")?), text(field(st,"skip_exit_flat")?)));
    }
    Ok(out)
}

pub fn write_trades_summary(dir: &Path, rows: &[Value]) -> io::Result<()> {
    fs::write(dir.join("trades_summary.md"), render_trades_summary(rows)?)
}

fn basename(name: &str) -> io::Result<()> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "파일명에 경로를 넣을 수 없습니다",
        )),
    }
}

/// 원본처럼 파일명 안의 모든 `ledger`를 `commentaries`로 바꾼다.
pub fn commentary_filename(ledger_filename: &str) -> io::Result<String> {
    basename(ledger_filename)?;
    Ok(ledger_filename.replace("ledger", "commentaries"))
}

/// 원본의 ledger_*.jsonl 사전순 우선, 없을 때 ledger.jsonl 대체 규칙.
pub fn ledger_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|n| n.starts_with("ledger_") && n.ends_with(".jsonl"))
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    if paths.is_empty() && dir.join("ledger.jsonl").try_exists()? {
        paths.push(dir.join("ledger.jsonl"));
    }
    Ok(paths)
}

/// 이미 계산한 해설 기록을 덮어쓴다. 빈 목록도 LF 하나를 쓴다.
/// generated_at·backend·model과 키 순서는 호출자가 제공한 기록에서 변경하지 않는다.
pub fn write_commentary(dir: &Path, ledger_filename: &str, rows: &[Value]) -> io::Result<PathBuf> {
    let path = dir.join(commentary_filename(ledger_filename)?);
    let body = rows
        .iter()
        .map(render_json)
        .collect::<io::Result<Vec<_>>>()?
        .join("\n")
        + "\n";
    fs::write(&path, body)?;
    Ok(path)
}

pub fn render_commentary_prompt(event: &Value) -> io::Result<String> {
    Ok(format!("주식 연구 기록 해설자. 아래 JSON의 값만 사용해 3문장 한국어 해설을 작성하라.\n모르는 값은 만들지 말고, 미래를 예측하지 말라. 마지막 문장은 반드시 '{}'로 끝내라.\n'추천', '매수하세요', '매도하세요' 같은 권유 표현을 쓰지 말라.\n{}", chart_trades_journal::commentary::DISCLAIMER, render_json(event)?))
}

/// Python NamedTemporaryFile 기본 prefix/suffix를 재현한다. 고유 token은 호출자가 주입한다.
/// 충돌 시 기존 파일을 덮어쓰지 않는다. 내용 끝에 개행을 추가하지 않는다.
pub fn write_prompt_file(dir: &Path, token: &str, prompt: &str) -> io::Result<PathBuf> {
    let name = format!("tmp{token}.txt");
    basename(&name)?;
    let path = dir.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(prompt.as_bytes())?;
    Ok(path)
}

/// 원본 finally처럼 성공·실패 모두 프롬프트 파일을 회수한다. 외부 실행은 하지 않는다.
pub fn with_prompt_file<T>(
    dir: &Path,
    token: &str,
    prompt: &str,
    consume: impl FnOnce(&Path) -> io::Result<T>,
) -> io::Result<T> {
    let path = write_prompt_file(dir, token, prompt)?;
    let result = consume(&path);
    fs::remove_file(&path)?;
    result
}
