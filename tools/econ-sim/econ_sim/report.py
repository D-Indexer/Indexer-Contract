"""Turns sweep results into charts and the generated block of docs/ECONOMICS.md."""
from . import charts
from .contract import ROOT, annual_rent_xlm
from .params import RECOMMENDED, Assumptions, documented
from .sweep import MIN_COVERAGE, SENSITIVITY_BASE, SWEEPS, select

DOC = ROOT / "docs" / "ECONOMICS.md"
OUT = ROOT / "docs" / "economics"
BEGIN, END = "<!-- BEGIN GENERATED:economics -->", "<!-- END GENERATED:economics -->"

PCT, NUM, TIMES, FEE = "{:.1%}".format, "{:,.0f}".format, "{:.1f}x".format, "{:g}".format
TABLES = {
    "base": ("Base fee", "XLM / year", (
        ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT), ("priced_out", "Priced out", PCT),
        ("served", "Got any name", PCT), ("claims_investor", "Squatter claims", NUM),
        ("claims_genuine", "Genuine claims", NUM), ("squatter_share", "Contested names squatted", PCT),
        ("revenue_last_year", "Year 3 income (XLM)", NUM), ("coverage_target", "Coverage, stressed rent", TIMES))),
    "tiers": ("Short-name tiers", "Tier set", (
        ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT), ("priced_out", "Priced out", PCT),
        ("claims_investor", "Squatter claims", NUM), ("revenue_last_year", "Year 3 income (XLM)", NUM))),
    "period": ("Lease period", "Days", (
        ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT), ("priced_out", "Priced out", PCT),
        ("lapse_rate", "Lapsed by accident", PCT), ("releases", "Releases", NUM),
        ("reclaim_investor", "Re-claimed by squatters", NUM), ("coverage_target", "Coverage, stressed rent", TIMES))),
    "grace": ("Grace period", "Days", (
        ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT), ("lapse_rate", "Lapsed by accident", PCT),
        ("accident_lost", "Never recovered", NUM), ("reclaim_same", "Re-claimed by same owner", NUM),
        ("reclaim_other", "Re-claimed by another user", NUM), ("reclaim_investor", "Re-claimed by squatters", NUM))),
    "royalty": ("Designer royalty", "Basis points", (
        ("designers", "Active designers", FEE), ("template_sales", "Template sales", NUM),
        ("royalties_xlm_year", "Royalties (XLM / year)", NUM),
        ("revenue_templates", "Treasury share (XLM / year)", NUM), ("coverage_target", "Coverage, stressed rent", TIMES))),
    "template": ("Template price", "XLM", (
        ("designers", "Active designers", FEE), ("template_sales", "Template sales", NUM),
        ("royalties_xlm_year", "Royalties (XLM / year)", NUM),
        ("revenue_templates", "Treasury share (XLM / year)", NUM))),
    "sponsor": ("Sponsored claims", "Per day", (
        ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT), ("served", "Got any name", PCT),
        ("sponsored_genuine", "Sponsored: genuine", NUM), ("sponsored_investor", "Sponsored: squatters", NUM),
        ("coverage_target", "Coverage, stressed rent", TIMES))),
    "deposit": ("Commit deposit (proposed rule)", "XLM", (
        ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT), ("priced_out", "Priced out", PCT),
        ("claims_investor", "Squatter claims", NUM), ("revenue_deposits", "Forfeits (XLM / year)", NUM))),
    "referral": ("Referral share (proposed rule)", "Basis points", (
        ("arrived", "Arrivals", NUM), ("access", "Got first choice", PCT), ("blocked", "Blocked", PCT),
        ("claims_investor", "Squatter claims", NUM), ("referral_paid_xlm", "Referrals paid (XLM)", NUM),
        ("revenue_last_year", "Year 3 income (XLM)", NUM))),
    "auction": ("Release auction (proposed rule)", "Opening premium, XLM", (
        ("access", "Got first choice", PCT), ("accident_lost", "Never recovered", NUM),
        ("reclaim_other", "Re-claimed by another user", NUM), ("reclaim_investor", "Re-claimed by squatters", NUM),
        ("revenue_auction", "Auction income (XLM / year)", NUM))),
}


def table(header, rows):
    line = "| " + " | ".join(header) + " |"
    return [line, "|" + "---|" * len(header)] + ["| " + " | ".join(r) + " |" for r in rows]


def recommended_value(name):
    value = getattr(RECOMMENDED, SWEEPS[name][0])
    if name == "tiers":
        from .sweep import TIERS
        return next(k for k, t in TIERS.items() if t == value)
    return value


def recommended_row(results):
    return next(r for r in results["sweeps"]["base"] if r["value"] == RECOMMENDED.base_xlm)


def sensitivity_rows(results):
    """Per assumption value: best base fee, and the access lost by not switching to it."""
    out = []
    for s in results["sensitivity"]:
        points = s["points"]
        best = select(points)
        ours = next(p for p in points if p["base"] == RECOMMENDED.base_xlm)
        top = best or max(points, key=lambda p: p["access"])
        out.append({"assumption": s["assumption"], "value": s["value"], "best": top["base"],
                    "feasible": best is not None, "ours": ours,
                    "regret": max(top["access"] - ours["access"], 0)})
    return out


def headline(results):
    r = recommended_row(results)
    years = Assumptions().days / 365
    return table(("Outcome at the recommended parameters", "Value"), [
        ("Arrivals who get their first-choice name at the protocol price*", PCT(r["access"])),
        ("... blocked by a squatter or speculator*", PCT(r["blocked"])),
        ("... find it too expensive*", PCT(r["priced_out"])),
        ("Arrivals who end up with some name", PCT(r["served"])),
        ("Claims over three years: genuine / squatter", f"{NUM(r['claims_genuine'])} / {NUM(r['claims_investor'])}"),
        ("Contested names held by squatters (time-weighted)", PCT(r["squatter_share"])),
        ("Treasury income in year 3", f"{NUM(r['revenue_last_year'])} XLM"),
        ("Treasury costs in year 3: rent today / rent at target state",
         f"{NUM(r['cost_now'])} / {NUM(r['cost_target'])} XLM"),
        ("Coverage: rent today / rent at target state", f"{TIMES(r['coverage_now'])} / {TIMES(r['coverage_target'])}"),
        ("Rent liability, next 12 months at target state", f"{NUM(r['rent_liability_target'])} XLM"),
        ("Names released per year, and re-claimed by anyone",
         f"{NUM(r['releases'] / years)} / "
         f"{NUM((r['reclaim_same'] + r['reclaim_other'] + r['reclaim_investor']) / years)}"),
    ]) + ["", "\\* Share of arrivals whose first choice was not already held by another genuine user."]


def render(results):
    a, net = Assumptions(), Assumptions().network
    sweeps = results["sweeps"]
    out = ["### Result at the recommended parameters", "", *headline(results), "",
           "### Rent per name", ""]
    out += table(("Network state size", "Rent per name (XLM / year)"), [
        (f"{size / 1e9:.2f} GB ({why})", f"{annual_rent_xlm(net, a.name_bytes, a.name_entries, size):.2f}")
        for size, why in ((net.state_bytes, "measured 2026-12-22"), (2.5e9, "between"),
                          (net.state_target_bytes, "network target"))])
    images = {"base": ("base-fee.svg", "Outcome for first-choice names by base fee"),
              "period": ("lease.svg", "Squatting and accidental lapses by lease and grace period"),
              "sponsor": ("sponsorship.svg", "Sponsored claims by who receives them")}
    for name, (title, unit, columns) in TABLES.items():
        out += ["", f"### {title}", ""]
        if name in images:
            out += [f"![{images[name][1]}](economics/{images[name][0]})", ""]
        if name == "base":
            out += ["![Treasury coverage by base fee](economics/coverage.svg)", ""]
        chosen = recommended_value(name)
        rows = []
        for r in sweeps[name]:
            v = r["value"] if isinstance(r["value"], str) else f"{r['value']:,g}"
            if r["value"] == chosen:
                v = f"**{v}**"
            rows.append([v] + [f(r[k]) for k, _, f in columns])
        out += table((unit, *(c[1] for c in columns)), rows)
    out += ["", "### Joint grid: ten best combinations", ""]
    grid = results["grid"]
    top = sorted(grid, key=lambda r: -r["access"])[:10]
    out += table(("Base (XLM / year)", "Tiers", "Sponsored / day", "Got first choice", "Std. error",
                  "Blocked", "Got any name", "Coverage, stressed rent"),
                 [(str(r["base"]), r["tiers"], str(r["cap"]), PCT(r["access"]), PCT(r["access_se"]),
                   PCT(r["blocked"]), PCT(r["served"]), TIMES(r["coverage_target"])) for r in top])
    pick = select(grid)
    out += ["", f"The selection rule picks base {pick['base']}, tiers \"{pick['tiers']}\", "
                f"{pick['cap']} sponsored claims per day."]
    out += ["", "### Sensitivity", "", "![Best base fee under each assumption](economics/sensitivity.svg)", "",
            f"\"Best fee\" re-optimises over {', '.join(map(str, SENSITIVITY_BASE))} XLM. \"Lost by keeping ours\" is the "
            "first-choice access given up by staying at the recommendation.", ""]
    rows = []
    for s in sensitivity_rows(results):
        note = "" if s["feasible"] else " (no fee meets the constraints)"
        rows.append((f"`{s['assumption']}`" if s["value"] is not None else "baseline",
                     "" if s["value"] is None else FEE(s["value"]), f"{s['best']}{note}", PCT(s["ours"]["access"]),
                     PCT(s["ours"]["blocked"]), TIMES(s["ours"]["coverage_target"]), PCT(s["regret"])))
    out += table(("Assumption", "Value", "Best fee", "First choice at ours", "Blocked at ours",
                  "Coverage at ours", "Lost by keeping ours"), rows)
    out += ["", "### Assumptions", ""]
    out += table(("Name", "Value", "Basis", "Meaning"),
                 [(f"`{n}`", f"{v:,g}", src, why) for n, v, src, why in documented()])
    return "\n".join(out)


def chart_files(results):
    s, p, years = results["sweeps"], RECOMMENDED, Assumptions().days / 365
    pairs = {}
    for row in sensitivity_rows(results):
        if row["value"] is not None:
            pairs.setdefault(row["assumption"], []).append(row)
    dumbbells = [(n, lo["value"], hi["value"], lo["best"], hi["best"]) for n, (lo, hi) in pairs.items()]
    dumbbells.sort(key=lambda r: -abs(SENSITIVITY_BASE.index(r[3]) - SENSITIVITY_BASE.index(r[4])))
    return {
        "base-fee.svg": charts.base_chart(s["base"], p.base_xlm),
        "coverage.svg": charts.coverage_chart(s["base"], p.base_xlm, MIN_COVERAGE),
        "lease.svg": charts.lease_chart(s["period"], s["grace"], p.period_days, p.grace_days),
        "sponsorship.svg": charts.sponsor_chart(s["sponsor"], p.sponsor_daily_cap, years),
        "sensitivity.svg": charts.sensitivity_chart(dumbbells, int(p.base_xlm), SENSITIVITY_BASE),
    }


def splice(doc, block):
    head, rest = doc.split(BEGIN)
    return f"{head}{BEGIN}\n{block}\n{END}{rest.split(END)[1]}"


def outputs(results):
    """Path -> expected content for every generated file."""
    files = {OUT / name: svg for name, svg in chart_files(results).items()}
    files[DOC] = splice(DOC.read_text(), render(results))
    return files
