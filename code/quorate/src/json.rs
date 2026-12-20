//! Chapter 3: just enough JSON for Maelstrom.
//!
//! Maelstrom sends every message as one JSON object on one line. quorate
//! uses no crate, so it reads and writes JSON itself: null, true and false,
//! whole numbers, strings, lists and objects. Maelstrom's workloads in this
//! book send nothing else; a number with a fraction or an exponent is
//! refused with an error, never a panic, like any other text that is not
//! JSON. Objects keep their keys sorted (a `BTreeMap`), so the same value
//! always prints the same line.

use std::collections::BTreeMap;
use std::fmt;

/// One JSON value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

/// Lists and objects nested deeper than this are refused, so a line of a
/// million `[` cannot use up the program's stack.
const MAX_DEPTH: usize = 32;

impl Json {
    /// An object from (key, value) pairs.
    pub fn obj(pairs: Vec<(&str, Json)>) -> Json {
        let map = pairs.into_iter().map(|(k, v)| (k.to_string(), v));
        Json::Obj(map.collect())
    }

    /// A string value.
    pub fn str(s: &str) -> Json {
        Json::Str(s.to_string())
    }

    /// The value of `key`, if this is an object that has one.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }

    /// Read one JSON value that fills the whole of `text`.
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut r = Reader {
            s: text.as_bytes(),
            i: 0,
        };
        let value = r.value(0)?;
        r.spaces();
        if r.i != r.s.len() {
            return Err(format!("unexpected text at byte {}", r.i));
        }
        Ok(value)
    }
}

/// The reader: `s` is the text, `i` the next byte to look at.
struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn spaces(&mut self) {
        while self.s.get(self.i).is_some_and(|b| b" \t\r\n".contains(b)) {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn expect(&mut self, b: u8) -> Result<(), String> {
        if self.peek() == Some(b) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", b as char, self.i))
        }
    }

    fn word(&mut self, w: &str, v: Json) -> Result<Json, String> {
        if self.s[self.i..].starts_with(w.as_bytes()) {
            self.i += w.len();
            Ok(v)
        } else {
            Err(format!("unknown word at byte {}", self.i))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err("nested too deeply".to_string());
        }
        self.spaces();
        match self.peek() {
            None => Err("the text ended early".to_string()),
            Some(b'n') => self.word("null", Json::Null),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b'[') => self.list(depth),
            Some(b'{') => self.object(depth),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(format!("unexpected byte at {}", self.i)),
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.i += 1;
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            return Err(format!("not a whole number at byte {start}"));
        }
        let digits = std::str::from_utf8(&self.s[start..self.i])
            .map_err(|_| "bad number".to_string())?;
        digits
            .parse::<i64>()
            .map(Json::Int)
            .map_err(|_| format!("not a number that fits at byte {start}"))
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(b) = self.peek() else {
                return Err("a string did not end".to_string());
            };
            self.i += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return Err("a string did not end".to_string());
                    };
                    self.i += 1;
                    match e {
                        b'"' | b'\\' | b'/' => out.push(e),
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let c = self.unicode()?;
                            let mut buf = [0; 4];
                            out.extend(c.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(format!("bad escape at {}", self.i)),
                    }
                }
                _ => out.push(b),
            }
        }
        String::from_utf8(out).map_err(|_| "a string is not UTF-8".to_string())
    }

    /// The four hex digits after `\u` (and a second `\uXXXX` for a
    /// character outside the first 65,536).
    fn unicode(&mut self) -> Result<char, String> {
        let hex4 = |r: &mut Reader| -> Result<u32, String> {
            let digits = r.s.get(r.i..r.i + 4).ok_or("short \\u escape")?;
            r.i += 4;
            let text = std::str::from_utf8(digits).map_err(|_| "bad \\u")?;
            u32::from_str_radix(text, 16).map_err(|_| "bad \\u".to_string())
        };
        let first = hex4(self)?;
        let code = if (0xd800..0xdc00).contains(&first) {
            self.expect(b'\\')?;
            self.expect(b'u')?;
            let second = hex4(self)?;
            if !(0xdc00..0xe000).contains(&second) {
                return Err("bad \\u pair".to_string());
            }
            0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00)
        } else {
            first
        };
        char::from_u32(code).ok_or_else(|| "bad \\u character".to_string())
    }

    fn list(&mut self, depth: usize) -> Result<Json, String> {
        self.expect(b'[')?;
        let mut items = Vec::new();
        self.spaces();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.spaces();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err(format!("expected , or ] at {}", self.i)),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        self.expect(b'{')?;
        let mut map = BTreeMap::new();
        self.spaces();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(Json::Obj(map));
        }
        loop {
            self.spaces();
            let key = self.string()?;
            self.spaces();
            self.expect(b':')?;
            let value = self.value(depth + 1)?;
            map.insert(key, value);
            self.spaces();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(map));
                }
                _ => return Err(format!("expected , or }} at {}", self.i)),
            }
        }
    }
}

/// A string in JSON's quotes, with `"`, `\` and control characters
/// escaped.
fn quoted(s: &str, f: &mut fmt::Formatter) -> fmt::Result {
    write!(f, "\"")?;
    for c in s.chars() {
        match c {
            '"' => write!(f, "\\\"")?,
            '\\' => write!(f, "\\\\")?,
            '\n' => write!(f, "\\n")?,
            '\r' => write!(f, "\\r")?,
            '\t' => write!(f, "\\t")?,
            c if (c as u32) < 0x20 => write!(f, "\\u{:04x}", c as u32)?,
            c => write!(f, "{c}")?,
        }
    }
    write!(f, "\"")
}

/// The value as one line of JSON, with no spaces.
impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Json::Null => write!(f, "null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Int(n) => write!(f, "{n}"),
            Json::Str(s) => quoted(s, f),
            Json::Arr(items) => {
                write!(f, "[")?;
                for (k, v) in items.iter().enumerate() {
                    if k > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, "]")
            }
            Json::Obj(map) => {
                write!(f, "{{")?;
                for (k, (key, v)) in map.iter().enumerate() {
                    if k > 0 {
                        write!(f, ",")?;
                    }
                    quoted(key, f)?;
                    write!(f, ":{v}")?;
                }
                write!(f, "}}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_maelstrom_init() {
        let line = r#"{"id":0,"src":"c0","dest":"n0","body":{"type":"init","node_id":"n0","node_ids":["n0","n1","n2"],"msg_id":1}}"#;
        let v = Json::parse(line).unwrap();
        let body = v.get("body").unwrap();
        assert_eq!(body.get("type").and_then(Json::as_str), Some("init"));
        assert_eq!(body.get("msg_id").and_then(Json::as_i64), Some(1));
        let ids = body.get("node_ids").and_then(Json::as_arr).unwrap();
        assert_eq!(ids.len(), 3);
        // keys come out sorted, with no spaces
        assert_eq!(
            Json::parse(r#"{ "b" : [1, -2, true], "a": null }"#)
                .unwrap()
                .to_string(),
            r#"{"a":null,"b":[1,-2,true]}"#
        );
    }

    #[test]
    fn strings_keep_their_escapes() {
        let v = Json::parse(r#""say \"hi\"\n\u00e9\ud83c\udf3e""#).unwrap();
        assert_eq!(v, Json::str("say \"hi\"\né\u{1f33e}"));
        assert_eq!(v.to_string(), "\"say \\\"hi\\\"\\né\u{1f33e}\"");
        assert_eq!(Json::parse(&v.to_string()), Ok(v));
    }

    #[test]
    fn refuses_what_is_not_json_without_a_panic() {
        let deep = "[".repeat(1000);
        for bad in [
            "",
            "{",
            "{\"a\":}",
            "[1,]",
            "nul",
            "1.5",
            "2e3",
            "99999999999999999999",
            "\"open",
            "\"\\x\"",
            "\"\\u12\"",
            "{} trailing",
            deep.as_str(),
        ] {
            assert!(Json::parse(bad).is_err(), "{bad:?}");
        }
    }
}
