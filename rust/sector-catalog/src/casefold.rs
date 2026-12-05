//! CPython `str.casefold()`와 같은 유니코드 케이스 폴딩.
//!
//! 표는 `src/casefold_table.rs`에 생성되어 있다. 표에 없는 문자는 접히지
//! 않으므로 원문 문자를 그대로 쓴다.

#[path = "casefold_table.rs"]
mod table;

/// 별칭 중복 판정에 쓰는 케이스 폴딩.
pub(crate) fn fold(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match table::CASEFOLD.binary_search_by_key(&(ch as u32), |(code, _)| *code) {
            Ok(index) => out.push_str(table::CASEFOLD[index].1),
            Err(_) => out.push(ch),
        }
    }
    out
}
