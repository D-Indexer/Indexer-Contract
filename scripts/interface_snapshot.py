#!/usr/bin/env python3
"""Generate and diff a normalised snapshot of the contract interface.

The snapshot is produced from `stellar contract info interface --output json`
run against the optimized wasm, then normalised (sorted, stable key order) so
that diffs only reflect real interface changes. Standard library only.

Usage:
  scripts/interface_snapshot.py generate --wasm <path> --out interface.snapshot.json
  scripts/interface_snapshot.py diff --base <old.json> --head <new.json> [--breaking-ok]
  scripts/interface_snapshot.py check-readme --snapshot <snapshot.json> --readme README.md

`diff` classifies every change as additive or breaking and exits non-zero when a
breaking change is found and `--breaking-ok` is not passed.

Breaking changes:
  - removed function, struct, enum, error enum, event, or type alias
  - removed or reordered function parameter, changed parameter name/type
  - changed return type, added a required parameter
  - removed struct field, changed field type, reordered fields
  - removed enum variant, changed variant value
  - removed error variant, changed error code
  - removed union case, changed union case payload
  - removed event field, changed event field type, reordered event fields
  - changed event topics or event data format
Additive changes:
  - new function, struct, enum, error enum, event, type alias
  - new struct field appended at the end
  - new enum variant appended at the end
  - new error variant appended at the end
  - new event field appended at the end
"""
import argparse
import json
import pathlib
import subprocess
import sys

SNAPSHOT_VERSION = 1


# `ScSpecEntry` JSON key -> snapshot section.
SPEC_SECTIONS = {
    "function_v0": "functions",
    "udt_struct_v0": "structs",
    "udt_union_v0": "unions",
    "udt_enum_v0": "enums",
    "udt_error_enum_v0": "error_enums",
    "event_v0": "events",
}


def from_spec_entries(entries: list) -> dict:
    """Group the CLI's flat `ScSpecEntry` array into the sections used here.

    An unknown entry kind is an error: dropping it would hide an interface
    change introduced by a newer SDK or CLI.
    """
    raw: dict = {section: [] for section in SPEC_SECTIONS.values()}
    for entry in entries:
        for kind, value in entry.items():
            if kind not in SPEC_SECTIONS:
                raise ValueError(f"unknown contract spec entry kind: {kind}")
            item = dict(value)
            if kind == "function_v0":
                item["outputs"] = [{"type": t} for t in value.get("outputs") or []]
            elif kind == "event_v0":
                item["fields"] = value.get("params")
            elif kind == "udt_union_v0":
                item["cases"] = [
                    {"name": case.get("name"), "type": case.get("type") or []}
                    for wrapped in value.get("cases") or []
                    for case in wrapped.values()
                ]
            raw[SPEC_SECTIONS[kind]].append(item)
    return raw


def run_interface(wasm: pathlib.Path) -> dict:
    proc = subprocess.run(
        ["stellar", "contract", "info", "interface", "--wasm", str(wasm), "--output", "json"],
        check=True,
        capture_output=True,
        text=True,
    )
    raw = json.loads(proc.stdout)
    return from_spec_entries(raw) if isinstance(raw, list) else raw


def _sorted_by_name(items):
    return sorted(items or [], key=lambda item: item.get("name", ""))


def find_duplicates(raw: dict) -> list:
    """Return a list of human-readable duplicate-name problems in a raw spec.

    Duplicate exported names (for example two `#[contractimpl]` methods with the
    same name, or two structs/enums/events sharing a name) make the exported
    contract spec undefined, so they are treated as hard errors.
    """
    problems: list = []
    sections = (
        ("function", "functions"),
        ("struct", "structs"),
        ("union", "unions"),
        ("enum", "enums"),
        ("error enum", "error_enums"),
        ("event", "events"),
        ("type alias", "type_aliases"),
    )
    for kind, key in sections:
        seen: dict = {}
        for item in raw.get(key) or []:
            name = item.get("name")
            seen[name] = seen.get(name, 0) + 1
        for name, count in sorted(seen.items(), key=lambda kv: str(kv[0])):
            if count > 1:
                problems.append(f"duplicate {kind} `{name}` exported {count} times")
    return problems


def _normalise_function(fn: dict) -> dict:
    return {
        "name": fn.get("name"),
        "inputs": [
            {"name": arg.get("name"), "type": arg.get("type")}
            for arg in fn.get("inputs") or fn.get("args") or []
        ],
        "outputs": [
            {"type": out.get("type")} for out in fn.get("outputs") or []
        ],
        "doc": fn.get("doc") or "",
    }


def _normalise_struct(item: dict) -> dict:
    return {
        "name": item.get("name"),
        "fields": [
            {"name": f.get("name"), "type": f.get("type")} for f in item.get("fields") or []
        ],
        "doc": item.get("doc") or "",
    }


def _normalise_enum(item: dict) -> dict:
    return {
        "name": item.get("name"),
        "cases": [
            {"name": c.get("name"), "value": c.get("value")} for c in item.get("cases") or []
        ],
        "doc": item.get("doc") or "",
    }


def _normalise_error(item: dict) -> dict:
    return {
        "name": item.get("name"),
        "cases": [
            {"name": c.get("name"), "value": c.get("value")} for c in item.get("cases") or []
        ],
        "doc": item.get("doc") or "",
    }


def _normalise_union(item: dict) -> dict:
    return {
        "name": item.get("name"),
        "cases": [
            {"name": c.get("name"), "type": c.get("type")} for c in item.get("cases") or []
        ],
        "doc": item.get("doc") or "",
    }


def _normalise_event(item: dict) -> dict:
    return {
        "name": item.get("name"),
        "prefix_topics": item.get("prefix_topics") or [],
        "data_format": item.get("data_format"),
        "fields": [
            {"name": f.get("name"), "type": f.get("type"), "location": f.get("location")}
            for f in item.get("fields") or []
        ],
        "doc": item.get("doc") or "",
    }


def _normalise_alias(item: dict) -> dict:
    return {"name": item.get("name"), "type": item.get("type"), "doc": item.get("doc") or ""}


def normalise(raw: dict) -> dict:
    """Return a deterministic, sorted snapshot of the interface."""
    return {
        "snapshot_version": SNAPSHOT_VERSION,
        "functions": [
            _normalise_function(fn) for fn in _sorted_by_name(raw.get("functions"))
        ],
        "structs": [_normalise_struct(s) for s in _sorted_by_name(raw.get("structs"))],
        "unions": [_normalise_union(u) for u in _sorted_by_name(raw.get("unions"))],
        "enums": [_normalise_enum(e) for e in _sorted_by_name(raw.get("enums"))],
        "error_enums": [
            _normalise_error(e) for e in _sorted_by_name(raw.get("error_enums"))
        ],
        "events": [_normalise_event(e) for e in _sorted_by_name(raw.get("events"))],
        "type_aliases": [
            _normalise_alias(a) for a in _sorted_by_name(raw.get("type_aliases"))
        ],
    }


def _index(items):
    return {item["name"]: item for item in items or []}


def _diff_ordered_fields(kind: str, name: str, base: list, head: list, changes: list) -> None:
    """Compare ordered field/case lists; appends are additive, the rest breaking."""
    base_names = [f["name"] for f in base]
    head_names = [f["name"] for f in head]
    head_by_name = _index(head)
    base_by_name = _index(base)

    for field in base:
        if field["name"] not in head_by_name:
            changes.append(("breaking", f"{kind} `{name}`: removed field `{field['name']}`"))
        elif head_by_name[field["name"]] != field:
            changes.append(
                ("breaking", f"{kind} `{name}`: changed field `{field['name']}`"
                 f" ({field} -> {head_by_name[field['name']]})")
            )
        elif field["name"] not in head_names:
            changes.append(("breaking", f"{kind} `{name}`: removed field `{field['name']}`"))

    common_base = [n for n in base_names if n in head_by_name]
    common_head = [n for n in head_names if n in base_by_name]
    if common_base != common_head:
        changes.append(
            ("breaking", f"{kind} `{name}`: reordered fields ({common_base} -> {common_head})")
        )

    for field in head:
        if field["name"] not in base_by_name:
            if base_names and head_names.index(field["name"]) < len(base_names):
                changes.append(
                    ("breaking", f"{kind} `{name}`: inserted field `{field['name']}` before the end")
                )
            else:
                changes.append(("additive", f"{kind} `{name}`: added field `{field['name']}`"))


def _diff_named(kind: str, base: list, head: list, changes: list, compare) -> None:
    base_by_name = _index(base)
    head_by_name = _index(head)
    for name, item in base_by_name.items():
        if name not in head_by_name:
            changes.append(("breaking", f"{kind} `{name}`: removed"))
        else:
            compare(kind, name, item, head_by_name[name], changes)
    for name in head_by_name:
        if name not in base_by_name:
            changes.append(("additive", f"{kind} `{name}`: added"))


def _compare_function(kind, name, base, head, changes):
    base_inputs = base["inputs"]
    head_inputs = head["inputs"]
    if len(head_inputs) < len(base_inputs):
        changes.append(("breaking", f"function `{name}`: removed parameters"))
    elif len(head_inputs) > len(base_inputs):
        changes.append(("breaking", f"function `{name}`: added required parameters"))
    for old, new in zip(base_inputs, head_inputs):
        if old != new:
            changes.append(
                ("breaking", f"function `{name}`: parameter changed ({old} -> {new})")
            )
    if base["outputs"] != head["outputs"]:
        changes.append(
            ("breaking", f"function `{name}`: return type changed"
             f" ({base['outputs']} -> {head['outputs']})")
        )


def _compare_struct(kind, name, base, head, changes):
    _diff_ordered_fields("struct", name, base["fields"], head["fields"], changes)


def _compare_enum(kind, name, base, head, changes):
    _diff_ordered_fields("enum", name, base["cases"], head["cases"], changes)


def _compare_union(kind, name, base, head, changes):
    _diff_ordered_fields("union", name, base["cases"], head["cases"], changes)


def _compare_error(kind, name, base, head, changes):
    _diff_ordered_fields("error enum", name, base["cases"], head["cases"], changes)


def _compare_event(kind, name, base, head, changes):
    for key in ("prefix_topics", "data_format"):
        if base.get(key) != head.get(key):
            changes.append(
                ("breaking", f"event `{name}`: {key} changed ({base.get(key)} -> {head.get(key)})")
            )
    _diff_ordered_fields("event", name, base["fields"], head["fields"], changes)


def _compare_alias(kind, name, base, head, changes):
    if base["type"] != head["type"]:
        changes.append(
            ("breaking", f"type alias `{name}`: changed ({base['type']} -> {head['type']})")
        )


def diff(base: dict, head: dict) -> list:
    changes: list = []
    _diff_named("function", base.get("functions"), head.get("functions"), changes, _compare_function)
    _diff_named("struct", base.get("structs"), head.get("structs"), changes, _compare_struct)
    _diff_named("union", base.get("unions"), head.get("unions"), changes, _compare_union)
    _diff_named("enum", base.get("enums"), head.get("enums"), changes, _compare_enum)
    _diff_named("error enum", base.get("error_enums"), head.get("error_enums"), changes, _compare_error)
    _diff_named("event", base.get("events"), head.get("events"), changes, _compare_event)
    _diff_named("type alias", base.get("type_aliases"), head.get("type_aliases"), changes, _compare_alias)
    return changes


def cmd_generate(args) -> int:
    raw = run_interface(pathlib.Path(args.wasm))
    duplicates = find_duplicates(raw)
    if duplicates:
        for problem in duplicates:
            print(f"ERROR: {problem}", file=sys.stderr)
        print(
            f"\n{len(duplicates)} duplicate exported name(s) in the contract interface. "
            "Remove the duplicate definitions (e.g. duplicate `#[contractimpl]` methods).",
            file=sys.stderr,
        )
        return 1
    snapshot = normalise(raw)
    out = pathlib.Path(args.out)
    out.write_text(json.dumps(snapshot, indent=2, sort_keys=True) + "\n")
    print(f"wrote {out}")
    return 0


def _readme_function_names(readme_text: str) -> list:
    """Extract function names from markdown tables in the README.

    A row is treated as a function row when its first cell is a backticked
    identifier that looks like a contract entry point (snake_case, no spaces).
    """
    names = []
    for line in readme_text.splitlines():
        stripped = line.strip()
        if not stripped.startswith("|"):
            continue
        cells = [cell.strip() for cell in stripped.strip("|").split("|")]
        if not cells:
            continue
        first = cells[0]
        if len(first) < 3 or not (first.startswith("`") and first.endswith("`")):
            continue
        candidate = first[1:-1].strip()
        if not candidate or "(" in candidate or " " in candidate:
            continue
        if not all(ch.isalnum() or ch == "_" for ch in candidate):
            continue
        if candidate.isdigit():
            continue
        names.append(candidate)
    return names


def cmd_check_readme(args) -> int:
    snapshot = json.loads(pathlib.Path(args.snapshot).read_text())
    readme_text = pathlib.Path(args.readme).read_text()
    exported = {fn["name"] for fn in snapshot.get("functions") or []}
    documented = _readme_function_names(readme_text)
    missing = sorted({name for name in documented if name not in exported})
    if missing:
        for name in missing:
            print(f"documented in README but not exported: {name}", file=sys.stderr)
        print(
            f"\n{len(missing)} README function(s) are missing from the exported interface.",
            file=sys.stderr,
        )
        return 1
    print(f"all {len(set(documented))} documented README functions are exported")
    return 0


def cmd_diff(args) -> int:
    base = json.loads(pathlib.Path(args.base).read_text())
    head = json.loads(pathlib.Path(args.head).read_text())

    duplicate_problems = find_duplicates(base) + find_duplicates(head)
    if duplicate_problems:
        for problem in duplicate_problems:
            print(f"ERROR: {problem}", file=sys.stderr)
        print(
            "\nDuplicate exported names found in a snapshot; the interface spec is undefined.",
            file=sys.stderr,
        )
        return 1

    changes = diff(base, head)

    breaking = [msg for kind, msg in changes if kind == "breaking"]
    additive = [msg for kind, msg in changes if kind == "additive"]

    for msg in additive:
        print(f"additive: {msg}")
    for msg in breaking:
        print(f"BREAKING: {msg}")

    if not changes:
        print("interface unchanged")
        return 0
    if breaking and not args.breaking_ok:
        print(
            f"\n{len(breaking)} breaking change(s) detected. "
            "Add the `breaking-change` label to the PR to allow this.",
            file=sys.stderr,
        )
        return 1
    if breaking:
        print(f"\n{len(breaking)} breaking change(s) allowed by the `breaking-change` label.")
    return 0


def cmd_check_duplicates(args) -> int:
    snapshot = json.loads(pathlib.Path(args.snapshot).read_text())
    problems = find_duplicates(snapshot)
    if problems:
        for problem in problems:
            print(f"ERROR: {problem}", file=sys.stderr)
        return 1
    print("no duplicate exported names")
    return 0


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)

    gen = sub.add_parser("generate", help="generate a normalised interface snapshot")
    gen.add_argument("--wasm", required=True)
    gen.add_argument("--out", default="interface.snapshot.json")
    gen.set_defaults(func=cmd_generate)

    dif = sub.add_parser("diff", help="classify the diff between two snapshots")
    dif.add_argument("--base", required=True)
    dif.add_argument("--head", required=True)
    dif.add_argument("--breaking-ok", action="store_true")
    dif.set_defaults(func=cmd_diff)

    chk = sub.add_parser(
        "check-duplicates",
        help="fail when a snapshot contains duplicate exported names",
    )
    chk.add_argument("--snapshot", required=True)
    chk.set_defaults(func=cmd_check_duplicates)

    readme = sub.add_parser(
        "check-readme",
        help="verify every function documented in the README is exported",
    )
    readme.add_argument("--snapshot", required=True)
    readme.add_argument("--readme", default="README.md")
    readme.set_defaults(func=cmd_check_readme)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
