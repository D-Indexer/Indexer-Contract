"""Draws the populations. The world depends only on (assumptions, seed), never on
protocol parameters, so every point of a sweep faces exactly the same people."""
import bisect
import math
import random
from dataclasses import dataclass
from itertools import accumulate

LENGTHS = ((3, 0.04), (4, 0.11), (5, 0.18), (6, 0.20), (7, 0.17), (8, 0.13), (9, 0.09), (10, 0.08))
MASK = (1 << 64) - 1
MAX_REFERRAL_UPLIFT = 1.0


def uniform(seed, n):
    """n-th uniform of an agent (splitmix64). Random access, so a policy that causes
    more renewals does not shift the draws behind any other decision."""
    z = (seed + (n + 1) * 0x9E3779B97F4A7C15) & MASK
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
    return ((z ^ (z >> 31)) >> 11) / (1 << 53)


@dataclass(slots=True)
class Label:
    id: int
    length: int
    demand: float   # genuine first-choice requests per year
    value: float    # relative to an ordinary name


@dataclass(slots=True)
class User:
    id: int
    day: int
    wants: tuple          # label ids; negative ids are personal, uncontested names
    wtp: float            # USD per year for an ordinary name
    upfront: float        # USD in one transaction
    leaves: int           # day interest is lost
    needs_sponsor: bool
    self_funds: bool
    template_wtp: float
    referral_rank: float  # 0 = arrives anyway; >0 = arrives once uplift reaches this
    seed: int


@dataclass(slots=True)
class Investor:
    id: int
    kind: str             # "squatter" or "speculator"
    day: int
    budget: float         # USD
    rate: int
    margin: float
    ask: float            # USD for an ordinary name
    max_len: int
    seed: int
    prospects: dict       # label id -> (expected sales per year, sale price in USD)


@dataclass(slots=True)
class Designer:
    id: int
    day: int
    quality: float
    needs: float          # USD per year


@dataclass(slots=True)
class World:
    labels: list
    users: list
    investors: list
    designers: list


def poisson(rng, mean):
    limit, k, p = math.exp(-mean), 0, rng.random()
    while p > limit:
        k += 1
        p *= rng.random()
    return k


def lognormal(rng, median, sigma):
    return median * math.exp(rng.gauss(0, sigma))


def prospects(a, labels, ask, max_len, seed):
    """What an investor believes about each label: how often a genuine user wants it
    and would pay the ask. Investors know true demand up to a factor of e^±0.5."""
    z = math.log(ask / (a.capital_years * a.wtp_usd)) / (a.wtp_sigma * math.sqrt(2))
    can_pay = 0.5 * math.erfc(z)
    return {lab.id: (lab.demand * can_pay * math.exp(uniform(seed, lab.id) - 0.5), ask * lab.value)
            for lab in labels if lab.length <= max_len}


def build(a, seed):
    # One stream per population: changing one does not reshuffle the others.
    streams = {k: random.Random(f"{seed}/{k}") for k in ("labels", "users", "investors", "designers")}

    rng = streams["labels"]
    cum = list(accumulate(w for _, w in LENGTHS))
    weights = [1 / (i + 1) ** a.zipf for i in range(a.pool)]
    cum_weights = list(accumulate(weights))
    per_year = a.users_per_day * 365 * a.contested_share / cum_weights[-1]
    special = {3: a.short_value_3, 4: a.short_value_4}
    labels = []
    for i in range(a.pool):
        length = LENGTHS[min(bisect.bisect(cum, rng.random() * cum[-1]), len(LENGTHS) - 1)][0]
        labels.append(Label(i, length, weights[i] * per_year, special.get(length, 1.0)))

    rng = streams["users"]
    shape = [1 + (a.launch_boost - 1) * math.exp(-d / 60) for d in range(a.days)]
    scale = a.users_per_day * a.days / sum(shape)
    users = []

    def contested():
        return min(bisect.bisect(cum_weights, rng.random() * cum_weights[-1]), a.pool - 1)

    for day in range(a.days):
        base = poisson(rng, scale * shape[day])
        for k in range(base + poisson(rng, scale * shape[day] * MAX_REFERRAL_UPLIFT)):
            uid = len(users)
            first = contested() if rng.random() < a.contested_share else -(2 * uid + 1)
            second = contested() if rng.random() < a.contested_share / 2 else -(2 * uid + 1)
            users.append(User(
                uid, day, tuple(dict.fromkeys((first, second, -(2 * uid + 2)))),
                lognormal(rng, a.wtp_usd, a.wtp_sigma), lognormal(rng, a.upfront_usd, 1.0),
                day + int(rng.expovariate(1 / (365 * a.lifetime_years))),
                rng.random() < a.needs_sponsor, rng.random() < a.onboard_without,
                lognormal(rng, a.template_wtp_usd, 1.0),
                0.0 if k < base else MAX_REFERRAL_UPLIFT * (1 - rng.random()),
                rng.getrandbits(64)))

    rng = streams["investors"]
    investors = []
    for i in range(a.squatters + a.speculators):
        bulk = i < a.squatters
        # Two thirds show up around launch, the rest at any time.
        day = int(rng.expovariate(1 / 20)) if rng.random() < 0.67 else int(rng.random() * a.days)
        budget = lognormal(rng, a.squatter_budget_usd if bulk else a.speculator_budget_usd, 1.0)
        ask = lognormal(rng, a.ask_usd * (1 if bulk else 3), 0.3)
        max_len, own = 99 if bulk else 5, rng.getrandbits(64)
        investors.append(Investor(
            i, "squatter" if bulk else "speculator", day, budget,
            a.squatter_rate if bulk else 3, 0.3 if bulk else 0.6, ask, max_len, own,
            prospects(a, labels, ask, max_len, own)))

    rng = streams["designers"]
    designers = [Designer(i, int(rng.random() * a.days * 0.5), lognormal(rng, 1.0, 0.8),
                          lognormal(rng, a.designer_income_usd, 0.8)) for i in range(a.designers)]
    return World(labels, users, investors, designers)
