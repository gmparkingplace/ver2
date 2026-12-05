//! X11 창에 WM_DELETE_WINDOW 클라이언트 메시지를 보내는 검증 보조 도구.
//!
//! 이 컨테이너에는 xdotool/wmctrl 이 없다. 창 관리자가 창을 닫을 때 보내는
//! 것과 같은 ClientMessage 를 x11rb(순수 Rust)로 직접 보내 창 닫기 경로를
//! 검증한다. 제품 실행 파일이 아니라 `cargo run --example wm_close` 용이다.
//!
//! 사용법:
//!   cargo run --example wm_close -- <0x창ID | 창제목 일부>
//!
//! 제목으로 찾을 때는 루트 아래 창 트리를 훑어 WM_NAME(STRING) 또는
//! _NET_WM_NAME(UTF-8) 에 부분 문자열이 있는 첫 창을 쓴다.

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageData, ClientMessageEvent, ConnectionExt, EventMask, Window,
};
use x11rb::rust_connection::RustConnection;

fn main() {
    if let Err(message) = run() {
        eprintln!("wm_close: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let target = std::env::args()
        .nth(1)
        .ok_or_else(|| "사용법: wm_close <0x창ID | 창제목 일부>".to_owned())?;
    let (connection, screen_number) =
        x11rb::connect(None).map_err(|err| format!("X11 연결 실패: {err}"))?;
    let root = connection
        .setup()
        .roots
        .get(screen_number)
        .ok_or_else(|| "화면 번호를 찾지 못했습니다".to_owned())?
        .root;

    let window = if let Some(hex) = target.strip_prefix("0x") {
        u32::from_str_radix(hex, 16).map_err(|err| format!("창 ID 해석 실패: {err}"))?
    } else if target.chars().all(|ch| ch.is_ascii_digit()) {
        target
            .parse::<u32>()
            .map_err(|err| format!("창 ID 해석 실패: {err}"))?
    } else {
        find_window_by_title(&connection, root, &target)?
            .ok_or_else(|| format!("제목에 {target:?} 가 들어간 창을 찾지 못했습니다"))?
    };

    let wm_protocols = atom(&connection, b"WM_PROTOCOLS")?;
    let wm_delete = atom(&connection, b"WM_DELETE_WINDOW")?;
    let event = ClientMessageEvent::new(
        32,
        window,
        wm_protocols,
        ClientMessageData::from([wm_delete, 0, 0, 0, 0]),
    );
    connection
        .send_event(false, window, EventMask::NO_EVENT, event)
        .map_err(|err| format!("WM_DELETE_WINDOW 전송 실패: {err}"))?
        .check()
        .map_err(|err| format!("WM_DELETE_WINDOW 확인 실패: {err}"))?;
    connection
        .flush()
        .map_err(|err| format!("X11 flush 실패: {err}"))?;
    println!("WM_DELETE_WINDOW 전송 완료 window=0x{window:x}");
    Ok(())
}

fn atom(connection: &RustConnection, name: &[u8]) -> Result<u32, String> {
    connection
        .intern_atom(false, name)
        .map_err(|err| format!("atom 조회 실패: {err}"))?
        .reply()
        .map_err(|err| format!("atom 응답 실패: {err}"))
        .map(|reply| reply.atom)
}

fn find_window_by_title(
    connection: &RustConnection,
    root: Window,
    needle: &str,
) -> Result<Option<Window>, String> {
    let mut stack = vec![root];
    while let Some(window) = stack.pop() {
        if window != root {
            if let Some(title) = window_title(connection, window)? {
                if title.contains(needle) {
                    return Ok(Some(window));
                }
            }
        }
        let tree = connection
            .query_tree(window)
            .map_err(|err| format!("창 트리 조회 실패: {err}"))?
            .reply()
            .map_err(|err| format!("창 트리 응답 실패: {err}"))?;
        stack.extend(tree.children);
    }
    Ok(None)
}

/// WM_NAME(STRING) 또는 _NET_WM_NAME(UTF-8). 없으면 None.
fn window_title(connection: &RustConnection, window: Window) -> Result<Option<String>, String> {
    let net_wm_name = atom(connection, b"_NET_WM_NAME")?;
    let utf8_string = atom(connection, b"UTF8_STRING")?;
    for (property, type_, kind) in [
        (net_wm_name, utf8_string, "net"),
        (AtomEnum::WM_NAME.into(), AtomEnum::STRING.into(), "wm"),
    ] {
        let reply = connection
            .get_property(false, window, property, type_, 0, 1024)
            .map_err(|err| format!("창 이름 조회 실패: {err}"))?
            .reply()
            .map_err(|err| format!("창 이름 응답 실패: {err}"))?;
        if reply.value.is_empty() {
            continue;
        }
        let text = if kind == "net" {
            String::from_utf8_lossy(&reply.value).into_owned()
        } else {
            reply
                .value
                .iter()
                .map(|byte| if *byte < 0x80 { *byte as char } else { '?' })
                .collect()
        };
        return Ok(Some(text));
    }
    Ok(None)
}
