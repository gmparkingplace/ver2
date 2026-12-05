//! 원본 `_text`, `_date`, `_url`, `_symbol`, `_aliases`의 경계 검사.

use crate::casefold;
use crate::json::Json;
use crate::{invalid, CatalogError, MAX_ALIASES, MAX_SOURCE, MAX_TEXT};
use std::collections::HashSet;
use std::net::Ipv6Addr;

/// CPython `str.isspace()`가 참인 문자. `str.strip()`도 같은 집합을 쓴다.
pub(crate) fn is_space(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}'
            | '\u{001c}'..='\u{001f}'
            | ' '
            | '\u{0085}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

fn trimmed(value: &str) -> &str {
    value.trim_matches(is_space)
}

/// 필수 문자열. 비었거나 앞뒤 공백이 있거나 최대 길이를 넘으면 거절한다.
pub(crate) fn text(
    value: Option<&Json>,
    field: &str,
    maximum: usize,
) -> Result<String, CatalogError> {
    let value = match value {
        Some(Json::String(value)) => value,
        _ => return Err(invalid(field)),
    };
    if value.is_empty() || value.chars().count() > maximum || trimmed(value) != value {
        return Err(invalid(field));
    }
    Ok(value.clone())
}

/// 선택 문자열. 없거나 JSON null이면 `None`이다.
pub(crate) fn optional_text(
    value: Option<&Json>,
    field: &str,
    maximum: usize,
) -> Result<Option<String>, CatalogError> {
    match value {
        None | Some(Json::Null) => Ok(None),
        _ => text(value, field, maximum).map(Some),
    }
}

/// `YYYY-MM-DD` 한 형식만 받고 1900..=2100년으로 제한한다.
pub(crate) fn date(value: Option<&Json>, field: &str) -> Result<String, CatalogError> {
    let value = match value {
        Some(Json::String(value)) => value,
        _ => return Err(invalid(field)),
    };
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return Err(invalid(field));
    }
    let year = parse_fixed(bytes, 0, 4).ok_or_else(|| invalid(field))?;
    let month = parse_fixed(bytes, 5, 2).ok_or_else(|| invalid(field))?;
    let day = parse_fixed(bytes, 8, 2).ok_or_else(|| invalid(field))?;
    if !(1900..=2100).contains(&year) || !(1..=12).contains(&month) {
        return Err(invalid(field));
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return Err(invalid(field)),
    };
    if day < 1 || day > days {
        return Err(invalid(field));
    }
    Ok(value.clone())
}

fn parse_fixed(bytes: &[u8], start: usize, length: usize) -> Option<i32> {
    let mut value = 0i32;
    for index in start..start + length {
        let byte = *bytes.get(index)?;
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + i32::from(byte - b'0');
    }
    Some(value)
}

/// 원본 `_symbol` 정규식과 길이·대문자 조건을 같은 순서로 검사한다.
pub(crate) fn symbol(value: Option<&Json>, field: &str) -> Result<String, CatalogError> {
    let value = match value {
        Some(Json::String(value)) => value,
        _ => return Err(invalid(field)),
    };
    let length = value.chars().count();
    if !(1..=24).contains(&length) {
        return Err(invalid(field));
    }
    let mut bytes = value.bytes();
    let first = bytes.next().ok_or_else(|| invalid(field))?;
    if !first.is_ascii_uppercase() {
        return Err(invalid(field));
    }
    let mut after_separator = false;
    for byte in bytes {
        if after_separator {
            if !byte.is_ascii_uppercase() && !byte.is_ascii_digit() {
                return Err(invalid(field));
            }
            after_separator = false;
        } else if byte.is_ascii_uppercase() || byte.is_ascii_digit() {
            continue;
        } else if byte == b'.' || byte == b'-' {
            after_separator = true;
        } else {
            return Err(invalid(field));
        }
    }
    if after_separator {
        return Err(invalid(field));
    }
    Ok(value.clone())
}

/// 원본 `_aliases`와 CPython `str.casefold()` 중복 판정.
pub(crate) fn aliases(value: Option<&Json>) -> Result<Vec<String>, CatalogError> {
    let values = match value {
        Some(Json::Array(values)) => values,
        _ => return Err(CatalogError::new("invalid-aliases")),
    };
    if values.len() > MAX_ALIASES {
        return Err(CatalogError::new("invalid-aliases"));
    }
    let mut seen = HashSet::new();
    let mut result = Vec::with_capacity(values.len());
    for item in values {
        let text = text(Some(item), "alias", MAX_TEXT)?;
        let folded = casefold::fold(&text);
        if !seen.insert(folded) {
            return Err(CatalogError::new("duplicate-alias"));
        }
        result.push(text);
    }
    Ok(result)
}

/// 원본 `_url`과 `urllib.parse.urlsplit`의 허용 경계.
pub(crate) fn url(value: Option<&Json>, field: &str) -> Result<String, CatalogError> {
    let value = match value {
        Some(Json::String(value)) => value,
        _ => return Err(invalid(field)),
    };
    let length = value.chars().count();
    if length == 0 || length > MAX_SOURCE || value.chars().any(is_space) {
        return Err(invalid(field));
    }
    // `urlsplit`은 선두의 C0 제어 문자와 공백만 제거하고 탭·줄바꿈은 지운다.
    // 공백은 위에서 이미 거절했으므로 여기서는 선두 제어 문자만 정리한다.
    let stripped = value.trim_start_matches(|ch: char| (ch as u32) <= 0x20);
    let scheme_end = stripped.find(':');
    let (scheme, rest) = match scheme_end {
        Some(index)
            if index > 0
                && stripped.as_bytes()[0].is_ascii_alphabetic()
                && stripped[..index].bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.')
                }) =>
        {
            (
                stripped[..index].to_ascii_lowercase(),
                &stripped[index + 1..],
            )
        }
        _ => (String::new(), stripped),
    };
    if scheme != "http" && scheme != "https" {
        return Err(invalid(field));
    }
    if !rest.starts_with("//") {
        return Err(invalid(field));
    }
    let after = &rest[2..];
    let netloc_end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let netloc = &after[..netloc_end];
    if netloc.is_empty() {
        return Err(invalid(field));
    }
    let opens = netloc.contains('[');
    let closes = netloc.contains(']');
    if opens != closes {
        return Err(invalid(field));
    }
    let hostinfo = match netloc.rfind('@') {
        Some(index) => &netloc[index + 1..],
        None => netloc,
    };
    if opens && closes && !bracketed_netloc_is_valid(hostinfo) {
        return Err(invalid(field));
    }
    // CPython `_checknetloc`는 비ASCII 호스트를 NFKC로 정규화한 뒤
    // `/?#@:`가 새로 생기면 거절한다. 구분자를 만드는 호환 문자만 확인한다.
    if !netloc.is_ascii()
        && netloc
            .chars()
            .any(|ch| !ch.is_ascii() && nfkc_separator(ch))
    {
        return Err(invalid(field));
    }
    if let Some(index) = netloc.rfind('@') {
        let userinfo = &netloc[..index];
        if !userinfo.is_empty() {
            let (username, password) = match userinfo.find(':') {
                Some(colon) => (&userinfo[..colon], Some(&userinfo[colon + 1..])),
                None => (userinfo, None),
            };
            if !username.is_empty() || password.is_some_and(|value| !value.is_empty()) {
                return Err(invalid(field));
            }
        }
    }
    Ok(value.clone())
}

fn bracketed_netloc_is_valid(hostinfo: &str) -> bool {
    let before = match hostinfo.find('[') {
        Some(index) => &hostinfo[..index],
        None => hostinfo,
    };
    if hostinfo.contains('[') {
        if !before.is_empty() {
            return false;
        }
        let bracketed = &hostinfo[hostinfo.find('[').map(|index| index + 1).unwrap_or(0)..];
        let hostname = match bracketed.find(']') {
            Some(index) => &bracketed[..index],
            None => return false,
        };
        let port = &bracketed[bracketed.find(']').map(|index| index + 1).unwrap_or(0)..];
        if !port.is_empty() && !port.starts_with(':') {
            return false;
        }
        bracketed_host_is_valid(hostname)
    } else {
        // 대괄호가 사용자 정보 쪽에만 있어도 원본은 호스트를 IP로 검사한다.
        let hostname = hostinfo.split(':').next().unwrap_or("");
        bracketed_host_is_valid(hostname)
    }
}

fn bracketed_host_is_valid(hostname: &str) -> bool {
    if let Some(rest) = hostname.strip_prefix('v') {
        let Some((version, name)) = rest.split_once('.') else {
            return false;
        };
        return !version.is_empty()
            && version.bytes().all(|byte| byte.is_ascii_hexdigit())
            && !name.is_empty();
    }
    match hostname.split_once('%') {
        Some((host, scope)) => {
            !scope.is_empty() && !scope.contains('%') && host.parse::<Ipv6Addr>().is_ok()
        }
        None => hostname.parse::<Ipv6Addr>().is_ok(),
    }
}

/// NFKC 정규화 결과에 `/ ? # @ :`가 새로 생기는 비ASCII 코드 포인트.
const NFKC_SEPARATORS: [u32; 19] = [
    0x2047, 0x2048, 0x2049, 0x2100, 0x2101, 0x2105, 0x2106, 0x2A74, 0xFE13, 0xFE16, 0xFE55, 0xFE56,
    0xFE5F, 0xFE6B, 0xFF03, 0xFF0F, 0xFF1A, 0xFF1F, 0xFF20,
];

fn nfkc_separator(ch: char) -> bool {
    NFKC_SEPARATORS.binary_search(&(ch as u32)).is_ok()
}
