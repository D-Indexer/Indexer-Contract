"""Parameter sweeps. Every point of a sweep runs on the same worlds (common random
numbers), so differences between points are policy effects rather than luck."""
import math
import multiprocessing
import os
from dataclasses import replace

from .engine import simulate
from .params import RECOMMENDED, Assumptions
from .world import build

SEEDS = (1, 2, 3, 4)
SENSITIVITY_SEEDS = (1, 2)   # 29 scenarios; paired worlds keep the comparison fair
QUICK_SEEDS = (1,)

TIERS = {
    "none": (),
    "low": ((3, 300.0), (4, 80.0)),
    "mid": ((3, 750.0), (4, 200.0)),
    "high": ((3, 1500.0), (4, 400.0)),
    "very high": ((3, 5000.0), (4, 1500.0)),
}
BASE = (0, 2, 5, 10, 15, 20, 30, 45, 70, 100, 200)

# name -> (protocol field, values). One at a time around the recommendation.
SWEEPS = {
    "base": ("base_xlm", BASE),
    "tiers": ("tiers_xlm", tuple(TIERS.values())),
    "period": ("period_days", (30, 90, 180, 365, 730, 1095)),
    "grace": ("grace_days", (14, 30, 45, 60, 90)),
    "royalty": ("designer_bps", (0, 2500, 5000, 6000, 7000, 8000, 9000)),
    "template": ("template_xlm", (5, 10, 20, 40, 80)),
    "sponsor": ("sponsor_daily_cap", (0, 1, 2, 3, 5, 10, 20)),
    "deposit": ("commit_deposit_xlm", (0, 1, 5, 20, 50, 100)),
    "referral": ("referral_bps", (0, 500, 1000, 2000, 3000)),
    "auction": ("auction_start_xlm", (0, 500, 2000, 10000)),
}

GRID_BASE = (10, 15, 20, 30, 45)
GRID_TIERS = ("low", "mid", "high", "very high")
GRID_CAP = (2, 3, 5)

# Assumption -> (low, high). Wide on purpose: these are the numbers nobody knows.
SENSITIVITY = {
    "xlm_usd": (0.05, 0.40),
    "users_per_day": (1.0, 16.0),
    "wtp_usd": (3.0, 20.0),
    "wtp_sigma": (0.7, 1.6),
    "contested_share": (0.3, 0.9),
    "zipf": (0.5, 1.1),
    "squatters": (5, 75),
    "squatter_budget_usd": (300.0, 8000.0),
    "ask_usd": (10.0, 60.0),
    "capital_years": (1.0, 4.0),
    "needs_sponsor": (0.1, 0.7),
    "bot_screen": (0.1, 0.9),
    "forget_prob": (0.03, 0.30),
    "lifetime_years": (1.0, 5.0),
}
SENSITIVITY_BASE = (5, 10, 15, 20, 30, 45)

MIN_COVERAGE = 2.0   # income over costs in year 3, with rent at the network's target state size
MIN_SERVED = 0.80    # share of arrivals that end up with some name
TIE = 0.005          # access differences below this are treated as equal


def _work(job):
    assumptions, seed, protocols = job
    world = build(assumptions, seed)
    return [simulate(p, assumptions, world) for p in protocols]


def summarise(runs):
    """Mean of every metric over seeds, and the standard error of `access`."""
    n = len(runs)
    out = {k: round(sum(r[k] for r in runs) / n, 4) for k in runs[0]}
    if n > 1:
        var = sum((r["access"] - out["access"]) ** 2 for r in runs) / (n - 1)
        out["access_se"] = round(math.sqrt(var / n), 4)
    return out


def evaluate(cases, seeds=SEEDS, workers=None):
    """`cases`: list of (assumptions, [protocols]). Returns a matching list of lists."""
    jobs = [(a, s, ps) for a, ps in cases for s in seeds]
    workers = min(workers or os.cpu_count() or 1, len(jobs))
    if workers > 1:
        with multiprocessing.Pool(workers) as pool:
            done = pool.map(_work, jobs, chunksize=1)
    else:
        done = [_work(j) for j in jobs]
    out = []
    for i, (_, protocols) in enumerate(cases):
        by_seed = done[i * len(seeds):(i + 1) * len(seeds)]
        out.append([summarise([runs[k] for runs in by_seed]) for k in range(len(protocols))])
    return out


def select(rows):
    """The recommendation rule. Of the points that keep the treasury solvent under
    stressed rent and serve most arrivals, take the best access; break near-ties by
    fewer names blocked by squatters. `rows` are dicts holding the metrics."""
    ok = [r for r in rows if r["coverage_target"] >= MIN_COVERAGE and r["served"] >= MIN_SERVED]
    if not ok:
        return None
    best = max(r["access"] for r in ok)
    return min((r for r in ok if r["access"] >= best - TIE), key=lambda r: r["blocked"])


def run_sweeps(seeds=SEEDS, base=RECOMMENDED, assumptions=Assumptions()):
    points = [(name, v, replace(base, **{field: v}))
              for name, (field, values) in SWEEPS.items() for v in values]
    unique = list(dict.fromkeys(p for _, _, p in points))
    rows = dict(zip(unique, evaluate([(assumptions, unique)], seeds)[0]))
    out = {name: [] for name in SWEEPS}
    for name, value, p in points:
        shown = next(k for k, t in TIERS.items() if t == value) if name == "tiers" else value
        out[name].append({"value": shown, **rows[p]})
    return out


def run_grid(seeds=SEEDS, base=RECOMMENDED, assumptions=Assumptions()):
    keys = [(b, t, c) for b in GRID_BASE for t in GRID_TIERS for c in GRID_CAP]
    protocols = [replace(base, base_xlm=float(b), tiers_xlm=TIERS[t], sponsor_daily_cap=c)
                 for b, t, c in keys]
    rows = evaluate([(assumptions, protocols)], seeds)[0]
    return [{"base": b, "tiers": t, "cap": c, **r} for (b, t, c), r in zip(keys, rows)]


def run_sensitivity(seeds=SENSITIVITY_SEEDS, base=RECOMMENDED, assumptions=Assumptions()):
    """Re-optimises the base fee in every scenario: does the advice survive?"""
    protocols = [replace(base, base_xlm=float(b)) for b in SENSITIVITY_BASE]
    scenarios = [("baseline", None, assumptions)]
    for name, bounds in SENSITIVITY.items():
        scenarios += [(name, v, assumptions.with_(**{name: v})) for v in bounds]
    results = evaluate([(a, protocols) for _, _, a in scenarios], seeds)
    return [{"assumption": name, "value": value,
             "points": [{"base": b, **r} for b, r in zip(SENSITIVITY_BASE, rows)]}
            for (name, value, _), rows in zip(scenarios, results)]
