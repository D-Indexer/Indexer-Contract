#!/usr/bin/env python3
"""Early warning for soroban-sdk and Stellar CLI upgrades. Standard library only.

Used by .github/workflows/sdk-canary.yml. It reports; it never changes a pin on
a branch, opens a PR or merges anything.

Usage:
  scripts/sdk_canary.py resolve [--sdk VERSION] [--cli VERSION]
      Print sdk=, cli= and cli_sha256= for the newest releases, release
      candidates included, in $GITHUB_OUTPUT format.
  scripts/sdk_canary.py pin VERSION
      Rewrite the exact soroban-sdk pin in Cargo.toml (throwaway checkouts only).
  scripts/sdk_canary.py report --base DIR --head DIR --out report.md [--sync-issue] [--no-close]
      Compare two scripts/sdk-canary.sh result directories. With --sync-issue,
      open, update or close the single tracking issue through `gh`.
"""
import argparse
import difflib
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import interface_snapshot  # noqa: E402

SDK_INDEX = "https://index.crates.io/so/ro/soroban-sdk"
CLI_RELEASES = "repos/stellar/stellar-cli/releases?per_page=50"
CLI_ASSET = "stellar-cli-{version}-x86_64-unknown-linux-gnu.tar.gz"
VERSION = re.compile(r"(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?")
SDK_PIN = re.compile(r'^(soroban-sdk\s*=.*?"=)([^"]+)(")', re.M)

LABEL = "sdk-canary"
TITLE = "SDK canary: the latest soroban-sdk / Stellar CLI needs attention"
STEPS = ("lock", "build", "test", "interface")

OK, BROKEN, CHANGED, BASELINE = "ok", "broken", "interface-changed", "baseline-broken"
VERDICTS = {
    OK: "✅ Everything passes and the interface is unchanged.",
    BROKEN: "❌ The upgrade breaks steps that pass with the pinned versions.",
    CHANGED: "⚠️ The upgrade changes the contract interface.",
    BASELINE: "❔ Inconclusive: `main` already fails with the pinned versions, so the upgrade "
    "cannot be judged. Fix `main` first.",
}


# ── Versions ─────────────────────────────────────────────────────────────────


def version_key(version: str) -> tuple:
    """Semver ordering key: a release sorts after its own release candidates."""
    match = VERSION.fullmatch(version)
    if not match:
        raise ValueError(f"not a version: {version!r}")
    pre = match.group(4)
    parts = tuple((0, int(p), "") if p.isdigit() else (1, 0, p) for p in pre.split(".")) if pre else ()
    return tuple(int(n) for n in match.group(1, 2, 3)), pre is None, parts


def latest_sdk(index: str) -> str:
    crates = [json.loads(line) for line in index.splitlines() if line.strip()]
    return max((c["vers"] for c in crates if not c.get("yanked")), key=version_key)


def pick_cli(releases: list, wanted: str = "") -> tuple:
    """Return (version, sha256) of `wanted`, or of the newest usable release."""
    found = {}
    for release in releases:
        version = release["tag_name"].removeprefix("v")
        if release.get("draft") or not VERSION.fullmatch(version):
            continue
        for asset in release.get("assets") or []:
            digest = asset.get("digest") or ""
            if asset["name"] == CLI_ASSET.format(version=version) and digest.startswith("sha256:"):
                found[version] = digest.removeprefix("sha256:")
    version = wanted or max(found, key=version_key, default="")
    if version not in found:
        raise ValueError(f"no Stellar CLI release with a linux x86_64 tarball and digest: {version or 'any'}")
    return version, found[version]


def pin_sdk(manifest: str, version: str) -> str:
    version_key(version)  # validates
    text, count = SDK_PIN.subn(rf"\g<1>{version}\g<3>", manifest)
    if not count:
        raise ValueError("no exact soroban-sdk pin found in Cargo.toml")
    return text


# ── Comparison ───────────────────────────────────────────────────────────────


def _read(path: pathlib.Path) -> str:
    return path.read_text(errors="replace").strip() if path.is_file() else ""


def _version(path: pathlib.Path) -> str:
    """One harmless line for a Markdown table (the file is untrusted)."""
    line = _read(path).partition("\n")[0]
    return re.sub(r"[^\w.+() -]", "", line)[:100] or "unknown"


def load(directory) -> dict:
    """Load one result directory. A missing one means the job died in setup."""
    d = pathlib.Path(directory)
    steps = {name: _read(d / f"{name}.rc") for name in STEPS}

    def outcome(name: str) -> str:
        if not steps[name]:  # a log without an exit code: killed, e.g. by a timeout
            return "unfinished" if (d / f"{name}.log").is_file() else "not run"
        return "pass" if steps[name] == "0" else "FAIL"

    interface = _read(d / "interface.json")
    return {
        "sdk": _version(d / "sdk.txt"),
        "cli": _version(d / "cli.txt"),
        "size": _read(d / "wasm_size.txt"),
        "steps": {name: outcome(name) for name in STEPS},
        "logs": {name: _read(d / f"{name}.log") for name in STEPS},
        "interface": json.loads(interface) if steps["interface"] == "0" and interface else None,
    }


def compare(base: dict, head: dict) -> dict:
    # Anything short of a pass counts, so a killed or incomplete run is never green.
    regressions = [
        name for name in STEPS if head["steps"][name] != "pass" and base["steps"][name] == "pass"
    ]
    changes = None
    if base["interface"] and head["interface"]:
        changes = interface_snapshot.diff(base["interface"], head["interface"])
    if regressions:
        verdict = BROKEN
    elif changes:
        verdict = CHANGED
    elif any(result != "pass" for result in base["steps"].values()):
        verdict = BASELINE
    else:
        verdict = OK
    return {"verdict": verdict, "regressions": regressions, "changes": changes}


# ── Report ───────────────────────────────────────────────────────────────────


def fence(text: str, lang: str = "") -> str:
    """Code block that its own content cannot close (logs are untrusted)."""
    longest = max((len(run) for run in re.findall(r"`+", text)), default=0)
    ticks = "`" * max(3, longest + 1)
    return f"{ticks}{lang}\n{text}\n{ticks}"


def details(summary: str, block: str) -> str:
    return f"<details><summary>{summary}</summary>\n\n{block}\n\n</details>"


def clip(text: str, limit: int, tail: bool = False) -> str:
    """Bound a section: GitHub rejects issue bodies over 65536 characters."""
    if len(text) <= limit:
        return text
    return "[truncated]\n" + text[-limit:] if tail else text[:limit] + "\n[truncated]"


def size_row(base: str, head: str) -> str:
    if base.isdigit() and head.isdigit():
        delta = int(head) - int(base)
        change = f"{delta:+d} ({delta / int(base):+.1%})" if int(base) else f"{delta:+d}"
    else:
        change = "n/a"
    return f"| {base or 'n/a'} | {head or 'n/a'} | {change} |"


def render(base: dict, head: dict, result: dict, run_url: str = "") -> str:
    out = [
        "## SDK canary report",
        VERDICTS[result["verdict"]],
        "Report only: nothing is upgraded or merged automatically. To take the upgrade, bump the "
        "pins in a PR and attach the full `scripts/sdk-compat.sh` report."
        + (f"\n\nRun: {run_url}" if run_url else ""),
    ]
    rows = ["| | pinned | latest |", "|---|---|---|"]
    rows += [f"| {key} | `{base[k]}` | `{head[k]}` |" for key, k in (("soroban-sdk", "sdk"), ("Stellar CLI", "cli"))]
    rows += [f"| {name} | {base['steps'][name]} | {head['steps'][name]} |" for name in STEPS]
    out.append("\n".join(rows))
    if head["steps"]["lock"] == "not run":
        out.append("The job for the latest versions produced no results; see its log in the run.")

    out.append("### Wasm size (optimized, bytes)")
    out.append("| pinned | latest | delta |\n|---|---|---|\n" + size_row(base["size"], head["size"]))

    out.append("### Interface")
    if result["changes"] is None:
        out.append("Not compared: at least one side produced no interface snapshot.")
    else:
        lines = [f"{kind}: {message}" for kind, message in result["changes"]]
        out.append(fence(clip("\n".join(lines), 8000)) if lines else "No changes.")
        old, new = (
            json.dumps(side["interface"], indent=2, sort_keys=True).splitlines() for side in (base, head)
        )
        raw = "\n".join(difflib.unified_diff(old, new, "pinned", "latest", lineterm=""))
        if raw:
            out.append(details("Snapshot diff", fence(clip(raw, 15000), "diff")))

    side, logs = ("latest", head) if failed_steps(head) else ("pinned", base)
    failed = failed_steps(logs)
    if failed:
        out.append("### Failures")
        for name in failed:
            tail = "\n".join(logs["logs"][name].splitlines()[-60:])
            out.append(details(f"{name} ({side})", fence(clip(tail, 6000, tail=True), "text")))
    return "\n\n".join(out) + "\n"


def failed_steps(side: dict) -> list:
    return [name for name in STEPS if side["steps"][name] in ("FAIL", "unfinished")]


# ── Tracking issue ───────────────────────────────────────────────────────────


def gh(*args: str) -> str:
    return subprocess.run(["gh", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def sync_issue(base: dict, head: dict, result: dict, report: str, close: bool = True, run=gh) -> str:
    """Keep exactly one open issue in step with the latest result.

    The body always holds the newest report. A comment, which notifies people,
    is added only when the result differs from the one already in the body.
    """
    listed = json.loads(
        run("issue", "list", "--label", LABEL, "--state", "open", "--limit", "100", "--json", "number,body")
    )
    issue = min(listed, key=lambda i: i["number"], default=None)

    if result["verdict"] == OK:
        if not issue or not close:
            return "nothing to do"
        number = str(issue["number"])
        run("issue", "comment", number, "--body", report)
        run("issue", "close", number)
        return f"closed #{number}"

    state = [result["verdict"], head["sdk"], head["cli"], result["regressions"], result["changes"]]
    marker = f"<!-- sdk-canary:{hashlib.sha256(json.dumps(state).encode()).hexdigest()[:16]} -->"
    body = f"{marker}\n{report}"
    if not issue:
        run("label", "create", LABEL, "--force", "--color", "FBCA04", "--description", "Weekly SDK canary findings")
        return "opened " + run("issue", "create", "--title", TITLE, "--label", LABEL, "--body", body).strip()
    number = str(issue["number"])
    run("issue", "edit", number, "--body", body)
    if marker in (issue.get("body") or ""):
        return f"updated #{number} (same result)"
    summary = f"The canary result changed: {VERDICTS[result['verdict']]} The description has the new report."
    run("issue", "comment", number, "--body", summary)
    return f"updated #{number} (new result)"


# ── Commands ─────────────────────────────────────────────────────────────────


def cmd_resolve(args) -> int:
    if args.sdk:
        version_key(args.sdk)
        sdk = args.sdk
    else:
        with urllib.request.urlopen(SDK_INDEX, timeout=30) as response:
            sdk = latest_sdk(response.read().decode())
    cli, sha256 = pick_cli(json.loads(gh("api", CLI_RELEASES)), args.cli)
    print(f"sdk={sdk}\ncli={cli}\ncli_sha256={sha256}")
    return 0


def cmd_pin(args) -> int:
    manifest = pathlib.Path("Cargo.toml")
    manifest.write_text(pin_sdk(manifest.read_text(), args.version))
    print(f"soroban-sdk pinned to ={args.version}")
    return 0


def cmd_report(args) -> int:
    base, head = load(args.base), load(args.head)
    result = compare(base, head)
    report = render(base, head, result, os.environ.get("RUN_URL", ""))
    pathlib.Path(args.out).write_text(report)
    print(f"verdict: {result['verdict']}")
    if args.sync_issue:
        print(sync_issue(base, head, result, report, close=not args.no_close))
    return 0


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    resolve = sub.add_parser("resolve")
    resolve.add_argument("--sdk", default="")
    resolve.add_argument("--cli", default="")
    resolve.set_defaults(func=cmd_resolve)
    pin = sub.add_parser("pin")
    pin.add_argument("version")
    pin.set_defaults(func=cmd_pin)
    report = sub.add_parser("report")
    report.add_argument("--base", required=True)
    report.add_argument("--head", required=True)
    report.add_argument("--out", required=True)
    report.add_argument("--sync-issue", action="store_true")
    report.add_argument("--no-close", action="store_true")
    report.set_defaults(func=cmd_report)
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except ValueError as error:
        print(f"::error::{error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
