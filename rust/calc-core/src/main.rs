use std::io::{self, BufRead, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stdin = io::stdin();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in stdin.lock().lines() {
        let reply = match serde_json::from_str::<serde_json::Value>(&line?) {
            Ok(v) => match chart_calc_core::execute(&v) {
                Ok(result) => serde_json::json!({"ok":result}),
                Err(e) => serde_json::json!({"error":e}),
            },
            Err(e) => serde_json::json!({"error":e.to_string()}),
        };
        writeln!(
            out,
            "{}",
            chart_json_compat::dumps(&reply, chart_json_compat::Layout::Body)?
        )?;
    }
    Ok(())
}
