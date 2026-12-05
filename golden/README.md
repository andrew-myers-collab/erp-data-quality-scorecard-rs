# Golden cases

Each folder holds one case: the input database `input.db`, the rule file `rules.json`, optional extra
options in `args.txt` (one argument per line), and the outputs of the original Python tool
`erp-data-quality-scorecard`:

- `expected.json`: the JSON report (`--json`).
- `expected_stdout.txt`: the printed summary, without the lines that name output paths.
- `expected_exit.txt`: the exit code.

| Case | What it covers | Exit |
|---|---|---|
| `clean` | Two small tables with no defect. Every check scores 100.0. | 0 |
| `planted` | The synthetic demo database of the original (seed 7) with planted defects. | 0 |
| `edge` | Text and REAL primary keys, non-ASCII text, 1 versus 1.0 versus '1', timestamps, a table with no valid date, no `pk` (rowid), weight overrides. | 0 |
| `options` | The `planted` database with `--as-of 2026-01-01 --max-null-rate 0.5 --fail-under 99`. | 1 |

`list_rules.txt` is the output of `list-rules`.

How the files were made:

1. `python golden/make_inputs.py` builds `clean/` and `edge/` inputs (Python 3 standard library).
2. `python -m dq_scorecard generate-sample` of the original wrote `samples/sample.db` and `samples/rules.json`;
   `planted/` and `options/` hold copies of them.
3. `python -m dq_scorecard profile --db <case>/input.db --rules <case>/rules.json [args.txt] --json ...`
   of the original wrote the expected outputs. Line ends were normalized to LF.

The tests in `tests/golden.rs` run the port on the same inputs and compare the JSON text, the summary
lines, and the exit code. All data is synthetic.
