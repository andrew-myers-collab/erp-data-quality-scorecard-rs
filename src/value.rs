//! Cell values, Python-compatible text forms, and calendar dates.

use std::cmp::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

/// One SQLite cell, by storage class.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

/// A hashable form of a value. Integral floats map to `Int`, so 1 and 1.0 are equal,
/// the same as in the original tool.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    Null,
    Int(i64),
    Float(u64),
    Text(String),
    Blob(Vec<u8>),
}

/// Give the key of a float: integral values become `Key::Int`.
pub fn float_key(f: f64) -> Key {
    if f.is_finite() && f.fract() == 0.0 && f >= -9.2e18 && f <= 9.2e18 {
        Key::Int(f as i64)
    } else {
        Key::Float(f.to_bits())
    }
}

impl Value {
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn key(&self) -> Key {
        match self {
            Value::Null => Key::Null,
            Value::Int(i) => Key::Int(*i),
            Value::Real(f) => float_key(*f),
            Value::Text(s) => Key::Text(s.clone()),
            Value::Blob(b) => Key::Blob(b.clone()),
        }
    }
}

/// Rank of the type name in the sample sort: None, bytes, float, int, str.
fn type_rank(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Blob(_) => 1,
        Value::Real(_) => 2,
        Value::Int(_) => 3,
        Value::Text(_) => 4,
    }
}

/// Sort order of sample keys: NULL first, then by type name, then by value.
pub fn cmp_sample(a: &Value, b: &Value) -> Ordering {
    let ra = type_rank(a);
    let rb = type_rank(b);
    if ra != rb {
        return ra.cmp(&rb);
    }
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Real(x), Value::Real(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Value::Text(x), Value::Text(y)) => x.cmp(y),
        (Value::Blob(x), Value::Blob(y)) => x.cmp(y),
        _ => Ordering::Equal,
    }
}

/// Write a float the way Python `repr` does (shortest round-trip form).
pub fn py_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".to_string() } else { "-inf".to_string() };
    }
    let s = format!("{:?}", f);
    match s.find('e') {
        None => s,
        Some(pos) => {
            let mant = s[..pos].to_string();
            let exp: i32 = s[pos + 1..].parse().unwrap_or(0);
            let sign = if exp < 0 { '-' } else { '+' };
            format!("{}e{}{:02}", mant, sign, exp.abs())
        }
    }
}

/// Write bytes the way Python `repr(bytes)` does.
pub fn py_bytes_repr(b: &[u8]) -> String {
    let quote = if b.contains(&b'\'') && !b.contains(&b'"') { '"' } else { '\'' };
    let mut s = String::from("b");
    s.push(quote);
    for &c in b {
        match c {
            b'\\' => s.push_str("\\\\"),
            b'\t' => s.push_str("\\t"),
            b'\n' => s.push_str("\\n"),
            b'\r' => s.push_str("\\r"),
            _ if c == quote as u8 => {
                s.push('\\');
                s.push(quote);
            }
            0x20..=0x7e => s.push(c as char),
            _ => s.push_str(&format!("\\x{:02x}", c)),
        }
    }
    s.push(quote);
    s
}

/// Write a string the way Python `repr(str)` does (common cases).
pub fn py_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c == quote => {
                out.push('\\');
                out.push(c);
            }
            _ if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            _ => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// The text of a value, as Python `str()` gives it.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Int(i) => i.to_string(),
        Value::Real(f) => py_float(*f),
        Value::Text(s) => s.clone(),
        Value::Blob(b) => py_bytes_repr(b),
    }
}

/// Python `str.isspace` for one character.
pub fn py_is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Python `str.strip()`.
pub fn py_strip(s: &str) -> String {
    s.trim_matches(py_is_space).to_string()
}

/// Python `str.casefold()` for the common cases.
pub fn casefold(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for c in lower.chars() {
        match c {
            'ß' => out.push_str("ss"),
            'ς' => out.push('σ'),
            _ => out.push(c),
        }
    }
    out
}

/// Tokens that DQ004 removes after it folds case.
pub const STOP_TOKENS: [&str; 9] = [
    "inc",
    "incorporated",
    "llc",
    "ltd",
    "limited",
    "corp",
    "corporation",
    "co",
    "company",
];

/// Fold case, turn punctuation into spaces, and drop company suffixes.
pub fn normalize(s: &str) -> String {
    let folded = casefold(s);
    let mut spaced = String::with_capacity(folded.len());
    for c in folded.chars() {
        if c.is_alphanumeric() || c == '_' || py_is_space(c) {
            spaced.push(c);
        } else {
            spaced.push(' ');
        }
    }
    let mut kept: Vec<&str> = Vec::new();
    for token in spaced.split(py_is_space) {
        if !token.is_empty() && !STOP_TOKENS.contains(&token) {
            kept.push(token);
        }
    }
    kept.join(" ")
}

/// Parse text as a number the way Python `float(text.strip())` does. Return only finite values.
pub fn text_to_number(s: &str) -> Option<f64> {
    let t = py_strip(s);
    let chars: Vec<char> = t.chars().collect();
    let mut clean = String::with_capacity(t.len());
    for (i, c) in chars.iter().enumerate() {
        if *c == '_' {
            // Python allows an underscore only between two digits.
            let before = i > 0 && chars[i - 1].is_ascii_digit();
            let after = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
            if !(before && after) {
                return None;
            }
        } else {
            clean.push(*c);
        }
    }
    match clean.parse::<f64>() {
        Ok(x) if x.is_finite() => Some(x),
        _ => None,
    }
}

/// The number in a value, for DQ009. Text is parsed; NULL and BLOB give None.
pub fn to_number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Real(f) => {
            if f.is_finite() {
                Some(*f)
            } else {
                None
            }
        }
        Value::Text(s) => text_to_number(s),
        _ => None,
    }
}

/// A calendar date. Field order gives the chronological order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub y: i64,
    pub m: i64,
    pub d: i64,
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

impl Date {
    /// Days since 1970-01-01.
    pub fn to_days(&self) -> i64 {
        let y = if self.m <= 2 { self.y - 1 } else { self.y };
        let era = (if y >= 0 { y } else { y - 399 }) / 400;
        let yoe = y - era * 400;
        let mp = (self.m + 9) % 12;
        let doy = (153 * mp + 2) / 5 + self.d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }

    /// The date for a day count since 1970-01-01.
    pub fn from_days(days: i64) -> Date {
        let z = days + 719468;
        let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        Date { y: if m <= 2 { y + 1 } else { y }, m, d }
    }

    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }

    /// Today in UTC.
    pub fn today() -> Date {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Date::from_days((secs / 86400) as i64)
    }
}

/// Parse a strict `YYYY-MM-DD` date. Return None for any other text or an invalid day.
pub fn parse_date(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    for (i, c) in b.iter().enumerate() {
        if i != 4 && i != 7 && !c.is_ascii_digit() {
            return None;
        }
    }
    let y: i64 = s[0..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    if y < 1 || !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
        return None;
    }
    Some(Date { y, m, d })
}

/// Date at the start of a timestamp: `YYYY-MM-DD` then the end, a space, a `T`, or a final newline.
pub fn leading_date(s: &str) -> Option<Date> {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 10 {
        return None;
    }
    let head: String = chars[..10].iter().collect();
    let rest: String = chars[10..].iter().collect();
    let rest_ok = rest.is_empty() || rest.starts_with(' ') || rest.starts_with('T') || rest == "\n";
    if !rest_ok {
        return None;
    }
    parse_date(&head)
}
