//! Rust 서버를 자식 프로세스로 띄우고 표준 출력의 주소를 읽는다.
//!
//! 서버 계약(`rust/app/src/server.rs`): 인자 검증 뒤 127.0.0.1 에 바인드하고
//! `http://127.0.0.1:<실제포트>` 한 줄을 표준 출력에 쓰고 flush 한다.
//! 이 모듈은 그 한 줄만 주소로 인정한다. 루프백이 아닌 주소는 거부한다.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::log;

const STDERR_TAIL_LINES: usize = 20;
const MONITOR_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub enum ServerEvent {
    /// 주소 줄을 읽었다. 이 시점부터 창에 페이지를 요청할 수 있다.
    Ready { generation: u64, url: String },
    /// 주소를 읽기 전에 실패했다(즉시 종료, 잘못된 주소 줄, 표준 출력 조기 종료).
    StartFailed { generation: u64, message: String },
    /// 준비 뒤 또는 준비 전에 자식이 종료됐다. `stderr_tail` 은 진단용 마지막 줄들.
    Exited {
        generation: u64,
        code: Option<i32>,
        stderr_tail: String,
    },
}

pub type Emit = Arc<dyn Fn(ServerEvent) + Send + Sync>;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub program: PathBuf,
    pub args: Vec<String>,
}

pub struct ServerProcess {
    pid: u32,
    slot: Arc<Mutex<Option<Child>>>,
    stopping: Arc<AtomicBool>,
    #[allow(dead_code)]
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl ServerProcess {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// 자식을 SIGKILL 로 끝내고 회수한다. 이미 회수됐으면 None.
    pub fn stop(&mut self) -> Option<ExitStatus> {
        self.stopping.store(true, Ordering::SeqCst);
        let mut guard = self.slot.lock().ok()?;
        let mut child = guard.take()?;
        drop(guard);
        let _ = child.kill();
        child.wait().ok()
    }
}

pub fn spawn(config: &ServerConfig, generation: u64, emit: Emit) -> std::io::Result<ServerProcess> {
    let mut command = Command::new(&config.program);
    command
        .args(&config.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let pid = child.id();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("서버 표준 출력을 열지 못했습니다"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| std::io::Error::other("서버 표준 오류를 열지 못했습니다"))?;

    let slot = Arc::new(Mutex::new(Some(child)));
    let stopping = Arc::new(AtomicBool::new(false));
    let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));

    // 표준 출력: 첫 `http://...` 줄만 주소로 쓰고, 나머지는 그대로 기록한다.
    {
        let emit = emit.clone();
        let tail = stderr_tail.clone();
        let builder = thread::Builder::new().name(format!("server-stdout-{generation}"));
        builder
            .spawn(move || read_stdout(stdout, generation, emit, tail))
            .map_err(|err| {
                // 스레드를 못 만들면 자식을 회수하고 실패로 돌려준다.
                if let Ok(mut guard) = slot.lock() {
                    if let Some(mut child) = guard.take() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
                err
            })?;
    }

    // 표준 오류: 즉시 기록하고 실패 보고에 쓸 마지막 줄을 보관한다.
    {
        let tail = stderr_tail.clone();
        thread::Builder::new()
            .name(format!("server-stderr-{generation}"))
            .spawn(move || read_stderr(stderr, tail))?;
    }

    // 자식 종료 감시: 50ms 간격 try_wait. 회수/종료 중이면 이벤트를 보내지 않는다.
    {
        let emit = emit.clone();
        let slot = slot.clone();
        let stopping = stopping.clone();
        let tail = stderr_tail.clone();
        thread::Builder::new()
            .name(format!("server-monitor-{generation}"))
            .spawn(move || monitor(slot, stopping, tail, generation, emit))?;
    }

    Ok(ServerProcess {
        pid,
        slot,
        stopping,
        stderr_tail,
    })
}

fn read_stdout(
    stdout: std::process::ChildStdout,
    generation: u64,
    emit: Emit,
    tail: Arc<Mutex<VecDeque<String>>>,
) {
    let mut reader = BufReader::new(stdout);
    let mut buffer = String::new();
    let mut ready = false;
    loop {
        buffer.clear();
        match reader.read_line(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(err) => {
                emit(ServerEvent::StartFailed {
                    generation,
                    message: format!("서버 표준 출력을 읽지 못했습니다: {err}"),
                });
                return;
            }
        }
        let line = buffer.trim_end_matches(['\n', '\r']);
        if !ready {
            match parse_address_line(line) {
                Some(Ok(url)) => {
                    ready = true;
                    emit(ServerEvent::Ready { generation, url });
                    continue;
                }
                Some(Err(message)) => {
                    emit(ServerEvent::StartFailed {
                        generation,
                        message: format!(
                            "서버 주소 줄이 올바르지 않습니다: {message} (줄: {line:?})"
                        ),
                    });
                    return;
                }
                None => {}
            }
        }
        log::server_stdout(line);
    }
    if !ready {
        let suffix = tail_suffix(&tail);
        emit(ServerEvent::StartFailed {
            generation,
            message: format!("서버가 주소를 출력하기 전에 표준 출력이 닫혔습니다{suffix}"),
        });
    }
}

fn read_stderr(stderr: std::process::ChildStderr, tail: Arc<Mutex<VecDeque<String>>>) {
    let mut reader = BufReader::new(stderr);
    let mut buffer = String::new();
    loop {
        buffer.clear();
        match reader.read_line(&mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let line = buffer.trim_end_matches(['\n', '\r']);
        log::server_stderr(line);
        if let Ok(mut tail) = tail.lock() {
            if tail.len() == STDERR_TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(line.to_owned());
        }
    }
}

fn monitor(
    slot: Arc<Mutex<Option<Child>>>,
    stopping: Arc<AtomicBool>,
    tail: Arc<Mutex<VecDeque<String>>>,
    generation: u64,
    emit: Emit,
) {
    loop {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        let mut guard = match slot.lock() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        let Some(child) = guard.as_mut() else {
            return;
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                *guard = None;
                drop(guard);
                emit(ServerEvent::Exited {
                    generation,
                    code: status.code(),
                    stderr_tail: tail_string(&tail),
                });
                return;
            }
            Ok(None) => {
                drop(guard);
                thread::sleep(MONITOR_INTERVAL);
            }
            Err(_) => {
                *guard = None;
                drop(guard);
                emit(ServerEvent::Exited {
                    generation,
                    code: None,
                    stderr_tail: tail_string(&tail),
                });
                return;
            }
        }
    }
}

fn tail_string(tail: &Arc<Mutex<VecDeque<String>>>) -> String {
    tail.lock()
        .map(|tail| {
            tail.iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn tail_suffix(tail: &Arc<Mutex<VecDeque<String>>>) -> String {
    let lines = tail_string(tail);
    if lines.is_empty() {
        String::new()
    } else {
        format!(" (표준 오류 마지막 줄: {lines})")
    }
}

/// 서버 표준 출력 한 줄에서 부팅 주소를 읽는다.
///
/// - `None`: `http://` 로 시작하지 않는 일반 출력. 주소 대기 중이면 무시하고 계속 읽는다.
/// - `Some(Ok(url))`: 계약에 맞는 루프백 주소.
/// - `Some(Err(message))`: 주소처럼 보이지만 계약 위반. 재기동 실패로 처리한다.
pub fn parse_address_line(line: &str) -> Option<Result<String, String>> {
    let token = line.split_whitespace().next()?;
    if !token.starts_with("http://") {
        return None;
    }
    Some(validate_loopback_http_url(token))
}

fn validate_loopback_http_url(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("http://")
        .expect("호출자가 접두사를 확인한다")
        .trim_end_matches('/');
    if rest.is_empty() {
        return Err("호스트가 없습니다".into());
    }
    if rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return Err(
            "주소에 경로·질의·조각이 붙었습니다. 데스크톱 셸은 서버 기준 주소만 받습니다".into(),
        );
    }
    let (host, port_text) = if let Some(after_bracket) = rest.strip_prefix('[') {
        let (inner, tail) = after_bracket
            .split_once(']')
            .ok_or_else(|| "IPv6 주소의 대괄호가 닫히지 않았습니다".to_owned())?;
        let port = tail
            .strip_prefix(':')
            .ok_or_else(|| "포트가 없습니다".to_owned())?;
        (format!("[{inner}]"), port)
    } else {
        let (host, port) = rest
            .rsplit_once(':')
            .ok_or_else(|| "호스트:포트 형식이 아닙니다".to_owned())?;
        (host.to_owned(), port)
    };
    if host.is_empty() {
        return Err("호스트가 비어 있습니다".into());
    }
    let port: u16 = port_text
        .parse()
        .map_err(|_| format!("포트가 0..=65535 정수가 아닙니다: {port_text:?}"))?;
    if port == 0 {
        return Err("포트 0은 실제 청취 주소가 아닙니다".into());
    }
    if !matches!(host.as_str(), "127.0.0.1" | "localhost" | "[::1]") {
        return Err(format!(
            "루프백 주소가 아닙니다: {host} (허용: 127.0.0.1, localhost, [::1])"
        ));
    }
    Ok(format!("http://{host}:{port}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_loopback_addresses() {
        assert_eq!(
            parse_address_line("http://127.0.0.1:54321"),
            Some(Ok("http://127.0.0.1:54321".to_owned()))
        );
        assert_eq!(
            parse_address_line("http://localhost:8734\r\n"),
            Some(Ok("http://localhost:8734".to_owned()))
        );
        assert_eq!(
            parse_address_line("http://127.0.0.1:4321/"),
            Some(Ok("http://127.0.0.1:4321".to_owned()))
        );
        assert_eq!(
            parse_address_line("http://[::1]:4321"),
            Some(Ok("http://[::1]:4321".to_owned()))
        );
    }

    #[test]
    fn ignores_non_address_lines() {
        assert_eq!(parse_address_line("listen port 0"), None);
        assert_eq!(parse_address_line(""), None);
        assert_eq!(parse_address_line("https://127.0.0.1:1"), None);
    }

    #[test]
    fn rejects_contract_violations() {
        for line in [
            "http://",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:70000",
            "http://0.0.0.0:8734",
            "http://192.168.0.2:8734",
            "http://127.0.0.1:8734/chart-first.html",
            "http://127.0.0.1:8734?x=1",
        ] {
            match parse_address_line(line) {
                Some(Err(_)) => {}
                other => panic!("거부해야 함: {line} => {other:?}"),
            }
        }
    }
}
