//! Python/Node 없이 창 상태·UI 점검·자식 트리를 검사하는 검증 전용 도구.
use serde_json::Value;
use std::{fs, path::Path};

fn main() {
    if let Err(err) = run() {
        eprintln!("검증 실패: {err}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("state") => {
            let value: Value = serde_json::from_str(&fs::read_to_string(&args[1])?)?;
            assert_eq!(
                value,
                serde_json::json!({"width":900,"height":600,"x":60,"y":40})
            );
            println!("저장된 창 상태 확인: {value}");
        }
        Some("ui") => {
            let log = fs::read_to_string(&args[1])?;
            let mode = &args[2];
            let mut found = None;
            for line in log.lines().filter(|line| line.contains("페이지 점검(")) {
                let Some((_, raw)) = line.split_once(") ") else {
                    continue;
                };
                let text: String = serde_json::from_str(raw)?;
                let value: Value = serde_json::from_str(&text)?;
                if (mode == "tradingview" && value["tradingView"]["version"] == "5.0.8")
                    || (mode != "tradingview"
                        && value["ui"]["protocol"] == "chart-ui/1"
                        && value["ui"]["api"]["loading"] == false)
                {
                    found = Some(value);
                }
            }
            let value = found.ok_or("준비된 화면 점검 없음")?;
            if mode == "tradingview" {
                let tv = &value["tradingView"];
                assert_eq!(value["errors"], serde_json::json!([]));
                assert_eq!(value["renderer"], "undefined");
                assert!(value["pixels"]["colors"].as_u64().unwrap_or(0) > 10);
                assert_eq!(value["symbolCount"], 14);
                assert_eq!(tv["selection"], "rsi");
                assert_eq!(tv["indicatorChart"], true);
                assert_eq!(tv["priceLines"], 4);
                assert!(tv["candleCount"].as_u64().unwrap_or(0) >= 200);
                assert!(tv["strategyMarkers"].as_u64().unwrap_or(0) > 0);
                assert_eq!(tv["screenerVisible"], true);
                let origin = value["href"].as_str().ok_or("화면 주소 없음")?.trim_end_matches('/');
                assert!(origin.starts_with("http://127.0.0.1:"));
                let requests = value["apiRequests"].as_array().ok_or("API 요청 없음")?;
                assert!(requests.iter().filter_map(Value::as_str).any(|url| {
                    url.strip_prefix(origin).is_some_and(|path| path.starts_with("/api/lookup?"))
                }));
                assert!(get(origin, "/api/universe")?.contains("200 OK"));
                println!("TradingView 주·보조 차트, 같은 출처 조회, 화면 오류 0: {value}");
                return Ok(());
            }
            assert_eq!(value["errors"], serde_json::json!([]));
            assert_eq!(value["uiErrors"], serde_json::json!([]));
            assert_eq!(value["ui"]["errorCount"], 0);
            assert!(value["pixels"]["samples"].as_u64().unwrap_or(0) > 1000);
            assert!(value["pixels"]["opaque"].as_u64().unwrap_or(0) > 1000);
            assert!(value["pixels"]["colors"].as_u64().unwrap_or(0) > 10);
            if mode == "offline" {
                assert_eq!(value["ui"]["api"]["mode"], "file");
                assert_eq!(value["symbolCount"], 14);
                assert!(!value["symbolTitle"].as_str().unwrap_or("").is_empty());
                assert_eq!(value["href"], "chart://localhost/index.html");
                assert_eq!(value["apiRequests"], serde_json::json!([]));
            } else {
                assert_eq!(value["ui"]["api"]["mode"], "api");
                assert!(value["href"]
                    .as_str()
                    .unwrap()
                    .starts_with("http://127.0.0.1:"));
                assert_eq!(value["search"], "");
                let requests = value["apiRequests"].as_array().ok_or("API 요청 없음")?;
                assert!(requests
                    .iter()
                    .any(|r| r.as_str().unwrap_or("").contains("/api/universe")));
                let origin = value["href"].as_str().unwrap().trim_end_matches('/');
                let universe = get(origin, "/api/universe")?;
                assert!(universe.contains("200 OK"));
                println!("독립 GET /api/universe: {universe}");
                if mode == "error" {
                    let error = value["ui"]["api"]["error"]
                        .as_str()
                        .ok_or("화면 오류 없음")?;
                    assert!(value["dataMode"].as_str().unwrap().contains("오류"));
                    let lookup = requests
                        .iter()
                        .filter_map(Value::as_str)
                        .find(|url| url.contains("/api/lookup?"))
                        .ok_or("lookup 요청 없음")?;
                    let path = lookup.strip_prefix(origin).ok_or("같은 출처가 아님")?;
                    let wire = get(origin, path)?;
                    assert!(!wire.contains("200 OK"));
                    let body = wire.split_once("\r\n\r\n").ok_or("HTTP 본문 없음")?.1;
                    let envelope: Value = serde_json::from_str(body)?;
                    let server_error = envelope["error"].as_str().ok_or("오류 봉투 없음")?;
                    assert!(
                        error.contains(server_error),
                        "화면과 서버 오류 불일치: {error} / {server_error}"
                    );
                    println!("독립 GET 오류 봉투: {wire}");
                    println!("API 오류 봉투의 화면 반영 확인: {error}");
                } else {
                    println!("API 모드 화면: {}", value["dataMode"]);
                }
            }
            println!(
                "UI 상태·오류 0·캔버스 표본 확인: {}",
                serde_json::to_string(&value)?
            );
        }
        Some("tree") => {
            let pid = args[1].parse::<u32>()?;
            let mut count = 0;
            tree(pid, &mut count)?;
            println!("자식 트리 {count}개 확인, python/node 0개");
        }
        _ => {
            return Err(
                "사용법: verify_evidence state <파일> | ui <로그> tradingview|app|error|offline | tree <PID>"
                    .into(),
            )
        }
    }
    Ok(())
}
fn get(origin: &str, path: &str) -> Result<String, Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    let address = origin.strip_prefix("http://").ok_or("HTTP 주소 아님")?;
    let mut stream = std::net::TcpStream::connect(address)?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: {address}\r\nConnection: close\r\n\r\n"
    )?;
    let mut wire = String::new();
    stream.read_to_string(&mut wire)?;
    Ok(wire)
}

fn tree(pid: u32, count: &mut usize) -> Result<(), Box<dyn std::error::Error>> {
    let base = format!("/proc/{pid}");
    let raw = fs::read(Path::new(&base).join("cmdline"))?;
    let words: Vec<_> = raw
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf8_lossy)
        .collect();
    let exe = words.first().ok_or("빈 cmdline")?.to_lowercase();
    let name = Path::new(&exe).file_name().unwrap().to_string_lossy();
    assert!(
        !name.contains("python") && name != "node" && name != "nodejs",
        "금지 실행기: {words:?}"
    );
    println!("pid={pid} cmdline={words:?}");
    *count += 1;
    // WebKit이 보조 스레드에서 만든 자식도 모든 task의 children으로 모은다.
    let mut children = std::collections::BTreeSet::new();
    for task in fs::read_dir(format!("{base}/task"))? {
        let path = task?.path().join("children");
        if let Ok(text) = fs::read_to_string(path) {
            for child in text.split_whitespace() {
                children.insert(child.parse::<u32>()?);
            }
        }
    }
    for child in children {
        tree(child, count)?;
    }
    Ok(())
}
