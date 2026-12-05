//! 토스 종목 코드와 카탈로그의 순수 정규화 계약.
//!
//! 네트워크·파일·키 탐색을 하지 않으며 오류는 원본의 제어된 코드로 반환한다.

/// 원본 `toss_symbol`과 같은 종목 코드 정규화.
///
/// 한국 6자리 뒤 `.KS`/`.KQ`는 제거한다. 지수·달러 표시 코인은 지원하지 않는다.
/// 이 함수는 조회가 가능한 종목의 존재까지 보증하지 않는다.
pub fn toss_symbol(code: &str) -> Result<String, &'static str> {
    let code = code.trim().to_uppercase();
    if let Some((digits, market)) = code.rsplit_once('.') {
        if matches!(market, "KS" | "KQ")
            && digits.chars().count() == 6
            && digits.chars().all(python_decimal_digit)
        {
            return Ok(digits.to_owned());
        }
    }
    if code.starts_with('^') || code.ends_with("-USD") {
        return Err("unsupported-market");
    }
    if !(1..=20).contains(&code.len())
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || b".-".contains(&byte))
    {
        return Err("invalid-symbol");
    }
    Ok(code)
}

/// 원본 `re`의 `\d`와 같은 유니코드 십진 숫자 판정.
///
/// 원본은 `.KS`/`.KQ` 제거 분기에서만 유니코드 십진 숫자를 허용한다.
/// ASCII 본문 정규식과 구별해야 한다.
fn python_decimal_digit(value: char) -> bool {
    let point = u32::from(value);
    // Unicode 16.0/CPython의 General_Category=Nd. 숫자 열은 모두 10자이며
    // 수학 영숫자 숫자 열 다섯 개는 연속 50자다.
    const STARTS: &[u32] = &[
        0x0030, 0x0660, 0x06f0, 0x07c0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66,
        0x0ce6, 0x0d66, 0x0de6, 0x0e50, 0x0ed0, 0x0f20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946,
        0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0,
        0xa9f0, 0xaa50, 0xabf0, 0xff10, 0x104a0, 0x10d30, 0x10d40, 0x11066, 0x110f0, 0x11136,
        0x111d0, 0x112f0, 0x11450, 0x114d0, 0x11650, 0x116c0, 0x116d0, 0x116da, 0x11730, 0x118e0,
        0x11950, 0x11bf0, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16130, 0x16a60, 0x16ac0, 0x16b50,
        0x16d70, 0x1ccf0, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0,
        0x1e5f1, 0x1e950, 0x1fbf0,
    ];
    STARTS
        .iter()
        .any(|start| (*start..*start + 10).contains(&point))
}

/// 거래소에 따른 카탈로그의 정식 코드. 알 수 없는 거래소는 접미사를 붙이지 않는다.
pub fn canonical(symbol: &str, market: &str) -> String {
    match market {
        "KOSPI" => format!("{symbol}.KS"),
        "KOSDAQ" => format!("{symbol}.KQ"),
        _ => symbol.to_owned(),
    }
}

/// 상향 실시간 구독 주제. 원본의 `str.isdigit()` 판정은 `\d`와 다르다.
pub fn topic_for(code: &str) -> Result<String, &'static str> {
    let symbol = toss_symbol(code)?;
    // 정규화 뒤 6자리 숫자로 남는 코드는 ASCII 또는 위 유니코드 Nd뿐이다.
    let market = if symbol.chars().count() == 6 && symbol.chars().all(python_decimal_digit) {
        "kr"
    } else {
        "us"
    };
    Ok(format!("trade:{market}:{symbol}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 한국과_미국_코드를_정규화한다() {
        assert_eq!(toss_symbol(" 005930.ks "), Ok("005930".into()));
        assert_eq!(toss_symbol(" nvda "), Ok("NVDA".into()));
        assert_eq!(toss_symbol("brk.b"), Ok("BRK.B".into()));
        assert_eq!(toss_symbol("１２３４５６.kq"), Ok("１２３４５６".into()));
        assert_eq!(toss_symbol("１２３４５６"), Err("invalid-symbol"));
        assert_eq!(toss_symbol("ß"), Ok("SS".into()));
    }

    #[test]
    fn 지원하지_않는_시장과_잘못된_코드를_구별한다() {
        assert_eq!(toss_symbol("^GSPC"), Err("unsupported-market"));
        assert_eq!(toss_symbol("btc-usd"), Err("unsupported-market"));
        assert_eq!(toss_symbol(""), Err("invalid-symbol"));
        assert_eq!(toss_symbol("A B"), Err("invalid-symbol"));
        assert_eq!(toss_symbol("1234567.KS"), Ok("1234567.KS".into()));
        assert_eq!(toss_symbol("A".repeat(21).as_str()), Err("invalid-symbol"));
    }

    #[test]
    fn 거래소와_실시간_주제를_정규화한다() {
        assert_eq!(canonical("005930", "KOSPI"), "005930.KS");
        assert_eq!(canonical("NVDA", "NASDAQ"), "NVDA");
        assert_eq!(topic_for("005930.KS"), Ok("trade:kr:005930".into()));
        assert_eq!(topic_for("NVDA"), Ok("trade:us:NVDA".into()));
    }
}
