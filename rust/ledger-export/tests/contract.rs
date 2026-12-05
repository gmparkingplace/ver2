//! 모든 쓰기는 이 시험이 소유한 임시 디렉터리에서만 수행한다.
use chart_ledger_export::*;
use serde_json::{json, Value};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
struct Owned(PathBuf);
impl Owned {
    fn new() -> io::Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "chart-ledger-contract-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // 이 객체가 create_dir로 직접 생성한 절대 경로만 회수한다.
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn 원본_두번_기록한_전체_파일_바이트를_재생한다() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let first = include_str!("../verification/original-1.jsonl");
    assert_eq!(first, include_str!("../verification/original-2.jsonl"));
    let mut count = 0;
    for line in first.lines() {
        let case: Value = serde_json::from_str(line)?;
        let owner = Owned::new()?;
        let dir = owner.0.join("산출물");
        if case["missing"] != true {
            fs::create_dir(&dir)?;
            if let Some(seed) = case["seed"].as_object() {
                for (name, body) in seed {
                    fs::write(
                        dir.join(name),
                        body.as_str().ok_or("문자열 기록이 필요합니다")?,
                    )?;
                }
            }
        }
        let mut request = case["request"].clone();
        request["dir"] = json!(dir.to_str().ok_or("UTF-8 경로가 필요합니다")?);
        let mut child = Command::new(env!("CARGO_BIN_EXE_chart-ledger-export"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().ok_or("표준입력이 필요합니다")?;
        writeln!(stdin, "{request}")?;
        drop(stdin);
        let output = child.wait_with_output()?;
        assert!(output.status.success(), "{}", case["label"]);
        let actual: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(actual, case["result"], "{}", case["label"]);
        let expected = case["files"].as_object().ok_or("파일 기록이 필요합니다")?;
        let actual_count = if dir.exists() {
            fs::read_dir(&dir)?.count()
        } else {
            0
        };
        assert_eq!(actual_count, expected.len(), "{}", case["label"]);
        for (name, bytes) in expected {
            assert_eq!(
                fs::read(dir.join(name))?,
                bytes.as_str().ok_or("문자열 기록이 필요합니다")?.as_bytes(),
                "{} / {name}",
                case["label"]
            );
        }
        count += 1;
    }
    assert_eq!(count, 39);
    Ok(())
}

fn event(id: &str) -> Value {
    json!({"event_id":id,"signal_bar_close":"2024-01-02T16:00:00-04:00","strategy":"A","side":"entry","reason_desc":"근거🙂|그대로","indicator_now":{"sma20":1.0,"sma60":2},"market_ref":{"trend":"up","beta_60":1.0},"sector_ref":{"trend":"down","beta_60":null}})
}

#[test]
fn 빈_원장과_빈_해설의_개행은_다르다() -> io::Result<()> {
    let d = Owned::new()?;
    assert_eq!(write_ledger(&d.0, &[])?, 0);
    assert_eq!(fs::read(d.0.join("ledger.jsonl"))?, b"");
    let p = write_commentary(&d.0, "ledger.jsonl", &[])?;
    assert_eq!(fs::read(p)?, b"\n");
    Ok(())
}
#[test]
fn 기존_id만_제외하고_호출내_중복은_유지한다() -> io::Result<()> {
    let d = Owned::new()?;
    let a = event("가");
    let b = event("나");
    assert_eq!(write_ledger(&d.0, &[a.clone(), a.clone()])?, 2);
    assert_eq!(write_ledger(&d.0, &[a, b.clone(), b])?, 2);
    assert_eq!(
        fs::read_to_string(d.0.join("ledger.jsonl"))?
            .lines()
            .count(),
        4
    );
    Ok(())
}
#[test]
fn 마지막_개행_없는_파일에_개행을_보충하지_않는다() -> io::Result<()> {
    let d = Owned::new()?;
    let initial = render_json(&event("기존"))?;
    fs::write(d.0.join("ledger.jsonl"), &initial)?;
    let next = event("추가");
    write_ledger(&d.0, std::slice::from_ref(&next))?;
    assert_eq!(
        fs::read_to_string(d.0.join("ledger.jsonl"))?,
        initial + &render_json(&next)? + "\n"
    );
    Ok(())
}
#[test]
fn 표는_누적_원장이_아니라_이번_행으로_덮어쓴다() -> io::Result<()> {
    let d = Owned::new()?;
    write_ledger(&d.0, &[event("처음")])?;
    write_ledger(&d.0, &[])?;
    assert_eq!(
        fs::read_to_string(d.0.join("ledger_table.md"))?,
        render_ledger_table(&[])?
    );
    Ok(())
}
#[test]
fn 한글_이모지_파이프와_숫자형을_변경하지_않는다() -> io::Result<()> {
    assert_eq!(
        render_json(&json!({"한글🙂|":1.0,"정수":1,"음수영":-0.0,"작은수":1e-7}))?,
        "{\"한글🙂|\": 1.0, \"정수\": 1, \"음수영\": -0.0, \"작은수\": 1e-07}"
    );
    assert!(render_ledger_table(&[event("가")])?.contains("근거🙂|그대로"));
    Ok(())
}
#[test]
fn 파일명은_모든_ledger를_치환한다() -> io::Result<()> {
    assert_eq!(
        commentary_filename("ledger_ledger_한글🙂.jsonl")?,
        "commentaries_commentaries_한글🙂.jsonl"
    );
    assert!(commentary_filename("../ledger.jsonl").is_err());
    Ok(())
}
#[test]
fn 파일_선택은_접미_원장_정렬을_우선한다() -> io::Result<()> {
    let d = Owned::new()?;
    for name in [
        "ledger.jsonl",
        "ledger_z.jsonl",
        "ledger_A.jsonl",
        "ledger_.jsonl",
    ] {
        fs::write(d.0.join(name), "")?;
    }
    let names: Vec<_> = ledger_files(&d.0)?
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    assert_eq!(names, ["ledger_.jsonl", "ledger_A.jsonl", "ledger_z.jsonl"]);
    Ok(())
}
#[test]
fn 기본_원장은_접미_원장이_없을때만_선택한다() -> io::Result<()> {
    let d = Owned::new()?;
    assert!(ledger_files(&d.0)?.is_empty());
    fs::write(d.0.join("ledger.jsonl"), "")?;
    assert_eq!(ledger_files(&d.0)?, [d.0.join("ledger.jsonl")]);
    Ok(())
}
#[test]
fn 프롬프트는_bom과_끝_개행없이_기록한다() -> io::Result<()> {
    let d = Owned::new()?;
    let prompt = render_commentary_prompt(&event("가"))?;
    let path = write_prompt_file(&d.0, "fixed123", &prompt)?;
    assert_eq!(
        path.file_name().and_then(|n| n.to_str()),
        Some("tmpfixed123.txt")
    );
    let body = fs::read(path)?;
    assert_eq!(body, prompt.as_bytes());
    assert!(!body.starts_with(&[0xef, 0xbb, 0xbf]));
    assert!(!body.ends_with(b"\n"));
    Ok(())
}
#[test]
fn 프롬프트_충돌시_기존_파일을_보존한다() -> io::Result<()> {
    let d = Owned::new()?;
    let p = write_prompt_file(&d.0, "고정", "먼저")?;
    assert_eq!(
        write_prompt_file(&d.0, "고정", "나중")
            .err()
            .map(|e| e.kind()),
        Some(io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read_to_string(p)?, "먼저");
    Ok(())
}
#[test]
fn 프롬프트_수신_성공과_실패_모두_파일을_회수한다() -> io::Result<()> {
    let d = Owned::new()?;
    let size = with_prompt_file(&d.0, "성공", "내용", |p| Ok(fs::read(p)?.len()))?;
    assert_eq!(size, "내용".len());
    let failed: io::Result<()> = with_prompt_file(&d.0, "실패", "내용", |_| {
        Err(io::Error::other("합성 실패"))
    });
    assert!(failed.is_err());
    assert_eq!(fs::read_dir(&d.0)?.count(), 0);
    Ok(())
}
#[test]
fn 디렉터리가_없으면_자동_생성하지_않는다() -> io::Result<()> {
    let d = Owned::new()?;
    let missing = d.0.join("없음");
    assert_eq!(
        write_ledger(&missing, &[]).err().map(|e| e.kind()),
        Some(io::ErrorKind::NotFound)
    );
    assert_eq!(
        write_trades_summary(&missing, &[]).err().map(|e| e.kind()),
        Some(io::ErrorKind::NotFound)
    );
    assert_eq!(
        write_commentary(&missing, "ledger.jsonl", &[])
            .err()
            .map(|e| e.kind()),
        Some(io::ErrorKind::NotFound)
    );
    assert_eq!(
        write_prompt_file(&missing, "고정", "내용")
            .err()
            .map(|e| e.kind()),
        Some(io::ErrorKind::NotFound)
    );
    assert!(!missing.exists());
    Ok(())
}
#[test]
fn 해설은_키_순서와_고정_시각을_보존하며_덮어쓴다() -> io::Result<()> {
    let d = Owned::new()?;
    let rows = [
        json!({"event_id":"가🙂","backend":"template","model":"","commentary":"내용|그대로","generated_at":"2026-12-04T00:00:00+00:00"}),
    ];
    let path = write_commentary(&d.0, "ledger.jsonl", &rows)?;
    assert_eq!(fs::read_to_string(&path)?, render_json(&rows[0])? + "\n");
    write_commentary(&d.0, "ledger.jsonl", &[])?;
    assert_eq!(fs::read(path)?, b"\n");
    Ok(())
}
