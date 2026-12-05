//! A small JSON reader for the rule file and a string writer for the report.
//! Object keys keep their file order. A repeated key keeps its first place and its last value.

use crate::value::{py_float, py_repr_str};

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// The value of a key in an object. Any other type gives None.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => {
                for (k, v) in items {
                    if k == key {
                        return Some(v);
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// Python truth value: null, false, 0, "", [] and {} are false.
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Int(i) => *i != 0,
            Json::Float(f) => *f != 0.0,
            Json::Str(s) => !s.is_empty(),
            Json::Arr(a) => !a.is_empty(),
            Json::Obj(o) => !o.is_empty(),
        }
    }

    pub fn is_obj(&self) -> bool {
        matches!(self, Json::Obj(_))
    }

    pub fn type_name(&self) -> String {
        let name = match self {
            Json::Null => "NoneType",
            Json::Bool(_) => "bool",
            Json::Int(_) => "int",
            Json::Float(_) => "float",
            Json::Str(_) => "str",
            Json::Arr(_) => "list",
            Json::Obj(_) => "dict",
        };
        name.to_string()
    }
}

/// Show a JSON value the way Python `repr` shows the parsed value.
pub fn py_repr(j: &Json) -> String {
    match j {
        Json::Null => "None".to_string(),
        Json::Bool(true) => "True".to_string(),
        Json::Bool(false) => "False".to_string(),
        Json::Int(i) => i.to_string(),
        Json::Float(f) => py_float(*f),
        Json::Str(s) => py_repr_str(s),
        Json::Arr(items) => {
            let parts: Vec<String> = items.iter().map(py_repr).collect();
            format!("[{}]", parts.join(", "))
        }
        Json::Obj(items) => {
            let mut parts: Vec<String> = Vec::new();
            for (k, v) in items {
                parts.push(format!("{}: {}", py_repr_str(k), py_repr(v)));
            }
            format!("{{{}}}", parts.join(", "))
        }
    }
}

/// Write a JSON string with ASCII-only output, as Python `json.dumps` does by default.
pub fn write_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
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
            ' '..='~' => out.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf).iter() {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
    out
}

/// Parse JSON text. The grammar is the one of Python `json.loads`.
pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = Parser { s: text.chars().collect(), i: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(p.err("Extra data"));
    }
    Ok(v)
}

struct Parser {
    s: Vec<char>,
    i: usize,
}

impl Parser {
    fn err(&self, msg: &str) -> String {
        format!("{} at char {}", msg, self.i)
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.s.get(self.i + offset).copied()
    }

    fn ws(&mut self) {
        while let Some(c) = self.peek() {
            if c == ' ' || c == '\t' || c == '\n' || c == '\r' {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn lit(&mut self, word: &str) -> bool {
        let w: Vec<char> = word.chars().collect();
        let end = self.i + w.len();
        if end <= self.s.len() && self.s[self.i..end] == w[..] {
            self.i = end;
            true
        } else {
            false
        }
    }

    fn digits(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        let c = match self.peek() {
            None => return Err(self.err("Expecting value")),
            Some(c) => c,
        };
        match c {
            '{' => self.object(),
            '[' => self.array(),
            '"' => {
                let s = self.string()?;
                Ok(Json::Str(s))
            }
            _ => {
                if self.lit("null") {
                    return Ok(Json::Null);
                }
                if self.lit("true") {
                    return Ok(Json::Bool(true));
                }
                if self.lit("false") {
                    return Ok(Json::Bool(false));
                }
                if self.lit("NaN") {
                    return Ok(Json::Float(f64::NAN));
                }
                if self.lit("Infinity") {
                    return Ok(Json::Float(f64::INFINITY));
                }
                if self.lit("-Infinity") {
                    return Ok(Json::Float(f64::NEG_INFINITY));
                }
                if c == '-' || c.is_ascii_digit() {
                    return self.number();
                }
                Err(self.err("Expecting value"))
            }
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some('-') {
            self.i += 1;
        }
        match self.peek() {
            Some('0') => self.i += 1,
            Some(c) if c.is_ascii_digit() => self.digits(),
            _ => return Err(self.err("Expecting value")),
        }
        let mut is_int = true;
        let frac_digit = match self.peek_at(1) {
            Some(c) => c.is_ascii_digit(),
            None => false,
        };
        if self.peek() == Some('.') && frac_digit {
            is_int = false;
            self.i += 1;
            self.digits();
        }
        if self.peek() == Some('e') || self.peek() == Some('E') {
            let save = self.i;
            self.i += 1;
            if self.peek() == Some('+') || self.peek() == Some('-') {
                self.i += 1;
            }
            let has_digit = match self.peek() {
                Some(c) => c.is_ascii_digit(),
                None => false,
            };
            if has_digit {
                is_int = false;
                self.digits();
            } else {
                self.i = save;
            }
        }
        let text: String = self.s[start..self.i].iter().collect();
        if is_int {
            if let Ok(v) = text.parse::<i64>() {
                return Ok(Json::Int(v));
            }
        }
        match text.parse::<f64>() {
            Ok(f) => Ok(Json::Float(f)),
            Err(_) => Err(self.err("Bad number")),
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        if self.i + 4 > self.s.len() {
            return Err(self.err("Invalid \\uXXXX escape"));
        }
        let mut v: u32 = 0;
        for k in 0..4 {
            let d = match self.s[self.i + k].to_digit(16) {
                Some(d) => d,
                None => return Err(self.err("Invalid \\uXXXX escape")),
            };
            v = v * 16 + d;
        }
        self.i += 4;
        Ok(v)
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1; // the opening quote
        let mut out = String::new();
        loop {
            let c = match self.peek() {
                None => return Err(self.err("Unterminated string")),
                Some(c) => c,
            };
            self.i += 1;
            if c == '"' {
                return Ok(out);
            }
            if (c as u32) < 0x20 {
                return Err(self.err("Invalid control character"));
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            let e = match self.peek() {
                None => return Err(self.err("Unterminated string")),
                Some(e) => e,
            };
            self.i += 1;
            match e {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hi = self.hex4()?;
                    let pair_next = self.peek() == Some('\\') && self.peek_at(1) == Some('u');
                    if (0xD800..0xDC00).contains(&hi) && pair_next {
                        let save = self.i;
                        self.i += 2;
                        let lo = self.hex4()?;
                        if (0xDC00..0xE000).contains(&lo) {
                            let cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        } else {
                            self.i = save;
                            out.push('\u{FFFD}');
                        }
                    } else {
                        out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                    }
                }
                _ => return Err(self.err("Invalid \\escape")),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            self.ws();
            let v = self.value()?;
            items.push(v);
            self.ws();
            match self.peek() {
                Some(',') => self.i += 1,
                Some(']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err(self.err("Expecting ',' delimiter")),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items: Vec<(String, Json)> = Vec::new();
        self.ws();
        if self.peek() == Some('}') {
            self.i += 1;
            return Ok(Json::Obj(items));
        }
        loop {
            self.ws();
            if self.peek() != Some('"') {
                return Err(self.err("Expecting property name enclosed in double quotes"));
            }
            let k = self.string()?;
            self.ws();
            if self.peek() != Some(':') {
                return Err(self.err("Expecting ':' delimiter"));
            }
            self.i += 1;
            self.ws();
            let v = self.value()?;
            let mut found = false;
            for item in items.iter_mut() {
                if item.0 == k {
                    item.1 = v.clone();
                    found = true;
                    break;
                }
            }
            if !found {
                items.push((k, v));
            }
            self.ws();
            match self.peek() {
                Some(',') => self.i += 1,
                Some('}') => {
                    self.i += 1;
                    return Ok(Json::Obj(items));
                }
                _ => return Err(self.err("Expecting ',' delimiter")),
            }
        }
    }
}
