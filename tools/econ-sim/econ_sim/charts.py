"""Static SVG charts, written by hand so the output is dependency-free and
byte-for-byte reproducible. Light surface only: GitHub shows them as images."""
import math

INK, MUTED, GRID, SURFACE = "#191919", "#666666", "#e4e4e4", "#ffffff"
SERIES = ("#257de0", "#f47230", "#00b894")
FONT = "font-family='system-ui, -apple-system, Segoe UI, sans-serif'"


def text(x, y, s, size=12, fill=MUTED, anchor="start", weight=400):
    s = str(s).replace("&", "&amp;").replace("<", "&lt;")
    return (f"<text x='{x:.1f}' y='{y:.1f}' font-size='{size}' fill='{fill}' "
            f"text-anchor='{anchor}' font-weight='{weight}'>{s}</text>")


def document(width, height, title, body):
    return (f"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {width} {height}' width='{width}' "
            f"height='{height}' role='img' aria-label='{title}' {FONT}>\n"
            f"<rect width='{width}' height='{height}' fill='{SURFACE}'/>\n" + "\n".join(body) + "\n</svg>\n")


def dot(x, y, color):
    return f"<circle cx='{x:.1f}' cy='{y:.1f}' r='5' fill='{color}' stroke='{SURFACE}' stroke-width='2'/>"


def dashed(x1, y1, x2, y2):
    return (f"<line x1='{x1:.1f}' y1='{y1:.1f}' x2='{x2:.1f}' y2='{y2:.1f}' stroke='{MUTED}' "
            "stroke-width='1.5' stroke-dasharray='6 4'/>")


def panel(x0, y0, w, h, title, xs, xlabel, series, ticks, fmt, log=False, mark=None, ref=None):
    """One line chart. `series`: [(name, values)]; x positions are evenly spaced."""
    lo, hi = ticks[0], ticks[-1]
    left, top, right, bottom = x0 + 44, y0 + 58, x0 + w - 16, y0 + h - 44

    def py(v):
        if log:
            v, a, b = (math.log10(max(t, lo)) for t in (v, lo, hi))
        else:
            a, b = lo, hi
        return bottom - (v - a) / (b - a) * (bottom - top)

    def px(i):
        return left + 12 + i * (right - left - 24) / max(len(xs) - 1, 1)

    out = [text(x0 + 4, y0 + 18, title, 14, INK, weight=600)]
    cx = x0 + 4
    if len(series) > 1:
        for k, (name, _) in enumerate(series):
            out.append(f"<line x1='{cx}' x2='{cx + 16}' y1='{y0 + 36}' y2='{y0 + 36}' "
                       f"stroke='{SERIES[k]}' stroke-width='3' stroke-linecap='round'/>")
            out.append(text(cx + 22, y0 + 40, name))
            cx += 22 + 6.4 * len(name) + 20
    for t in ticks:
        out.append(f"<line x1='{left}' x2='{right}' y1='{py(t):.1f}' y2='{py(t):.1f}' stroke='{GRID}'/>")
        out.append(text(left - 8, py(t) + 4, fmt(t), 11, anchor="end"))
    for i, x in enumerate(xs):
        chosen = i == mark
        out.append(text(px(i), bottom + 17, f"{x:,}" if isinstance(x, int) else x, 11,
                        INK if chosen else MUTED, "middle", 700 if chosen else 400))
    out.append(text((left + right) / 2, bottom + 36, xlabel, 11, anchor="middle"))
    if mark is not None:
        out.append(dashed(px(mark), top - 4, px(mark), bottom))
    if ref is not None:
        out.append(dashed(left, py(ref[1]), right, py(ref[1])))
        out.append(text(right, py(ref[1]) - 6, ref[0], 11, anchor="end"))
    for k, (_, values) in enumerate(series):
        pts = " ".join(f"{px(i):.1f},{py(v):.1f}" for i, v in enumerate(values))
        out.append(f"<polyline points='{pts}' fill='none' stroke='{SERIES[k]}' stroke-width='2' "
                   "stroke-linejoin='round' stroke-linecap='round'/>")
        out += [dot(px(i), py(v), SERIES[k]) for i, v in enumerate(values)]
    return out


def percent(t):
    return f"{t * 100:g}%"


def column(rows, key):
    return [r[key] for r in rows]


def base_chart(rows, chosen):
    xs = column(rows, "value")
    return document(720, 360, "Outcome for first-choice names by base fee", panel(
        8, 8, 704, 344, "What happens to a user's first-choice name, by base fee", xs,
        "Base fee, XLM per year (steps not to scale; dashed line = recommended)",
        [("Got it at the protocol price", column(rows, "access")),
         ("Held by a squatter or speculator", column(rows, "blocked")),
         ("Too expensive", column(rows, "priced_out"))],
        (0, 0.2, 0.4, 0.6, 0.8), percent, mark=xs.index(chosen)))


def coverage_chart(rows, chosen, minimum):
    xs = column(rows, "value")
    return document(720, 340, "Treasury coverage by base fee", panel(
        8, 8, 704, 324, "Treasury income divided by its costs in year 3 (log scale)", xs,
        "Base fee, XLM per year (steps not to scale; vertical dashed line = recommended)",
        [("Rent at today's price", column(rows, "coverage_now")),
         ("Rent when network state hits its target", column(rows, "coverage_target"))],
        (0.1, 1, 10, 100), lambda t: f"{t:g}x", log=True, mark=xs.index(chosen),
        ref=(f"Required: {minimum:g}x", minimum)))


def lease_chart(periods, graces, period, grace):
    names = [("First choice blocked", "blocked"), ("Lapsed by accident", "lapse_rate")]
    ticks = (0, 0.1, 0.2, 0.3, 0.4)
    body = []
    for x0, rows, chosen, title, label in (
            (8, periods, period, "Lease period", "Lease period, days (price per year held constant)"),
            (368, graces, grace, "Grace period", "Grace period, days")):
        xs = column(rows, "value")
        body += panel(x0, 8, 344, 324, title, xs, label, [(n, column(rows, k)) for n, k in names],
                      ticks, percent, mark=xs.index(chosen))
    return document(720, 340, "Squatting and accidental lapses by lease and grace period", body)


def sponsor_chart(rows, chosen, years):
    xs = column(rows, "value")
    series = [("Genuine users", [r["sponsored_genuine"] / years for r in rows]),
              ("Squatters", [r["sponsored_investor"] / years for r in rows])]
    top = max(max(v) for _, v in series)
    step = next(s for s in (100, 200, 250, 500, 1000, 2000, 5000) if top / s <= 5)
    ticks = [i * step for i in range(math.ceil(top / step) + 1)]
    return document(720, 340, "Sponsored claims by who receives them", panel(
        8, 8, 704, 324, "Who receives treasury-sponsored claims (per year)", xs,
        "Sponsored claims allowed per day (dashed line = recommended)", series, ticks,
        lambda t: f"{t:,}", mark=xs.index(chosen)))


def sensitivity_chart(rows, baseline, bases):
    """`rows`: (assumption, low value, high value, best fee at low, best fee at high)."""
    left, right, top, step = 300, 690, 84, 26
    height = top + step * len(rows) + 48
    bottom = top + step * len(rows)

    def px(fee):
        return left + bases.index(fee) * (right - left) / (len(bases) - 1)

    out = [text(12, 26, "Best base fee when one assumption is wrong", 14, INK, weight=600)]
    for x, color, name in ((12, SERIES[0], "Assumption at its low value"),
                           (212, SERIES[1], "Assumption at its high value")):
        out += [dot(x + 6, 46, color), text(x + 18, 50, name)]
    for fee in bases:
        out.append(f"<line x1='{px(fee):.1f}' x2='{px(fee):.1f}' y1='{top - 8}' y2='{bottom}' stroke='{GRID}'/>")
        out.append(text(px(fee), bottom + 18, fee, 11, anchor="middle"))
    out.append(dashed(px(baseline), top - 8, px(baseline), bottom))
    out.append(text(px(baseline), top - 14, f"Recommended: {baseline}", 11, anchor="middle"))
    out.append(text((left + right) / 2, bottom + 36, "Best base fee, XLM per year (steps not to scale)",
                    11, anchor="middle"))
    for i, (name, lo, hi, best_lo, best_hi) in enumerate(rows):
        y = top + step * i + step / 2
        out.append(text(left - 24, y + 4, f"{name} ({lo:g} to {hi:g})", 12, INK, "end"))
        a, b = px(best_lo), px(best_hi)
        if a == b:   # same answer both ways: sit the dots side by side
            a, b = a - 5, b + 5
        out.append(f"<line x1='{a:.1f}' x2='{b:.1f}' y1='{y}' y2='{y}' stroke='{MUTED}' stroke-width='2'/>")
        out += [dot(a, y, SERIES[0]), dot(b, y, SERIES[1])]
    return document(720, height, "Best base fee under each assumption", out)
