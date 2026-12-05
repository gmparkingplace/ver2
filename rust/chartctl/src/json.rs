//! 순서와 Python JSON 출력 수치 종류를 보존하는 작은 JSON 값.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}
impl Value {
    pub fn get(&self, key: &str) -> Option<&Self> {
        if let Self::Object(items) = self {
            items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
        } else {
            None
        }
    }
    pub fn text(&self) -> Option<&str> {
        if let Self::String(s) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn array(&self) -> Option<&[Self]> {
        if let Self::Array(a) = self {
            Some(a)
        } else {
            None
        }
    }
    pub fn object(items: Vec<(&str, Value)>) -> Self {
        Self::Object(items.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
    pub fn string(s: impl Into<String>) -> Self {
        Self::String(s.into())
    }
    pub fn compact(&self) -> String {
        self.render(None, false)
    }
    pub fn pretty(&self) -> String {
        self.render(Some(2), false)
    }
    pub fn request(&self) -> String {
        self.render(None, true)
    }
    fn render(&self, indent: Option<usize>, ascii: bool) -> String {
        fn walk(v: &Value, out: &mut String, level: usize, indent: Option<usize>, ascii: bool) {
            match v {
                Value::Null => out.push_str("null"),
                Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                Value::Number(n) => out.push_str(n),
                Value::String(s) => quote(s, out, ascii),
                Value::Array(items) => {
                    out.push('[');
                    for (i, v) in items.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                            if indent.is_none() {
                                out.push(' ');
                            }
                        }
                        if let Some(n) = indent {
                            out.push('\n');
                            out.push_str(&" ".repeat((level + 1) * n));
                        }
                        walk(v, out, level + 1, indent, ascii);
                    }
                    if !items.is_empty() {
                        if let Some(n) = indent {
                            out.push('\n');
                            out.push_str(&" ".repeat(level * n));
                        }
                    }
                    out.push(']');
                }
                Value::Object(items) => {
                    out.push('{');
                    for (i, (k, v)) in items.iter().enumerate() {
                        if i > 0 {
                            out.push(',');
                            if indent.is_none() {
                                out.push(' ');
                            }
                        }
                        if let Some(n) = indent {
                            out.push('\n');
                            out.push_str(&" ".repeat((level + 1) * n));
                        }
                        quote(k, out, ascii);
                        out.push_str(": ");
                        walk(v, out, level + 1, indent, ascii);
                    }
                    if !items.is_empty() {
                        if let Some(n) = indent {
                            out.push('\n');
                            out.push_str(&" ".repeat(level * n));
                        }
                    }
                    out.push('}');
                }
            }
        }
        let mut out = String::new();
        walk(self, &mut out, 0, indent, ascii);
        out
    }
    pub fn python_str(&self) -> String {
        match self {
            Self::Null => "None".into(),
            Self::Bool(b) => {
                if *b {
                    "True".into()
                } else {
                    "False".into()
                }
            }
            Self::String(s) => s.clone(),
            _ => self.compact(),
        }
    }
}
fn quote(s: &str, out: &mut String, ascii: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' || (ascii && !c.is_ascii()) => {
                for u in c.encode_utf16(&mut [0; 2]) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
fn float_text(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n == f64::INFINITY {
        return "Infinity".into();
    }
    if n == f64::NEG_INFINITY {
        return "-Infinity".into();
    }
    let mut buffer = ryu::Buffer::new();
    let raw = buffer.format_finite(n);
    let adjusted;
    let s = if n != 0.0 && n.abs() < 1e-4 && !raw.contains('e') {
        let negative = raw.starts_with('-');
        let unsigned = raw.trim_start_matches('-');
        let fraction = unsigned.strip_prefix("0.").unwrap_or(unsigned);
        let zeros = fraction.bytes().take_while(|b| *b == b'0').count();
        let digits = &fraction[zeros..];
        let base = if digits.len() > 1 {
            format!("{}.{}", &digits[..1], &digits[1..])
        } else {
            digits.into()
        };
        adjusted = format!("{}{base}e-{}", if negative { "-" } else { "" }, zeros + 1);
        adjusted.as_str()
    } else {
        raw
    };
    if let Some((base, exp)) = s.split_once('e') {
        let exp = exp.parse::<i32>().unwrap_or(0);
        format!(
            "{base}e{}{exp:02}",
            if exp < 0 { "-" } else { "+" },
            exp = exp.abs()
        )
    } else {
        s.into()
    }
}
pub fn parse(s: &str) -> Result<Value, String> {
    struct Parser<'a> {
        s: &'a str,
        i: usize,
    }
    impl Parser<'_> {
        fn err(&self, msg: &str) -> String {
            let before = &self.s[..self.i];
            let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
            let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
            format!(
                "{msg}: line {line} column {col} (char {})",
                before.chars().count()
            )
        }
        fn ws(&mut self) {
            while matches!(
                self.s.as_bytes().get(self.i),
                Some(b' ' | b'\n' | b'\r' | b'\t')
            ) {
                self.i += 1;
            }
        }
        fn take(&mut self, b: u8) -> bool {
            if self.s.as_bytes().get(self.i) == Some(&b) {
                self.i += 1;
                true
            } else {
                false
            }
        }
        fn string(&mut self) -> Result<String, String> {
            let start = self.i;
            self.i += 1;
            let mut out = String::new();
            loop {
                let c = self.s[self.i..].chars().next().ok_or_else(|| {
                    self.i = start;
                    self.err("Unterminated string starting at")
                })?;
                self.i += c.len_utf8();
                match c {
                    '"' => return Ok(out),
                    '\\' => {
                        let e = self
                            .s
                            .as_bytes()
                            .get(self.i)
                            .copied()
                            .ok_or_else(|| self.err("Unterminated string starting at"))?;
                        self.i += 1;
                        match e {
                            b'"' => out.push('"'),
                            b'\\' => out.push('\\'),
                            b'/' => out.push('/'),
                            b'b' => out.push('\u{8}'),
                            b'f' => out.push('\u{c}'),
                            b'n' => out.push('\n'),
                            b'r' => out.push('\r'),
                            b't' => out.push('\t'),
                            b'u' => {
                                let mut n = self.hex()?;
                                if (0xd800..=0xdbff).contains(&n)
                                    && self.s[self.i..].starts_with("\\u")
                                {
                                    self.i += 2;
                                    let m = self.hex()?;
                                    if !(0xdc00..=0xdfff).contains(&m) {
                                        return Err(self.err("Invalid surrogate pair"));
                                    }
                                    n = 0x10000 + ((n - 0xd800) << 10) + (m - 0xdc00);
                                }
                                out.push(
                                    char::from_u32(n)
                                        .ok_or_else(|| self.err("Unsupported lone surrogate"))?,
                                );
                            }
                            _ => {
                                self.i -= 2;
                                return Err(self.err("Invalid \\escape"));
                            }
                        }
                    }
                    c if c < ' ' => {
                        self.i -= c.len_utf8();
                        return Err(self.err("Invalid control character at"));
                    }
                    c => out.push(c),
                }
            }
        }
        fn hex(&mut self) -> Result<u32, String> {
            let end = self.i + 4;
            let h = self
                .s
                .get(self.i..end)
                .ok_or_else(|| self.err("Invalid \\uXXXX escape"))?;
            let v = u32::from_str_radix(h, 16).map_err(|_| self.err("Invalid \\uXXXX escape"))?;
            self.i = end;
            Ok(v)
        }
        fn value(&mut self, depth: usize) -> Result<Value, String> {
            if depth > 256 {
                return Err("JSON nesting exceeds safe limit".into());
            }
            self.ws();
            match self.s.as_bytes().get(self.i) {
                Some(b'"') => Ok(Value::String(self.string()?)),
                Some(b'[') => {
                    self.i += 1;
                    self.ws();
                    let mut a = vec![];
                    if self.take(b']') {
                        return Ok(Value::Array(a));
                    }
                    loop {
                        a.push(self.value(depth + 1)?);
                        self.ws();
                        if self.take(b']') {
                            return Ok(Value::Array(a));
                        }
                        if !self.take(b',') {
                            return Err(self.err("Expecting ',' delimiter"));
                        }
                    }
                }
                Some(b'{') => {
                    self.i += 1;
                    self.ws();
                    let mut a: Vec<(String, Value)> = vec![];
                    if self.take(b'}') {
                        return Ok(Value::Object(a));
                    }
                    loop {
                        self.ws();
                        if self.s.as_bytes().get(self.i) != Some(&b'"') {
                            return Err(
                                self.err("Expecting property name enclosed in double quotes")
                            );
                        }
                        let k = self.string()?;
                        self.ws();
                        if !self.take(b':') {
                            return Err(self.err("Expecting ':' delimiter"));
                        }
                        let v = self.value(depth + 1)?;
                        if let Some((_, old)) = a.iter_mut().find(|(key, _)| *key == k) {
                            *old = v;
                        } else {
                            a.push((k, v));
                        }
                        self.ws();
                        if self.take(b'}') {
                            return Ok(Value::Object(a));
                        }
                        if !self.take(b',') {
                            return Err(self.err("Expecting ',' delimiter"));
                        }
                    }
                }
                _ => {
                    for (token, v) in [
                        ("null", Value::Null),
                        ("true", Value::Bool(true)),
                        ("false", Value::Bool(false)),
                        ("NaN", Value::Number("NaN".into())),
                        ("Infinity", Value::Number("Infinity".into())),
                        ("-Infinity", Value::Number("-Infinity".into())),
                    ] {
                        if self.s[self.i..].starts_with(token) {
                            self.i += token.len();
                            return Ok(v);
                        }
                    }
                    let start = self.i;
                    self.take(b'-');
                    if !self.take(b'0') {
                        let digit_start = self.i;
                        while self
                            .s
                            .as_bytes()
                            .get(self.i)
                            .is_some_and(u8::is_ascii_digit)
                        {
                            self.i += 1;
                        }
                        if self.i == digit_start {
                            self.i = start;
                            return Err(self.err("Expecting value"));
                        }
                    }
                    let mut is_float = false;
                    if self.s.as_bytes().get(self.i) == Some(&b'.')
                        && self
                            .s
                            .as_bytes()
                            .get(self.i + 1)
                            .is_some_and(u8::is_ascii_digit)
                    {
                        is_float = true;
                        self.i += 1;
                        while self
                            .s
                            .as_bytes()
                            .get(self.i)
                            .is_some_and(u8::is_ascii_digit)
                        {
                            self.i += 1;
                        }
                    }
                    if matches!(self.s.as_bytes().get(self.i), Some(b'e' | b'E')) {
                        let save = self.i;
                        self.i += 1;
                        if matches!(self.s.as_bytes().get(self.i), Some(b'+' | b'-')) {
                            self.i += 1;
                        }
                        let d = self.i;
                        while self
                            .s
                            .as_bytes()
                            .get(self.i)
                            .is_some_and(u8::is_ascii_digit)
                        {
                            self.i += 1;
                        }
                        if self.i == d {
                            self.i = save;
                        } else {
                            is_float = true;
                        }
                    }
                    let raw = &self.s[start..self.i];
                    let n = if is_float {
                        float_text(raw.parse().map_err(|_| self.err("Invalid number"))?)
                    } else if raw == "-0" {
                        "0".into()
                    } else {
                        raw.into()
                    };
                    Ok(Value::Number(n))
                }
            }
        }
    }
    let mut p = Parser { s, i: 0 };
    let v = p.value(0)?;
    p.ws();
    if p.i != s.len() {
        return Err(p.err("Extra data"));
    }
    Ok(v)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_numbers_and_order() {
        let v=parse(r#"{"z":1.0,"가":1e20,"small":1e-7,"negative":-0.0,"integer":123456789012345678901234567890,"z":2.0}"#).unwrap();
        assert_eq!(v.pretty(),"{\n  \"z\": 2.0,\n  \"가\": 1e+20,\n  \"small\": 1e-07,\n  \"negative\": -0.0,\n  \"integer\": 123456789012345678901234567890\n}");
    }
    #[test]
    fn escapes() {
        let v = parse(r#"["가😀\uD83D\uDE00\n\t"]"#).unwrap();
        assert_eq!(v.request(), r#"["\uac00\ud83d\ude00\ud83d\ude00\n\t"]"#);
    }
    #[test]
    fn error_positions() {
        assert_eq!(
            parse("{bad").unwrap_err(),
            "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"
        );
        assert_eq!(
            parse("no").unwrap_err(),
            "Expecting value: line 1 column 1 (char 0)"
        );
    }
}
