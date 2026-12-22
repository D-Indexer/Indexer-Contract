#!/usr/bin/env python3
"""Reproduce docs/ECONOMICS.md.

  run_sweep.py                    run every stage, then write results, charts and tables
  run_sweep.py --only grid        re-run one stage (sweeps, grid or sensitivity)
  run_sweep.py --render           rebuild charts and tables from the stored results
  run_sweep.py --check            fail if the committed files are stale (a few seconds)
  run_sweep.py --quick            one seed, prints the headline, writes nothing

A full run takes a few minutes on two cores. Results depend only on the code and
the seeds, not on the number of workers. Standard library only.
"""
import argparse
import json
import sys
import time

from econ_sim import report, sweep
from econ_sim.params import RECOMMENDED, Assumptions

RESULTS = report.OUT / "results.json"
STAGES = {"sweeps": sweep.run_sweeps, "grid": sweep.run_grid, "sensitivity": sweep.run_sensitivity}


def check(results):
    """Stale if the recommended point no longer reproduces, the recommendation is not
    what the grid selects, or a generated file differs from what the results render to."""
    problems = []
    fresh = sweep.evaluate([(Assumptions(), [RECOMMENDED])])[0][0]
    if fresh != {k: v for k, v in report.recommended_row(results).items() if k != "value"}:
        problems.append("the model no longer reproduces results.json; run run_sweep.py")
    pick = sweep.select(results["grid"])
    chosen = (RECOMMENDED.base_xlm, report.recommended_value("tiers"), RECOMMENDED.sponsor_daily_cap)
    if pick is None or (pick["base"], pick["tiers"], pick["cap"]) != chosen:
        problems.append("RECOMMENDED is not what the joint grid selects")
    for path, content in report.outputs(results).items():
        if not path.exists() or path.read_text() != content:
            problems.append(f"{path.relative_to(report.ROOT)} is stale; run run_sweep.py --render")
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--only", choices=STAGES)
    mode.add_argument("--render", action="store_true")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--quick", action="store_true")
    args = parser.parse_args(argv)

    if args.quick:
        row = sweep.evaluate([(Assumptions(), [RECOMMENDED])], sweep.QUICK_SEEDS)[0][0]
        print(json.dumps(row, indent=1))
        return 0
    results = json.loads(RESULTS.read_text()) if RESULTS.exists() else {}
    if args.check:
        problems = check(results)
        for p in problems:
            print(f"error: {p}", file=sys.stderr)
        print("economics: " + ("stale" if problems else "ok"))
        return bool(problems)
    if not args.render:
        for name in [args.only] if args.only else STAGES:
            start = time.time()
            results[name] = STAGES[name]()
            print(f"{name}: {time.time() - start:.0f}s", file=sys.stderr)
            RESULTS.parent.mkdir(parents=True, exist_ok=True)
            RESULTS.write_text(json.dumps(results, indent=1, sort_keys=True) + "\n")
    if set(STAGES) - set(results):
        print("some stages have not been run yet; nothing rendered", file=sys.stderr)
        return 0
    for path, content in report.outputs(results).items():
        path.write_text(content)
    return 0


if __name__ == "__main__":
    sys.exit(main())
