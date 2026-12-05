//! 검증 로그. 모든 줄에 `[desktop]` 접두와 시작 후 경과 초를 붙여
//! 셸 로그와 서버 자식 로그를 구분한다.

use std::io::{self, Write};
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

pub fn start() {
    START.get_or_init(Instant::now);
}

fn elapsed() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

pub fn info(message: impl AsRef<str>) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "[desktop] {:>8.3}s {}", elapsed(), message.as_ref());
    let _ = out.flush();
}

pub fn error(message: impl AsRef<str>) {
    let mut out = io::stderr().lock();
    let _ = writeln!(
        out,
        "[desktop] {:>8.3}s 오류: {}",
        elapsed(),
        message.as_ref()
    );
    let _ = out.flush();
}

pub fn server_stdout(line: &str) {
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "[server:stdout] {line}");
    let _ = out.flush();
}

pub fn server_stderr(line: &str) {
    let mut out = io::stderr().lock();
    let _ = writeln!(out, "[server:stderr] {line}");
    let _ = out.flush();
}
