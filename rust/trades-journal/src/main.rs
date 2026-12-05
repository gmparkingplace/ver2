use std::io::{self, BufRead};
fn main() {
    for line in io::stdin().lock().lines() {
        let result = line
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))
            .and_then(|v| chart_trades_journal::calculate(&v));
        let output = match result {
            Ok(v) => serde_json::json!({"ok":v}),
            Err(e) => serde_json::json!({"error":e}),
        };
        match serde_json::to_string(&output) {
            Ok(s) => println!("{s}"),
            Err(e) => eprintln!("직렬화 실패: {e}"),
        }
    }
}
