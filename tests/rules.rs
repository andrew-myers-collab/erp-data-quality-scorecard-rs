//! Rule tests: each rule ID fires and does not fire on tiny in-memory databases.

use dq_scorecard::engine::{run_checks, Check};
use dq_scorecard::json::parse;
use dq_scorecard::score::parse_fraction;
use dq_scorecard::value::{normalize, Date, Value};
use rusqlite::Connection;

fn as_of() -> Date {
    Date { y: 2026, m: 6, d: 30 }
}

/// Profile an in-memory database. Return the checks or the error text.
fn run_rate(sql: &str, rules: &str, rate: &str) -> Result<Vec<Check>, String> {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(sql).unwrap();
    let rules = parse(rules).unwrap();
    run_checks(&conn, &rules, as_of(), parse_fraction(rate).unwrap()).map_err(|e| e.0)
}

fn run(sql: &str, rules: &str) -> Vec<Check> {
    run_rate(sql, rules, "0.20").unwrap()
}

fn find(checks: &[Check], key: &str) -> Option<Check> {
    checks.iter().find(|c| c.key == key).cloned()
}

fn one(sql: &str, rules: &str, key: &str) -> Check {
    find(&run(sql, rules), key).expect(key)
}

/// Rules for table t with primary key id and the given extra config.
fn tables(cfg: &str) -> String {
    String::from("{\"tables\": {\"t\": {\"pk\": \"id\", ") + cfg + "}}}"
}

/// Create table t(id, v) with the given SQL values.
fn make(values: &[&str]) -> String {
    let mut sql = String::from("CREATE TABLE t(id INTEGER PRIMARY KEY, v);");
    for (i, v) in values.iter().enumerate() {
        sql.push_str(&format!("INSERT INTO t VALUES({}, {});", i + 1, v));
    }
    sql
}

fn ints(v: &[i64]) -> Vec<Value> {
    v.iter().map(|i| Value::Int(*i)).collect()
}

#[test]
fn dq001_null_vs_empty() {
    let c = one(&make(&["NULL", "''", "'  '", "'x'"]), &tables("\"required\": [\"v\"]"), "DQ001:t.v");
    assert_eq!((c.rows, c.failing, c.samples), (4, 3, ints(&[1, 2, 3])));
}

#[test]
fn dq001_zero_is_not_empty() {
    let c = one(&make(&["0", "'x'"]), &tables("\"required\": [\"v\"]"), "DQ001:t.v");
    assert_eq!(c.failing, 0);
}

#[test]
fn dq002_placeholder() {
    let sql = make(&["'n/a'", "' tbd '", "'-'", "'?'", "'Austin'", "NULL"]);
    let c = one(&sql, &tables("\"text_columns\": [\"v\"]"), "DQ002:t.v");
    assert_eq!((c.rows, c.failing), (5, 4));
}

#[test]
fn dq003_null_key_skipped() {
    let sql = make(&["'a'", "'a'", "'a'", "NULL", "NULL", "'b'"]);
    let c = one(&sql, &tables("\"duplicate_key\": [\"v\"]"), "DQ003:t.v");
    assert_eq!((c.rows, c.failing, c.samples), (6, 2, ints(&[2, 3])));
}

#[test]
fn dq003_case_is_raw() {
    let c = one(&make(&["'A'", "'a'"]), &tables("\"duplicate_key\": [\"v\"]"), "DQ003:t.v");
    assert_eq!(c.failing, 0);
}

#[test]
fn dq004_needs_two_raw_keys() {
    let sql = make(&["'Acme Inc.'", "'Acme Inc.'", "'ACME, INC'", "'Zed LLC'", "'Zed LLC'"]);
    let r = run(&sql, &tables("\"duplicate_key\": [\"v\"]"));
    assert_eq!(find(&r, "DQ003:t.v").unwrap().failing, 2);
    // 3 rows with 2 distinct raw keys; the exact Zed pair is excluded.
    assert_eq!(find(&r, "DQ004:t.v").unwrap().failing, 2);
}

#[test]
fn dq004_exact_pair_alone_does_not_fire() {
    let r = run(&make(&["'Zed LLC'", "'Zed LLC'"]), &tables("\"duplicate_key\": [\"v\"]"));
    assert_eq!(find(&r, "DQ004:t.v").unwrap().failing, 0);
}

#[test]
fn dq005_null_child_not_orphan() {
    let sql = "CREATE TABLE p(id INTEGER PRIMARY KEY); INSERT INTO p VALUES(1),(2);\
               CREATE TABLE c(id INTEGER PRIMARY KEY, pid); \
               INSERT INTO c VALUES(1,1),(2,NULL),(3,9),(4,2);";
    let rules = r#"{"tables": {}, "relations": [{"child": "c.pid", "parent": "p.id"}]}"#;
    let c = one(sql, rules, "DQ005:c.pid");
    assert_eq!((c.rows, c.failing, c.samples), (3, 1, ints(&[3])));
}

#[test]
fn dq006_parent_without_children() {
    let sql = "CREATE TABLE p(id INTEGER PRIMARY KEY); INSERT INTO p VALUES(1),(2),(3);\
               CREATE TABLE c(id INTEGER PRIMARY KEY, pid); INSERT INTO c VALUES(1,1);";
    let yes = r#"{"tables": {}, "relations": [{"child": "c.pid", "parent": "p.id", "expect_children": true}]}"#;
    let c = one(sql, yes, "DQ006:p.id");
    assert_eq!((c.rows, c.failing), (3, 2));
    let no = r#"{"tables": {}, "relations": [{"child": "c.pid", "parent": "p.id", "expect_children": false}]}"#;
    assert!(find(&run(sql, no), "DQ006:p.id").is_none());
}

#[test]
fn dq007_codes_list_and_table() {
    let sql = make(&["'EA'", "'ea'", "'XX'", "''", "NULL"])
        + "CREATE TABLE u(code); INSERT INTO u VALUES('EA'),('CS');";
    let c = one(&sql, &tables("\"codes\": {\"v\": [\"EA\", \"CS\"]}"), "DQ007:t.v");
    assert_eq!((c.rows, c.failing), (4, 2)); // 'ea' and 'XX'
    let c = one(&sql, &tables("\"codes\": {\"v\": {\"table\": \"u\", \"column\": \"code\"}}"), "DQ007:t.v");
    assert_eq!(c.failing, 2);
}

#[test]
fn dq007_integer_code_matches_real_value() {
    let c = one(&make(&["1", "1.0", "'1'", "2"]), &tables("\"codes\": {\"v\": [1]}"), "DQ007:t.v");
    assert_eq!((c.failing, c.samples), (2, ints(&[3, 4])));
}

#[test]
fn dq008_regex_and_date() {
    let sql = make(&["'12345'", "'1234'", "'12345-6789'", "'123456'"]);
    let c = one(&sql, &tables(r#""formats": {"v": "^\\d{5}(-\\d{4})?$"}"#), "DQ008:t.v");
    assert_eq!(c.failing, 2);
    let sql = make(&["'2026-02-28'", "'2026-02-30'", "'03/04/2026'", "'2026-1-1'"]);
    let c = one(&sql, &tables("\"formats\": {\"v\": \"@date\"}"), "DQ008:t.v");
    assert_eq!(c.failing, 3);
}

#[test]
fn dq008_pattern_must_match_in_full() {
    let c = one(&make(&["'ab'", "'abc'", "'xab'"]), &tables("\"formats\": {\"v\": \"ab\"}"), "DQ008:t.v");
    assert_eq!((c.failing, c.samples), (2, ints(&[2, 3])));
}

#[test]
fn dq009_range_skips_text() {
    let sql = make(&["-1", "0", "5", "11", "'abc'", "'7'", "NULL"]);
    let c = one(&sql, &tables("\"ranges\": {\"v\": {\"min\": 0, \"max\": 10}}"), "DQ009:t.v");
    assert_eq!((c.rows, c.failing, c.samples), (5, 2, ints(&[1, 4])));
}

#[test]
fn dq010_date_order() {
    let sql = "CREATE TABLE t(id INTEGER PRIMARY KEY, a, b); INSERT INTO t VALUES\
               (1,'2026-01-02','2026-01-01'),(2,'2026-01-01','2026-01-01'),\
               (3,'bad','2026-01-01'),(4,'2026-01-01',NULL);";
    let rules = r#"{"tables": {}, "date_order": [{"table": "t", "first": "a", "second": "b"}]}"#;
    let c = one(sql, rules, "DQ010:t.a<=b");
    assert_eq!((c.rows, c.failing, c.samples), (2, 1, ints(&[1])));
}

#[test]
fn dq011_integer_and_real_one_class() {
    let c = one(&make(&["1", "2.5", "3", "'x'", "NULL"]), &tables("\"mixed_types\": [\"v\"]"), "DQ011:t.v");
    assert_eq!((c.rows, c.failing, c.samples), (4, 1, ints(&[4])));
}

#[test]
fn dq011_tie_goes_alphabetical() {
    let c = one(&make(&["1", "'x'"]), &tables("\"mixed_types\": [\"v\"]"), "DQ011:t.v");
    assert_eq!(c.samples, ints(&[2])); // numeric sorts before text, so text fails
}

#[test]
fn dq012_stale() {
    let fresh = "\"freshness\": {\"column\": \"v\", \"max_age_days\": 30}";
    let c = one(&make(&["'2026-06-01'", "'garbage'"]), &tables(fresh), "DQ012:t.v");
    assert_eq!(c.failing, 0);
    let c = one(&make(&["'2026-05-30'"]), &tables(fresh), "DQ012:t.v");
    assert_eq!((c.rows, c.failing, c.samples.len()), (1, 1, 0));
}

#[test]
fn dq012_timestamp_counts_as_date() {
    let fresh = "\"freshness\": {\"column\": \"v\", \"max_age_days\": 30}";
    let c = one(&make(&["'2026-06-01T08:00:00'"]), &tables(fresh), "DQ012:t.v");
    assert_eq!(c.failing, 0);
}

#[test]
fn normalize_removes_suffixes() {
    assert_eq!(normalize("Acme Supply Inc."), "acme supply");
    assert_eq!(normalize("Acme Corporation Ltd"), "acme");
}

#[test]
fn normalize_punctuation() {
    assert_eq!(normalize("A.B.-C,  D"), "a b c d");
}

#[test]
fn normalize_case() {
    assert_eq!(normalize("ACME"), normalize("acme"));
}

#[test]
fn optional_rate_boundary() {
    let check = |nulls: usize| -> Check {
        let mut vals: Vec<&str> = vec!["NULL"; nulls];
        vals.extend(vec!["'x'"; 1000 - nulls]);
        one(&make(&vals), &tables("\"optional\": [\"v\"]"), "DQ001:t.v")
    };
    assert_eq!(check(200).failing, 0); // 20.0 percent
    assert_eq!(check(201).failing, 201); // 20.1 percent
}

#[test]
fn optional_weight_is_one() {
    assert_eq!(one(&make(&["NULL"]), &tables("\"optional\": [\"v\"]"), "DQ001:t.v").weight, 1);
}

#[test]
fn max_null_rate_option_raises_the_limit() {
    let sql = make(&["NULL", "NULL", "'x'", "'y'"]);
    let checks = run_rate(&sql, &tables("\"optional\": [\"v\"]"), "0.5").unwrap();
    assert_eq!(find(&checks, "DQ001:t.v").unwrap().failing, 0);
}

#[test]
fn zero_rows_not_counted() {
    let r = run("CREATE TABLE t(id INTEGER PRIMARY KEY, v);", &tables("\"required\": [\"v\"]"));
    assert!(r.is_empty());
}

#[test]
fn weight_override() {
    let rules = r#"{"tables": {"t": {"pk": "id", "required": ["v"]}}, "weights": {"DQ001": 7}}"#;
    assert_eq!(one(&make(&["NULL"]), rules, "DQ001:t.v").weight, 7);
}

#[test]
fn bad_weight_is_error() {
    let rules = r#"{"tables": {"t": {"required": ["v"]}}, "weights": {"DQ001": 0}}"#;
    assert!(run_rate(&make(&["NULL"]), rules, "0.20").is_err());
}

#[test]
fn no_pk_uses_rowid() {
    let rules = r#"{"tables": {"t": {"required": ["v"]}}}"#;
    let c = one("CREATE TABLE t(v); INSERT INTO t VALUES('a'),(NULL);", rules, "DQ001:t.v");
    assert_eq!(c.samples, ints(&[2]));
}

#[test]
fn unknown_and_quoted_names_are_errors() {
    let sql = make(&["'a'"]);
    let err = run_rate(&sql, r#"{"tables": {"nope": {}}}"#, "0.20").unwrap_err();
    assert!(err.contains("unknown table"), "{}", err);
    let err = run_rate(&sql, &tables("\"required\": [\"nope\"]"), "0.20").unwrap_err();
    assert!(err.contains("unknown column"), "{}", err);
    let err = run_rate(&sql, &tables("\"required\": [\"v\\\" FROM t; --\"]"), "0.20").unwrap_err();
    assert!(err.contains("invalid column name"), "{}", err);
}

#[test]
fn check_order_follows_rule_file() {
    let rules = tables("\"required\": [\"v\"], \"text_columns\": [\"v\"], \"mixed_types\": [\"v\"]");
    let keys: Vec<String> = run(&make(&["'x'"]), &rules).into_iter().map(|c| c.key).collect();
    assert_eq!(keys, vec!["DQ001:t.v", "DQ002:t.v", "DQ011:t.v"]);
}
