//! 종목 이름·분류·기본 비교 지수. 원본의 별칭 치환은 종목 종류를 판정하기 전에 한다.
#![forbid(unsafe_code)]
mod data;
pub use data::{COINS, NAMES, UNIVERSE};

pub fn name(code: &str) -> &str {
    NAMES
        .iter()
        .find_map(|&(symbol, name)| (symbol == code).then_some(name))
        .unwrap_or(code)
}
pub fn is_coin(code: &str) -> bool {
    code.ends_with("-USD")
}
pub fn is_kr(code: &str) -> bool {
    code.ends_with(".KS") || code.ends_with(".KQ") || matches!(code, "^KS11" | "^KQ11")
}
pub fn market_of(code: &str) -> (&'static str, &'static str, &'static str) {
    if is_kr(code) {
        ("Asia/Seoul", "069500.KS", "091160.KS")
    } else if is_coin(code) {
        ("UTC", "BTC-USD", "ETH-USD")
    } else {
        ("America/New_York", "SPY", "XLK")
    }
}
/// Python int의 유니코드 십진 숫자와 종목 정규화의 isdigit은 범위가 다르다.
pub fn decimal(c: char) -> Option<u8> {
    let n = c as u32;
    let i = data::DECIMAL_STARTS
        .partition_point(|&start| start <= n)
        .checked_sub(1)?;
    let offset = n - data::DECIMAL_STARTS[i];
    (offset < 10).then_some(offset as u8)
}
fn is_digit(c: char) -> bool {
    decimal(c).is_some()
        || data::EXTRA_DIGITS
            .iter()
            .any(|&(a, b)| (a..=b).contains(&(c as u32)))
}
pub fn norm_code(raw: &str) -> String {
    let code = raw
        .trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
        .to_uppercase();
    if let Some(&s) = COINS
        .iter()
        .find(|&&s| name(s) == code || s.strip_suffix("-USD") == Some(&code))
    {
        return s.into();
    }
    if code.chars().count() == 6 && code.chars().all(is_digit) {
        format!("{code}.KS")
    } else {
        code
    }
}
