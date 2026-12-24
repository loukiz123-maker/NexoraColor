//! Strict, dependency-free JSON reader and writer.
//!
//! NexoraColor links no external crates, but presets and the NexoraStudio transfer
//! file are JSON (NexoraStudio reads them with `serde_json`). This module therefore
//! implements the JSON grammar directly and is deliberately stricter than a
//! permissive parser: duplicate keys, trailing data, non-finite numbers, control
//! characters inside strings, lone UTF-16 surrogates and excessive nesting are all
//! rejected with a message that carries the byte offset. A corrupted file can never
//! be accepted silently.

/// Nesting limit; presets are shallow, so anything deeper is treated as corrupt input.
pub const MAX_DEPTH: usize = 32;
/// Files above this size are refused before parsing (mirrors the preset reader limit).
pub const MAX_INPUT_BYTES: usize = 4_000_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn string(text: &str) -> Self {
        Value::String(text.to_owned())
    }

    pub fn number(value: f64) -> Self {
        Value::Number(value)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(items) => items
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Object(items) => Some(items),
            _ => None,
        }
    }

    /// Unsigned 32-bit integer view used for schema/version fields.
    pub fn as_u32(&self) -> Option<u32> {
        match self {
            Value::Number(value) => {
                let rounded = value.fract() == 0.0
                    && *value >= 0.0
                    && *value <= f64::from(u32::MAX)
                    && value.is_finite();
                if rounded {
                    Some(*value as u32)
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

pub fn parse(text: &str) -> Result<Value, String> {
    if text.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "JSON больше {MAX_INPUT_BYTES} байт; файл отклонён"
        ));
    }
    let mut parser = Parser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    parser.skip_whitespace();
    if parser.pos >= parser.bytes.len() {
        return Err("JSON: пустой файл".to_owned());
    }
    let value = parser.parse_value(0)?;
    parser.skip_whitespace();
    if parser.pos != parser.bytes.len() {
        return Err(parser.error("лишние данные после значения"));
    }
    Ok(value)
}

pub fn to_pretty(value: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_value(value, 0, &mut out)?;
    out.push('\n');
    Ok(out)
}

fn write_value(value: &Value, depth: usize, out: &mut String) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("JSON: превышена допустимая вложенность при записи".to_owned());
    }
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => {
            if !number.is_finite() {
                return Err("JSON: нельзя записать NaN или бесконечность".to_owned());
            }
            out.push_str(&format_number(*number));
        }
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            out.push_str("[\n");
            for (index, item) in items.iter().enumerate() {
                indent(depth + 1, out);
                write_value(item, depth + 1, out)?;
                if index + 1 != items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(depth, out);
            out.push(']');
        }
        Value::Object(items) => {
            if items.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push_str("{\n");
            for (index, (key, item)) in items.iter().enumerate() {
                indent(depth + 1, out);
                write_string(key, out);
                out.push_str(": ");
                write_value(item, depth + 1, out)?;
                if index + 1 != items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(depth, out);
            out.push('}');
        }
    }
    Ok(())
}

fn format_number(number: f64) -> String {
    let text = format!("{number}");
    if text == "-0" {
        "0".to_owned()
    } else {
        text
    }
}

fn indent(depth: usize, out: &mut String) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", control as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn error(&self, message: &str) -> String {
        format!("JSON: {message} (позиция {})", self.pos)
    }

    fn skip_whitespace(&mut self) {
        while let Some(byte) = self.bytes.get(self.pos) {
            match byte {
                b' ' | b'\t' | b'\n' | b'\r' => self.pos += 1,
                _ => break,
            }
        }
    }

    fn peek(&self) -> Result<u8, String> {
        match self.bytes.get(self.pos) {
            Some(byte) => Ok(*byte),
            None => Err(self.error("неожиданный конец файла")),
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek()? != byte {
            return Err(self.error(&format!("ожидался символ '{}'", byte as char)));
        }
        self.pos += 1;
        Ok(())
    }

    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > MAX_DEPTH {
            return Err(self.error("превышена допустимая вложенность"));
        }
        match self.peek()? {
            b'{' => self.parse_object(depth),
            b'[' => self.parse_array(depth),
            b'"' => Ok(Value::String(self.parse_string()?)),
            b't' => {
                self.expect_word("true")?;
                Ok(Value::Bool(true))
            }
            b'f' => {
                self.expect_word("false")?;
                Ok(Value::Bool(false))
            }
            b'n' => {
                self.expect_word("null")?;
                Ok(Value::Null)
            }
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(self.error(&format!(
                "неожиданный символ '{}'",
                other as char
            ))),
        }
    }

    fn expect_word(&mut self, word: &str) -> Result<(), String> {
        let end = self.pos + word.len();
        if end > self.bytes.len() || &self.bytes[self.pos..end] != word.as_bytes() {
            return Err(self.error(&format!("ожидалось значение {word}")));
        }
        self.pos = end;
        Ok(())
    }

    fn parse_object(&mut self, depth: usize) -> Result<Value, String> {
        self.expect(b'{')?;
        let mut items: Vec<(String, Value)> = Vec::new();
        self.skip_whitespace();
        if self.peek()? == b'}' {
            self.pos += 1;
            return Ok(Value::Object(items));
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            if items.iter().any(|(existing, _)| *existing == key) {
                return Err(self.error(&format!("повторяющийся ключ \"{key}\"")));
            }
            self.skip_whitespace();
            self.expect(b':')?;
            self.skip_whitespace();
            let value = self.parse_value(depth + 1)?;
            items.push((key, value));
            self.skip_whitespace();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                }
                b'}' => {
                    self.pos += 1;
                    return Ok(Value::Object(items));
                }
                _ => return Err(self.error("ожидалась ',' или '}'")),
            }
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<Value, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek()? == b']' {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_whitespace();
            items.push(self.parse_value(depth + 1)?);
            self.skip_whitespace();
            match self.peek()? {
                b',' => {
                    self.pos += 1;
                }
                b']' => {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.error("ожидалась ',' или ']'")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        let mut start = self.pos;
        loop {
            let byte = self.peek()?;
            match byte {
                b'"' => {
                    out.push_str(self.slice(start, self.pos)?);
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    out.push_str(self.slice(start, self.pos)?);
                    self.pos += 1;
                    let escape = self.peek()?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let scalar = if (0xD800..=0xDBFF).contains(&first) {
                                if self.peek()? != b'\\' {
                                    return Err(self.error("обрезанная суррогатная пара"));
                                }
                                self.pos += 1;
                                if self.peek()? != b'u' {
                                    return Err(self.error("обрезанная суррогатная пара"));
                                }
                                self.pos += 1;
                                let second = self.hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&second) {
                                    return Err(self.error("неверная суррогатная пара"));
                                }
                                let combined = 0x1_0000
                                    + ((u32::from(first) - 0xD800) << 10)
                                    + (u32::from(second) - 0xDC00);
                                match char::from_u32(combined) {
                                    Some(ch) => ch,
                                    None => return Err(self.error("неверный символ Unicode")),
                                }
                            } else if (0xDC00..=0xDFFF).contains(&first) {
                                return Err(self.error("одиночный суррогат в строке"));
                            } else {
                                match char::from_u32(u32::from(first)) {
                                    Some(ch) => ch,
                                    None => return Err(self.error("неверный символ Unicode")),
                                }
                            };
                            out.push(scalar);
                        }
                        _ => return Err(self.error("неизвестная escape-последовательность")),
                    }
                    start = self.pos;
                }
                control if control < 0x20 => {
                    return Err(self.error("управляющий символ внутри строки"));
                }
                _ => self.pos += 1,
            }
        }
    }

    fn slice(&self, start: usize, end: usize) -> Result<&'a str, String> {
        match std::str::from_utf8(&self.bytes[start..end]) {
            Ok(text) => Ok(text),
            Err(_) => Err(self.error("строка не является корректным UTF-8")),
        }
    }

    fn hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.error("обрезанный \\u escape"));
        }
        let chunk = self.slice(self.pos, self.pos + 4)?;
        match u16::from_str_radix(chunk, 16) {
            Ok(value) => {
                self.pos += 4;
                Ok(value)
            }
            Err(_) => Err(self.error("неверный \\u escape")),
        }
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.peek()? {
            b'0' => {
                self.pos += 1;
                if let Some(next) = self.bytes.get(self.pos) {
                    if next.is_ascii_digit() {
                        return Err(self.error("ведущий ноль в числе"));
                    }
                }
            }
            b'1'..=b'9' => {
                while matches!(self.bytes.get(self.pos), Some(byte) if byte.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.error("ожидалась цифра")),
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let digits_start = self.pos;
            while matches!(self.bytes.get(self.pos), Some(byte) if byte.is_ascii_digit()) {
                self.pos += 1;
            }
            if digits_start == self.pos {
                return Err(self.error("дробная часть без цифр"));
            }
        }
        let has_exponent = matches!(self.bytes.get(self.pos), Some(byte) if *byte == b'e' || *byte == b'E');
        if has_exponent {
            self.pos += 1;
            let signed = matches!(self.bytes.get(self.pos), Some(byte) if *byte == b'+' || *byte == b'-');
            if signed {
                self.pos += 1;
            }
            let digits_start = self.pos;
            while matches!(self.bytes.get(self.pos), Some(byte) if byte.is_ascii_digit()) {
                self.pos += 1;
            }
            if digits_start == self.pos {
                return Err(self.error("экспонента без цифр"));
            }
        }
        let text = self.slice(start, self.pos)?;
        let value: f64 = match text.parse() {
            Ok(number) => number,
            Err(_) => return Err(self.error("неверное число")),
        };
        if !value.is_finite() {
            return Err(self.error("число вне допустимого диапазона"));
        }
        Ok(Value::Number(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_nested_document() {
        let text = r#"{"a": [1, 2.5, -3e2], "b": {"c": "текст \"x\" \n", "d": null, "e": true}}"#;
        let value = parse(text).unwrap();
        assert_eq!(value.get("b").and_then(|v| v.get("d")), Some(&Value::Null));
        let written = to_pretty(&value).unwrap();
        assert_eq!(parse(&written).unwrap(), value);
    }

    #[test]
    fn rejects_corrupt_documents() {
        for text in [
            "",
            "  ",
            "{",
            "{\"a\":}",
            "{\"a\":1,}",
            "[1,]",
            "{\"a\":1} junk",
            "{\"a\":1,\"a\":2}",
            "{\"a\":01}",
            "{\"a\":NaN}",
            "{\"a\":Infinity}",
            "{\"a\":1e999}",
            "{\"a\":\"\t\"}",
            "{\"a\":\"\\uD800\"}",
            "{\"a\":\"\\uD800\\u0041\"}",
            "{\"a\":\"\\q\"}",
            "{\"a\":+1}",
        ] {
            assert!(parse(text).is_err(), "принят битый JSON: {text}");
        }
    }

    #[test]
    fn rejects_excessive_nesting() {
        let deep = format!("{}1{}", "[".repeat(MAX_DEPTH + 2), "]".repeat(MAX_DEPTH + 2));
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn decodes_surrogate_pairs_and_escapes() {
        let value = parse(r#"{"t":"\u00e9\uD83C\uDFAC\/"}"#).unwrap();
        assert_eq!(value.get("t").and_then(Value::as_str), Some("é🎬/"));
    }

    #[test]
    fn writer_rejects_non_finite_numbers() {
        let value = Value::Object(vec![("a".to_owned(), Value::Number(f64::NAN))]);
        assert!(to_pretty(&value).is_err());
    }

    #[test]
    fn integer_view_is_strict() {
        assert_eq!(parse("4").unwrap().as_u32(), Some(4));
        assert_eq!(parse("4.5").unwrap().as_u32(), None);
        assert_eq!(parse("-1").unwrap().as_u32(), None);
        assert_eq!(parse("\"4\"").unwrap().as_u32(), None);
    }
}
