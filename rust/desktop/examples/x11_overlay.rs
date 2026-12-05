//! 검증용 X11 오버레이 창. 창 관리자 없이 앱 창보다 위에 겹치는 창을 만든다.
//!
//! `WM_DELETE_WINDOW`를 보낸 뒤 앱 창이 실제로 raise 되는지 스태킹 순서로
//! 관찰하기 위한 도구다. 제품 실행 파일이 아니다.
//!
//! 사용법: x11_overlay <유지_초>   (기본 30초)

use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, EventMask, WindowClass};

fn main() {
    if let Err(message) = run() {
        eprintln!("x11_overlay: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(30);
    let (connection, screen_number) =
        x11rb::connect(None).map_err(|err| format!("X11 연결 실패: {err}"))?;
    let screen = connection
        .setup()
        .roots
        .get(screen_number)
        .ok_or_else(|| "화면 번호를 찾지 못했습니다".to_owned())?;
    let window = connection
        .generate_id()
        .map_err(|err| format!("창 id 생성 실패: {err}"))?;
    connection
        .create_window(
            0,
            window,
            screen.root,
            0,
            0,
            320,
            240,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .background_pixel(0xff00ff)
                .override_redirect(1),
        )
        .map_err(|err| format!("오버레이 창 생성 실패: {err}"))?
        .check()
        .map_err(|err| format!("오버레이 창 확인 실패: {err}"))?;
    connection
        .map_window(window)
        .map_err(|err| format!("오버레이 창 매핑 실패: {err}"))?
        .check()
        .map_err(|err| format!("오버레이 매핑 확인 실패: {err}"))?;
    connection
        .change_window_attributes(
            window,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                .event_mask(EventMask::EXPOSURE),
        )
        .ok();
    connection
        .flush()
        .map_err(|err| format!("X11 flush 실패: {err}"))?;
    println!("overlay window=0x{window:x} 유지={seconds}s");
    std::thread::sleep(Duration::from_secs(seconds));
    Ok(())
}
