//! X11 창을 지정한 위치로 옮기는 검증 보조 도구.
//! 창 상태 저장·복원 시험에서 위치를 만들기 위해 쓴다. 제품 실행 파일이 아니다.
//!
//! 사용법: x11_move <창ID> <x> <y>

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};

fn main() {
    if let Err(message) = run() {
        eprintln!("x11_move: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("사용법: x11_move <창ID> <x> <y>".to_owned());
    }
    let window = parse_window(&args[0])?;
    let x: i32 = args[1]
        .parse()
        .map_err(|err| format!("x 해석 실패: {err}"))?;
    let y: i32 = args[2]
        .parse()
        .map_err(|err| format!("y 해석 실패: {err}"))?;
    let (connection, _screen) =
        x11rb::connect(None).map_err(|err| format!("X11 연결 실패: {err}"))?;
    connection
        .configure_window(window, &ConfigureWindowAux::new().x(x).y(y))
        .map_err(|err| format!("창 이동 요청 실패: {err}"))?
        .check()
        .map_err(|err| format!("창 이동 확인 실패: {err}"))?;
    connection
        .flush()
        .map_err(|err| format!("X11 flush 실패: {err}"))?;
    println!("x11_move 완료 window=0x{window:x} x={x} y={y}");
    Ok(())
}

fn parse_window(text: &str) -> Result<u32, String> {
    let hex = text.strip_prefix("0x").unwrap_or(text);
    u32::from_str_radix(hex, 16).map_err(|err| format!("창 ID 해석 실패: {err}"))
}
