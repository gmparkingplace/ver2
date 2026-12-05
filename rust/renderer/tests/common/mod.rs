//! 시험 공용 도우미. 각 통합 시험 크레이트에 개별 포함된다.
#![allow(dead_code)]

use chart_renderer::frame::{Candle, Frame, Line, Mark, Ohlc, Side, TimeValue};

pub fn candle(time: &str, open: f64, high: f64, low: f64, close: f64) -> Candle {
    Candle {
        time: Some(TimeValue::Text(time.to_owned())),
        ohlc: Some(Ohlc {
            open,
            high,
            low,
            close,
            volume: Some(1_000.0),
        }),
    }
}

pub fn candle_number(time: f64, open: f64, high: f64, low: f64, close: f64) -> Candle {
    Candle {
        time: Some(TimeValue::Number(time)),
        ohlc: Some(Ohlc {
            open,
            high,
            low,
            close,
            volume: Some(1_000.0),
        }),
    }
}

/// 결정적인 합성 일봉. 2024-01-01부터 하루씩 증가한다.
pub fn daily_candles(count: usize, start_price: f64) -> Vec<Candle> {
    let mut candles = Vec::with_capacity(count);
    let mut close = start_price;
    let mut days = 19_723_i64; // 2024-01-01
    for index in 0..count {
        let step = ((index * 37 + 11) % 23) as f64 - 11.0;
        let open = close;
        close = (open + step * 0.25).max(5.0);
        let high = open.max(close) + (((index * 13) % 7) as f64 + 1.0) * 0.18;
        let low = open.min(close) - (((index * 17) % 5) as f64 + 1.0) * 0.16;
        let (year, month, day) = chart_renderer::civil_from_days(days);
        candles.push(candle(
            &format!("{year:04}-{month:02}-{day:02}"),
            open,
            high,
            low,
            close,
        ));
        days += 1;
    }
    candles
}

pub fn frame_with(candles: Vec<Candle>) -> Frame {
    Frame {
        symbol: Some("TEST".to_owned()),
        tf: Some("D".to_owned()),
        confirmed: Some(true),
        candles,
        lines: Vec::new(),
        marks: Default::default(),
        overlays: Vec::new(),
        overlays_skipped: 0,
    }
}

pub fn daily_frame(count: usize, start_price: f64) -> Frame {
    frame_with(daily_candles(count, start_price))
}

pub fn line_with_points(key: &str, points: Vec<(TimeValue, f64)>) -> Line {
    Line {
        key: key.to_owned(),
        color: None,
        points,
    }
}

pub fn mark(time: &str, side: Side) -> Mark {
    Mark {
        time: TimeValue::Text(time.to_owned()),
        side,
        info: String::new(),
    }
}

/// 고정 텍스트 폭(px). 한글 1자 13px, ASCII 1자 6.5px로 결정한다.
pub fn measure_fixed(text: &str) -> f64 {
    let mut width = 0.0;
    for character in text.chars() {
        width += if (character as u32) > 0x2e80 {
            13.0
        } else {
            6.5
        };
    }
    width
}

pub fn first_time(frame: &Frame) -> TimeValue {
    frame.candles[0].time.clone().unwrap()
}
