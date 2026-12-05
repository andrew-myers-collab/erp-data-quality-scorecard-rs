# erp-data-quality-scorecard-rs

[![ci](https://github.com/andrew-myers-collab/erp-data-quality-scorecard-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/andrew-myers-collab/erp-data-quality-scorecard-rs/actions/workflows/ci.yml)

ERP master and transaction data decay through duplicates, orphan rows, invalid codes, and empty fields, and nobody can say how bad it is. This tool profiles a SQLite database against a JSON rule file. It runs 12 checks, computes a weighted score from 0 to 100 per check, table, and dimension, prints a summary, and writes a JSON report. It is a Rust port of the Python project `erp-data-quality-scorecard`, with the same rules, rule IDs, formulas, rounding, and exit codes, so that a reader can compare the two implementations.

## Quick start

```
cargo run --quiet -- demo
```

The demo profiles the synthetic database in `samples/`, prints the summary, and writes `demo_out/scorecard.json`. To run the steps by hand:

```
cargo run --quiet -- list-rules
cargo run --quiet -- profile --db samples/sample.db --rules samples/rules.json --fail-under 90
cargo test
```

Commands: `list-rules`, `profile`, `demo`. Options of `profile`: `--db`, `--rules`, `--as-of`, `--max-null-rate` (default 0.20), `--fail-under`, `--json` (default `scorecard.json`), `--out` (accepted, no HTML is written). Exit codes: 0 ok, 1 overall score below `--fail-under`, 2 error (bad file, unknown table or column, bad regex, bad option).

## Sample output

Output of `cargo run --quiet -- demo` (the path lines are shortened). The summary lines are the golden output of the original on the same database; `tests/cli.rs` asserts that the port prints them.

```
Database: <project>/samples/sample.db
  customers: 500 rows
  items: 300 rows
  order_lines: 3000 rows
  orders: 1200 rows
  price_list: 300 rows
  uom_codes: 6 rows
As of: 2026-06-30
Overall score: 94.0  Grade: B
Dimensions:
  Completeness: 94.6
  Consistency: 97.0
  Timeliness: 50.0
  Uniqueness: 95.9
  Validity: 95.0
Worst 5 checks (by weight x points lost):
  DQ012:price_list.effective_date  1 of 1 failing  score 0.0
  DQ001:customers.email  140 of 500 failing  score 72.0
  DQ007:items.uom  36 of 300 failing  score 88.0
  DQ008:customers.email  33 of 360 failing  score 90.8
  DQ008:customers.postal_code  42 of 500 failing  score 91.6
JSON file: <project>/demo_out/scorecard.json
```

## Rule catalog

| ID | Test | Dimension | Weight |
|---|---|---|---|
| DQ001 | Required value is NULL or empty. Optional columns fire only above `--max-null-rate` (weight 1). | Completeness | 3 |
| DQ002 | Text value is a placeholder (N/A, NA, NULL, NONE, TBD, UNKNOWN, -, ?). | Completeness | 1 |
| DQ003 | Rows share the same raw duplicate key. NULL keys are skipped. | Uniqueness | 3 |
| DQ004 | Rows share the same normalized key but have different raw keys. | Uniqueness | 2 |
| DQ005 | Child value is not NULL and has no parent row. | Consistency | 3 |
| DQ006 | Parent row has no child (only if `expect_children` is true). | Consistency | 1 |
| DQ007 | Value is not in the code list (case-sensitive). | Validity | 2 |
| DQ008 | Value does not match the regex, or is not a valid `YYYY-MM-DD` date. | Validity | 2 |
| DQ009 | Numeric value is below `min` or above `max`. | Validity | 2 |
| DQ010 | First date is later than second date. | Consistency | 2 |
| DQ011 | Value storage class differs from the dominant class (`typeof()`). | Validity | 2 |
| DQ012 | Newest date is older than `max_age_days` before the as-of date. | Timeliness | 1 |

Dimension names follow the DAMA UK 2013 paper "The Six Primary Dimensions for Data Quality Assessment". DQ004 removes the tokens inc, incorporated, llc, ltd, limited, corp, corporation, co, and company after it folds case and turns punctuation into spaces.

## Scoring formula

Each check has `N` (rows it applies to) and `f` (failing rows). Check score = `100 * (1 - f / N)`. A check with `N = 0` is not counted. Table, dimension, and overall scores are weighted averages: `sum(weight * score) / sum(weight)`. Results round half up to one decimal. The grade uses the rounded overall score: A at 95 or more, B at 85, C at 70, D at 50, else F. `--fail-under` compares to the same rounded score. Checks are listed worst first by `weight x points lost`, then by key.

## Rule file

The rule file format is the one of the original (`samples/rules.json` is a full example): `as_of`, `tables.<name>` with `pk`, `required`, `optional`, `text_columns`, `duplicate_key`, `codes`, `formats`, `ranges`, `mixed_types`, `freshness`; then `relations`, `date_order`, and `weights`. `scorecard.json` holds `as_of`, `overall`, `grade`, `dimensions`, `tables`, and `checks` (each with `key`, `rule`, `table`, `weight`, `rows`, `failing`, `score`, `samples`), in this key order.

## Design notes

- `src/engine.rs` holds the 12 checks, `src/score.rs` the exact scoring and the JSON writer, `src/json.rs` a small JSON reader, `src/value.rs` cell values and dates, `src/cli.rs` the commands.
- Two crates, exact versions: `rusqlite` (with bundled SQLite) and `regex`. JSON reading and writing are written by hand.
- Scores use integers only. A weighted average is kept as an exact fraction in a small big-integer type, then rounded half up to whole tenths. This gives the same results as the Python `fractions.Fraction` code of the original.
- Values follow Python comparison rules where the original depends on them: 1 and 1.0 are the same key, a float key prints as Python `repr` (`2.0`), and samples sort NULL first, then by type name, then by value.
- The JSON writer escapes non-ASCII text as `\uXXXX`, the same as Python `json.dumps`, so the reports compare as text.
- Golden files in `golden/` come from runs of the original. See `golden/README.md`.

## Safety notes

The tool never writes to the database. It opens it read-only. It checks every table and column name from the rule file against `sqlite_master` and `pragma_table_info`, rejects a name that holds a double quote, and quotes each name. The tool measures data against the rules you write. It does not make any system compliant.

## Differences from the original

- No HTML report. `--out` is accepted so that old command lines still work, but no file is written and the "HTML report:" line is not printed. The port prints "JSON file:" as its last line instead.
- No `generate-sample` command. The original generator depends on the Python random number generator; the port ships the database that the original wrote (`samples/sample.db`, seed 7) instead. The demo profiles that file and does not generate one.
- Regex formats (DQ008) use the Rust `regex` crate. Look-around and back-references are not supported and give exit code 2. Other syntax is the same for common patterns.
- Error message text can differ from the original. Exit codes are the same.
- With no `as_of` in the rule file and no `--as-of`, the port uses today's date in UTC; the original uses the local date.
- Case folding for DQ004 uses Rust lowercase plus the folds for `ß` and final sigma; rare Unicode folds can differ from Python `casefold`.
- Text that is not valid UTF-8 is read with replacement characters; the original stops with an error.

## Limits

- SQLite only. No other database engine.
- No automatic rule discovery and no fixing of data.
- No fuzzy duplicate search. DQ004 uses normalized keys only.
- No trend history.
- The tool reads the rows of a checked table into memory. It suits extracts of up to a few million rows.
- Dates must be `YYYY-MM-DD`. DQ012 also accepts a time after the date.
- `--fail-under` and `--max-null-rate` values with more than about 30 significant digits are rejected.

All data is synthetic.

## License

MIT. See [LICENSE](LICENSE).
