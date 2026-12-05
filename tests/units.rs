//! Unit tests: scoring, rounding, grades, JSON text, and Python-compatible value text.

use dq_scorecard::engine::Check;
use dq_scorecard::json::{parse, write_str, Json};
use dq_scorecard::score::{build, check_tenths, fmt_tenths, grade, parse_fraction, round1, tenths_below, to_json};
use dq_scorecard::value::{leading_date, parse_date, py_float, text_to_number, Date};

fn chk(key: &str, rule: &str, table: &str, w: i64, n: i64, f: i64) -> Check {
    Check {
        key: key.to_string(),
        rule: rule.to_string(),
        table: table.to_string(),
        weight: w,
        rows: n,
        failing: f,
        samples: Vec::new(),
    }
}

/// Three checks: (weight, rows, failing) = (3, 10, 1), (1, 4, 2), (2, 5, 0).
fn fixture() -> Vec<Check> {
    vec![
        chk("a", "DQ001", "t1", 3, 10, 1),
        chk("b", "DQ002", "t1", 1, 4, 2),
        chk("c", "DQ003", "t2", 2, 5, 0),
    ]
}

fn day() -> Date {
    Date { y: 2026, m: 6, d: 30 }
}

#[test]
fn check_score() {
    assert_eq!(check_tenths(&fixture()[0]), 900);
}

#[test]
fn table_dimension_overall_by_hand() {
    let card = build(&fixture(), day()).unwrap();
    // t1: (3*90 + 1*50) / 4 = 80; t2: 100; overall: (270 + 50 + 200) / 6 = 86.666... -> 86.7
    assert_eq!(card.tables, vec![("t1".to_string(), 800), ("t2".to_string(), 1000)]);
    assert_eq!(card.dimensions, vec![("Completeness".to_string(), 800), ("Uniqueness".to_string(), 1000)]);
    assert_eq!(fmt_tenths(card.overall), "86.7");
    assert_eq!(card.grade, "B");
}

#[test]
fn checks_sorted_worst_first_then_by_key() {
    let card = build(&fixture(), day()).unwrap();
    let keys: Vec<&str> = card.checks.iter().map(|c| c.key.as_str()).collect();
    // impact: a = 3 * 10 = 30, b = 1 * 50 = 50, c = 0
    assert_eq!(keys, vec!["b", "a", "c"]);
}

#[test]
fn round_half_up() {
    assert_eq!(fmt_tenths(round1(1005, 100)), "10.1");
    assert_eq!(fmt_tenths(round1(1004, 100)), "10.0");
    assert_eq!(fmt_tenths(round1(8995, 100)), "90.0");
}

#[test]
fn grade_boundaries() {
    let got: Vec<String> = [950, 949, 850, 849, 700, 699, 500, 499].iter().map(|t| grade(*t)).collect();
    assert_eq!(got, vec!["A", "B", "B", "C", "C", "D", "D", "F"]);
}

#[test]
fn no_checks_is_error() {
    assert!(build(&[], day()).is_err());
}

#[test]
fn many_checks_average_stays_exact() {
    // 40 checks with different row counts: the exact average of 100 * (n - 1) / n.
    // Expected value from Python fractions: 97.838... -> 97.8.
    let checks: Vec<Check> = (0..40).map(|i| chk(&format!("k{}", i), "DQ001", "t", 1, 3 + i * 7, 1)).collect();
    let card = build(&checks, day()).unwrap();
    assert_eq!(fmt_tenths(card.overall), "97.8");
}

#[test]
fn fraction_parsing_like_python() {
    let r = parse_fraction("0.20").unwrap();
    assert_eq!(r.num * 5, r.den);
    assert!(parse_fraction(" 3/4 ").is_some());
    assert!(parse_fraction("1e2").is_some());
    assert!(parse_fraction("1_000").is_some());
    assert!(parse_fraction("abc").is_none());
    assert!(parse_fraction("1/0").is_none());
    assert!(tenths_below(963, parse_fraction("99").unwrap()));
    assert!(!tenths_below(990, parse_fraction("99").unwrap()));
}

#[test]
fn json_parse_keeps_order_and_last_duplicate() {
    let j = parse(r#"{"b": 1, "a": [true, null, 2.5, "xé"], "b": 3}"#).unwrap();
    match &j {
        Json::Obj(items) => {
            assert_eq!(items[0], ("b".to_string(), Json::Int(3)));
            assert_eq!(items[1].0, "a");
        }
        _ => panic!("not an object"),
    }
    assert!(parse("{\"a\": 1,}").is_err());
    assert!(parse("").is_err());
}

#[test]
fn json_strings_are_ascii_like_python() {
    assert_eq!(write_str("V\u{e9}-08"), "\"V\\u00e9-08\"");
    assert_eq!(write_str("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    assert_eq!(write_str("\u{1F600}"), "\"\\ud83d\\ude00\"");
}

#[test]
fn json_report_layout() {
    let card = build(&fixture(), day()).unwrap();
    let text = to_json(&card);
    assert!(text.starts_with("{\n  \"as_of\": \"2026-06-30\",\n  \"overall\": 86.7,\n  \"grade\": \"B\",\n"));
    assert!(text.contains("      \"samples\": []\n"));
    assert!(text.ends_with("\n  ]\n}"));
}

#[test]
fn python_float_text() {
    assert_eq!(py_float(2.0), "2.0");
    assert_eq!(py_float(3.25), "3.25");
    assert_eq!(py_float(1e16), "1e+16");
    assert_eq!(py_float(0.00001), "1e-05");
}

#[test]
fn number_text_like_python_float() {
    assert_eq!(text_to_number(" 7 "), Some(7.0));
    assert_eq!(text_to_number("1_000"), Some(1000.0));
    assert_eq!(text_to_number("inf"), None);
    assert_eq!(text_to_number("abc"), None);
    assert_eq!(text_to_number("1__0"), None);
}

#[test]
fn dates_are_strict() {
    assert!(parse_date("2026-02-28").is_some());
    assert!(parse_date("2026-02-29").is_none());
    assert!(parse_date("2024-02-29").is_some());
    assert!(parse_date("2026-1-1").is_none());
    assert!(leading_date("2026-04-01 08:00").is_some());
    assert!(leading_date("2026-04-01x").is_none());
    let d = parse_date("2026-06-30").unwrap();
    assert_eq!(d.to_days() - parse_date("2026-06-01").unwrap().to_days(), 29);
    assert_eq!(Date::from_days(d.to_days()), d);
}
