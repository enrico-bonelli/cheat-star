#!/usr/bin/env python3
"""Collect comparable offline coverage metrics without executing table scripts."""
import argparse
from collections import Counter
import hashlib
import json
from pathlib import Path
import subprocess


def summarize_allocations(rows):
    reviews = [row["allocation_review"] for row in rows if "allocation_review" in row]
    locals_ = [item for review in reviews for item in review["locals"]]
    return dict(
        records=len(reviews),
        classes=Counter(review["class"] for review in reviews),
        next_blockers=Counter(review["next_blocker"]["operation"] for review in reviews
                              if review["next_blocker"]),
        invalid_first=sum(not review["first_declaration_valid"] for review in reviews),
        local_declarations=len(locals_),
        declared_bytes=sum(item["bytes"] for item in locals_),
        explicit_releases=sum(item["dealloc_line"] is not None for item in locals_),
        data_rows=sum(review["data_rows"] for review in reviews),
        unplaced_rows=sum(review["unplaced_rows"] for review in reviews),
        out_of_bounds_rows=sum(review["out_of_bounds_rows"] for review in reviews),
    )


def summarize_local_api(tables):
    # The same name can be assigned in one root and unresolved in another.
    calls = Counter()
    affected = Counter()
    names = {}
    elsewhere = Counter()
    records = with_calls = 0
    for table in tables:
        for row in table["mixed_check"]["records"]:
            if "local_api" not in row:
                continue
            api = row["local_api"]
            records += 1
            with_calls += int(api["calls"] > 0)
            modes = set()
            for group in api["globals"]:
                mode, name, count = group["availability"], group["name"], group["calls"]
                modes.add(mode)
                calls[mode] += count
                names.setdefault(mode, Counter())[name] += count
            affected.update(sorted(modes))
        elsewhere.update(table["local_assigned_elsewhere"])
    return dict(records=records, with_calls=with_calls, calls=sum(calls.values()),
                available_calls=sum(calls[k] for k in ("offline", "virtual", "local_data")),
                calls_by_mode=calls, records_by_mode=affected, globals_by_mode=names,
                assigned_elsewhere=elsewhere)


def summarize_mixed(tables):
    # Count one first finding per record. Hotkey totals count bindings instead.
    rows = [r for t in tables for r in t["mixed_check"]["records"]]
    partial = [r for r in rows if r["static_finding"]]
    models = [r["local_model"] for r in rows if "local_model" in r]
    ready = [model for model in models if model["status"] == "ready"]
    local_rows = [r for r in rows if "local_preflight" in r]
    local = [r["local_preflight"] for r in local_rows]

    def operations(records):
        return Counter(r["preflight"]["finding"]["operation"] for r in records
                       if r["preflight"]["status"] == "aa_rejected")

    return dict(
        allocations=summarize_allocations(rows),
        local_api=summarize_local_api(tables),
        local_preflight=dict(
            checked=len(local),
            prepared_lua_blocks=sum(r["lua_blocks"] for r in local_rows
                                    if r["local_preflight"]["status"] == "prepared"),
            statuses=Counter(p["status"] for p in local),
            lua_errors=Counter(p["finding"]["code"] for p in local if p["status"] == "lua_error"),
        ),
        local_models=dict(
            candidates=len(models),
            ready=len(ready),
            rejections=Counter(m["code"] for m in models if m["status"] == "rejected"),
            declared_bytes=sum(m["declared_bytes"] for m in ready),
            initialized_bytes=sum(m["initialized_bytes"] for m in ready),
            exports=sum(len(m["exports"]) for m in ready),
            integer_values=sum(m["integer_values"] for m in ready),
            float_values=sum(m["float_values"] for m in ready),
        ),
        statuses=Counter(r["preflight"]["status"] for r in rows),
        first_static_operations=Counter(r["static_finding"]["operation"] for r in partial),
        first_aa_rejections=operations(rows),
        partial_first_aa_rejections=operations(partial),
        partial_rejected_earlier=sum(
            r["preflight"]["status"] == "aa_rejected"
            and r["preflight"]["finding"]["line"] < r["static_finding"]["line"]
            for r in partial
        ),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/cheat-star"))
    parser.add_argument("--appimage", action="store_true", help="Extract and run the supplied AppImage")
    parser.add_argument("tables", type=Path, nargs="+")
    args = parser.parse_args()
    command = [str(args.binary.resolve())]
    if args.appimage:
        command.append("--appimage-extract-and-run")

    def check(flag, path, *options):
        result = subprocess.run([*command, flag, str(path), *options], stdout=subprocess.PIPE)
        # Syntax and AA diagnostics are valid reports with exit status 1.
        if result.returncode not in (0, 1) or not result.stdout:
            raise SystemExit(f"{flag} failed for {path}")
        return json.loads(result.stdout)

    version = subprocess.check_output([*command, "--version"], text=True).strip()
    tables = []
    unresolved = set()
    blockers = Counter()
    fingerprints = []
    for path in sorted(args.tables):
        lua = check("--audit-lua", path)
        aa = check("--check-aa", path)
        keys = check("--check-hotkeys", path)
        mixed = check("--check-mixed", path, "--local-data")
        extra = 0
        assigned = {g["name"] for g in lua["globals"] if g["availability"] == "table_assigned"}
        elsewhere = Counter()
        for row in mixed["records"]:
            ready = row.get("local_model", {}).get("status") == "ready"
            if ready and row["preflight"]["status"] != "aa_rejected":
                raise SystemExit(f"Overlapping preflight groups for {path} at entry {row['entry']}")
            if ready != ("local_preflight" in row):
                raise SystemExit(f"Inconsistent local preflight for {path} at entry {row['entry']}")
            prepared = row.get("local_preflight", {}).get("status") == "prepared"
            if prepared != ("local_api" in row):
                raise SystemExit(f"Inconsistent local API inventory for {path} at entry {row['entry']}")
            if prepared:
                extra += 1
                api = row["local_api"]
                if api["calls"] != sum(g["calls"] for g in api["globals"]):
                    raise SystemExit(f"Inconsistent local API counts for {path} at entry {row['entry']}")
                for group in api["globals"]:
                    if group["availability"] == "unresolved" and group["name"] in assigned:
                        elsewhere[group["name"]] += group["calls"]
        if extra != mixed["local_prepared_records"]:
            raise SystemExit(f"Inconsistent local preflight count for {path}")
        expected = [r["entry"] for r in aa["records"] if r["mixed"]]
        if (expected != [r["entry"] for r in mixed["records"]]
                or mixed["partial_records"] != aa["mixed_partial_records"]):
            raise SystemExit(f"Inconsistent mixed record inventory for {path}")
        blockers.update(keys["aa_blockers"])
        unresolved.update(item["name"] for item in lua["globals"]
                          if item["availability"] == "unresolved")
        syntax = lua["syntax"]
        counts = dict(
            lua_chunks=syntax["table_chunks"] + syntax["embedded_chunks"],
            lua_errors=len(syntax["errors"]),
            direct_calls=lua["calls"],
            unresolved_calls=lua["unresolved_calls"],
            virtual_calls=lua["virtual_calls"],
            aa_records=len(aa["records"]),
            aa_errors=aa["errors"],
            aa_partial=aa["partial_records"],
            mixed=aa["mixed_records"],
            mixed_partial=aa["mixed_partial_records"],
            mixed_prepared=mixed["prepared_records"],
            mixed_local_prepared=extra,
            mixed_prepared_either=mixed["prepared_records"] + extra,
            hotkeys=keys["bindings"],
            prepared=keys["prepared"],
            duplicate_id_bindings=keys["ambiguous_bindings"],
        )
        fingerprints.append(hashlib.sha256(path.read_bytes()).digest())
        tables.append(dict(table=path.name, counts=counts, initializer_error=keys["initializer_error"],
                           aa_blockers=keys["aa_blockers"], mixed_check=mixed, local_assigned_elsewhere=elsewhere,
                           blocked=[{"entry": row["entry"], "selector": row["selector"],
                                     "bindings": row["bindings"], "error": row["error"],
                                     "aa_blocker": row.get("aa_blocker")}
                                    for row in keys["owners"] if row["error"]]))
    totals = {key: sum(row["counts"][key] for row in tables) for key in tables[0]["counts"]}
    print(json.dumps(dict(
        version=version,
        scope="Static and compile-only checks per table, mixed record and hotkey owner. No scripts executed or addresses verified.",
        corpus_sha256=hashlib.sha256(b"".join(sorted(fingerprints))).hexdigest(),
        aa_blockers=dict(sorted(blockers.items())),
        mixed_summary=summarize_mixed(tables),
        table_count=len(tables), totals=totals, unresolved_names=sorted(unresolved), tables=tables,
    ), indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
