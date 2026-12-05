"""Build the input databases and rule files of the clean and edge golden cases.

Python 3 standard library only. Run from the repository root:
    python golden/make_inputs.py
The expected outputs come from the original Python tool (see golden/README.md).
"""
import json
import sqlite3
from pathlib import Path

HERE = Path(__file__).resolve().parent


def build(case, sql, rules):
    out = HERE / case
    out.mkdir(exist_ok=True)
    db = out / "input.db"
    db.unlink(missing_ok=True)
    conn = sqlite3.connect(db)
    conn.executescript(sql)
    conn.commit()
    conn.close()
    (out / "rules.json").write_text(json.dumps(rules, indent=2) + "\n", encoding="utf-8", newline="\n")


CLEAN_SQL = """
CREATE TABLE units(code TEXT PRIMARY KEY, label TEXT);
INSERT INTO units VALUES('EA','Each'),('CS','Case');
CREATE TABLE parts(part_id INTEGER PRIMARY KEY, sku TEXT, uom TEXT, cost REAL, made TEXT);
INSERT INTO parts VALUES
 (1,'DEMO-1001','EA',1.25,'2026-03-01'),(2,'DEMO-1002','CS',10.0,'2026-03-02'),
 (3,'DEMO-1003','EA',0.5,'2026-03-03'),(4,'DEMO-1004','CS',7.75,'2026-03-04');
CREATE TABLE moves(move_id INTEGER PRIMARY KEY, part_id INTEGER, qty INTEGER,
  start_date TEXT, end_date TEXT, status TEXT, ref TEXT);
INSERT INTO moves VALUES
 (1,1,5,'2026-03-10','2026-03-11','OPEN','R-0001'),
 (2,2,1,'2026-03-10','2026-03-10','DONE','R-0002'),
 (3,3,12,'2026-03-11','2026-03-15','OPEN','R-0003'),
 (4,4,3,'2026-03-12','2026-03-20','DONE','R-0004'),
 (5,1,8,'2026-03-13','2026-03-14','DONE','R-0005');
"""

CLEAN_RULES = {
    "as_of": "2026-03-31",
    "tables": {
        "parts": {
            "pk": "part_id", "required": ["sku", "uom"], "text_columns": ["sku"],
            "duplicate_key": ["sku"], "codes": {"uom": {"table": "units", "column": "code"}},
            "formats": {"made": "@date", "sku": "^DEMO-\\d{4}$"},
            "ranges": {"cost": {"min": 0.01, "max": 100}}, "mixed_types": ["cost"],
            "freshness": {"column": "made", "max_age_days": 60}},
        "moves": {
            "pk": "move_id", "required": ["start_date"], "optional": ["ref"],
            "codes": {"status": ["OPEN", "DONE"]}, "ranges": {"qty": {"min": 1}},
            "freshness": {"column": "end_date", "max_age_days": 30}},
    },
    "relations": [{"child": "moves.part_id", "parent": "parts.part_id", "expect_children": True}],
    "date_order": [{"table": "moves", "first": "start_date", "second": "end_date"}],
}

EDGE_SQL = """
CREATE TABLE vendors(code TEXT PRIMARY KEY, name TEXT, region, note TEXT, score, seen TEXT);
INSERT INTO vendors VALUES
 ('V-01','Demo Widgets Inc.','N','ok',1,'2026-06-01T10:00:00'),
 ('V-02','DEMO WIDGETS, INC','N','n/a',2.5,'2026-05-01'),
 ('V-03','Demo Widgets Inc.','S','  TBD ',3,'garbage'),
 ('V-04',NULL,'S','',NULL,NULL),
 ('V-05','  ','E','?','x','2026-04-01 08:00'),
 ('V-06','Zed Corp','E','fine',4,'2026-04-02'),
 ('V-07','Zed Corp','E',NULL,'y',NULL),
 ('Vé-08','Café Société Ltd','W','unknown',5,NULL),
 ('Vé-09','CAFÉ SOCIÉTÉ','W','-',6,NULL);
CREATE TABLE lots(lot_no REAL PRIMARY KEY, vendor TEXT, made TEXT, used TEXT, grams, kind);
INSERT INTO lots VALUES
 (1.5,'V-01','2026-01-02','2026-01-01',' 7 ',1),
 (2.0,'V-02','2026-01-01','2026-01-01','1_000',1.0),
 (3.25,'V-99','bad','2026-01-01','inf','1'),
 (4.0,NULL,'2026-01-01',NULL,-3,'A'),
 (5.5,'v-01','2026-02-30','2026-03-01','abc',2),
 (6.0,'V-03','2026-03-01','2026-02-01',12.5,'B');
CREATE TABLE notes(body TEXT, tag);
INSERT INTO notes VALUES('alpha',1),(NULL,'x'),('',2),('gamma',NULL);
CREATE TABLE stale(d TEXT);
INSERT INTO stale VALUES('not a date'),('2026/01/01');
"""

EDGE_RULES = {
    "as_of": "2026-06-30",
    "tables": {
        "vendors": {
            "pk": "code", "required": ["name"], "optional": ["note"], "text_columns": ["note"],
            "duplicate_key": ["name"], "codes": {"region": ["N", "S", "E"]},
            "formats": {"code": "V\\w?-\\d+"}, "ranges": {"score": {"min": 2, "max": 5}},
            "mixed_types": ["score"], "freshness": {"column": "seen", "max_age_days": 29}},
        "lots": {
            "pk": "lot_no", "duplicate_key": ["kind"], "codes": {"kind": [1, "A"]},
            "formats": {"made": "@date"}, "ranges": {"grams": {"min": 0, "max": 999.5}},
            "mixed_types": ["kind"]},
        "notes": {"required": ["body"], "optional": ["tag"], "mixed_types": ["tag"]},
        "stale": {"freshness": {"column": "d", "max_age_days": 365}},
    },
    "relations": [
        {"child": "lots.vendor", "parent": "vendors.code", "expect_children": True},
    ],
    "date_order": [{"table": "lots", "first": "made", "second": "used"}],
    "weights": {"DQ005": 5, "DQ001.optional": 2, "DQ011": 4},
}

if __name__ == "__main__":
    build("clean", CLEAN_SQL, CLEAN_RULES)
    build("edge", EDGE_SQL, EDGE_RULES)
    print("Wrote golden/clean and golden/edge inputs")
