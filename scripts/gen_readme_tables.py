#!/usr/bin/env python3
"""Generate the README "Public functions" and "Error codes" tables from the
contract spec embedded in the optimized wasm.

The contract spec (`contractspecv0`) is the authoritative source for function
names, argument types, doc comments and the error enum.  What the spec cannot
express -- the required signer, the event a function emits and the errors it
may return -- lives in `docs/functions.meta.yaml`.

Usage:
    python3 scripts/gen_readme_tables.py            # rewrite README.md
    python3 scripts/gen_readme_tables.py --check    # fail if README.md is stale
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Any

try:  # PyYAML is optional; fall back to a tiny parser for the meta file.
    import yaml  # type: ignore
except ImportError:  # pragma: no cover - exercised only without PyYAML
    yaml = None  # type: ignore


REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_README = REPO_ROOT / "README.md"
DEFAULT_META = REPO_ROOT / "docs" / "functions.meta.yaml"
DEFAULT_WASM = REPO_ROOT / "target" / "wasm32v1-none" / "release" / "contract.wasm"
DEFAULT_STORAGE = REPO_ROOT / "docs" / "STORAGE.md"
DEFAULT_STORAGE_TABLE = REPO_ROOT / "docs" / "storage.ttl.yaml"

FUNCTIONS_BEGIN = "<!-- BEGIN GENERATED:functions -->"
FUNCTIONS_END = "<!-- END GENERATED:functions -->"
ERRORS_BEGIN = "<!-- BEGIN GENERATED:errors -->"
ERRORS_END = "<!-- END GENERATED:errors -->"
TTL_BEGIN = "<!-- BEGIN GENERATED:ttl -->"
TTL_END = "<!-- END GENERATED:ttl -->"


class SpecError(RuntimeError):
    """Raised when the contract spec cannot be read or is malformed."""


class MetaError(RuntimeError):
    """Raised when docs/functions.meta.yaml is missing or inconsistent."""


# ---------------------------------------------------------------------------
# Spec loading
# ---------------------------------------------------------------------------


def _run_interface_command(wasm: Path) -> str:
    """Return the JSON interface for `wasm` via the stellar CLI."""
    cmd = [
        "stellar",
        "contract",
        "info",
        "interface",
        "--wasm",
        str(wasm),
        "--output",
        "json",
    ]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
    except FileNotFoundError as exc:  # pragma: no cover - depends on env
        raise SpecError(
            "`stellar` CLI not found; install stellar-cli or pass --spec-json"
        ) from exc
    if proc.returncode != 0:
        raise SpecError(
            f"`{' '.join(cmd)}` failed ({proc.returncode}): {proc.stderr.strip()}"
        )
    return proc.stdout


def load_spec_from_wasm(wasm: Path) -> dict[str, Any]:
    """Load the contract spec from the optimized wasm."""
    if not wasm.exists():
        raise SpecError(
            f"wasm not found at {wasm}; run `make build` first or pass --spec-json"
        )
    return json.loads(_run_interface_command(wasm))


def load_spec_json(path: Path) -> dict[str, Any]:
    """Load a previously exported interface JSON file."""
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise SpecError(f"spec json not found: {path}") from exc
    except json.JSONDecodeError as exc:
        raise SpecError(f"spec json is not valid JSON: {path}: {exc}") from exc


# ---------------------------------------------------------------------------
# Spec parsing (mirrors scripts/interface_snapshot.py / scripts/errors_json.py)
# ---------------------------------------------------------------------------


def _spec_root(spec: dict[str, Any]) -> dict[str, Any]:
    """Return the object holding `functions` and `error_enum`."""
    if "functions" in spec or "error_enum" in spec:
        return spec
    # `stellar contract info interface` wraps the spec in a few shapes.
    for key in ("spec", "contract_spec", "contractspecv0"):
        inner = spec.get(key)
        if isinstance(inner, dict) and ("functions" in inner or "error_enum" in inner):
            return inner
    raise SpecError("could not locate `functions`/`error_enum` in the spec")


def _type_name(type_spec: Any) -> str:
    """Render a ScSpecTypeDef-ish value as a short Rust-ish type name."""
    if isinstance(type_spec, str):
        return type_spec
    if not isinstance(type_spec, dict):
        return "unknown"
    if "udt" in type_spec:
        udt = type_spec["udt"]
        if isinstance(udt, dict):
            return str(udt.get("name") or udt.get("type") or "udt")
        return str(udt)
    if "vec" in type_spec:
        return f"Vec<{_type_name(type_spec['vec'])}>"
    if "option" in type_spec:
        return f"Option<{_type_name(type_spec['option'])}>"
    if "result" in type_spec:
        res = type_spec["result"]
        if isinstance(res, dict):
            ok = _type_name(res.get("ok"))
            err = _type_name(res.get("error"))
            return f"Result<{ok}, {err}>"
        return "Result"
    if "map" in type_spec:
        m = type_spec["map"]
        if isinstance(m, dict):
            return f"Map<{_type_name(m.get('key'))}, {_type_name(m.get('value'))}>"
        return "Map"
    if "tuple" in type_spec:
        tup = type_spec["tuple"]
        if isinstance(tup, dict):
            tup = tup.get("value", [])
        if isinstance(tup, list):
            return "(" + ", ".join(_type_name(t) for t in tup) + ")"
        return "tuple"
    for key in ("u32", "i32", "u64", "i64", "u128", "i128", "u256", "i256",
                "bool", "symbol", "string", "bytes", "address", "void",
                "timepoint", "duration", "bytes_n"):
        if key in type_spec:
            return key
    return "unknown"


def parse_functions(spec: dict[str, Any]) -> list[dict[str, Any]]:
    """Return exported functions sorted by name.

    Each entry: {"name", "args": [(name, type)], "returns": str, "doc": str}.
    """
    root = _spec_root(spec)
    raw = root.get("functions") or []
    out: list[dict[str, Any]] = []
    for fn in raw:
        if not isinstance(fn, dict):
            continue
        name = fn.get("name")
        if not name:
            continue
        args: list[tuple[str, str]] = []
        for arg in fn.get("inputs") or fn.get("args") or []:
            if isinstance(arg, dict):
                args.append((str(arg.get("name", "")), _type_name(arg.get("type"))))
            elif isinstance(arg, (list, tuple)) and len(arg) == 2:
                args.append((str(arg[0]), _type_name(arg[1])))
        outputs = fn.get("outputs") or []
        if isinstance(outputs, list) and outputs:
            returns = _type_name(outputs[0])
        elif isinstance(outputs, dict):
            returns = _type_name(outputs)
        else:
            returns = "()"
        doc = fn.get("doc") or ""
        if isinstance(doc, list):
            doc = " ".join(str(d).strip() for d in doc)
        out.append(
            {
                "name": str(name),
                "args": args,
                "returns": returns,
                "doc": " ".join(str(doc).split()),
            }
        )
    out.sort(key=lambda f: f["name"])
    return out


def parse_errors(spec: dict[str, Any]) -> list[dict[str, Any]]:
    """Return the error enum entries sorted by code.

    Each entry: {"code": int, "name": str, "doc": str}.
    """
    root = _spec_root(spec)
    raw = root.get("error_enum") or root.get("errors") or []
    if isinstance(raw, dict):
        raw = raw.get("cases") or raw.get("variants") or []
    out: list[dict[str, Any]] = []
    for entry in raw:
        if not isinstance(entry, dict):
            continue
        code = entry.get("code", entry.get("value"))
        name = entry.get("name")
        if code is None or not name:
            continue
        doc = entry.get("doc") or ""
        if isinstance(doc, list):
            doc = " ".join(str(d).strip() for d in doc)
        out.append(
            {
                "code": int(code),
                "name": str(name),
                "doc": " ".join(str(doc).split()),
            }
        )
    out.sort(key=lambda e: (e["code"], e["name"]))
    return out


# ---------------------------------------------------------------------------
# Meta file
# ---------------------------------------------------------------------------


def _parse_meta_fallback(text: str) -> dict[str, Any]:
    """Minimal parser for the subset of YAML used by functions.meta.yaml.

    Supports a top-level `functions:` mapping whose entries are mappings with
    scalar values or inline lists (`[A, B]`).  Used only when PyYAML is absent.
    """
    functions: dict[str, dict[str, Any]] = {}
    current: str | None = None
    in_functions = False
    for raw_line in text.splitlines():
        line = raw_line.split("#", 1)[0].rstrip()
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip())
        stripped = line.strip()
        if indent == 0:
            in_functions = stripped == "functions:"
            current = None
            continue
        if not in_functions:
            continue
        if indent == 2 and stripped.endswith(":"):
            current = stripped[:-1].strip()
            functions[current] = {}
            continue
        if indent >= 4 and current is not None and ":" in stripped:
            key, _, value = stripped.partition(":")
            key = key.strip()
            value = value.strip()
            if value.startswith("[") and value.endswith("]"):
                inner = value[1:-1].strip()
                functions[current][key] = (
                    [v.strip().strip("'\"") for v in inner.split(",") if v.strip()]
                    if inner
                    else []
                )
            else:
                functions[current][key] = value.strip("'\"")
    return {"functions": functions}


def load_meta(path: Path) -> dict[str, Any]:
    """Load docs/functions.meta.yaml."""
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError as exc:
        raise MetaError(f"meta file not found: {path}") from exc
    if yaml is not None:
        data = yaml.safe_load(text) or {}
    else:  # pragma: no cover - depends on env
        data = _parse_meta_fallback(text)
    if not isinstance(data, dict):
        raise MetaError(f"meta file must be a mapping: {path}")
    functions = data.get("functions")
    if not isinstance(functions, dict):
        raise MetaError(f"meta file must contain a `functions:` mapping: {path}")
    return data


def validate_meta(
    functions: list[dict[str, Any]], meta: dict[str, Any]
) -> dict[str, dict[str, Any]]:
    """Check the meta file covers exactly the exported functions.

    Returns the meta entries keyed by function name.
    """
    entries = meta.get("functions") or {}
    exported = {f["name"] for f in functions}
    documented = set(entries)

    missing = sorted(exported - documented)
    unknown = sorted(documented - exported)

    problems: list[str] = []
    if missing:
        problems.append(
            "exported functions missing from docs/functions.meta.yaml: "
            + ", ".join(missing)
        )
    if unknown:
        problems.append(
            "docs/functions.meta.yaml names functions that are not exported: "
            + ", ".join(unknown)
        )

    for name in sorted(exported & documented):
        entry = entries[name]
        if not isinstance(entry, dict):
            problems.append(f"meta entry for `{name}` must be a mapping")
            continue
        for field in ("signer", "event", "errors"):
            if field not in entry:
                problems.append(f"meta entry for `{name}` is missing `{field}`")
        errors = entry.get("errors")
        if errors is not None and not isinstance(errors, list):
            problems.append(f"meta entry for `{name}`: `errors` must be a list")
        problems.extend(_validate_kind_and_signers(name, entry))

    if problems:
        raise MetaError("\n".join(problems))
    return entries


def _validate_kind_and_signers(name: str, entry: dict[str, Any]) -> list[str]:
    """Validate the `kind` / `signers` fields shared with the auth tests.

    Every entry must declare `kind: read|write`.  Writes must declare the
    argument names that must authorize the call (`signers: [arg, ...]`), and
    reads must declare `signers: none` (or an empty list) since they take no
    authorization.
    """
    problems: list[str] = []
    kind = entry.get("kind")
    if kind not in ("read", "write"):
        problems.append(
            f"meta entry for `{name}`: `kind` must be `read` or `write` "
            f"(got {kind!r})"
        )
        return problems

    signers = entry.get("signers")
    if kind == "write":
        if signers is None:
            problems.append(
                f"meta entry for `{name}`: write entries must declare `signers`"
            )
        elif signers == "none":
            problems.append(
                f"meta entry for `{name}`: write entries must declare at least "
                "one signer argument"
            )
        elif not isinstance(signers, list) or not signers:
            problems.append(
                f"meta entry for `{name}`: `signers` must be a non-empty list "
                "of argument names for write entries"
            )
        elif not all(isinstance(s, str) and s for s in signers):
            problems.append(
                f"meta entry for `{name}`: `signers` entries must be non-empty "
                "strings"
            )
    else:  # read
        if signers not in (None, "none", []):
            problems.append(
                f"meta entry for `{name}`: read entries must declare "
                "`signers: none` (got {signers!r})"
            )
    return problems


def declared_signers(entry: dict[str, Any]) -> list[str]:
    """Return the declared signer argument names for a meta entry.

    Reads (and entries declaring `signers: none`) return an empty list.
    """
    signers = entry.get("signers")
    if signers in (None, "none"):
        return []
    if isinstance(signers, list):
        return [str(s) for s in signers]
    return [str(signers)]


# ---------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------


def _escape_cell(text: str) -> str:
    return text.replace("|", "\\|").replace("\n", " ").strip()


def _format_signature(fn: dict[str, Any]) -> str:
    args = ", ".join(f"{name}: {typ}" for name, typ in fn["args"])
    return f"`{fn['name']}({args}) -> {fn['returns']}`"


def render_functions_table(
    functions: list[dict[str, Any]], meta_entries: dict[str, dict[str, Any]]
) -> str:
    lines = [
        "| Function | Signature | Signer | Event | Errors |",
        "| --- | --- | --- | --- | --- |",
    ]
    for fn in functions:
        entry = meta_entries[fn["name"]]
        signer = _escape_cell(str(entry.get("signer", "")))
        if not signer:
            signer = _escape_cell(", ".join(declared_signers(entry)))
        event = _escape_cell(str(entry.get("event", "")))
        errors = entry.get("errors") or []
        errors_cell = _escape_cell(", ".join(str(e) for e in errors)) or "—"
        lines.append(
            "| {name} | {sig} | {signer} | {event} | {errors} |".format(
                name=f"`{fn['name']}`",
                sig=_escape_cell(_format_signature(fn)),
                signer=signer or "—",
                event=event or "—",
                errors=errors_cell,
            )
        )
    return "\n".join(lines)


def render_errors_table(errors: list[dict[str, Any]]) -> str:
    lines = [
        "| Code | Name | Description |",
        "| --- | --- | --- |",
    ]
    for err in errors:
        lines.append(
            "| {code} | `{name}` | {doc} |".format(
                code=err["code"],
                name=err["name"],
                doc=_escape_cell(err["doc"]) or "—",
            )
        )
    return "\n".join(lines)


def replace_block(text: str, begin: str, end: str, body: str) -> str:
    """Replace the content between `begin` and `end` markers (inclusive)."""
    pattern = re.compile(
        re.escape(begin) + r".*?" + re.escape(end), re.DOTALL
    )
    replacement = f"{begin}\n{body}\n{end}"
    if not pattern.search(text):
        raise SpecError(
            f"README is missing the {begin} / {end} markers"
        )
    return pattern.sub(lambda _m: replacement, text, count=1)


# ---------------------------------------------------------------------------
# Storage TTL table (docs/STORAGE.md)
# ---------------------------------------------------------------------------


def _parse_storage_fallback(text: str) -> dict[str, Any]:
    """Minimal parser for the subset of YAML used by storage.ttl.yaml.

    Supports a top-level `keys:` list whose entries are mappings with scalar
    values.  Used only when PyYAML is absent.
    """
    keys: list[dict[str, Any]] = []
    current: dict[str, Any] | None = None
    in_keys = False
    for raw_line in text.splitlines():
        line = raw_line.split("#", 1)[0].rstrip()
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip())
        stripped = line.strip()
        if indent == 0:
            in_keys = stripped == "keys:"
            current = None
            continue
        if not in_keys:
            continue
        if stripped.startswith("- "):
            current = {}
            keys.append(current)
            stripped = stripped[2:].strip()
            if not stripped:
                continue
        if current is not None and ":" in stripped:
            key, _, value = stripped.partition(":")
            current[key.strip()] = value.strip().strip("'\"")
    return {"keys": keys}


def load_storage_table(path: Path) -> list[dict[str, Any]]:
    """Load the exhaustive persistent-key table (docs/storage.ttl.yaml).

    Each entry must carry `key`, `ttl_path` and `justification`.  Entries
    whose `ttl_path` is `none` must explain why the key is never extended.
    """
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError as exc:
        raise MetaError(f"storage table not found: {path}") from exc
    if yaml is not None:
        data = yaml.safe_load(text) or {}
    else:  # pragma: no cover - depends on env
        data = _parse_storage_fallback(text)
    if not isinstance(data, dict):
        raise MetaError(f"storage table must be a mapping: {path}")
    keys = data.get("keys")
    if not isinstance(keys, list) or not keys:
        raise MetaError(f"storage table must contain a non-empty `keys:` list: {path}")

    problems: list[str] = []
    seen: set[str] = set()
    for entry in keys:
        if not isinstance(entry, dict):
            problems.append("every storage table entry must be a mapping")
            continue
        name = entry.get("key")
        if not name:
            problems.append("storage table entry is missing `key`")
            continue
        if name in seen:
            problems.append(f"duplicate storage table entry for `{name}`")
        seen.add(name)
        ttl_path = entry.get("ttl_path")
        if not ttl_path:
            problems.append(f"storage table entry `{name}` is missing `ttl_path`")
        elif str(ttl_path).strip().lower() == "none" and not entry.get("justification"):
            problems.append(
                f"storage table entry `{name}` is never extended and needs a "
                "`justification`"
            )
    if problems:
        raise MetaError("\n".join(problems))
    return keys


def render_ttl_table(keys: list[dict[str, Any]]) -> str:
    lines = [
        "| Key | TTL path | Justification |",
        "| --- | --- | --- |",
    ]
    for entry in keys:
        lines.append(
            "| `{key}` | {ttl} | {why} |".format(
                key=entry["key"],
                ttl=_escape_cell(str(entry.get("ttl_path", ""))) or "—",
                why=_escape_cell(str(entry.get("justification", ""))) or "—",
            )
        )
    return "\n".join(lines)


def render_storage(
    storage_text: str, keys: list[dict[str, Any]]
) -> str:
    return replace_block(
        storage_text,
        TTL_BEGIN,
        TTL_END,
        render_ttl_table(keys),
    )


def render_readme(
    readme_text: str,
    functions: list[dict[str, Any]],
    errors: list[dict[str, Any]],
    meta_entries: dict[str, dict[str, Any]],
) -> str:
    text = replace_block(
        readme_text,
        FUNCTIONS_BEGIN,
        FUNCTIONS_END,
        render_functions_table(functions, meta_entries),
    )
    text = replace_block(
        text,
        ERRORS_BEGIN,
        ERRORS_END,
        render_errors_table(errors),
    )
    return text


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--wasm",
        type=Path,
        default=DEFAULT_WASM,
        help="path to the optimized contract wasm",
    )
    parser.add_argument(
        "--spec-json",
        type=Path,
        default=None,
        help="use a pre-exported interface JSON instead of reading the wasm",
    )
    parser.add_argument(
        "--meta",
        type=Path,
        default=DEFAULT_META,
        help="path to docs/functions.meta.yaml",
    )
    parser.add_argument(
        "--readme",
        type=Path,
        default=DEFAULT_README,
        help="path to README.md",
    )
    parser.add_argument(
        "--storage",
        type=Path,
        default=DEFAULT_STORAGE,
        help="path to docs/STORAGE.md",
    )
    parser.add_argument(
        "--storage-table",
        type=Path,
        default=DEFAULT_STORAGE_TABLE,
        help="path to docs/storage.ttl.yaml",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="fail if README.md or docs/STORAGE.md differs from the generated output",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)

    try:
        spec = (
            load_spec_json(args.spec_json)
            if args.spec_json is not None
            else load_spec_from_wasm(args.wasm)
        )
        functions = parse_functions(spec)
        errors = parse_errors(spec)
        meta = load_meta(args.meta)
        meta_entries = validate_meta(functions, meta)
    except (SpecError, MetaError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    try:
        current = args.readme.read_text(encoding="utf-8")
    except FileNotFoundError:
        print(f"error: README not found: {args.readme}", file=sys.stderr)
        return 1

    try:
        rendered = render_readme(current, functions, errors, meta_entries)
    except SpecError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    try:
        storage_keys = load_storage_table(args.storage_table)
    except MetaError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    try:
        storage_current = args.storage.read_text(encoding="utf-8")
    except FileNotFoundError:
        print(f"error: STORAGE.md not found: {args.storage}", file=sys.stderr)
        return 1

    try:
        storage_rendered = render_storage(storage_current, storage_keys)
    except SpecError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    if args.check:
        stale = False
        if rendered != current:
            print(
                "README.md is out of date; run `make readme` to regenerate the "
                "function and error tables.",
                file=sys.stderr,
            )
            stale = True
        if storage_rendered != storage_current:
            print(
                "docs/STORAGE.md is out of date; run `make readme` to regenerate "
                "the TTL table.",
                file=sys.stderr,
            )
            stale = True
        if stale:
            return 1
        print("README.md and docs/STORAGE.md tables are up to date.")
        return 0

    if rendered != current:
        args.readme.write_text(rendered, encoding="utf-8")
        print(f"updated {args.readme}")
    else:
        print(f"{args.readme} already up to date")

    if storage_rendered != storage_current:
        args.storage.write_text(storage_rendered, encoding="utf-8")
        print(f"updated {args.storage}")
    else:
        print(f"{args.storage} already up to date")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())