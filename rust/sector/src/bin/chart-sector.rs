use std::io::{self, BufRead, BufWriter, Write};

fn main() -> io::Result<()> {
    let mut writer = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let item = serde_json::from_str(&line)
            .map_err(|_| "유효한 JSON 입력이 필요합니다.".to_owned())
            .and_then(|req| chart_sector_core::run(&req));
        let value = match item {
            Ok(v) => serde_json::json!({"ok":true,"value":v}),
            Err(e) => serde_json::json!({"ok":false,"error":e}),
        };
        serde_json::to_writer(&mut writer, &value)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
    Ok(())
}
