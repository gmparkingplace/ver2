//! 창 크기·위치 저장·복원. `--state-dir` 안의 `window-state.json`을 쓴다.
//!
//! 단일 인스턴스 잠금(`desktop.lock`·`desktop.sock`)과 같은 폴더를 쓰지만 파일은
//! 분리한다. `--state-dir`가 없으면 저장·복원을 하지 않는다(사용자 홈을 쓰지 않는다).

use std::fs;
use std::path::{Path, PathBuf};

use crate::log;

pub const STATE_FILE: &str = "window-state.json";
pub const MIN_WIDTH: u32 = 320;
pub const MIN_HEIGHT: u32 = 240;
pub const MAX_SIZE: u32 = 7_680;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    pub x: Option<i32>,
    pub y: Option<i32>,
}

pub fn path(state_dir: &Path) -> PathBuf {
    state_dir.join(STATE_FILE)
}

/// 저장 파일을 읽는다. 없거나 깨졌으면 None(앱은 기본 크기로 뜬다).
pub fn load(state_dir: &Path) -> Option<WindowState> {
    let file = path(state_dir);
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(err) => {
            if err.kind() != std::io::ErrorKind::NotFound {
                log::error(format!(
                    "창 상태를 읽지 못했습니다: {}: {err}",
                    file.display()
                ));
            }
            return None;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(err) => {
            log::error(format!(
                "창 상태 JSON이 올바르지 않습니다: {}: {err}",
                file.display()
            ));
            return None;
        }
    };
    let width = value.get("width")?.as_u64()?;
    let height = value.get("height")?.as_u64()?;
    let width = u32::try_from(width).ok()?;
    let height = u32::try_from(height).ok()?;
    if !(MIN_WIDTH..=MAX_SIZE).contains(&width) || !(MIN_HEIGHT..=MAX_SIZE).contains(&height) {
        log::error(format!(
            "창 상태 크기가 범위를 벗어났습니다: {width}x{height}"
        ));
        return None;
    }
    let x = value
        .get("x")
        .and_then(|value| value.as_i64())
        .and_then(|value| i32::try_from(value).ok());
    let y = value
        .get("y")
        .and_then(|value| value.as_i64())
        .and_then(|value| i32::try_from(value).ok());
    Some(WindowState {
        width,
        height,
        x,
        y,
    })
}

/// 원자적으로 저장한다(임시 파일 → rename).
pub fn save(state_dir: &Path, state: &WindowState) -> Result<(), String> {
    fs::create_dir_all(state_dir).map_err(|err| {
        format!(
            "--state-dir 폴더를 만들지 못했습니다: {}: {err}",
            state_dir.display()
        )
    })?;
    let file = path(state_dir);
    let temp = state_dir.join(format!("{STATE_FILE}.tmp.{}", std::process::id()));
    let body = serde_json::json!({
        "width": state.width,
        "height": state.height,
        "x": state.x,
        "y": state.y,
    });
    let text = serde_json::to_string_pretty(&body)
        .map_err(|err| format!("창 상태 JSON을 만들지 못했습니다: {err}"))?;
    fs::write(&temp, text.as_bytes())
        .map_err(|err| format!("창 상태를 쓰지 못했습니다: {}: {err}", temp.display()))?;
    fs::rename(&temp, &file).map_err(|err| {
        let _ = fs::remove_file(&temp);
        format!("창 상태를 저장하지 못했습니다: {}: {err}", file.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "chart-desktop-window-state-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("폴더");
        dir
    }

    #[test]
    fn round_trips_state() {
        let dir = temp_dir("roundtrip");
        let state = WindowState {
            width: 900,
            height: 600,
            x: Some(60),
            y: Some(40),
        };
        save(&dir, &state).expect("저장");
        assert_eq!(load(&dir), Some(state));
        assert!(path(&dir).exists());
    }

    #[test]
    fn missing_file_is_none() {
        let dir = temp_dir("missing");
        assert_eq!(load(&dir), None);
    }

    #[test]
    fn malformed_or_out_of_range_is_ignored() {
        let dir = temp_dir("bad");
        fs::write(path(&dir), b"not json").expect("쓰기");
        assert_eq!(load(&dir), None);
        fs::write(path(&dir), br#"{"width": 10, "height": 600}"#).expect("쓰기");
        assert_eq!(load(&dir), None);
        fs::write(path(&dir), br#"{"width": 900, "height": 600}"#).expect("쓰기");
        assert_eq!(
            load(&dir),
            Some(WindowState {
                width: 900,
                height: 600,
                x: None,
                y: None
            })
        );
    }

    #[test]
    fn save_replaces_existing_file() {
        let dir = temp_dir("replace");
        save(
            &dir,
            &WindowState {
                width: 900,
                height: 600,
                x: Some(1),
                y: Some(2),
            },
        )
        .expect("저장1");
        save(
            &dir,
            &WindowState {
                width: 1000,
                height: 700,
                x: Some(3),
                y: Some(4),
            },
        )
        .expect("저장2");
        assert_eq!(
            load(&dir),
            Some(WindowState {
                width: 1000,
                height: 700,
                x: Some(3),
                y: Some(4)
            })
        );
    }
}
