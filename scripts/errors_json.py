#!/usr/bin/env python3
"""Generate errors.json from the ContractError enum in src/errors.rs.

Each variant must carry `///` doc comments: a description, then a line
starting with `User message:`.

  python3 scripts/errors_json.py          # write errors.json
  python3 scripts/errors_json.py --check  # fail if errors.json is stale
  python3 scripts/errors_json.py --lock   # write/check errors.lock.json
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src" / "errors.rs"
SRC_DIR = ROOT / "src"
OUT = ROOT / "errors.json"
LOCK = ROOT / "errors.lock.json"
README = ROOT / "README.md"
TS_OUT = ROOT / "clients" / "ts-e2e" / "src" / "errors.ts"
USER_PREFIX = "User message:"
ACTION_PREFIX = "Action:"
RETRYABLE_PREFIX = "Retryable:"

VARIANT = re.compile(r"^\s*([A-Z][A-Za-z0-9]*)\s*=\s*(\d+)\s*,?\s*$")
README_ROW = re.compile(r"^\|\s*(\d+)\s*\|\s*`?([A-Z][A-Za-z0-9]*)`?\s*\|")
TS_ENTRY = re.compile(r"^\s*([A-Z][A-Za-z0-9]*)\s*:\s*(\d+)\s*,?\s*$")
REFERENCE = re.compile(r"ContractError::([A-Za-z][A-Za-z0-9]*)")


def parse(text):
    body = text.split("pub enum ContractError", 1)[1]
    body = body[body.index("{") + 1 : body.index("}")]
    errors, docs = [], []
    for line in body.splitlines():
        stripped = line.strip()
        if stripped.startswith("///"):
            docs.append(stripped[3:].strip())
            continue
        match = VARIANT.match(line)
        if not match:
            continue
        name, code = match.group(1), int(match.group(2))
        description = " ".join(d for d in docs if d and not d.startswith(USER_PREFIX))
        user = [d[len(USER_PREFIX) :].strip() for d in docs if d.startswith(USER_PREFIX)]
        if not description or not user or not user[0]:
            raise ValueError(
                f"{name}: needs a doc comment description and a '{USER_PREFIX}' line"
            )
        entry = {"code": code, "name": name, "description": description, "user_message": user[0]}
        actions = [d[len(ACTION_PREFIX):].strip() for d in docs if d.startswith(ACTION_PREFIX)]
        retries = [d[len(RETRYABLE_PREFIX):].strip() for d in docs if d.startswith(RETRYABLE_PREFIX)]
        if actions: entry["action"] = actions[0]
        if retries: entry["retryable"] = retries[0]
        errors.append(entry)
        docs = []
    if not errors:
        raise ValueError("no ContractError variants found")
    return errors


def check_references(errors):
    """Fail when src/ references a ContractError variant that is not defined."""
    defined = {entry["name"] for entry in errors}
    missing = {}
    for path in sorted(SRC_DIR.rglob("*.rs")):
        text = path.read_text()
        for match in REFERENCE.finditer(text):
            name = match.group(1)
            if name not in defined:
                missing.setdefault(name, set()).add(str(path.relative_to(ROOT)))
    if missing:
        details = "; ".join(
            f"ContractError::{name} (referenced in {', '.join(sorted(paths))})"
            for name, paths in sorted(missing.items())
        )
        raise ValueError(f"undefined ContractError variant(s) referenced: {details}")


ERRORS_JSON = OUT
TS_MAP = TS_OUT
ERRORS_BEGIN = "<!-- BEGIN GENERATED:errors -->"
ERRORS_END = "<!-- END GENERATED:errors -->"


def referenced_variants(source):
    """Return the set of ContractError variants referenced in Rust source."""
    return set(REFERENCE.findall(source))


def render_json(errors):
    return render(errors)


def render_errors_block(errors):
    rows = ["| Code | Error | Code | Error |", "| --- | --- | --- | --- |"]
    ordered = sorted(errors, key=lambda e: e["code"])
    for i in range(0, len(ordered), 2):
        left = ordered[i]
        right = ordered[i + 1] if i + 1 < len(ordered) else None
        left_cell = f"`{left['name']}`"
        right_cell = f"`{right['name']}`" if right else ""
        right_code = str(right["code"]) if right else ""
        rows.append(
            f"| {left['code']} | {left_cell} | {right_code} | {right_cell} |"
        )
    return "\n".join(rows)


def render_readme(errors):
    text = README.read_text()
    pattern = re.compile(
        re.escape(ERRORS_BEGIN) + r".*?" + re.escape(ERRORS_END), re.DOTALL
    )
    replacement = f"{ERRORS_BEGIN}\n{render_errors_block(errors)}\n{ERRORS_END}"
    if not pattern.search(text):
        raise ValueError("README.md is missing the generated errors markers")
    return pattern.sub(lambda _m: replacement, text, count=1)


def render_ts(errors):
    text = TS_MAP.read_text()
    start = text.index("export const ErrorCode = {")
    body_start = start + len("export const ErrorCode = {")
    end = text.index("} as const;", body_start)
    entries = "\n" + "".join(
        f"  {e['name']}: {e['code']},\n" for e in sorted(errors, key=lambda e: e["code"])
    )
    return text[:body_start] + entries + text[end:]


def render(errors):
    return json.dumps(errors, indent=2) + "\n"


def render_lock(errors):
    lock = {e["name"]: e["code"] for e in sorted(errors, key=lambda e: e["code"])}
    return json.dumps(lock, indent=2) + "\n"


def check_lock(errors, existing):
    """Enforce the append-only rule against an existing lock mapping.

    Returns a list of human-readable violations (empty when valid).
    """
    if isinstance(errors, list) and isinstance(existing, dict):
        current = {e["name"]: e["code"] for e in errors}
        existing = dict(existing)
    else:
        old = errors if isinstance(errors, dict) else {e["name"]: e["code"] for e in errors}
        current = existing if isinstance(existing, dict) else {e["name"]: e["code"] for e in existing}
        existing = dict(old)
    problems = []
    for name, code in existing.items():
        if name not in current:
            problems.append(f"{name} (code {code}) was deleted from ContractError")
        elif current[name] != code:
            problems.append(
                f"{name} changed code {code} -> {current[name]}; codes are append-only"
            )
    seen = {}
    for name, code in current.items():
        if code in seen and seen[code] != name:
            problems.append(f"code {code} is reused by {seen[code]} and {name}")
        seen[code] = name
    if existing:
        max_existing = max(existing.values())
        for name, code in current.items():
            if name not in existing and code <= max_existing:
                problems.append(
                    f"new error {name} uses code {code}; new errors must be appended "
                    f"above the current maximum ({max_existing})"
                )
    return problems


def parse_readme(text):
    """Extract (code, name) pairs from the README error-code table."""
    rows = []
    for line in text.splitlines():
        match = README_ROW.match(line.strip())
        if match:
            rows.append((int(match.group(1)), match.group(2)))
    return rows


def parse_ts(text):
    """Extract (code, name) pairs from the TS error map."""
    rows = []
    for line in text.splitlines():
        match = TS_ENTRY.match(line)
        if match:
            rows.append((int(match.group(1)), match.group(2)))
    return rows


def check_sources(errors):
    """Verify errors.json, the README table and the TS map agree with the source."""
    problems = []
    expected = render(errors)
    if not OUT.exists() or OUT.read_text() != expected:
        problems.append("errors.json is stale; run: python3 scripts/errors_json.py")
    if not README.exists():
        problems.append("README.md is missing")
    else:
        readme = README.read_text()
        try:
            rendered_readme = render_readme(errors)
        except ValueError as exc:
            problems.append(str(exc))
        else:
            if rendered_readme != readme:
                problems.append(
                    "README.md error-code table disagrees with src/errors.rs; "
                    "run: python3 scripts/errors_json.py"
                )
    if not TS_OUT.exists():
        problems.append(f"{TS_OUT.relative_to(ROOT)} is missing")
    else:
        try:
            rendered_ts = render_ts(errors)
        except ValueError as exc:
            problems.append(str(exc))
        else:
            if rendered_ts != TS_OUT.read_text():
                problems.append(
                    f"{TS_OUT.relative_to(ROOT)} disagrees with src/errors.rs; "
                    "run: python3 scripts/errors_json.py"
                )
    return problems


def main(argv):
    try:
        errors = parse(SRC.read_text())
        check_references(errors)
        expected = render(errors)
    except ValueError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
    if "--lock" in argv:
        expected = render_lock(errors)
        if "--check" in argv:
            if not LOCK.exists():
                print("errors.lock.json is missing; run: python3 scripts/errors_json.py --lock", file=sys.stderr)
                return 1
            existing = json.loads(LOCK.read_text())
            problems = check_lock(errors, existing)
            if problems:
                for problem in problems:
                    print(f"error: {problem}", file=sys.stderr)
                return 1
            if LOCK.read_text() != expected:
                print("errors.lock.json is stale; run: python3 scripts/errors_json.py --lock", file=sys.stderr)
                return 1
            return 0
        existing = json.loads(LOCK.read_text()) if LOCK.exists() else {}
        problems = check_lock(errors, existing)
        if problems:
            for problem in problems:
                print(f"error: {problem}", file=sys.stderr)
            return 1
        LOCK.write_text(expected)
        return 0
    if "--check" in argv:
        problems = check_sources(errors)
        if problems:
            for problem in problems:
                print(f"error: {problem}", file=sys.stderr)
            return 1
        return 0
    OUT.write_text(render(errors))
    README.write_text(render_readme(errors))
    TS_OUT.write_text(render_ts(errors))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
