//! Command line tests: exit codes for good input, bad input, and the demo.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use dq_scorecard::connect_ro;
use rusqlite::Connection;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dqrs-cli-{}-{}", name, std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

fn p(path: &PathBuf) -> String {
    path.to_string_lossy().to_string()
}

/// Run the binary in a folder. Return (exit code, stdout, stderr).
fn run_in(dir: &PathBuf, args: &[String]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dq-scorecard"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
        String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n"),
    )
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// A folder with a tiny database t(id, v) = (1, 'a'), (2, NULL).
fn small_db(name: &str) -> PathBuf {
    let d = tmp(name);
    let db = d.join("t.db");
    let _ = fs::remove_file(&db);
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch("CREATE TABLE t(id INTEGER PRIMARY KEY, v); INSERT INTO t VALUES(1, 'a'), (2, NULL);")
        .unwrap();
    drop(conn);
    d
}

/// Profile the small database with the given rule text and extra options.
fn profile_small(name: &str, rules: &str, extra: &[&str]) -> (i32, String, String) {
    let d = small_db(name);
    let rules_path = d.join("r.json");
    fs::write(&rules_path, rules).unwrap();
    let mut args = strings(&["profile", "--db"]);
    args.push(p(&d.join("t.db")));
    args.push("--rules".to_string());
    args.push(p(&rules_path));
    args.push("--json".to_string());
    args.push(p(&d.join("o.json")));
    args.extend(strings(extra));
    let r = run_in(&d, &args);
    let _ = fs::remove_dir_all(&d);
    r
}

const OK_RULES: &str = r#"{"as_of": "2026-06-30", "tables": {"t": {"pk": "id", "required": ["v"]}}}"#;

/// Profile the planted sample with extra options.
fn profile_sample(name: &str, extra: &[&str]) -> (i32, String, String) {
    let d = tmp(name);
    let mut args = strings(&["profile", "--db"]);
    args.push(p(&root().join("samples").join("sample.db")));
    args.push("--rules".to_string());
    args.push(p(&root().join("samples").join("rules.json")));
    args.push("--json".to_string());
    args.push(p(&d.join("s.json")));
    args.extend(strings(extra));
    let r = run_in(&d, &args);
    let _ = fs::remove_dir_all(&d);
    r
}

#[test]
fn ok_baseline_exits_0() {
    let (code, out, _) = profile_small("ok", OK_RULES, &[]);
    assert_eq!(code, 0);
    assert!(out.contains("Overall score: 50.0  Grade: D"), "{}", out);
}

#[test]
fn fail_under_exits_1_and_passes_below_score() {
    assert_eq!(profile_sample("fu99", &["--fail-under", "99"]).0, 1);
    assert_eq!(profile_sample("fu50", &["--fail-under", "50"]).0, 0);
}

#[test]
fn fail_under_bad_value_exits_2() {
    assert_eq!(profile_sample("fubad", &["--fail-under", "ninety"]).0, 2);
}

#[test]
fn as_of_override_changes_timeliness() {
    let a = profile_sample("asof1", &["--as-of", "2026-06-30"]).1;
    let b = profile_sample("asof2", &["--as-of", "2026-01-01"]).1;
    assert_ne!(a, b);
}

#[test]
fn bad_as_of_exits_2() {
    assert_eq!(profile_sample("asofbad", &["--as-of", "30/06/2026"]).0, 2);
}

#[test]
fn bad_max_null_rate_exits_2() {
    assert_eq!(profile_sample("mnr1", &["--max-null-rate", "abc"]).0, 2);
    assert_eq!(profile_sample("mnr2", &["--max-null-rate", "1.5"]).0, 2);
}

#[test]
fn unknown_table_exits_2() {
    let (code, _, err) = profile_small("ut", r#"{"tables": {"nope": {"required": ["v"]}}}"#, &[]);
    assert_eq!(code, 2);
    assert!(err.contains("error: unknown table: nope"), "{}", err);
}

#[test]
fn unknown_column_exits_2() {
    assert_eq!(profile_small("uc", r#"{"tables": {"t": {"required": ["nope"]}}}"#, &[]).0, 2);
}

#[test]
fn quote_in_name_rejected() {
    assert_eq!(profile_small("q1", r#"{"tables": {"t": {"required": ["v\" FROM t; --"]}}}"#, &[]).0, 2);
    assert_eq!(profile_small("q2", r#"{"tables": {"t\"": {}}}"#, &[]).0, 2);
}

#[test]
fn bad_regex_exits_2() {
    let rules = r#"{"tables": {"t": {"formats": {"v": "(["}}}}"#;
    assert_eq!(profile_small("rx", rules, &[]).0, 2);
}

#[test]
fn empty_rules_file_exits_2() {
    assert_eq!(profile_small("empty", "", &[]).0, 2);
}

#[test]
fn rules_not_an_object_exits_2() {
    assert_eq!(profile_small("arr", "[1, 2]", &[]).0, 2);
}

#[test]
fn no_countable_checks_exits_2() {
    assert_eq!(profile_small("none", r#"{"tables": {}}"#, &[]).0, 2);
}

#[test]
fn missing_database_exits_2() {
    let d = tmp("nodb");
    let rules = d.join("r.json");
    fs::write(&rules, OK_RULES).unwrap();
    let mut args = strings(&["profile", "--db"]);
    args.push(p(&d.join("none.db")));
    args.push("--rules".to_string());
    args.push(p(&rules));
    let (code, _, err) = run_in(&d, &args);
    let _ = fs::remove_dir_all(&d);
    assert_eq!(code, 2);
    assert!(err.contains("database not found"), "{}", err);
}

#[test]
fn missing_rules_file_exits_2() {
    let d = small_db("norules");
    let mut args = strings(&["profile", "--db"]);
    args.push(p(&d.join("t.db")));
    args.push("--rules".to_string());
    args.push(p(&d.join("none.json")));
    let (code, _, _) = run_in(&d, &args);
    let _ = fs::remove_dir_all(&d);
    assert_eq!(code, 2);
}

#[test]
fn wrong_option_exits_2() {
    assert_eq!(profile_small("wrong", OK_RULES, &["--colour", "red"]).0, 2);
}

#[test]
fn missing_required_option_exits_2() {
    let d = tmp("req");
    let (code, _, err) = run_in(&d, &strings(&["profile", "--db", "x.db"]));
    assert_eq!(code, 2);
    assert!(err.contains("required: --rules"), "{}", err);
}

#[test]
fn unknown_command_exits_2() {
    let d = tmp("cmd");
    assert_eq!(run_in(&d, &strings(&["generate"])).0, 2);
    assert_eq!(run_in(&d, &strings(&[])).0, 2);
}

#[test]
fn option_prefix_and_equals_form_work() {
    let (code, out, _) = profile_small("prefix", OK_RULES, &["--fail=40", "--max-null", "0.5"]);
    assert_eq!(code, 0);
    assert!(out.contains("Overall score: 50.0"), "{}", out);
}

#[test]
fn list_rules_shows_12() {
    let d = tmp("list");
    let (code, out, _) = run_in(&d, &strings(&["list-rules"]));
    let ids: Vec<&str> = out.lines().filter(|l| l.starts_with("DQ")).collect();
    assert_eq!((code, ids.len()), (0, 12));
}

#[test]
fn database_is_read_only() {
    let d = small_db("ro");
    let conn = connect_ro(&p(&d.join("t.db"))).unwrap();
    assert!(conn.execute("INSERT INTO t VALUES(99, 'x')", rusqlite::params![]).is_err());
    drop(conn);
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn json_report_matches_summary() {
    let d = tmp("match");
    let json_path = d.join("s.json");
    let mut args = strings(&["profile", "--db"]);
    args.push(p(&root().join("samples").join("sample.db")));
    args.push("--rules".to_string());
    args.push(p(&root().join("samples").join("rules.json")));
    args.push("--json".to_string());
    args.push(p(&json_path));
    let (code, out, _) = run_in(&d, &args);
    let json = fs::read_to_string(&json_path).unwrap();
    let _ = fs::remove_dir_all(&d);
    assert_eq!(code, 0);
    assert!(out.contains("Overall score: 94.0  Grade: B"), "{}", out);
    assert!(json.contains("\"overall\": 94.0,"));
}

#[test]
fn demo_exits_0_and_prints_the_summary() {
    let d = tmp("demo");
    let (code, out, err) = run_in(&d, &strings(&["demo"]));
    let wrote = d.join("demo_out").join("scorecard.json").is_file();
    let _ = fs::remove_dir_all(&d);
    assert_eq!(code, 0, "{}", err);
    assert!(wrote);
    assert!(out.contains("  customers: 500 rows"), "{}", out);
    let want = fs::read_to_string(root().join("golden").join("planted").join("expected_stdout.txt"))
        .unwrap()
        .replace("\r\n", "\n");
    assert!(out.contains(want.trim_end()), "{}", out);
}
