#!/usr/bin/env python3
"""Aggregate per-entry preflights. No source XML, filenames or script text in output."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--binary", default="target/debug/cheat-star")
parser.add_argument("--appimage", action="store_true")
parser.add_argument("tables", type=Path, nargs="+")
args = parser.parse_args()
command = [args.binary] + (["--appimage-extract-and-run"] if args.appimage else [])
totals = Counter()
families = Counter()
tables = []
for path in args.tables:
    report = json.loads(subprocess.check_output([*command, "--capabilities", path]))
    assert report["executed"] is False
    version = report["version"]
    counts = Counter()
    for i, row in enumerate(report["entries"]):
        assert i == row["entry"]
        assert row["copy_reopen"] == "passed_in_memory"
        assert row["activation"] in ("not_tested", "not_applicable")
        counts["entries"] += 1
        families[row["family"]] += 1
        counts[row["capability"]["status"]] += 1
        if row.get("local_data", {}).get("status") == "prepared":
            counts["local_prepared"] += 1
        if row["compilation"] == "passed":
            counts["compiled_entries"] += 1
        elif row["compilation"] == "failed":
            counts["compile_failures"] += 1
    totals.update(counts)
    tables.append(dict(sha256=hashlib.sha256(path.read_bytes()).hexdigest(), counts=counts))
print(json.dumps(dict(version=version, executed=False, totals=totals, families=families, tables=tables), indent=2, sort_keys=True))
