//! XTEST로 키·마우스 이벤트를 실제 X 서버에 주입하는 검증 보조 도구.
//!
//! 메뉴 가속기·차트 휠/드래그 상호작용을 Xvfb에서 시험한다. xdotool이 없는
//! 환경에서 `x11rb`의 XTEST 확장을 쓴다. 제품 실행 파일이 아니다.
//!
//! 사용법:
//!   x11_input <창ID> key <조합>            예: ctrl+shift+p, ctrl+r, f1
//!   x11_input <창ID> wheel <x> <y> <up|down> <횟수>
//!   x11_input <창ID> drag <x1> <y1> <x2> <y2>
//!   x11_input <창ID> mnemonic <메뉴키> <항목키>   예: f p
//!
//! 좌표는 루트(화면) 기준이다. Xvfb 화면이 1280x800이고 창이 (0,0)이면 창 좌표와 같다.
//! 이벤트 전에 대상 창에 입력 포커스를 준다(창 관리자가 없는 Xvfb 대응).

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, InputFocus};
use x11rb::protocol::xtest;
use x11rb::CURRENT_TIME;

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION_NOTIFY: u8 = 6;

fn main() {
    if let Err(message) = run() {
        eprintln!("x11_input: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err(
            "사용법: x11_input <창ID> key|wheel|drag|mnemonic ... (예: x11_input 0x200004 key ctrl+shift+p)"
                .to_owned(),
        );
    }
    let window = parse_window(&args[0])?;
    let command = args[1].as_str();
    let (connection, screen_number) =
        x11rb::connect(None).map_err(|err| format!("X11 연결 실패: {err}"))?;
    let root = connection
        .setup()
        .roots
        .get(screen_number)
        .ok_or_else(|| "화면 번호를 찾지 못했습니다".to_owned())?
        .root;
    focus(&connection, window)?;
    let keys = Keymap::new(&connection)?;
    match command {
        "key" => {
            let combo = args
                .get(2)
                .ok_or_else(|| "key 조합이 필요합니다".to_owned())?;
            keys.send_combo(&connection, root, combo)?;
        }
        "wheel" => {
            let x = parse_i16(args.get(2), "x")?;
            let y = parse_i16(args.get(3), "y")?;
            let direction = args
                .get(4)
                .ok_or_else(|| "up|down 이 필요합니다".to_owned())?;
            let count: u32 = args
                .get(5)
                .ok_or_else(|| "횟수가 필요합니다".to_owned())?
                .parse()
                .map_err(|err| format!("횟수 해석 실패: {err}"))?;
            let button = match direction.as_str() {
                "up" => 4,
                "down" => 5,
                other => return Err(format!("up|down 만 됩니다: {other}")),
            };
            fake_motion(&connection, root, x, y)?;
            for _ in 0..count {
                fake_button(&connection, root, button, true)?;
                fake_button(&connection, root, button, false)?;
                thread::sleep(Duration::from_millis(20));
            }
        }
        "drag" => {
            let x1 = parse_i16(args.get(2), "x1")?;
            let y1 = parse_i16(args.get(3), "y1")?;
            let x2 = parse_i16(args.get(4), "x2")?;
            let y2 = parse_i16(args.get(5), "y2")?;
            fake_motion(&connection, root, x1, y1)?;
            fake_button(&connection, root, 1, true)?;
            thread::sleep(Duration::from_millis(30));
            fake_motion(&connection, root, x2, y2)?;
            thread::sleep(Duration::from_millis(30));
            fake_button(&connection, root, 1, false)?;
        }
        "mnemonic" => {
            let menu_key = args
                .get(2)
                .ok_or_else(|| "메뉴 키가 필요합니다".to_owned())?;
            let item_key = args
                .get(3)
                .ok_or_else(|| "항목 키가 필요합니다".to_owned())?;
            keys.press_modifier(&connection, root, keysym("alt"))?;
            keys.tap(&connection, root, &keysym(menu_key))?;
            keys.release_modifier(&connection, root, keysym("alt"))?;
            thread::sleep(Duration::from_millis(80));
            keys.tap(&connection, root, &keysym(item_key))?;
            thread::sleep(Duration::from_millis(80));
        }
        "menu_nav" => {
            let menu_key = args
                .get(2)
                .ok_or_else(|| "메뉴 키가 필요합니다".to_owned())?;
            let item_index: usize = args
                .get(3)
                .ok_or_else(|| "항목 순번이 필요합니다".to_owned())?
                .parse()
                .map_err(|err| format!("항목 순번 해석 실패: {err}"))?;
            keys.press_modifier(&connection, root, keysym("alt"))?;
            keys.tap(&connection, root, &keysym(menu_key))?;
            keys.release_modifier(&connection, root, keysym("alt"))?;
            thread::sleep(Duration::from_millis(100));
            for _ in 0..item_index {
                keys.tap(&connection, root, &keysym("down"))?;
            }
            keys.tap(&connection, root, &keysym("return"))?;
            thread::sleep(Duration::from_millis(100));
        }
        other => return Err(format!("알 수 없는 명령: {other}")),
    }
    connection
        .flush()
        .map_err(|err| format!("X11 flush 실패: {err}"))?;
    println!("x11_input 완료 window=0x{window:x} command={command}");
    Ok(())
}

fn focus(connection: &impl Connection, window: u32) -> Result<(), String> {
    connection
        .set_input_focus(InputFocus::PARENT, window, CURRENT_TIME)
        .map_err(|err| format!("입력 포커스 설정 실패: {err}"))?
        .check()
        .map_err(|err| format!("입력 포커스 확인 실패: {err}"))?;
    connection
        .flush()
        .map_err(|err| format!("X11 flush 실패: {err}"))?;
    thread::sleep(Duration::from_millis(80));
    Ok(())
}

fn parse_window(text: &str) -> Result<u32, String> {
    let hex = text.strip_prefix("0x").unwrap_or(text);
    u32::from_str_radix(hex, 16).map_err(|err| format!("창 ID 해석 실패: {err}"))
}

fn parse_i16(value: Option<&String>, label: &str) -> Result<i16, String> {
    value
        .ok_or_else(|| format!("{label} 값이 필요합니다"))?
        .parse()
        .map_err(|err| format!("{label} 해석 실패: {err}"))
}

fn fake_motion(connection: &impl Connection, root: u32, x: i16, y: i16) -> Result<(), String> {
    xtest::fake_input(connection, MOTION_NOTIFY, 0, CURRENT_TIME, root, x, y, 0)
        .map_err(|err| format!("마우스 이동 주입 실패: {err}"))?
        .check()
        .map_err(|err| format!("마우스 이동 확인 실패: {err}"))
}

fn fake_button(
    connection: &impl Connection,
    root: u32,
    button: u8,
    press: bool,
) -> Result<(), String> {
    let type_ = if press { BUTTON_PRESS } else { BUTTON_RELEASE };
    xtest::fake_input(connection, type_, button, CURRENT_TIME, root, 0, 0, 0)
        .map_err(|err| format!("버튼 주입 실패: {err}"))?
        .check()
        .map_err(|err| format!("버튼 확인 실패: {err}"))
}

struct Keymap {
    by_keysym: HashMap<u32, u8>,
}

impl Keymap {
    fn new(connection: &impl Connection) -> Result<Self, String> {
        let setup = connection.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let count = max - min + 1;
        let reply = connection
            .get_keyboard_mapping(min, count)
            .map_err(|err| format!("키맵 조회 실패: {err}"))?
            .reply()
            .map_err(|err| format!("키맵 응답 실패: {err}"))?;
        let per = usize::from(reply.keysyms_per_keycode);
        let mut by_keysym = HashMap::new();
        for (index, keycode) in (min..=max).enumerate() {
            let base = index * per;
            for slot in 0..per {
                if let Some(&keysym) = reply.keysyms.get(base + slot) {
                    by_keysym.entry(keysym).or_insert(keycode as u8);
                }
            }
        }
        Ok(Self { by_keysym })
    }

    fn keycode(&self, keysym: u32) -> Result<u8, String> {
        self.by_keysym
            .get(&keysym)
            .copied()
            .ok_or_else(|| format!("키맵에 keysym 0x{keysym:x} 이 없습니다"))
    }

    fn send_combo(
        &self,
        connection: &impl Connection,
        root: u32,
        combo: &str,
    ) -> Result<(), String> {
        let parts: Vec<&str> = combo.split('+').map(str::trim).collect();
        let Some((key, modifiers)) = parts.split_last() else {
            return Err("빈 조합".to_owned());
        };
        for modifier in modifiers {
            self.press_modifier(connection, root, keysym(modifier))?;
        }
        self.tap(connection, root, &keysym(key))?;
        for modifier in modifiers.iter().rev() {
            self.release_modifier(connection, root, keysym(modifier))?;
        }
        Ok(())
    }

    fn tap(&self, connection: &impl Connection, root: u32, keysym: &u32) -> Result<(), String> {
        let keycode = self.keycode(*keysym)?;
        xtest::fake_input(connection, KEY_PRESS, keycode, CURRENT_TIME, root, 0, 0, 0)
            .map_err(|err| format!("키 누름 주입 실패: {err}"))?
            .check()
            .map_err(|err| format!("키 누름 확인 실패: {err}"))?;
        thread::sleep(Duration::from_millis(20));
        xtest::fake_input(
            connection,
            KEY_RELEASE,
            keycode,
            CURRENT_TIME,
            root,
            0,
            0,
            0,
        )
        .map_err(|err| format!("키 뗌 주입 실패: {err}"))?
        .check()
        .map_err(|err| format!("키 뗌 확인 실패: {err}"))?;
        thread::sleep(Duration::from_millis(20));
        Ok(())
    }

    fn press_modifier(
        &self,
        connection: &impl Connection,
        root: u32,
        keysym: u32,
    ) -> Result<(), String> {
        let keycode = self.keycode(keysym)?;
        xtest::fake_input(connection, KEY_PRESS, keycode, CURRENT_TIME, root, 0, 0, 0)
            .map_err(|err| format!("보조키 누름 실패: {err}"))?
            .check()
            .map_err(|err| format!("보조키 누름 확인 실패: {err}"))?;
        Ok(())
    }

    fn release_modifier(
        &self,
        connection: &impl Connection,
        root: u32,
        keysym: u32,
    ) -> Result<(), String> {
        let keycode = self.keycode(keysym)?;
        xtest::fake_input(
            connection,
            KEY_RELEASE,
            keycode,
            CURRENT_TIME,
            root,
            0,
            0,
            0,
        )
        .map_err(|err| format!("보조키 뗌 실패: {err}"))?
        .check()
        .map_err(|err| format!("보조키 뗌 확인 실패: {err}"))?;
        Ok(())
    }
}

fn keysym(name: &str) -> u32 {
    match name {
        "ctrl" | "control" => 0xffe3,
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "plus" => 0x2b,
        "minus" => 0x2d,
        "equal" => 0x3d,
        "f1" => 0xffbe,
        "return" | "enter" => 0xff0d,
        "down" => 0xff54,
        "escape" => 0xff1b,
        "space" => 0x20,
        other => {
            let bytes = other.as_bytes();
            if bytes.len() == 1 {
                let byte = bytes[0];
                if byte.is_ascii_lowercase() || byte.is_ascii_uppercase() {
                    return u32::from(byte);
                }
            }
            0
        }
    }
}
