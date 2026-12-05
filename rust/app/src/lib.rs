//! 차트 앱에서 계산기를 다시 실행하지 않고 같은 프로세스의 Rust 함수를 호출한다.
pub mod shared;
pub mod toss_live;
pub mod toss_stream;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

pub const SECTOR_INPUT_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
pub enum Engine {
    Entry,
    Sector,
    Observe,
}

impl Engine {
    pub fn evaluate(self, input: &Value) -> Result<Value, String> {
        match self {
            Self::Entry => chart_entry_core::run(input),
            Self::Sector => chart_sector_core::run(input),
            Self::Observe => chart_observation_core::observe(input),
        }
    }

    fn line_limit(self) -> usize {
        match self {
            Self::Entry | Self::Observe => usize::MAX,
            Self::Sector => SECTOR_INPUT_LIMIT,
        }
    }
}

/// 한도 초과 줄은 담지 않고 끝까지 소비하여 다음 요청과 섞이지 않게 한다.
/// 줄바꿈도 입력 한도에 포함한다. 호출한 쪽이 가진 표준 입출력을 닫지 않는다.
pub fn run_lines<R: BufRead, W: Write>(engine: Engine, mut input: R, mut out: W) -> io::Result<()> {
    let limit = engine.line_limit();
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut oversized = false;
        loop {
            let buf = input.fill_buf()?;
            if buf.is_empty() {
                if line.is_empty() && !oversized {
                    return Ok(());
                }
                break;
            }
            let lf = buf.iter().position(|c| *c == b'\n');
            let take = lf.map_or(buf.len(), |i| i + 1);
            if take > limit.saturating_sub(line.len()) {
                oversized = true;
            }
            if !oversized {
                line.extend_from_slice(&buf[..take]);
            }
            input.consume(take);
            if lf.is_some() {
                break;
            }
        }
        let result = if oversized {
            Err("engine-input-too-large".to_owned())
        } else {
            let text = std::str::from_utf8(&line).map_err(|_| io::ErrorKind::InvalidData)?;
            if text.trim().is_empty() {
                continue;
            }
            serde_json::from_str(text)
                .map_err(|_| "유효한 JSON 입력이 필요합니다.".to_owned())
                .and_then(|req| engine.evaluate(&req))
        };
        let envelope = match result {
            Ok(value) => json!({"ok": true, "value": value}),
            Err(error) => json!({"ok": false, "error": error}),
        };
        if matches!(engine, Engine::Observe) {
            // 브라우저 관찰 모델 계약: 같은 숫자라도 90.0 대신 90 등 원문의 JSON 표기를 유지한다.
            out.write_all(chart_observation_core::json_text(&envelope).as_bytes())?;
        } else {
            serde_json::to_writer(&mut out, &envelope)?;
        }
        out.write_all(b"\n")?;
        out.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    fn lines(engine: Engine, bytes: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        run_lines(engine, BufReader::with_capacity(53, bytes), &mut out).unwrap();
        out
    }

    #[test]
    fn installed_sector_examples_remain_byte_exact() {
        assert_eq!(
            lines(
                Engine::Sector,
                include_bytes!("../../sector/examples/sectors.jsonl")
            ),
            include_bytes!("../../sector/examples/expected.jsonl")
        );
    }

    #[test]
    fn oversized_line_recovers_at_the_next_newline() {
        let mut data = vec![b' '; SECTOR_INPUT_LIMIT];
        data.extend_from_slice(b"\n{\"op\":\"bad\"}\n");
        let output = String::from_utf8(lines(Engine::Sector, &data)).unwrap();
        let rows: Vec<Value> = output
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(
            rows,
            [
                json!({"ok":false,"error":"engine-input-too-large"}),
                json!({"ok":false,"error":"op는 sectors, bundle 또는 observe입니다."})
            ]
        );
    }

    #[test]
    fn exact_limit_is_valid_and_blank_lines_are_not_requests() {
        let mut data = b"{}".to_vec();
        data.resize(SECTOR_INPUT_LIMIT - 1, b' ');
        data.extend_from_slice(b"\n \t\r\n");
        assert_eq!(lines(Engine::Sector, &data), lines(Engine::Sector, b"{}"));
    }

    #[test]
    fn final_unterminated_error_and_frame_are_independent() {
        let out = lines(Engine::Entry, b"\n{\n{\"op\":\"frame\",\"bars\":[]}");
        let rows: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            json!({"ok":false,"error":"유효한 JSON 입력이 필요합니다."})
        );
        assert_eq!(rows[1]["value"]["candles"], json!([]));
        assert_eq!(rows[1]["ok"], true);
        assert_eq!(
            run_lines(Engine::Sector, Cursor::new([255]), Vec::new())
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
    }
}
