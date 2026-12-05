//! Exact scoring. All averages use integer arithmetic; no float takes part in a score.
//! Scores are kept as whole tenths (943 means 94.3) after half-up rounding.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::engine::{dimension_of, Check};
use crate::json::write_str;
use crate::value::{py_bytes_repr, py_float, py_is_space, Date, Value};
use crate::DqError;

/// An exact fraction `num / den` with `den > 0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    pub num: i128,
    pub den: i128,
}

fn pow10(e: u32) -> Option<i128> {
    10i128.checked_pow(e)
}

/// Read a digit group: digits with single underscores between them. Return the digits only.
fn digit_group(chars: &[char], i: &mut usize) -> Option<String> {
    let mut out = String::new();
    while *i < chars.len() {
        let c = chars[*i];
        if c.is_ascii_digit() {
            out.push(c);
            *i += 1;
        } else if c == '_' && !out.is_empty() && *i + 1 < chars.len() && chars[*i + 1].is_ascii_digit() {
            *i += 1;
        } else {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn to_i128(digits: &str) -> Option<i128> {
    if digits.is_empty() {
        return Some(0);
    }
    digits.parse::<i128>().ok()
}

/// Parse a number the way Python `Fraction(text)` does: "0.2", "3/4", "1e2", "-5".
/// Return None for bad text, a zero denominator, or a value too large for this tool.
pub fn parse_fraction(text: &str) -> Option<Ratio> {
    let trimmed: String = text.trim_matches(py_is_space).to_string();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut i = 0;
    let mut negative = false;
    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
        negative = chars[i] == '-';
        i += 1;
    }
    // A digit, or a point and a digit, must come next.
    let starts_ok = match chars.get(i) {
        Some(c) if c.is_ascii_digit() => true,
        Some(&'.') => matches!(chars.get(i + 1), Some(c) if c.is_ascii_digit()),
        _ => false,
    };
    if !starts_ok {
        return None;
    }
    let int_part = digit_group(&chars, &mut i).unwrap_or_default();
    let mut num: i128;
    let mut den: i128 = 1;
    if chars.get(i) == Some(&'/') {
        i += 1;
        let d = digit_group(&chars, &mut i)?;
        num = to_i128(&int_part)?;
        den = to_i128(&d)?;
        if den == 0 {
            return None;
        }
    } else {
        let mut frac = String::new();
        if chars.get(i) == Some(&'.') {
            i += 1;
            frac = digit_group(&chars, &mut i).unwrap_or_default();
        }
        let all = format!("{}{}", int_part, frac);
        num = to_i128(&all)?;
        den = den.checked_mul(pow10(frac.len() as u32)?)?;
        if chars.get(i) == Some(&'e') || chars.get(i) == Some(&'E') {
            i += 1;
            let mut exp_negative = false;
            if chars.get(i) == Some(&'+') || chars.get(i) == Some(&'-') {
                exp_negative = chars[i] == '-';
                i += 1;
            }
            let e = digit_group(&chars, &mut i)?;
            let e: u32 = e.parse().ok()?;
            if exp_negative {
                den = den.checked_mul(pow10(e)?)?;
            } else {
                num = num.checked_mul(pow10(e)?)?;
            }
        }
    }
    if i != chars.len() {
        return None;
    }
    if negative {
        num = -num;
    }
    Some(Ratio { num, den })
}

/// True when `n / d <= r`. `d` must be above 0.
pub fn frac_le(n: usize, d: usize, r: Ratio) -> bool {
    let left = (n as i128).checked_mul(r.den);
    let right = r.num.checked_mul(d as i128);
    match (left, right) {
        (Some(a), Some(b)) => a <= b,
        _ => (n as f64) / (d as f64) <= (r.num as f64) / (r.den as f64),
    }
}

/// True when a score in tenths is below `r`.
pub fn tenths_below(tenths: i64, r: Ratio) -> bool {
    let left = (tenths as i128).checked_mul(r.den);
    let right = r.num.checked_mul(10);
    match (left, right) {
        (Some(a), Some(b)) => a < b,
        _ => (tenths as f64) / 10.0 < (r.num as f64) / (r.den as f64),
    }
}

/// Round `num / den` half up to whole tenths: floor(10 * x + 1/2).
pub fn round1(num: u128, den: u128) -> i64 {
    ((20 * num + den) / (2 * den)) as i64
}

/// Write tenths as text with one decimal, for example 943 -> "94.3".
pub fn fmt_tenths(t: i64) -> String {
    format!("{}.{}", t / 10, t % 10)
}

/// Grade of a rounded score. Boundaries are inclusive.
pub fn grade(tenths: i64) -> String {
    let g = if tenths >= 950 {
        "A"
    } else if tenths >= 850 {
        "B"
    } else if tenths >= 700 {
        "C"
    } else if tenths >= 500 {
        "D"
    } else {
        "F"
    };
    g.to_string()
}

/// Score of one check in tenths: 100 * (1 - failing / rows), rounded.
pub fn check_tenths(c: &Check) -> i64 {
    round1(100 * (c.rows - c.failing) as u128, c.rows as u128)
}

/// A small unsigned big integer (base 2^32, low limb first) for exact weighted averages.
#[derive(Clone, Debug)]
struct Big {
    limbs: Vec<u32>,
}

impl Big {
    fn from_u64(v: u64) -> Big {
        let mut b = Big { limbs: vec![(v & 0xffff_ffff) as u32, (v >> 32) as u32] };
        b.trim();
        b
    }

    fn trim(&mut self) {
        while let Some(&0) = self.limbs.last() {
            self.limbs.pop();
        }
    }

    fn mul_small(&self, m: u64) -> Big {
        let mut out: Vec<u32> = Vec::with_capacity(self.limbs.len() + 2);
        let mut carry: u128 = 0;
        for &limb in &self.limbs {
            let t = (limb as u128) * (m as u128) + carry;
            out.push((t & 0xffff_ffff) as u32);
            carry = t >> 32;
        }
        while carry > 0 {
            out.push((carry & 0xffff_ffff) as u32);
            carry >>= 32;
        }
        let mut b = Big { limbs: out };
        b.trim();
        b
    }

    fn add(&self, other: &Big) -> Big {
        let n = self.limbs.len().max(other.limbs.len());
        let mut out: Vec<u32> = Vec::with_capacity(n + 1);
        let mut carry: u64 = 0;
        for k in 0..n {
            let a = *self.limbs.get(k).unwrap_or(&0) as u64;
            let b = *other.limbs.get(k).unwrap_or(&0) as u64;
            let t = a + b + carry;
            out.push((t & 0xffff_ffff) as u32);
            carry = t >> 32;
        }
        if carry > 0 {
            out.push(carry as u32);
        }
        let mut r = Big { limbs: out };
        r.trim();
        r
    }

    fn cmp_big(&self, other: &Big) -> Ordering {
        if self.limbs.len() != other.limbs.len() {
            return self.limbs.len().cmp(&other.limbs.len());
        }
        for k in (0..self.limbs.len()).rev() {
            if self.limbs[k] != other.limbs[k] {
                return self.limbs[k].cmp(&other.limbs[k]);
            }
        }
        Ordering::Equal
    }
}

/// Weighted average of check scores, rounded half up to tenths:
/// sum(weight * score) / sum(weight), with score = 100 * (rows - failing) / rows.
pub fn weighted_tenths(checks: &[Check]) -> i64 {
    // p / q is the exact sum of weight * score.
    let mut p = Big::from_u64(0);
    let mut q = Big::from_u64(1);
    let mut w_total: u64 = 0;
    for c in checks {
        let rows = c.rows as u64;
        let term = q.mul_small(c.weight as u64).mul_small(100 * (c.rows - c.failing) as u64);
        p = p.mul_small(rows).add(&term);
        q = q.mul_small(rows);
        w_total += c.weight as u64;
    }
    // result = floor((20 p + W q) / (2 W q)), found by a search in 0..=1000.
    let num = p.mul_small(20).add(&q.mul_small(w_total));
    let den = q.mul_small(2 * w_total);
    let mut lo: u64 = 0;
    let mut hi: u64 = 1001;
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if den.mul_small(mid).cmp_big(&num) != Ordering::Greater {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo as i64
}

/// Compare the impact (weight x points lost) of two checks.
fn cmp_impact(a: &Check, b: &Check) -> Ordering {
    let left = (a.weight as i128) * (a.failing as i128) * (b.rows as i128);
    let right = (b.weight as i128) * (b.failing as i128) * (a.rows as i128);
    left.cmp(&right)
}

/// The scorecard: scores in tenths, checks worst first.
#[derive(Clone, Debug)]
pub struct Card {
    pub as_of: String,
    pub overall: i64,
    pub grade: String,
    pub dimensions: Vec<(String, i64)>,
    pub tables: Vec<(String, i64)>,
    pub checks: Vec<Check>,
}

/// Build the scorecard from the checks.
pub fn build(checks: &[Check], as_of: Date) -> Result<Card, DqError> {
    if checks.is_empty() {
        return Err(DqError(
            "no countable checks: enable at least one rule on a table with rows".to_string(),
        ));
    }
    let mut ordered: Vec<Check> = checks.to_vec();
    ordered.sort_by(|a, b| cmp_impact(b, a).then_with(|| a.key.cmp(&b.key)));
    let mut dims: BTreeMap<String, Vec<Check>> = BTreeMap::new();
    let mut tables: BTreeMap<String, Vec<Check>> = BTreeMap::new();
    for c in &ordered {
        dims.entry(dimension_of(&c.rule)).or_default().push(c.clone());
        tables.entry(c.table.clone()).or_default().push(c.clone());
    }
    let overall = weighted_tenths(checks);
    let mut dim_scores = Vec::new();
    for (d, cs) in &dims {
        dim_scores.push((d.clone(), weighted_tenths(cs)));
    }
    let mut table_scores = Vec::new();
    for (t, cs) in &tables {
        table_scores.push((t.clone(), weighted_tenths(cs)));
    }
    Ok(Card {
        as_of: as_of.iso(),
        overall,
        grade: grade(overall),
        dimensions: dim_scores,
        tables: table_scores,
        checks: ordered,
    })
}

/// A sample key as JSON: integers and text stay as they are, other types become text.
fn sample_json(v: &Value) -> String {
    match v {
        Value::Int(i) => i.to_string(),
        Value::Text(s) => write_str(s),
        Value::Real(f) => write_str(&py_float(*f)),
        Value::Blob(b) => write_str(&py_bytes_repr(b)),
        Value::Null => write_str("None"),
    }
}

fn push_map(out: &mut String, items: &[(String, i64)]) {
    out.push_str("{\n");
    let lines: Vec<String> = items
        .iter()
        .map(|(k, v)| format!("    {}: {}", write_str(k), fmt_tenths(*v)))
        .collect();
    out.push_str(&lines.join(",\n"));
    out.push_str("\n  }");
}

/// Write the scorecard as JSON with two-space indent, in the key order of the original.
pub fn to_json(card: &Card) -> String {
    let mut s = String::new();
    s.push_str("{\n");
    s.push_str(&format!("  \"as_of\": {},\n", write_str(&card.as_of)));
    s.push_str(&format!("  \"overall\": {},\n", fmt_tenths(card.overall)));
    s.push_str(&format!("  \"grade\": {},\n", write_str(&card.grade)));
    s.push_str("  \"dimensions\": ");
    push_map(&mut s, &card.dimensions);
    s.push_str(",\n  \"tables\": ");
    push_map(&mut s, &card.tables);
    s.push_str(",\n  \"checks\": [\n");
    let mut blocks: Vec<String> = Vec::new();
    for c in &card.checks {
        let mut b = String::new();
        b.push_str("    {\n");
        b.push_str(&format!("      \"key\": {},\n", write_str(&c.key)));
        b.push_str(&format!("      \"rule\": {},\n", write_str(&c.rule)));
        b.push_str(&format!("      \"table\": {},\n", write_str(&c.table)));
        b.push_str(&format!("      \"weight\": {},\n", c.weight));
        b.push_str(&format!("      \"rows\": {},\n", c.rows));
        b.push_str(&format!("      \"failing\": {},\n", c.failing));
        b.push_str(&format!("      \"score\": {},\n", fmt_tenths(check_tenths(c))));
        if c.samples.is_empty() {
            b.push_str("      \"samples\": []\n");
        } else {
            let items: Vec<String> = c
                .samples
                .iter()
                .map(|v| format!("        {}", sample_json(v)))
                .collect();
            b.push_str("      \"samples\": [\n");
            b.push_str(&items.join(",\n"));
            b.push_str("\n      ]\n");
        }
        b.push_str("    }");
        blocks.push(b);
    }
    s.push_str(&blocks.join(",\n"));
    s.push_str("\n  ]\n}");
    s
}
