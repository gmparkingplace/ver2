//! 고정 데모 프레임 생성기(네이티브 전용).
//!
//! 지표·판단은 새로 계산하지 않고 검증된 `chart-entry-core::produce`를 그대로
//! 호출한다. 입력 봉은 결정적 합성 자료이며 개인·동결 자료를 복사하지 않는다.
//!
//! 사용: cargo run --example gen_demo_frame -- [봉수] > verification/demo-frame.json

use chart_entry_core::producer::produce;
use chart_entry_core::Bar;

fn main() {
    let count: usize = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(120);
    let mut bars = Vec::with_capacity(count);
    let mut close = 100.0_f64;
    let start = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).expect("날짜");
    for index in 0..count {
        let step = ((index * 37 + 11) % 23) as f64 - 11.0;
        let open = close;
        close = (open + step * 0.25).max(5.0);
        let high = open.max(close) + (((index * 13) % 7) as f64 + 1.0) * 0.18;
        let low = open.min(close) - (((index * 17) % 5) as f64 + 1.0) * 0.16;
        let volume = 500_000.0 + ((index * 7919) % 400_000) as f64;
        let date = start + chrono::Duration::days(index as i64);
        bars.push(Bar {
            time: date.format("%Y-%m-%d").to_string(),
            open,
            high,
            low,
            close,
            volume,
        });
    }
    let produced = produce(&bars);
    let frame = serde_json::json!({
        "symbol": "SYNTH",
        "tf": "D",
        "confirmed": true,
        "candles": produced["candles"].clone(),
        "lines": produced["lines"].clone(),
        "marks": produced["marks"].clone(),
    });
    println!("{}", serde_json::to_string(&frame).expect("직렬화"));
}
