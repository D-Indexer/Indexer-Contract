"""Shared harness for the incident drills (issue #416).

Every drill deploys its own throwaway contract on testnet, so nothing here can
touch the contract in deployments/. The network is hard-coded and checked
against the RPC's own passphrase before anything is signed.

Drill state, including testnet secret keys, lives in .drills/<drill>-<stamp>/
(git-ignored):
  state.json    facilitator's record: contract ID, injected actions, notes
  attacker/     Stellar CLI config dir with the attacker's keys
  responder/    Stellar CLI config dir to hand to the responders
"""
import argparse
import concurrent.futures
import datetime
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import admin_monitor  # noqa: E402

PASSPHRASE = "Test SDF Network ; September 2015"
RPC_URL = os.environ.get("RPC_URL", "https://soroban-testnet.stellar.org")
EXPLORER = "https://stellar.expert/explorer/testnet"
LEDGER_SECONDS = 5
WORKERS = 8


def fail(message):
    sys.exit(f"drill: {message}")


def iso(ts):
    return datetime.datetime.fromtimestamp(ts, datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_iso(text):
    return datetime.datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


def duration(seconds):
    if seconds is None:
        return "not reached"
    minutes, secs = divmod(int(seconds), 60)
    hours, minutes = divmod(minutes, 60)
    return f"{hours}h {minutes:02d}m {secs:02d}s"


def parallel(fn, items):
    """Runs fn over items on a small pool; re-raises the first failure."""
    with concurrent.futures.ThreadPoolExecutor(WORKERS) as pool:
        return list(pool.map(fn, items))


class Drill:
    def __init__(self, path):
        self.path = pathlib.Path(path).resolve()
        self.state = json.loads((self.path / "state.json").read_text())

    @classmethod
    def create(cls, name, mode):
        base = ROOT / ".drills"
        path = base / f"{name}-{int(time.time())}"
        path.mkdir(parents=True, mode=0o700)
        (path / "state.json").write_text(json.dumps(
            {"drill": name, "mode": mode, "created": time.time(), "injected": {}, "notes": []}))
        return cls(path)

    def save(self):
        tmp = self.path / "state.json.tmp"
        tmp.write_text(json.dumps(self.state, indent=2))
        tmp.replace(self.path / "state.json")

    # ── Stellar CLI ──────────────────────────────────────────────────────────

    def cli(self, side, *args, network=True):
        options = ["--config-dir", str(self.path / side)]
        if network:
            options += ["--rpc-url", RPC_URL, "--network-passphrase", PASSPHRASE]
        # Everything after "--" belongs to the contract function.
        split = args.index("--") if "--" in args else len(args)
        done = subprocess.run(["stellar", *args[:split], *options, *args[split:]],
                              capture_output=True, text=True)
        if done.returncode:
            raise RuntimeError(f"stellar {' '.join(args[:2])} failed: {done.stderr.strip()[-1500:]}")
        return done.stdout.strip()

    def key(self, side, name):
        """Creates a Friendbot-funded identity and returns its address."""
        (self.path / side).mkdir(exist_ok=True, mode=0o700)
        self.cli(side, "keys", "generate", name, "--fund")
        return self.address(side, name)

    def address(self, side, name):
        return self.cli(side, "keys", "address", name, network=False)

    def share_key(self, name, source, dest):
        """Gives `dest` a copy of a key `source` holds (a stolen key, say)."""
        target = self.path / dest / "identity"
        target.mkdir(parents=True, exist_ok=True, mode=0o700)
        shutil.copy2(self.path / source / "identity" / f"{name}.toml", target)

    def deploy(self, side, name, wasm):
        """Deploys and initializes the throwaway contract with `name` as admin."""
        self.state["wasm_hash"] = self.cli(
            side, "contract", "upload", "--wasm", str(wasm), "--source-account", name)
        self.state["contract_id"] = self.cli(
            side, "contract", "deploy", "--wasm-hash", self.state["wasm_hash"],
            "--source-account", name)
        self.state["interface"] = self.cli(
            side, "contract", "info", "interface", "--id", self.state["contract_id"])
        self.save()
        self.invoke(side, name, "initialize", admin=self.address(side, name))

    def invoke(self, side, name, function, **params):
        args = [part for key, value in params.items() for part in (f"--{key}", str(value))]
        return self.cli(side, "contract", "invoke", "--id", self.state["contract_id"],
                        "--source-account", name, "--", function, *args)

    def supports(self, pattern):
        return re.search(pattern, self.state["interface"]) is not None

    def require(self, *functions):
        missing = [f for f in functions if not self.supports(rf"fn {f}\(")]
        if missing:
            fail(f"the supplied wasm has no {', '.join(missing)}; this drill needs a build that does")

    # ── Events ───────────────────────────────────────────────────────────────

    def raw_events(self):
        """All contract events since the drill was created, oldest first.

        One getEvents call scans a bounded ledger range, so page until the
        cursor reaches the chain tip rather than until a short page.
        """
        health = admin_monitor.rpc(RPC_URL, "getHealth")
        age = int((time.time() - self.state["created"]) / LEDGER_SECONDS * 1.3) + 60
        start = health["latestLedger"] - age
        if start < health["oldestLedger"]:
            print("drill: warning: drill is older than the RPC retention window; "
                  "early events may be missing", file=sys.stderr)
            start = health["oldestLedger"]
        params = {"startLedger": start,
                  "filters": [{"type": "contract", "contractIds": [self.state["contract_id"]]}]}
        events, cursor = [], None
        while True:
            page = {"limit": admin_monitor.PAGE_LIMIT, **({"cursor": cursor} if cursor else {})}
            result = admin_monitor.rpc(RPC_URL, "getEvents", {**params, "pagination": page})
            params.pop("startLedger", None)
            events += result["events"]
            previous, cursor = cursor, result.get("cursor")
            # The high 32 bits of a cursor's first half are its ledger.
            if not cursor or cursor == previous \
                    or int(cursor.split("-")[0]) >> 32 >= health["latestLedger"]:
                return events


def decode(raw):
    return {
        "name": admin_monitor.decode_scval(raw["topic"][0]),
        "data": admin_monitor.decode_scval(raw["value"]),
        "time": parse_iso(raw["ledgerClosedAt"]),
        "ledger": raw["ledger"],
        "tx": raw["txHash"],
    }


def monitor_coverage(raw_events, expected_admins):
    """What scripts/admin_monitor.py would say about these events.

    Returns {event name: (count, alerts, reasons)}, using the monitor's own
    decoder and rules so that the report shows its real blind spots.
    """
    decoded = [d for d in map(admin_monitor.decode_event, raw_events) if d]
    alerts = admin_monitor.evaluate_all(decoded, expected_admins)
    coverage = {}
    for raw in raw_events:
        name = admin_monitor.decode_scval(raw["topic"][0])
        count, hits, reasons = coverage.get(name, (0, 0, []))
        coverage[name] = (count + 1, hits, reasons)
    for alert in alerts:
        count, hits, reasons = coverage[alert["event"]]
        coverage[alert["event"]] = (count, hits + 1, reasons + [
            r for r in alert["reasons"] if r not in reasons])
    return coverage


# ── Report ───────────────────────────────────────────────────────────────────

def render(drill, raw_events, outcome):
    state = drill.state
    events = [decode(raw) for raw in raw_events]
    started = state["injected"]["at"]
    acks = [n["time"] for n in state["notes"] if n["ack"] and n["time"] >= started]
    detected = min(acks) - started if acks else None
    contained = outcome["contained_at"] - started if outcome["contained_at"] else None
    if outcome["breached"]:
        verdict = "FAILED: the attack took effect"
    elif contained is None:
        verdict = "OPEN: not contained"
    else:
        verdict = "CONTAINED"
    lines = [
        f"- Mode: **{state['mode']}**",
        f"- Contract (throwaway): [`{state['contract_id']}`]({EXPLORER}/contract/{state['contract_id']})",
        f"- Wasm hash: `{state['wasm_hash']}`",
        "",
        "## Result", "",
        "| Measure | Value |", "|---|---|",
        f"| Attack started (T0) | {iso(started)} |",
        f"| Acknowledged after | {duration(detected) if acks else 'no acknowledgement recorded'} |",
        f"| Contained after | {duration(contained)} |",
        f"| Deadline | {outcome['deadline']} |",
        f"| Outcome | **{verdict}** |",
        "", outcome["detail"], "",
        "## Timeline", "",
        "On-chain times are ledger close times.", "",
        "| T+ | Time (UTC) | What | Evidence |", "|---|---|---|---|",
    ]
    rows = [(n["time"], f"{'Acknowledged: ' if n['ack'] else ''}{n['text']}", "note")
            for n in state["notes"]]
    groups = {}  # collapse runs such as 200 claims into one row
    for event in events:
        groups.setdefault((event["name"], event["time"] >= started), []).append(event)
    for (name, _), members in groups.items():
        shown = members if len(members) <= 6 else [members[0], members[-1]]
        for event in shown:
            label = f"`{name}`"
            if len(members) > 6:
                label += f" ({'first' if event is members[0] else 'last'} of {len(members)})"
            rows.append((event["time"], label, f"[`{event['tx'][:12]}…`]({EXPLORER}/tx/{event['tx']})"))
    for when, what, evidence in sorted(rows, key=lambda row: row[0]):
        offset = duration(when - started) if when >= started else "setup"
        lines.append(f"| {offset} | {iso(when)} | {what.replace('|', '/')} | {evidence} |")
    lines += [
        "", "## Monitor coverage", "",
        "These events replayed through `scripts/admin_monitor.py`:", "",
        "| Event | Emitted | Alerts | High-priority reasons |", "|---|---|---|---|",
    ]
    for name, (count, hits, reasons) in monitor_coverage(raw_events, set(state["admins"])).items():
        lines.append(f"| `{name}` | {count} | {hits or '**none**'} | {'; '.join(reasons) or '-'} |")
    if state["injected"].get("skipped"):
        lines += ["", "## Steps not run", ""] + [f"- {s}" for s in state["injected"]["skipped"]]
    return "\n".join(lines) + "\n"


# ── Command line ─────────────────────────────────────────────────────────────

def main(name, description, setup, inject, assess, options=None):
    parser = argparse.ArgumentParser(description=description,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    p = commands.add_parser("setup", help="deploy a throwaway contract and create the keys")
    p.add_argument("--wasm", required=True, type=pathlib.Path, help="contract build to drill against")
    p.add_argument("--mode", choices=["unannounced", "rehearsal"], default="unannounced",
                   help="rehearsal: responders knew, or nobody but the facilitator took part")
    if options:
        options(p)
    for command, text in [
        ("inject", "start the attack; this is T0"),
        ("monitor", "run scripts/admin_monitor.py against the drill contract"),
        ("note", "add a timestamped entry to the timeline"),
        ("report", "print the Markdown record"),
    ]:
        p = commands.add_parser(command, help=text)
        p.add_argument("dir", help="the .drills/ directory printed by setup")
        if command == "monitor":
            p.add_argument("--every", type=float, metavar="MINUTES", help="repeat until interrupted")
        if command == "note":
            p.add_argument("text")
            p.add_argument("--ack", action="store_true", help="a responder has noticed the incident")
    args = parser.parse_args()

    if args.command == "setup":
        if not args.wasm.is_file():
            fail(f"no such file: {args.wasm}")
        network = admin_monitor.rpc(RPC_URL, "getNetwork")
        if network["passphrase"] != PASSPHRASE:
            fail(f"{RPC_URL} is not testnet; drills only run on testnet")
        drill = Drill.create(name, args.mode)
        print(f"drill directory: {drill.path}", flush=True)
        setup(drill, args)
        drill.save()
        print(f"contract:        {drill.state['contract_id']}")
        print(f"responder keys:  {drill.path / 'responder'}")
        return

    drill = Drill(args.dir)
    if drill.state["drill"] != name:
        fail(f"{args.dir} belongs to the {drill.state['drill']} drill")
    if args.command == "inject":
        if drill.state["injected"]:
            fail("this drill was already injected; run setup again for a new one")
        drill.state["injected"] = {"at": int(time.time()), "skipped": []}
        drill.save()
        inject(drill)
        drill.save()
        print(f"attack started at {iso(drill.state['injected']['at'])}")
    elif args.command == "monitor":
        env = {**os.environ, "RPC_URL": RPC_URL, "CONTRACT_ID": drill.state["contract_id"],
               "NETWORK": "testnet", "EXPECTED_ADMINS": ",".join(drill.state["admins"]),
               "STATE_FILE": str(drill.path / "monitor.json")}
        while True:
            code = subprocess.run(
                [sys.executable, str(ROOT / "scripts" / "admin_monitor.py")], env=env).returncode
            if not args.every:
                sys.exit(code)
            time.sleep(args.every * 60)
    elif args.command == "note":
        drill.state["notes"].append({"time": int(time.time()), "text": args.text, "ack": args.ack})
        drill.save()
    elif args.command == "report":
        if not drill.state["injected"]:
            fail("nothing to report: the drill was not injected")
        raw = drill.raw_events()
        print(render(drill, raw, assess(drill.state, [decode(r) for r in raw])))
