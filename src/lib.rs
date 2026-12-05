//! ERP data quality scorecard: profile a SQLite database against a JSON rule file.

pub mod cli;
pub mod engine;
pub mod json;
pub mod score;
pub mod value;

use std::fmt;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};

use crate::json::{py_repr, Json};
use crate::score::{fmt_tenths, parse_fraction, Card};
use crate::value::{parse_date, Date};

/// A bad file, an unknown name, or a bad rule. The command line maps it to exit code 2.
#[derive(Clone, Debug, PartialEq)]
pub struct DqError(pub String);

impl fmt::Display for DqError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<rusqlite::Error> for DqError {
    fn from(e: rusqlite::Error) -> DqError {
        DqError(e.to_string())
    }
}

/// Number of checks in the summary list.
pub const TOP: usize = 5;

/// Open the database read-only.
pub fn connect_ro(path: &str) -> Result<Connection, DqError> {
    if !Path::new(path).is_file() {
        return Err(DqError(format!("database not found: {}", path)));
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(conn)
}

/// Read and parse a rule file.
pub fn read_rules(path: &str) -> Result<Json, DqError> {
    let bytes = std::fs::read(path).map_err(|e| DqError(format!("cannot read rules file: {}", e)))?;
    let text = String::from_utf8(bytes).map_err(|e| DqError(format!("cannot read rules file: {}", e)))?;
    json::parse(&text).map_err(|e| DqError(format!("cannot read rules file: {}", e)))
}

/// Return the scorecard for a database and a rule file.
pub fn profile(db: &str, rules_path: &str, as_of: Option<&str>, max_null_rate: &str) -> Result<Card, DqError> {
    let rules = read_rules(rules_path)?;
    if !rules.is_obj() {
        return Err(DqError("rules file must hold a JSON object".to_string()));
    }
    // The --as-of option wins over the "as_of" key; with neither, use today.
    let text = match as_of {
        Some(s) if !s.is_empty() => Json::Str(s.to_string()),
        _ => rules.get("as_of").cloned().unwrap_or(Json::Null),
    };
    let day = match &text {
        Json::Null => Date::today(),
        Json::Str(s) => match parse_date(s) {
            Some(d) => d,
            None => return Err(DqError(format!("as-of date must be YYYY-MM-DD: {}", py_repr(&text)))),
        },
        other => return Err(DqError(format!("as-of date must be YYYY-MM-DD: {}", py_repr(other)))),
    };
    let max_null = match parse_fraction(max_null_rate) {
        Some(r) => r,
        None => return Err(DqError(format!("bad --max-null-rate: {}", max_null_rate))),
    };
    if max_null.num < 0 || max_null.num > max_null.den {
        return Err(DqError("--max-null-rate must be between 0 and 1".to_string()));
    }
    let conn = connect_ro(db)?;
    let checks = engine::run_checks(&conn, &rules, day, max_null)?;
    score::build(&checks, day)
}

/// The text summary that the commands print.
pub fn summary(card: &Card) -> String {
    let mut lines: Vec<String> = vec![
        format!("As of: {}", card.as_of),
        format!("Overall score: {}  Grade: {}", fmt_tenths(card.overall), card.grade),
        "Dimensions:".to_string(),
    ];
    for (d, s) in &card.dimensions {
        lines.push(format!("  {}: {}", d, fmt_tenths(*s)));
    }
    lines.push(format!("Worst {} checks (by weight x points lost):", TOP));
    for c in card.checks.iter().take(TOP) {
        lines.push(format!(
            "  {}  {} of {} failing  score {}",
            c.key,
            c.failing,
            c.rows,
            fmt_tenths(score::check_tenths(c))
        ));
    }
    lines.join("\n")
}
