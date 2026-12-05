//! Command line. Exit codes: 0 ok, 1 overall score below --fail-under, 2 error.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::engine::{select_rows, RULES};
use crate::score::{fmt_tenths, parse_fraction, tenths_below, to_json, Card};
use crate::value::Value;
use crate::{connect_ro, profile, summary, DqError};

const PROG: &str = "dq-scorecard";
const PROFILE_OPTS: [&str; 7] = [
    "--db",
    "--rules",
    "--as-of",
    "--max-null-rate",
    "--fail-under",
    "--out",
    "--json",
];

fn usage() -> String {
    format!("usage: {} [-h] {{list-rules,profile,demo}} ...", PROG)
}

fn help() -> String {
    format!(
        "{}\n\nERP data quality scorecard\n\ncommands:\n  list-rules  print the rule catalog\n  profile     score a database\n              --db FILE --rules FILE [--as-of YYYY-MM-DD] [--max-null-rate R]\n              [--fail-under N] [--json FILE] [--out FILE (accepted, no HTML is written)]\n  demo        profile the sample database",
        usage()
    )
}

/// Print a usage error to stderr and return exit code 2.
fn usage_error(msg: &str) -> i32 {
    eprintln!("{}\n{}: error: {}", usage(), PROG, msg);
    2
}

/// True when an argument is a negative number, which is a value and not an option.
fn is_negative_number(s: &str) -> bool {
    let body = match s.strip_prefix('-') {
        Some(b) => b,
        None => return false,
    };
    if body.is_empty() {
        return false;
    }
    let parts: Vec<&str> = body.splitn(2, '.').collect();
    let all_digits = |t: &str| t.chars().all(|c| c.is_ascii_digit());
    if parts.len() == 1 {
        all_digits(parts[0])
    } else {
        all_digits(parts[0]) && !parts[1].is_empty() && all_digits(parts[1])
    }
}

fn looks_like_option(s: &str) -> bool {
    s.starts_with('-') && s != "-" && !is_negative_number(s)
}

/// Find the full option name. A unique prefix is accepted, as argparse does.
fn resolve(flag: &str, names: &[&str]) -> Result<String, String> {
    if names.contains(&flag) {
        return Ok(flag.to_string());
    }
    let mut hits: Vec<String> = Vec::new();
    for n in names {
        if flag.len() > 2 && n.starts_with(flag) {
            hits.push(n.to_string());
        }
    }
    match hits.len() {
        1 => Ok(hits[0].clone()),
        0 => Err(format!("unrecognized arguments: {}", flag)),
        _ => Err(format!(
            "ambiguous option: {} could match {}",
            flag,
            hits.join(", ")
        )),
    }
}

/// Parse `--name value` and `--name=value` pairs. The last value of a repeated option wins.
fn parse_opts(args: &[String], names: &[&str]) -> Result<HashMap<String, String>, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if !a.starts_with("--") {
            return Err(format!("unrecognized arguments: {}", a));
        }
        let (flag, inline) = match a.find('=') {
            Some(p) => (a[..p].to_string(), Some(a[p + 1..].to_string())),
            None => (a.clone(), None),
        };
        let full = resolve(&flag, names)?;
        let value = match inline {
            Some(v) => v,
            None => {
                i += 1;
                match args.get(i) {
                    Some(v) if !looks_like_option(v) => v.clone(),
                    _ => return Err(format!("argument {}: expected one argument", full)),
                }
            }
        };
        out.insert(full, value);
        i += 1;
    }
    Ok(out)
}

/// Run the command line. Return the exit code.
pub fn run(args: &[String]) -> i32 {
    if args.is_empty() {
        return usage_error("the following arguments are required: command");
    }
    let rest = &args[1..];
    if args[0] == "-h" || args[0] == "--help" || rest.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", help());
        return 0;
    }
    let result = match args[0].as_str() {
        "list-rules" => {
            if !rest.is_empty() {
                return usage_error(&format!("unrecognized arguments: {}", rest.join(" ")));
            }
            Ok(cmd_list())
        }
        "demo" => {
            if !rest.is_empty() {
                return usage_error(&format!("unrecognized arguments: {}", rest.join(" ")));
            }
            cmd_demo()
        }
        "profile" => {
            let opts = match parse_opts(rest, &PROFILE_OPTS) {
                Ok(o) => o,
                Err(msg) => return usage_error(&msg),
            };
            let mut missing: Vec<&str> = Vec::new();
            for name in ["--db", "--rules"] {
                if !opts.contains_key(name) {
                    missing.push(name);
                }
            }
            if !missing.is_empty() {
                return usage_error(&format!(
                    "the following arguments are required: {}",
                    missing.join(", ")
                ));
            }
            cmd_profile(&opts)
        }
        other => {
            return usage_error(&format!(
                "argument command: invalid choice: '{}' (choose from 'list-rules', 'profile', 'demo')",
                other
            ));
        }
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {}", e);
            2
        }
    }
}

fn write_json(card: &Card, path: &str) -> Result<(), DqError> {
    std::fs::write(path, to_json(card) + "\n").map_err(|e| DqError(format!("{}: {}", e, path)))
}

fn cmd_profile(opts: &HashMap<String, String>) -> Result<i32, DqError> {
    let db = opts.get("--db").cloned().unwrap_or_default();
    let rules = opts.get("--rules").cloned().unwrap_or_default();
    let as_of = opts.get("--as-of").map(|s| s.as_str());
    let max_null = match opts.get("--max-null-rate") {
        Some(s) => s.clone(),
        None => "0.20".to_string(),
    };
    let json_path = match opts.get("--json") {
        Some(s) => s.clone(),
        None => "scorecard.json".to_string(),
    };
    let card = profile(&db, &rules, as_of, &max_null)?;
    write_json(&card, &json_path)?;
    println!("{}", summary(&card));
    println!("JSON file: {}", json_path);
    if let Some(limit_text) = opts.get("--fail-under") {
        let limit = match parse_fraction(limit_text) {
            Some(r) => r,
            None => return Err(DqError(format!("bad --fail-under: {}", limit_text))),
        };
        if tenths_below(card.overall, limit) {
            println!("FAIL: overall {} is below {}", fmt_tenths(card.overall), limit_text);
            return Ok(1);
        }
    }
    Ok(0)
}

fn cmd_list() -> i32 {
    println!("{:<7}{:<32}{:<14}Weight", "ID", "Name", "Dimension");
    for r in RULES.iter() {
        println!("{:<7}{:<32}{:<14}{}", r.id, r.name, r.dimension, r.weight);
    }
    println!("Note: DQ001 optional columns use weight 1.");
    0
}

/// The folder with the sample database: `./samples`, else the one next to Cargo.toml.
fn sample_dir() -> PathBuf {
    let local = Path::new("samples");
    if local.join("sample.db").is_file() {
        local.to_path_buf()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples")
    }
}

fn absolute(p: &Path) -> String {
    if p.is_absolute() {
        return p.display().to_string();
    }
    match std::env::current_dir() {
        Ok(cwd) => cwd.join(p).display().to_string(),
        Err(_) => p.display().to_string(),
    }
}

fn cmd_demo() -> Result<i32, DqError> {
    let dir = sample_dir();
    let db = dir.join("sample.db");
    let rules = dir.join("rules.json");
    let db_text = db.to_string_lossy().to_string();
    let rules_text = rules.to_string_lossy().to_string();
    let conn = connect_ro(&db_text)?;
    println!("Database: {}", absolute(&db));
    let names = select_rows(&conn, "SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
    for row in names {
        if let Some(Value::Text(name)) = row.first() {
            let sql = format!("SELECT COUNT(*) FROM \"{}\"", name.replace('"', "\"\""));
            let count = match select_rows(&conn, &sql)?.first().and_then(|r| r.first()) {
                Some(Value::Int(n)) => *n,
                _ => 0,
            };
            println!("  {}: {} rows", name, count);
        }
    }
    drop(conn);
    let card = profile(&db_text, &rules_text, None, "0.20")?;
    let out = Path::new("demo_out");
    std::fs::create_dir_all(out).map_err(|e| DqError(format!("{}: demo_out", e)))?;
    let json_path = out.join("scorecard.json");
    write_json(&card, &json_path.to_string_lossy())?;
    println!("{}", summary(&card));
    println!("JSON file: {}", absolute(&json_path));
    Ok(0)
}
