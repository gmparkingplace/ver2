//! X11 입력 포커스와 루트 창 스태킹 순서를 출력하는 검증 보조 도구.
//!
//! 창 관리자가 없는 Xvfb에서는 `_NET_ACTIVE_WINDOW`가 없으므로
//! `GetInputFocus`와 QueryTree 자식 순서(아래→위)로 창 전면화를 관찰한다.
//! 제품 실행 파일이 아니라 `cargo run --example x11_focus` 용이다.
//!
//! 사용법:
//!   x11_focus            입력 포커스 창 id 출력
//!   x11_focus --stack    루트 자식 창 id를 스태킹 순서(아래→위)로 출력

use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt;

fn main() {
    if let Err(message) = run() {
        eprintln!("x11_focus: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let stack = std::env::args().nth(1).as_deref() == Some("--stack");
    let (connection, screen_number) =
        x11rb::connect(None).map_err(|err| format!("X11 연결 실패: {err}"))?;
    let root = connection
        .setup()
        .roots
        .get(screen_number)
        .ok_or_else(|| "화면 번호를 찾지 못했습니다".to_owned())?
        .root;
    if stack {
        let tree = connection
            .query_tree(root)
            .map_err(|err| format!("창 트리 조회 실패: {err}"))?
            .reply()
            .map_err(|err| format!("창 트리 응답 실패: {err}"))?;
        for child in tree.children {
            println!("0x{child:x}");
        }
        return Ok(());
    }
    let reply = connection
        .get_input_focus()
        .map_err(|err| format!("입력 포커스 조회 실패: {err}"))?
        .reply()
        .map_err(|err| format!("입력 포커스 응답 실패: {err}"))?;
    println!("0x{:x}", reply.focus);
    Ok(())
}
