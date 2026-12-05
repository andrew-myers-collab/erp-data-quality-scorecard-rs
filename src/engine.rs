//! The 12 data quality checks (DQ001 to DQ012) on a SQLite database.

use std::collections::{HashMap, HashSet};

use regex::Regex;
use rusqlite::types::ValueRef;
use rusqlite::Connection;

use crate::json::{py_repr, Json};
use crate::score::{frac_le, Ratio};
use crate::value::{
    cmp_sample, float_key, leading_date, normalize, parse_date, py_str, py_strip, to_number, Date,
    Key, Value,
};
use crate::DqError;

/// One rule of the catalog.
pub struct RuleInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub dimension: &'static str,
    pub weight: i64,
}

pub static RULES: [RuleInfo; 12] = [
    RuleInfo { id: "DQ001", name: "Null or empty required field", dimension: "Completeness", weight: 3 },
    RuleInfo { id: "DQ002", name: "Placeholder value", dimension: "Completeness", weight: 1 },
    RuleInfo { id: "DQ003", name: "Exact duplicate key", dimension: "Uniqueness", weight: 3 },
    RuleInfo { id: "DQ004", name: "Near duplicate key", dimension: "Uniqueness", weight: 2 },
    RuleInfo { id: "DQ005", name: "Orphan record", dimension: "Consistency", weight: 3 },
    RuleInfo { id: "DQ006", name: "Parent without children", dimension: "Consistency", weight: 1 },
    RuleInfo { id: "DQ007", name: "Invalid code", dimension: "Validity", weight: 2 },
    RuleInfo { id: "DQ008", name: "Format violation", dimension: "Validity", weight: 2 },
    RuleInfo { id: "DQ009", name: "Out of range", dimension: "Validity", weight: 2 },
    RuleInfo { id: "DQ010", name: "Date order", dimension: "Consistency", weight: 2 },
    RuleInfo { id: "DQ011", name: "Mixed storage types", dimension: "Validity", weight: 2 },
    RuleInfo { id: "DQ012", name: "Stale table", dimension: "Timeliness", weight: 1 },
];

/// Weight of DQ001 on an optional column, unless the rule file sets `DQ001.optional`.
pub const OPTIONAL_WEIGHT: i64 = 1;

const PLACEHOLDERS: [&str; 8] = ["N/A", "NA", "NULL", "NONE", "TBD", "UNKNOWN", "-", "?"];

/// The dimension name of a rule ID.
pub fn dimension_of(rule: &str) -> String {
    for r in RULES.iter() {
        if r.id == rule {
            return r.dimension.to_string();
        }
    }
    String::new()
}

fn default_weight(rule: &str) -> i64 {
    for r in RULES.iter() {
        if r.id == rule {
            return r.weight;
        }
    }
    1
}

/// The result of one check.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub key: String,
    pub rule: String,
    pub table: String,
    pub weight: i64,
    pub rows: i64,
    pub failing: i64,
    pub samples: Vec<Value>,
}

fn structure(msg: &str) -> DqError {
    DqError(format!("bad rules file structure: {}", msg))
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name)
}

/// The text of a JSON name (a column name that passed the checks is always a string).
fn json_text(j: &Json) -> String {
    match j {
        Json::Str(s) => s.clone(),
        other => py_repr(other),
    }
}

/// Items of an iterable rule value: a list gives its items, a string its characters,
/// an object its keys. A missing key gives no items.
fn list_of(j: Option<&Json>, what: &str) -> Result<Vec<Json>, DqError> {
    match j {
        None => Ok(Vec::new()),
        Some(Json::Arr(items)) => Ok(items.clone()),
        Some(Json::Str(s)) => Ok(s.chars().map(|c| Json::Str(c.to_string())).collect()),
        Some(Json::Obj(items)) => Ok(items.iter().map(|(k, _)| Json::Str(k.clone())).collect()),
        Some(other) => Err(structure(&format!(
            "{}: '{}' object is not iterable",
            what,
            other.type_name()
        ))),
    }
}

/// Entries of an object rule value. A missing key gives no entries.
fn obj_items(j: Option<&Json>, what: &str) -> Result<Vec<(String, Json)>, DqError> {
    match j {
        None => Ok(Vec::new()),
        Some(Json::Obj(items)) => Ok(items.clone()),
        Some(other) => Err(structure(&format!(
            "{}: '{}' object has no attribute 'items'",
            what,
            other.type_name()
        ))),
    }
}

/// The hash key of a code in a JSON code list.
fn json_key(j: &Json) -> Result<Key, DqError> {
    match j {
        Json::Null => Ok(Key::Null),
        Json::Bool(b) => Ok(Key::Int(if *b { 1 } else { 0 })),
        Json::Int(i) => Ok(Key::Int(*i)),
        Json::Float(f) => Ok(float_key(*f)),
        Json::Str(s) => Ok(Key::Text(s.clone())),
        other => Err(structure(&format!("unhashable type: '{}'", other.type_name()))),
    }
}

fn from_ref(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Int(i),
        ValueRef::Real(f) => Value::Real(f),
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    }
}

/// Run a query with no parameters and return every row.
pub fn select_rows(conn: &Connection, sql: &str) -> Result<Vec<Vec<Value>>, DqError> {
    let mut stmt = conn.prepare(sql)?;
    let n = stmt.column_count();
    let mut rows = stmt.query(rusqlite::params![])?;
    let mut out: Vec<Vec<Value>> = Vec::new();
    while let Some(row) = rows.next()? {
        let mut vals: Vec<Value> = Vec::with_capacity(n);
        for i in 0..n {
            vals.push(from_ref(row.get_ref(i)?));
        }
        out.push(vals);
    }
    Ok(out)
}

fn text_column(rows: Vec<Vec<Value>>) -> Vec<String> {
    let mut out = Vec::new();
    for r in rows {
        if let Some(Value::Text(s)) = r.first() {
            out.push(s.clone());
        }
    }
    out
}

/// True for NULL, or for text that is empty after the whitespace is removed.
fn is_blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Text(s) => py_strip(s).is_empty(),
        _ => false,
    }
}

fn is_blank_text(v: &Value) -> bool {
    match v {
        Value::Text(s) => py_strip(s).is_empty(),
        _ => false,
    }
}

fn is_placeholder(v: &Value) -> bool {
    let text = py_strip(&py_str(v)).to_uppercase();
    PLACEHOLDERS.contains(&text.as_str())
}

/// A date from a text value only.
fn value_date(v: &Value) -> Option<Date> {
    match v {
        Value::Text(s) => parse_date(s),
        _ => None,
    }
}

/// Run all checks of a rule file on an open database.
pub fn run_checks(
    conn: &Connection,
    rules: &Json,
    as_of: Date,
    max_null: Ratio,
) -> Result<Vec<Check>, DqError> {
    let mut p = Profiler::new(conn, rules, as_of, max_null)?;
    p.run(conn)?;
    Ok(p.checks)
}

struct Profiler {
    rules: Json,
    as_of: Date,
    max_null: Ratio,
    cols: HashMap<String, HashSet<String>>,
    weights: HashMap<String, i64>,
    checks: Vec<Check>,
}

impl Profiler {
    fn new(conn: &Connection, rules: &Json, as_of: Date, max_null: Ratio) -> Result<Profiler, DqError> {
        let names = text_column(select_rows(
            conn,
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?);
        let mut cols: HashMap<String, HashSet<String>> = HashMap::new();
        for t in names {
            let mut stmt = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
            let mut rows = stmt.query(rusqlite::params![t])?;
            let mut set: HashSet<String> = HashSet::new();
            while let Some(row) = rows.next()? {
                if let Value::Text(s) = from_ref(row.get_ref(0)?) {
                    set.insert(s);
                }
            }
            cols.insert(t, set);
        }
        let mut weights: HashMap<String, i64> = HashMap::new();
        if let Some(w) = rules.get("weights") {
            if w.truthy() {
                for (k, v) in obj_items(Some(w), "weights")? {
                    match v {
                        Json::Int(n) if n > 0 => {
                            weights.insert(k, n);
                        }
                        _ => {
                            return Err(DqError(format!("weight for {} must be a positive integer", k)));
                        }
                    }
                }
            }
        }
        Ok(Profiler {
            rules: rules.clone(),
            as_of,
            max_null,
            cols,
            weights,
            checks: Vec::new(),
        })
    }

    // Name checks: a name must be a string with no double quote, and it must exist.
    fn table(&self, name: &Json) -> Result<String, DqError> {
        match name {
            Json::Str(s) if !s.contains('"') => {
                if self.cols.contains_key(s) {
                    Ok(s.clone())
                } else {
                    Err(DqError(format!("unknown table: {}", s)))
                }
            }
            _ => Err(DqError(format!("invalid table name: {}", py_repr(name)))),
        }
    }

    fn col(&self, table: &Json, name: &Json) -> Result<(String, String), DqError> {
        let t = self.table(table)?;
        match name {
            Json::Str(s) if !s.contains('"') => {
                let known = match self.cols.get(&t) {
                    Some(set) => set.contains(s),
                    None => false,
                };
                if known {
                    Ok((t, s.clone()))
                } else {
                    Err(DqError(format!("unknown column: {}.{}", t, s)))
                }
            }
            _ => Err(DqError(format!("invalid column name: {}", py_repr(name)))),
        }
    }

    /// The row identifier: the `pk` column of the table, else the SQLite rowid.
    fn id_expr(&self, table: &str) -> Result<String, DqError> {
        let cfg = match self.rules.get("tables") {
            Some(t) => t.get(table),
            None => None,
        };
        let pk = match cfg {
            Some(c) if c.truthy() => {
                if !c.is_obj() {
                    return Err(structure(&format!("table config for {} must be an object", table)));
                }
                c.get("pk").cloned()
            }
            _ => None,
        };
        match pk {
            Some(p) if p.truthy() => {
                let (_, c) = self.col(&Json::Str(table.to_string()), &p)?;
                Ok(quote(&c))
            }
            _ => Ok("rowid".to_string()),
        }
    }

    /// Rows as (id, value, ...). Every name is checked before the query runs.
    fn fetch(&self, conn: &Connection, table: &str, columns: &[Json]) -> Result<Vec<Vec<Value>>, DqError> {
        let tj = Json::Str(table.to_string());
        let mut qcols: Vec<String> = Vec::new();
        for c in columns {
            let (_, name) = self.col(&tj, c)?;
            qcols.push(quote(&name));
        }
        let id = self.id_expr(table)?;
        let sql = format!("SELECT {}, {} FROM {}", id, qcols.join(", "), quote(table));
        select_rows(conn, &sql)
    }

    fn weight(&self, rule: &str) -> i64 {
        match self.weights.get(rule) {
            Some(w) => *w,
            None => default_weight(rule),
        }
    }

    /// Record a check. A check with no rows is not counted.
    fn add(&mut self, rule: &str, key: String, table: &str, weight: i64, rows: usize, bad: Vec<Value>) {
        if rows == 0 {
            return;
        }
        let failing = bad.len() as i64;
        let mut samples = bad;
        samples.sort_by(cmp_sample);
        samples.truncate(5);
        self.checks.push(Check {
            key,
            rule: rule.to_string(),
            table: table.to_string(),
            weight,
            rows: rows as i64,
            failing,
            samples,
        });
    }

    fn run(&mut self, conn: &Connection) -> Result<(), DqError> {
        let tables = match self.rules.get("tables") {
            Some(Json::Obj(items)) => items.clone(),
            _ => return Err(DqError("rules file needs a 'tables' object".to_string())),
        };
        for (t, cfg) in tables {
            self.table(&Json::Str(t.clone()))?;
            let cfg = if cfg.truthy() { cfg } else { Json::Obj(Vec::new()) };
            if !cfg.is_obj() {
                return Err(structure(&format!("table config for {} must be an object", t)));
            }
            self.run_table(conn, &t, &cfg)?;
        }
        let relations = list_of(self.rules.get("relations"), "relations")?;
        for rel in relations {
            self.run_relation(conn, &rel)?;
        }
        let orders = list_of(self.rules.get("date_order"), "date_order")?;
        for d in orders {
            self.run_date_order(conn, &d)?;
        }
        Ok(())
    }

    fn run_table(&mut self, conn: &Connection, t: &str, cfg: &Json) -> Result<(), DqError> {
        for c in list_of(cfg.get("required"), "required")? {
            self.nulls(conn, t, &c, false)?;
        }
        for c in list_of(cfg.get("optional"), "optional")? {
            self.nulls(conn, t, &c, true)?;
        }
        for c in list_of(cfg.get("text_columns"), "text_columns")? {
            self.placeholder(conn, t, &c)?;
        }
        if let Some(k) = cfg.get("duplicate_key") {
            if k.truthy() {
                self.duplicates(conn, t, k)?;
            }
        }
        for (c, codes) in obj_items(cfg.get("codes"), "codes")? {
            self.codes(conn, t, &c, &codes)?;
        }
        for (c, pattern) in obj_items(cfg.get("formats"), "formats")? {
            self.format(conn, t, &c, &pattern)?;
        }
        for (c, bounds) in obj_items(cfg.get("ranges"), "ranges")? {
            self.range(conn, t, &c, &bounds)?;
        }
        for c in list_of(cfg.get("mixed_types"), "mixed_types")? {
            self.mixed(conn, t, &c)?;
        }
        if let Some(f) = cfg.get("freshness") {
            if f.truthy() {
                self.stale(conn, t, f)?;
            }
        }
        Ok(())
    }

    // DQ001
    fn nulls(&mut self, conn: &Connection, t: &str, c: &Json, optional: bool) -> Result<(), DqError> {
        let rows = self.fetch(conn, t, &[c.clone()])?;
        let mut bad: Vec<Value> = Vec::new();
        for r in &rows {
            if is_blank(&r[1]) {
                bad.push(r[0].clone());
            }
        }
        let w = if optional {
            if !rows.is_empty() && frac_le(bad.len(), rows.len(), self.max_null) {
                bad.clear();
            }
            match self.weights.get("DQ001.optional") {
                Some(w) => *w,
                None => OPTIONAL_WEIGHT,
            }
        } else {
            self.weight("DQ001")
        };
        let key = format!("DQ001:{}.{}", t, json_text(c));
        self.add("DQ001", key, t, w, rows.len(), bad);
        Ok(())
    }

    // DQ002
    fn placeholder(&mut self, conn: &Connection, t: &str, c: &Json) -> Result<(), DqError> {
        let rows = self.fetch(conn, t, &[c.clone()])?;
        let mut n = 0;
        let mut bad: Vec<Value> = Vec::new();
        for r in &rows {
            if r[1].is_null() {
                continue;
            }
            n += 1;
            if is_placeholder(&r[1]) {
                bad.push(r[0].clone());
            }
        }
        let w = self.weight("DQ002");
        self.add("DQ002", format!("DQ002:{}.{}", t, json_text(c)), t, w, n, bad);
        Ok(())
    }

    // DQ003 and DQ004
    fn duplicates(&mut self, conn: &Connection, t: &str, key_json: &Json) -> Result<(), DqError> {
        let key_cols = list_of(Some(key_json), "duplicate_key")?;
        let rows = self.fetch(conn, t, &key_cols)?;
        let total = rows.len();
        let names: Vec<String> = key_cols.iter().map(json_text).collect();
        let name = format!("{}.{}", t, names.join("+"));
        let mut exact: HashMap<Vec<Key>, Vec<Value>> = HashMap::new();
        let mut near: HashMap<Vec<String>, Vec<(Value, Vec<Key>)>> = HashMap::new();
        for r in &rows {
            if r[1..].iter().any(|v| v.is_null()) {
                continue; // NULL keys are skipped
            }
            let raw: Vec<Key> = r[1..].iter().map(|v| v.key()).collect();
            let norm: Vec<String> = r[1..].iter().map(|v| normalize(&py_str(v))).collect();
            exact.entry(raw.clone()).or_default().push(r[0].clone());
            near.entry(norm).or_default().push((r[0].clone(), raw));
        }
        let mut bad3: Vec<Value> = Vec::new();
        for ids in exact.into_values() {
            let mut ids = ids;
            ids.sort_by(cmp_sample);
            bad3.extend(ids.into_iter().skip(1));
        }
        let mut bad4: Vec<Value> = Vec::new();
        for grp in near.into_values() {
            let mut distinct: HashSet<Vec<Key>> = HashSet::new();
            let mut ids: Vec<Value> = Vec::new();
            for (id, raw) in grp {
                distinct.insert(raw);
                ids.push(id);
            }
            if distinct.len() >= 2 {
                ids.sort_by(cmp_sample);
                bad4.extend(ids.into_iter().skip(1));
            }
        }
        let w3 = self.weight("DQ003");
        let w4 = self.weight("DQ004");
        self.add("DQ003", format!("DQ003:{}", name), t, w3, total, bad3);
        self.add("DQ004", format!("DQ004:{}", name), t, w4, total, bad4);
        Ok(())
    }

    // DQ005 and DQ006
    fn split_ref(&self, r: Option<&Json>) -> Result<(String, String), DqError> {
        let parts: Vec<String> = match r {
            Some(Json::Str(s)) => s.splitn(2, '.').map(|p| p.to_string()).collect(),
            _ => Vec::new(),
        };
        if parts.len() != 2 {
            let shown = match r {
                Some(j) => py_repr(j),
                None => "None".to_string(),
            };
            return Err(DqError(format!("reference must look like table.column: {}", shown)));
        }
        self.col(&Json::Str(parts[0].clone()), &Json::Str(parts[1].clone()))
    }

    fn run_relation(&mut self, conn: &Connection, rel: &Json) -> Result<(), DqError> {
        if !rel.is_obj() {
            return Err(structure("each relation must be an object"));
        }
        let (ct, cc) = self.split_ref(rel.get("child"))?;
        let (pt, pc) = self.split_ref(rel.get("parent"))?;
        let parents = self.fetch(conn, &pt, &[Json::Str(pc.clone())])?;
        let mut parent_vals: HashSet<Key> = HashSet::new();
        for r in &parents {
            if !r[1].is_null() {
                parent_vals.insert(r[1].key());
            }
        }
        let mut children: Vec<Vec<Value>> = Vec::new();
        for r in self.fetch(conn, &ct, &[Json::Str(cc.clone())])? {
            if !r[1].is_null() {
                children.push(r);
            }
        }
        let mut bad: Vec<Value> = Vec::new();
        for r in &children {
            if !parent_vals.contains(&r[1].key()) {
                bad.push(r[0].clone());
            }
        }
        let w5 = self.weight("DQ005");
        self.add("DQ005", format!("DQ005:{}.{}", ct, cc), &ct, w5, children.len(), bad);
        let expect = match rel.get("expect_children") {
            Some(j) => j.truthy(),
            None => false,
        };
        if expect {
            let mut child_vals: HashSet<Key> = HashSet::new();
            for r in &children {
                child_vals.insert(r[1].key());
            }
            let mut bad: Vec<Value> = Vec::new();
            for r in &parents {
                if !child_vals.contains(&r[1].key()) {
                    bad.push(r[0].clone());
                }
            }
            let w6 = self.weight("DQ006");
            self.add("DQ006", format!("DQ006:{}.{}", pt, pc), &pt, w6, parents.len(), bad);
        }
        Ok(())
    }

    // DQ007
    fn codes(&mut self, conn: &Connection, t: &str, c: &str, codes: &Json) -> Result<(), DqError> {
        let mut allowed: HashSet<Key> = HashSet::new();
        match codes {
            Json::Obj(_) => {
                let ref_table = codes.get("table").cloned().unwrap_or(Json::Null);
                let ref_col = codes.get("column").cloned().unwrap_or(Json::Null);
                let (ct, cc) = self.col(&ref_table, &ref_col)?;
                let sql = format!("SELECT {} FROM {}", quote(&cc), quote(&ct));
                for r in select_rows(conn, &sql)? {
                    allowed.insert(r[0].key());
                }
            }
            Json::Arr(items) => {
                for item in items {
                    allowed.insert(json_key(item)?);
                }
            }
            _ => {
                return Err(DqError(format!(
                    "codes for {}.{} must be a list or a table reference",
                    t, c
                )));
            }
        }
        let rows = self.fetch(conn, t, &[Json::Str(c.to_string())])?;
        let mut n = 0;
        let mut bad: Vec<Value> = Vec::new();
        for r in &rows {
            if r[1].is_null() {
                continue;
            }
            n += 1;
            if !is_blank_text(&r[1]) && !allowed.contains(&r[1].key()) {
                bad.push(r[0].clone());
            }
        }
        let w = self.weight("DQ007");
        self.add("DQ007", format!("DQ007:{}.{}", t, c), t, w, n, bad);
        Ok(())
    }

    // DQ008
    fn format(&mut self, conn: &Connection, t: &str, c: &str, pattern: &Json) -> Result<(), DqError> {
        let rx: Option<Regex> = match pattern {
            Json::Str(p) if p == "@date" => None,
            Json::Str(p) => {
                // Anchor both ends: the value must match in full.
                let full = format!("\\A(?:{})\\z", p);
                match Regex::new(&full) {
                    Ok(r) => Some(r),
                    Err(e) => return Err(DqError(format!("bad regex for {}.{}: {}", t, c, e))),
                }
            }
            _ => {
                return Err(DqError(format!(
                    "bad regex for {}.{}: first argument must be string or compiled pattern",
                    t, c
                )));
            }
        };
        let rows = self.fetch(conn, t, &[Json::Str(c.to_string())])?;
        let mut n = 0;
        let mut bad: Vec<Value> = Vec::new();
        for r in &rows {
            if r[1].is_null() {
                continue;
            }
            n += 1;
            let text = py_str(&r[1]);
            let ok = match &rx {
                Some(re) => re.is_match(&text),
                None => parse_date(&text).is_some(),
            };
            if !ok {
                bad.push(r[0].clone());
            }
        }
        let w = self.weight("DQ008");
        self.add("DQ008", format!("DQ008:{}.{}", t, c), t, w, n, bad);
        Ok(())
    }

    // DQ009
    fn range(&mut self, conn: &Connection, t: &str, c: &str, bounds: &Json) -> Result<(), DqError> {
        if !bounds.is_obj() {
            return Err(structure(&format!("range for {}.{} must be an object", t, c)));
        }
        let lo = bound(bounds.get("min"), t, c)?;
        let hi = bound(bounds.get("max"), t, c)?;
        let rows = self.fetch(conn, t, &[Json::Str(c.to_string())])?;
        let mut n = 0;
        let mut bad: Vec<Value> = Vec::new();
        for r in &rows {
            let x = match to_number(&r[1]) {
                Some(x) => x,
                None => continue, // NULL or text that is not a number
            };
            n += 1;
            let below = match lo {
                Some(l) => x < l,
                None => false,
            };
            let above = match hi {
                Some(h) => x > h,
                None => false,
            };
            if below || above {
                bad.push(r[0].clone());
            }
        }
        let w = self.weight("DQ009");
        self.add("DQ009", format!("DQ009:{}.{}", t, c), t, w, n, bad);
        Ok(())
    }

    // DQ010
    fn run_date_order(&mut self, conn: &Connection, d: &Json) -> Result<(), DqError> {
        if !d.is_obj() {
            return Err(structure("each date_order entry must be an object"));
        }
        let tj = d.get("table").cloned().unwrap_or(Json::Null);
        let a = d.get("first").cloned().unwrap_or(Json::Null);
        let b = d.get("second").cloned().unwrap_or(Json::Null);
        let t = self.table(&tj)?;
        let rows = self.fetch(conn, &t, &[a.clone(), b.clone()])?;
        let mut n = 0;
        let mut bad: Vec<Value> = Vec::new();
        for r in &rows {
            let x = value_date(&r[1]);
            let y = value_date(&r[2]);
            if let (Some(x), Some(y)) = (x, y) {
                n += 1;
                if x > y {
                    bad.push(r[0].clone());
                }
            }
        }
        let w = self.weight("DQ010");
        let key = format!("DQ010:{}.{}<={}", t, json_text(&a), json_text(&b));
        self.add("DQ010", key, &t, w, n, bad);
        Ok(())
    }

    // DQ011
    fn mixed(&mut self, conn: &Connection, t: &str, c: &Json) -> Result<(), DqError> {
        let (tn, cn) = self.col(&Json::Str(t.to_string()), c)?;
        let sql = format!("SELECT {}, typeof({}) FROM {}", self.id_expr(t)?, quote(&cn), quote(&tn));
        let mut classed: Vec<(Value, String)> = Vec::new();
        for r in select_rows(conn, &sql)? {
            let kind = match &r[1] {
                Value::Text(s) => s.clone(),
                _ => String::new(),
            };
            if kind == "null" {
                continue;
            }
            let class = if kind == "integer" || kind == "real" { "numeric".to_string() } else { kind };
            classed.push((r[0].clone(), class));
        }
        let mut counts: HashMap<String, usize> = HashMap::new();
        for (_, k) in &classed {
            *counts.entry(k.clone()).or_insert(0) += 1;
        }
        // The dominant class has the most rows; a tie goes to the first name in sort order.
        let mut dominant: Option<(String, usize)> = None;
        for (k, n) in &counts {
            let better = match &dominant {
                None => true,
                Some((bk, bn)) => *n > *bn || (*n == *bn && k < bk),
            };
            if better {
                dominant = Some((k.clone(), *n));
            }
        }
        let mut bad: Vec<Value> = Vec::new();
        if let Some((dom, _)) = dominant {
            for (id, k) in &classed {
                if *k != dom {
                    bad.push(id.clone());
                }
            }
        }
        let w = self.weight("DQ011");
        self.add("DQ011", format!("DQ011:{}.{}", t, cn), t, w, classed.len(), bad);
        Ok(())
    }

    // DQ012
    fn stale(&mut self, conn: &Connection, t: &str, cfg: &Json) -> Result<(), DqError> {
        if !cfg.is_obj() {
            return Err(structure(&format!("freshness for {} must be an object", t)));
        }
        let c = cfg.get("column").cloned().unwrap_or(Json::Null);
        let limit = match cfg.get("max_age_days") {
            Some(Json::Int(n)) => *n,
            _ => {
                return Err(DqError(format!(
                    "freshness for {} needs an integer max_age_days",
                    t
                )));
            }
        };
        let rows = self.fetch(conn, t, &[c.clone()])?;
        let mut newest: Option<Date> = None;
        for r in &rows {
            if let Value::Text(s) = &r[1] {
                if let Some(d) = leading_date(s) {
                    let newer = match newest {
                        None => true,
                        Some(n) => d > n,
                    };
                    if newer {
                        newest = Some(d);
                    }
                }
            }
        }
        let stale = match newest {
            None => true, // a table with no valid date counts as stale
            Some(n) => self.as_of.to_days() - n.to_days() > limit,
        };
        let w = self.weight("DQ012");
        let bad = if stale { vec![Value::Int(0)] } else { Vec::new() };
        self.add("DQ012", format!("DQ012:{}.{}", t, json_text(&c)), t, w, 1, bad);
        if stale {
            if let Some(last) = self.checks.last_mut() {
                last.samples.clear(); // no failing row to show
            }
        }
        Ok(())
    }
}

/// One range bound: a number or null. Any other type is an error.
fn bound(j: Option<&Json>, t: &str, c: &str) -> Result<Option<f64>, DqError> {
    match j {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Int(i)) => Ok(Some(*i as f64)),
        Some(Json::Float(f)) => Ok(Some(*f)),
        _ => Err(DqError(format!("range bounds for {}.{} must be numbers", t, c))),
    }
}
