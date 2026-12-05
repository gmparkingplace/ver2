//! 단일 인스턴스: `--state-dir` 안의 잠금 파일과 유닉스 소켓.
//!
//! 첫 실행이 잠금 파일(`desktop.lock`, `create_new`로 원자 획득)과 유닉스 소켓을
//! 만들고, 두 번째 실행은 소켓에 `focus`를 보낸 뒤 스스로 종료한다(코드 0).
//! 잠금 소유 프로세스가 죽어 잔여 잠금·소켓이 남으면 다음 실행이 정리하고 새로
//! 획득한다. 사용자 홈·설정은 쓰지 않는다: 폴더는 `--state-dir`로만 받는다.

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use crate::log;

const LOCK_NAME: &str = "desktop.lock";
const SOCKET_NAME: &str = "desktop.sock";
const CONNECT_WAIT: Duration = Duration::from_secs(3);
const RETRY_INTERVAL: Duration = Duration::from_millis(50);

pub enum Acquire {
    /// 이 프로세스가 첫 인스턴스다. `Guard`가 잠금·소켓을 소유한다.
    Primary(Guard),
    /// 이미 실행 중인 인스턴스에 포커스를 요청했다. 이 프로세스는 종료해야 한다.
    Secondary,
}

pub struct Guard {
    socket_path: PathBuf,
    lock_path: PathBuf,
    cleaned: bool,
}

impl Guard {
    /// 소켓·잠금 파일을 지운다. 두 번 호출해도 안전하다.
    pub fn cleanup(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        let socket = fs::remove_file(&self.socket_path);
        let lock = fs::remove_file(&self.lock_path);
        log::info(format!(
            "단일 인스턴스 잠금 정리 lock={} (제거={}) socket={} (제거={})",
            self.lock_path.display(),
            lock.is_ok(),
            self.socket_path.display(),
            socket.is_ok()
        ));
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// 잠금·소켓을 얻거나, 기존 인스턴스에 포커스를 요청한다.
///
/// `on_focus`는 소켓으로 `focus` 요청이 왔을 때 IPC 스레드에서 호출된다.
pub fn acquire<F>(state_dir: &Path, on_focus: F) -> Result<Acquire, String>
where
    F: Fn() + Send + Sync + 'static,
{
    fs::create_dir_all(state_dir).map_err(|err| {
        format!(
            "--state-dir 폴더를 만들지 못했습니다: {}: {err}",
            state_dir.display()
        )
    })?;
    let lock_path = state_dir.join(LOCK_NAME);
    let socket_path = state_dir.join(SOCKET_NAME);
    let deadline = Instant::now() + CONNECT_WAIT;
    let on_focus = std::sync::Arc::new(on_focus);

    loop {
        match create_lock(&lock_path) {
            Ok(()) => break,
            Err(LockError::Held(pid)) => {
                // 소유자가 pid를 아직 쓰지 않았거나 이미 죽었으면 잔여 잠금이다.
                if pid == 0 || !pid_alive(pid) {
                    if pid == 0 && Instant::now() < deadline {
                        // create_new 직후 pid 쓰기 전일 수 있다. 잠깐 기다린다.
                        thread::sleep(RETRY_INTERVAL);
                        continue;
                    }
                    log::info(format!(
                        "잔여 잠금 정리 lock={} pid={pid}",
                        lock_path.display()
                    ));
                    let _ = fs::remove_file(&lock_path);
                    let _ = fs::remove_file(&socket_path);
                    continue;
                }
                match connect_and_focus(&socket_path) {
                    Ok(()) => {
                        log::info(format!(
                            "기존 인스턴스(pid={pid})에 포커스 요청을 보냈습니다. 이 실행은 종료합니다."
                        ));
                        return Ok(Acquire::Secondary);
                    }
                    Err(err) => {
                        if Instant::now() >= deadline {
                            return Err(format!(
                                "기존 인스턴스(pid={pid})가 응답하지 않습니다: {err}"
                            ));
                        }
                        thread::sleep(RETRY_INTERVAL);
                    }
                }
            }
            Err(LockError::Other(message)) => return Err(message),
        }
    }

    // 잠금을 얻었다. 이전 실행이 남긴 소켓 파일을 지우고 새로 만든다.
    let _ = fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path).map_err(|err| {
        format!(
            "단일 인스턴스 소켓을 만들지 못했습니다: {}: {err}",
            socket_path.display()
        )
    })?;
    spawn_ipc(listener, on_focus);
    log::info(format!(
        "단일 인스턴스 잠금 획득 lock={} socket={}",
        lock_path.display(),
        socket_path.display()
    ));
    Ok(Acquire::Primary(Guard {
        socket_path,
        lock_path,
        cleaned: false,
    }))
}

enum LockError {
    /// 이미 다른 프로세스가 잠금을 가졌다. 값은 읽어 낸 pid(없으면 0).
    Held(u32),
    Other(String),
}

fn create_lock(path: &Path) -> Result<(), LockError> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            let content = format!("pid={}\n", std::process::id());
            file.write_all(content.as_bytes())
                .map_err(|err| LockError::Other(format!("잠금 파일에 쓰지 못했습니다: {err}")))?;
            file.flush()
                .map_err(|err| LockError::Other(format!("잠금 파일을 비우지 못했습니다: {err}")))?;
            Ok(())
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            Err(LockError::Held(read_lock_pid(path).unwrap_or(0)))
        }
        Err(err) => Err(LockError::Other(format!(
            "잠금 파일을 만들지 못했습니다: {}: {err}",
            path.display()
        ))),
    }
}

fn read_lock_pid(path: &Path) -> Option<u32> {
    let text = fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix("pid="))
        .and_then(|value| value.trim().parse().ok())
}

fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn connect_and_focus(socket_path: &Path) -> Result<(), String> {
    let mut stream =
        UnixStream::connect(socket_path).map_err(|err| format!("소켓 연결 실패: {err}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .map_err(|err| format!("읽기 제한 시간 설정 실패: {err}"))?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .map_err(|err| format!("쓰기 제한 시간 설정 실패: {err}"))?;
    stream
        .write_all(b"focus\n")
        .map_err(|err| format!("포커스 요청 전송 실패: {err}"))?;
    stream.flush().ok();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|err| format!("포커스 응답을 읽지 못했습니다: {err}"))?;
    if line.trim() == "ok" {
        Ok(())
    } else {
        Err(format!("예상 밖 응답: {line:?}"))
    }
}

fn spawn_ipc<F>(listener: UnixListener, on_focus: std::sync::Arc<F>)
where
    F: Fn() + Send + Sync + 'static,
{
    let _ = thread::Builder::new()
        .name("single-instance-ipc".to_owned())
        .spawn(move || {
            for stream in listener.incoming() {
                let stream = match stream {
                    Ok(stream) => stream,
                    Err(_) => break,
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                {
                    let mut reader = BufReader::new(&stream);
                    if reader.read_line(&mut line).is_err() {
                        continue;
                    }
                }
                let mut writer = &stream;
                match line.trim() {
                    "focus" => {
                        on_focus();
                        let _ = writer.write_all(b"ok\n");
                    }
                    "ping" => {
                        let _ = writer.write_all(b"pong\n");
                    }
                    _ => {
                        let _ = writer.write_all(b"err\n");
                    }
                }
                let _ = writer.flush();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn temp_state(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "chart-desktop-single-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("폴더");
        dir
    }

    #[test]
    fn first_is_primary_and_second_gets_focus() {
        let dir = temp_state("basic");
        let focus_count = Arc::new(AtomicUsize::new(0));
        let counter = focus_count.clone();
        let primary = acquire(&dir, move || {
            counter.fetch_add(1, Ordering::SeqCst);
        })
        .expect("첫 인스턴스");
        let mut guard = match primary {
            Acquire::Primary(guard) => guard,
            Acquire::Secondary => panic!("첫 실행이 Secondary 이면 안 됨"),
        };
        assert!(guard.lock_path.exists());
        assert!(guard.socket_path.exists());
        let second = acquire(&dir, || {}).expect("두 번째 인스턴스");
        assert!(matches!(second, Acquire::Secondary));
        // IPC 스레드가 focus 콜백을 처리할 시간을 준다.
        for _ in 0..100 {
            if focus_count.load(Ordering::SeqCst) == 1 {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(focus_count.load(Ordering::SeqCst), 1);
        guard.cleanup();
        assert!(!guard.lock_path.exists());
        assert!(!guard.socket_path.exists());
    }

    #[test]
    fn stale_lock_is_cleaned_up() {
        let dir = temp_state("stale");
        // 죽은 pid를 가진 잠금 파일과 아무도 듣지 않는 소켓 파일을 남긴다.
        fs::write(dir.join(LOCK_NAME), b"pid=999999999\n").expect("잠금");
        let dead_listener = UnixListener::bind(dir.join(SOCKET_NAME)).expect("소켓");
        drop(dead_listener);
        let acquired = acquire(&dir, || {}).expect("잔여 잠금 정리 후 획득");
        let mut guard = match acquired {
            Acquire::Primary(guard) => guard,
            Acquire::Secondary => panic!("잔여 잠금은 정리되어야 함"),
        };
        guard.cleanup();
    }

    #[test]
    fn empty_lock_is_treated_as_stale_after_wait() {
        let dir = temp_state("empty-lock");
        fs::write(dir.join(LOCK_NAME), b"").expect("잠금");
        // pid를 쓰기 전 상태로 간주되어 대기 후 정리된다(테스트에서는 대기 시간 단축 불가).
        let acquired = acquire(&dir, || {}).expect("빈 잠금 정리 후 획득");
        let mut guard = match acquired {
            Acquire::Primary(guard) => guard,
            Acquire::Secondary => panic!("빈 잠금은 정리되어야 함"),
        };
        guard.cleanup();
    }

    #[test]
    fn concurrent_acquire_has_exactly_one_primary() {
        let dir = temp_state("race");
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let handles: Vec<_> = (0..2)
            .map(|index| {
                let dir = dir.clone();
                let barrier = barrier.clone();
                thread::spawn(move || {
                    barrier.wait();
                    let acquired = acquire(&dir, || {});
                    (index, acquired)
                })
            })
            .collect();
        let results: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("스레드"))
            .collect();
        let mut primaries = 0;
        let mut secondaries = 0;
        let mut guards = Vec::new();
        for (_, result) in results {
            match result.expect("획득") {
                Acquire::Primary(guard) => {
                    primaries += 1;
                    guards.push(guard);
                }
                Acquire::Secondary => secondaries += 1,
            }
        }
        assert_eq!(primaries, 1, "primary 수");
        assert_eq!(secondaries, 1, "secondary 수");
        for guard in &mut guards {
            guard.cleanup();
        }
    }

    #[test]
    fn pid_alive_checks_proc() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(999_999_999));
    }

    #[test]
    fn read_lock_pid_parses_file() {
        let dir = temp_state("read-pid");
        let path = dir.join(LOCK_NAME);
        fs::write(&path, b"pid=1234\n").expect("잠금");
        assert_eq!(read_lock_pid(&path), Some(1234));
        fs::write(&path, b"").expect("빈 잠금");
        assert_eq!(read_lock_pid(&path), None);
    }
}
