#!/usr/bin/env python3
"""Enforce per-module mutation-score gates from a cargo-mutants report.

Usage:
    python3 scripts/mutation_gate.py --report-dir mutants.out

The report directory is produced by `cargo mutants --in-place=false` and
contains either `outcomes.json` or the plain-text outcome files
(`caught.txt`, `missed.txt`, `timeout.txt`, `unviable.txt`, `excluded.txt`).
Mutants are attributed to the source file in their scenario string.

Score = (caught + timeout + unviable + excluded) / total * 100.  A missed
mutant is a surviving mutant and reduces the score.  Missing or empty
reports and security-critical modules with no recorded mutants fail the gate.
"""

import argparse
import json
import os
import re
import sys

# Per-module minimum mutation scores (percent).  The two access-control /
# recovery modules are held at 100%: a surviving mutant there is a security
# regression, not a coverage metric to trade off.
DEFAULT_THRESHOLDS = {
    "src/recovery.rs": 100.0,
    "src/access_control.rs": 100.0,
    "src/economics.rs": 90.0,
    "src/pricing.rs": 90.0,
    "src/royalties.rs": 90.0,
    "src/identity_map.rs": 90.0,
}

MODULE_RE = re.compile(r"(?:^|[\s(\"'`])((?:src/)?[A-Za-z0-9_./-]+\.rs)(?=[:)'\"`\s]|$)")

TEXT_FILES = (
    ("caught.txt", "caught"),
    ("killed.txt", "caught"),
    ("missed.txt", "missed"),
    ("timeout.txt", "timeout"),
    ("unviable.txt", "unviable"),
    ("excluded.txt", "excluded"),
    ("skipped.txt", "excluded"),
)


def normalize_module(path):
    path = path.replace("\\", "/").strip()
    if path.startswith("./"):
        path = path[2:]
    if not path.startswith("src/"):
        path = "src/" + path
    return path


def find_module(text):
    match = MODULE_RE.search(str(text))
    if not match:
        return None
    return normalize_module(match.group(1))


def classify(status):
    """Map a cargo-mutants status string to a bucket."""
    value = str(status).strip().lower()
    if value in ("caught", "caught_mutant", "killed", "failure", "test_failure"):
        return "caught"
    if value in ("timeout", "timed_out"):
        return "timeout"
    if value in ("unviable", "compile_error"):
        return "unviable"
    if value in ("excluded", "skipped", "ignored"):
        return "excluded"
    if value in ("missed", "missed_mutant", "success", "survived", "survivor"):
        return "missed"
    # Defensive matching for enum variants with decorators/suffixes.
    if "unviable" in value:
        return "unviable"
    if "timeout" in value:
        return "timeout"
    if "excluded" in value or "skip" in value:
        return "excluded"
    if "caught" in value or "kill" in value:
        return "caught"
    if "miss" in value or "surviv" in value or "success" in value:
        return "missed"
    return None


def record_status(entry):
    """Extract a normalized status from a JSON outcome entry."""
    if isinstance(entry, str):
        return classify(entry)
    if not isinstance(entry, dict):
        return None
    for key in ("summary", "status", "outcome", "result", "kind"):
        value = entry.get(key)
        if isinstance(value, str):
            bucket = classify(value)
            if bucket:
                return bucket
        elif isinstance(value, dict):
            # e.g. {"result": {"Caught": {...}}}
            for nested_key in value:
                bucket = classify(nested_key)
                if bucket:
                    return bucket
            bucket = record_status(value)
            if bucket:
                return bucket
    # Nested outcome objects such as {"Caught": {...}} or {"Missed": {...}}.
    for key, value in entry.items():
        bucket = classify(key)
        if bucket:
            return bucket
        if isinstance(value, dict):
            bucket = record_status(value)
            if bucket:
                return bucket
    return None


def record_module(entry):
    """Extract the mutated source module from a JSON outcome entry."""
    if isinstance(entry, dict):
        for key in ("source_file", "file", "path", "module"):
            value = entry.get(key)
            if isinstance(value, str) and value.endswith(".rs"):
                return normalize_module(value)
        scenario = entry.get("scenario")
        if isinstance(scenario, dict):
            for key in ("source_file", "file", "path"):
                value = scenario.get(key)
                if isinstance(value, str) and value.endswith(".rs"):
                    return normalize_module(value)
            text = scenario.get("Mutant") or scenario.get("name") or scenario
            mod = find_module(text)
            if mod:
                return mod
        for key in ("scenario", "name", "description", "id"):
            value = entry.get(key)
            if isinstance(value, (str, dict)):
                mod = find_module(value)
                if mod:
                    return mod
    mod = find_module(entry)
    return mod


def flatten_outcomes(data):
    """Yield records from the various outcomes.json shapes cargo-mutants uses."""
    if isinstance(data, list):
        for item in data:
            yield item
    elif isinstance(data, dict):
        # {"mutants": [...]} / {"outcomes": [...]} / {"results": [...]}
        for key in ("mutants", "outcomes", "results", "entries"):
            value = data.get(key)
            if isinstance(value, (list, dict)):
                for item in flatten_outcomes(value):
                    yield item
                return
        # Category-keyed maps: {"caught": [...], "missed": [...]}
        recognized = False
        for key, value in data.items():
            if classify(key) and isinstance(value, list):
                recognized = True
                for item in value:
                    if isinstance(item, dict):
                        merged = dict(item)
                        merged.setdefault("status", key)
                        yield merged
                    else:
                        yield {"status": key, "scenario": str(item)}
        if recognized:
            return
        # Keyed by scenario id -> outcome object.
        for key, value in data.items():
            if isinstance(value, dict):
                mod = find_module(key) or record_module(value)
                bucket = record_status(value)
                if bucket:
                    yield {"scenario": key, "source_file": mod, "status": bucket}
            elif isinstance(value, str):
                bucket = classify(value)
                if bucket:
                    yield {"scenario": key, "status": bucket}


def load_from_json(path):
    with open(path, encoding="utf-8") as handle:
        raw = handle.read().strip()
    if not raw:
        return []
    try:
        data = json.loads(raw)
    except json.JSONDecodeError:
        # JSON Lines fallback.
        data = [json.loads(line) for line in raw.splitlines() if line.strip()]
    records = []
    for entry in flatten_outcomes(data):
        mod = record_module(entry)
        status = record_status(entry)
        if mod and status:
            records.append((mod, status))
    return records


def load_from_text(report_dir):
    records = []
    for filename, bucket in TEXT_FILES:
        path = os.path.join(report_dir, filename)
        if not os.path.isfile(path):
            continue
        with open(path, encoding="utf-8") as handle:
            for line in handle:
                line = line.strip()
                if not line:
                    continue
                mod = find_module(line)
                if mod:
                    records.append((mod, bucket))
    return records


def load_records(report_dir):
    outcomes = os.path.join(report_dir, "outcomes.json")
    if os.path.isfile(outcomes):
        records = load_from_json(outcomes)
        if records:
            return records, "outcomes.json"
    records = load_from_text(report_dir)
    return records, "text outcome files"


def summarize(records):
    modules = {}
    for module, status in records:
        bucket = modules.setdefault(
            module,
            {
                "caught": 0,
                "timeout": 0,
                "unviable": 0,
                "excluded": 0,
                "missed": 0,
            },
        )
        bucket[status] += 1
    for bucket in modules.values():
        resolved = (
            bucket["caught"]
            + bucket["timeout"]
            + bucket["unviable"]
            + bucket["excluded"]
        )
        total = resolved + bucket["missed"]
        bucket["score"] = (100.0 * resolved / total) if total else 0.0
        bucket["total"] = total
    return modules


def print_table(modules, thresholds):
    header = (
        "| Module | Total | Caught | Timeout | Unviable | Excluded | "
        "Missed | Score | Gate | Status |"
    )
    print(header)
    print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |")
    for module in sorted(modules):
        bucket = modules[module]
        threshold = thresholds.get(module)
        gate = f"{threshold:.0f}%" if threshold is not None else "-"
        if threshold is None:
            status = "report"
        elif bucket["score"] + 1e-9 >= threshold:
            status = "ok"
        else:
            status = "FAIL"
        print(
            f"| {module} | {bucket['total']} | {bucket['caught']} | "
            f"{bucket['timeout']} | {bucket['unviable']} | {bucket['excluded']} | "
            f"{bucket['missed']} | {bucket['score']:.1f}% | {gate} | {status} |"
        )
    for module, threshold in sorted(thresholds.items()):
        if module not in modules:
            print(
                f"| {module} | 0 | 0 | 0 | 0 | 0 | 0 | - | "
                f"{threshold:.0f}% | FAIL (missing) |"
            )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--report-dir",
        default="mutants.out",
        help="path to the cargo-mutants output directory",
    )
    parser.add_argument(
        "--allow-missing",
        action="store_true",
        help="do not fail when a gated module has no mutants in the report",
    )
    args = parser.parse_args(argv)

    if not os.path.isdir(args.report_dir):
        print(
            f"error: mutation report directory not found: {args.report_dir}",
            file=sys.stderr,
        )
        return 2

    records, source = load_records(args.report_dir)
    if not records:
        print(
            f"error: no mutation outcomes found in {args.report_dir} "
            "(looked for outcomes.json and text outcome files)",
            file=sys.stderr,
        )
        return 2

    modules = summarize(records)
    print(f"mutation report source: {source}")
    print_table(modules, DEFAULT_THRESHOLDS)

    failures = []
    for module, threshold in sorted(DEFAULT_THRESHOLDS.items()):
        bucket = modules.get(module)
        if bucket is None:
            if not args.allow_missing:
                failures.append(f"{module}: no mutants reported")
            continue
        if bucket["total"] == 0:
            if not args.allow_missing:
                failures.append(f"{module}: no mutants reported")
            continue
        if bucket["missed"] > 0 or bucket["score"] + 1e-9 < threshold:
            failures.append(
                f"{module}: score {bucket['score']:.1f}% "
                f"({bucket['missed']} missed) is below the {threshold:.0f}% gate"
            )

    if failures:
        for failure in failures:
            print(f"error: {failure}", file=sys.stderr)
        return 1
    print("ok: all gated modules meet their mutation-score thresholds")
    return 0


if __name__ == "__main__":
    sys.exit(main())
