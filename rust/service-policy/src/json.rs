//! CPython `json.loads`의 기본 동작을 따르는 설정 전용 JSON 파서.
//!
//! `.local.json`은 작은 설정 파일이지만, 원본은 최상위 값의 종류와 키별 값만
//! 판단한다. 여기서도 전체 문서를 검증하고 최상위 객체의 키별 종류·문자열만
//! 남긴다. 중복 키는 마지막 값이 이기고, `NaN`/`Infinity`/`-Infinity`를 받아들이며,
//! 앞 BOM과 문자열 안의 제어 문자, 잘못된 UTF-8은 거절한다.
//!
//! 재귀 없이 명시적 스택으로 컨테이너를 처리한다. Python 3.14가 아주 깊은
//! 중첩에서 `RecursionError`를 내는 경계는 재현하지 않는다.

/// 최상위 JSON 값의 종류. `AttributeError` 메시지의 Python 형 이름을 제공한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JsonKind {
    None,
    Bool,
    Int,
    Float,
    Str,
    List,
    Object,
}

impl JsonKind {
    /// Python `type(value).__name__`.
    pub fn python_type(self) -> &'static str {
        match self {
            JsonKind::None => "NoneType",
            JsonKind::Bool => "bool",
            JsonKind::Int => "int",
            JsonKind::Float => "float",
            JsonKind::Str => "str",
            JsonKind::List => "list",
            JsonKind::Object => "dict",
        }
    }
}

/// 설정 판단에 필요한 만큼만 남긴 값.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Slim {
    Null,
    Bool(bool),
    Int,
    Float,
    String(String),
    Array,
    Object,
}

impl Slim {
    pub(crate) fn kind(&self) -> JsonKind {
        match self {
            Slim::Null => JsonKind::None,
            Slim::Bool(_) => JsonKind::Bool,
            Slim::Int => JsonKind::Int,
            Slim::Float => JsonKind::Float,
            Slim::String(_) => JsonKind::Str,
            Slim::Array => JsonKind::List,
            Slim::Object => JsonKind::Object,
        }
    }
}

pub(crate) enum Parsed {
    NonObject(Slim),
    Object(Vec<(String, Slim)>),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ParseError;

pub(crate) fn parse(bytes: &[u8]) -> Result<Parsed, ParseError> {
    if std::str::from_utf8(bytes).is_err() {
        return Err(ParseError);
    }
    Parser { bytes, pos: 0 }.parse_document()
}

#[derive(Clone, Copy)]
enum Frame {
    Array,
    Object,
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn is_digit(&self) -> bool {
        matches!(self.peek(), Some(b'0'..=b'9'))
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), ParseError> {
        if self.peek() == Some(byte) {
            self.pos += 1;
            Ok(())
        } else {
            Err(ParseError)
        }
    }

    fn text(&self, start: usize, end: usize) -> Result<&'a str, ParseError> {
        std::str::from_utf8(&self.bytes[start..end]).map_err(|_| ParseError)
    }

    fn keyword(&mut self, word: &[u8]) -> Result<(), ParseError> {
        if self.bytes[self.pos..].starts_with(word) {
            self.pos += word.len();
            Ok(())
        } else {
            Err(ParseError)
        }
    }

    fn parse_document(&mut self) -> Result<Parsed, ParseError> {
        let mut stack: Vec<Frame> = Vec::new();
        let mut pairs: Vec<(String, Slim)> = Vec::new();
        let mut top_object = false;
        let mut pending: Option<String> = None;

        let top = 'value: loop {
            self.ws();
            let mut value = match self.peek() {
                Some(b'{') => {
                    if stack.is_empty() {
                        top_object = true;
                    }
                    self.pos += 1;
                    self.ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        Slim::Object
                    } else {
                        stack.push(Frame::Object);
                        let key = self.parse_string()?;
                        self.ws();
                        self.expect(b':')?;
                        if stack.len() == 1 && top_object {
                            pending = Some(key);
                        }
                        continue 'value;
                    }
                }
                Some(b'[') => {
                    self.pos += 1;
                    self.ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        Slim::Array
                    } else {
                        stack.push(Frame::Array);
                        continue 'value;
                    }
                }
                Some(_) => self.parse_scalar()?,
                None => return Err(ParseError),
            };

            loop {
                if stack.is_empty() {
                    break 'value Some(value);
                }
                if stack.len() == 1 && top_object {
                    let key = pending.take().ok_or(ParseError)?;
                    put_pair(&mut pairs, key, value.clone());
                }
                self.ws();
                match stack.last().copied().ok_or(ParseError)? {
                    Frame::Array => match self.peek() {
                        Some(b',') => {
                            self.pos += 1;
                            continue 'value;
                        }
                        Some(b']') => {
                            self.pos += 1;
                            stack.pop();
                            value = Slim::Array;
                        }
                        _ => return Err(ParseError),
                    },
                    Frame::Object => match self.peek() {
                        Some(b',') => {
                            self.pos += 1;
                            self.ws();
                            let key = self.parse_string()?;
                            self.ws();
                            self.expect(b':')?;
                            if stack.len() == 1 && top_object {
                                pending = Some(key);
                            }
                            continue 'value;
                        }
                        Some(b'}') => {
                            self.pos += 1;
                            stack.pop();
                            value = Slim::Object;
                        }
                        _ => return Err(ParseError),
                    },
                }
            }
        };

        self.ws();
        if self.pos != self.bytes.len() {
            return Err(ParseError);
        }
        match top {
            Some(Slim::Object) if top_object => Ok(Parsed::Object(pairs)),
            Some(value) => Ok(Parsed::NonObject(value)),
            None => Err(ParseError),
        }
    }

    fn parse_scalar(&mut self) -> Result<Slim, ParseError> {
        match self.peek().ok_or(ParseError)? {
            b'"' => Ok(Slim::String(self.parse_string()?)),
            b't' => {
                self.keyword(b"true")?;
                Ok(Slim::Bool(true))
            }
            b'f' => {
                self.keyword(b"false")?;
                Ok(Slim::Bool(false))
            }
            b'n' => {
                self.keyword(b"null")?;
                Ok(Slim::Null)
            }
            b'N' => {
                self.keyword(b"NaN")?;
                Ok(Slim::Float)
            }
            b'I' => {
                self.keyword(b"Infinity")?;
                Ok(Slim::Float)
            }
            b'-' if self.bytes[self.pos..].starts_with(b"-Infinity") => {
                self.pos += "-Infinity".len();
                Ok(Slim::Float)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(ParseError),
        }
    }

    fn parse_number(&mut self) -> Result<Slim, ParseError> {
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if self.is_digit() {
                    return Err(ParseError);
                }
            }
            Some(b'1'..=b'9') => {
                while self.is_digit() {
                    self.pos += 1;
                }
            }
            _ => return Err(ParseError),
        }
        let mut float = false;
        if self.peek() == Some(b'.') {
            float = true;
            self.pos += 1;
            if !self.is_digit() {
                return Err(ParseError);
            }
            while self.is_digit() {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.is_digit() {
                return Err(ParseError);
            }
            while self.is_digit() {
                self.pos += 1;
            }
        }
        Ok(if float { Slim::Float } else { Slim::Int })
    }

    fn parse_string(&mut self) -> Result<String, ParseError> {
        self.expect(b'"')?;
        let mut out = String::new();
        let mut start = self.pos;
        loop {
            let byte = self.peek().ok_or(ParseError)?;
            match byte {
                b'"' => {
                    out.push_str(self.text(start, self.pos)?);
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    out.push_str(self.text(start, self.pos)?);
                    self.pos += 1;
                    self.parse_escape(&mut out)?;
                    start = self.pos;
                }
                0x00..=0x1f => return Err(ParseError),
                _ => self.pos += 1,
            }
        }
    }

    fn parse_escape(&mut self, out: &mut String) -> Result<(), ParseError> {
        let byte = self.peek().ok_or(ParseError)?;
        match byte {
            b'"' => {
                out.push('"');
                self.pos += 1;
            }
            b'\\' => {
                out.push('\\');
                self.pos += 1;
            }
            b'/' => {
                out.push('/');
                self.pos += 1;
            }
            b'b' => {
                out.push('\u{8}');
                self.pos += 1;
            }
            b'f' => {
                out.push('\u{c}');
                self.pos += 1;
            }
            b'n' => {
                out.push('\n');
                self.pos += 1;
            }
            b'r' => {
                out.push('\r');
                self.pos += 1;
            }
            b't' => {
                out.push('\t');
                self.pos += 1;
            }
            b'u' => {
                self.pos += 1;
                let unit = self.hex4()?;
                if (0xD800..=0xDBFF).contains(&unit) {
                    if self.bytes[self.pos..].starts_with(b"\\u") {
                        self.pos += 2;
                        let low = self.hex4()?;
                        if (0xDC00..=0xDFFF).contains(&low) {
                            let point = 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
                            out.push(char::from_u32(point).ok_or(ParseError)?);
                        } else {
                            // 원본은 고립 대리문자를 보존한다. ASCII 키·공급처
                            // 문자열과는 절대 같아지지 않으므로 대체 문자로 둔다.
                            out.push('\u{FFFD}');
                            out.push(char::from_u32(low).unwrap_or('\u{FFFD}'));
                        }
                    } else {
                        out.push('\u{FFFD}');
                    }
                } else if (0xDC00..=0xDFFF).contains(&unit) {
                    out.push('\u{FFFD}');
                } else {
                    out.push(char::from_u32(unit).ok_or(ParseError)?);
                }
            }
            _ => return Err(ParseError),
        }
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self.peek().ok_or(ParseError)?;
            let digit = match byte {
                b'0'..=b'9' => u32::from(byte - b'0'),
                b'a'..=b'f' => u32::from(byte - b'a') + 10,
                b'A'..=b'F' => u32::from(byte - b'A') + 10,
                _ => return Err(ParseError),
            };
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }
}

fn put_pair(pairs: &mut Vec<(String, Slim)>, key: String, value: Slim) {
    if let Some(slot) = pairs.iter_mut().find(|(existing, _)| *existing == key) {
        slot.1 = value;
    } else {
        pairs.push((key, value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(bytes: &[u8]) -> Vec<(String, Slim)> {
        match parse(bytes) {
            Ok(Parsed::Object(pairs)) => pairs,
            _ => panic!("객체가 아님"),
        }
    }

    fn get<'a>(pairs: &'a [(String, Slim)], key: &str) -> Option<&'a Slim> {
        pairs
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    #[test]
    fn duplicate_key_uses_last_value() {
        let pairs = object(br#"{"a": true, "a": false}"#);
        assert_eq!(get(&pairs, "a"), Some(&Slim::Bool(false)));
    }

    #[test]
    fn accepts_python_constants_and_numbers() {
        let pairs =
            object(br#"{"nan": NaN, "inf": Infinity, "neg": -Infinity, "zero": 0, "float": 1e2}"#);
        assert_eq!(get(&pairs, "nan"), Some(&Slim::Float));
        assert_eq!(get(&pairs, "inf"), Some(&Slim::Float));
        assert_eq!(get(&pairs, "neg"), Some(&Slim::Float));
        assert_eq!(get(&pairs, "zero"), Some(&Slim::Int));
        assert_eq!(get(&pairs, "float"), Some(&Slim::Float));
    }

    #[test]
    fn decodes_escaped_keys_and_surrogate_pairs() {
        let pairs = object(br#"{"sector\u0045xplorerV2": false, "music": "\uD834\uDD1E"}"#);
        assert_eq!(get(&pairs, "sectorExplorerV2"), Some(&Slim::Bool(false)));
        assert_eq!(
            get(&pairs, "music"),
            Some(&Slim::String("\u{1D11E}".to_string()))
        );
    }

    #[test]
    fn rejects_bom_and_malformed_documents() {
        assert!(parse(b"\xef\xbb\xbf{}").is_err());
        assert!(parse(br#"{"a": 1,}"#).is_err());
        assert!(parse(br#"{"a" 1}"#).is_err());
        assert!(parse(br#"{"a": 01}"#).is_err());
        assert!(parse(b"{\"a\": \"x\"}\n").is_ok());
        assert!(parse(b"{} x").is_err());
        assert!(parse(b"").is_err());
        assert!(parse(b"[]").is_ok());
    }

    #[test]
    fn rejects_control_characters_and_bad_escapes() {
        assert!(parse(b"{\"a\": \"line\nbreak\"}").is_err());
        assert!(parse(br#"{"a": "\x"}"#).is_err());
        assert!(parse(br#"{"a": "\u12"}"#).is_err());
        assert!(parse(b"{\"a\": \"\xff\"}").is_err());
    }

    #[test]
    fn classifies_non_objects() {
        for (raw, kind) in [
            (&b"null"[..], JsonKind::None),
            (b"true", JsonKind::Bool),
            (b"1", JsonKind::Int),
            (b"1.0", JsonKind::Float),
            (b"\"x\"", JsonKind::Str),
            (b"[]", JsonKind::List),
        ] {
            match parse(raw) {
                Ok(Parsed::NonObject(value)) => assert_eq!(value.kind(), kind),
                _ => panic!("비객체가 아님: {raw:?}"),
            }
        }
    }
}
