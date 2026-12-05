//! Golden tests: the port output must equal the output of the original tool.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("dqrs-golden-{}-{}", name, std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

/// Read text and turn CRLF into LF, so the test works after a Windows checkout.
fn read_text(p: &PathBuf) -> String {
    fs::read_to_string(p).unwrap().replace("\r\n", "\n")
}

fn path_text(p: &PathBuf) -> String {
    p.to_string_lossy().to_string()
}

fn golden_case(case: &str) {
    let dir = root().join("golden").join(case);
    let t = tmp(case);
    let json_out = t.join("s.json");
    let mut args: Vec<String> = vec![
        "profile".to_string(),
        "--db".to_string(),
        path_text(&dir.join("input.db")),
        "--rules".to_string(),
        path_text(&dir.join("rules.json")),
        "--out".to_string(),
        path_text(&t.join("r.html")),
        "--json".to_string(),
        path_text(&json_out),
    ];
    let extra = dir.join("args.txt");
    if extra.is_file() {
        for line in read_text(&extra).lines() {
            let l = line.trim();
            if !l.is_empty() {
                args.push(l.to_string());
            }
        }
    }
    let out = Command::new(env!("CARGO_BIN_EXE_dq-scorecard"))
        .args(&args)
        .output()
        .unwrap();
    let want_code: i32 = read_text(&dir.join("expected_exit.txt")).trim().parse().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert_eq!(out.status.code(), Some(want_code), "exit code of {}; stderr: {}", case, stderr);

    let got = read_text(&json_out);
    let want = read_text(&dir.join("expected.json"));
    assert_eq!(got.trim_end(), want.trim_end(), "JSON report of {}", case);

    let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    let got_lines: Vec<&str> = stdout
        .lines()
        .filter(|l| !l.starts_with("JSON file:") && !l.starts_with("HTML report:"))
        .collect();
    let want_text = read_text(&dir.join("expected_stdout.txt"));
    let want_lines: Vec<&str> = want_text.lines().collect();
    assert_eq!(got_lines, want_lines, "summary of {}", case);
    let _ = fs::remove_dir_all(&t);
}

#[test]
fn golden_clean_database() {
    golden_case("clean");
}

#[test]
fn golden_planted_defects() {
    golden_case("planted");
}

#[test]
fn golden_edge_cases() {
    golden_case("edge");
}

#[test]
fn golden_options_as_of_null_rate_fail_under() {
    golden_case("options");
}

#[test]
fn golden_list_rules() {
    let out = Command::new(env!("CARGO_BIN_EXE_dq-scorecard"))
        .arg("list-rules")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let got = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    let want = read_text(&root().join("golden").join("list_rules.txt"));
    assert_eq!(got.trim_end(), want.trim_end());
}
