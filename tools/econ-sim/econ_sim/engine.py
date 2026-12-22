"""Daily simulation of one policy in one world.

Order within a day: expiries, releases, investors, users. Investors go first on
purpose: bots watch the ledger, people do not. That is the pessimistic case.
"""
import math
from collections import Counter, defaultdict

from .contract import ACTIVE, RELEASED, STROOPS, Registry, annual_rent_xlm, split
from .world import LENGTHS, uniform

PERSONAL_LEN = 9            # personal names are long, so always base-tier
BELIEF_DECAY = 0.7          # investors mark demand down after each unsold year
SPONSOR_RETRY_DAYS = 7
CENSUS_DAYS = 10
FORGET, NOTICE, FIND, PICK, REVEAL = 0, 1_000_000, 2_000_000, 3_000_000, 4_000_000


def auction_premium(p, days_since_release):
    """PROPOSED rule. Exponentially decaying premium in stroops, zero once it ends."""
    if p.auction_start_xlm <= 0 or not 0 <= days_since_release < p.auction_days:
        return 0
    return round(p.auction_start_xlm * STROOPS * 0.5 ** (days_since_release / p.auction_halflife_days))


class Simulation:
    def __init__(self, protocol, assumptions, world):
        self.p, self.a, self.w = protocol, assumptions, world
        self.reg = Registry(*protocol.contract_args())
        self.tier_max = max((n for n, _ in protocol.tiers_xlm), default=0)
        self.m = Counter()
        self.revenue = Counter()             # stroops by source
        self.revenue_by_year = Counter()
        self.name_days_by_year = Counter()
        self.sponsored_by_year = Counter()
        self.events = defaultdict(list)
        self.dropped = {}                    # name -> release day, while of interest
        self.holder = {}                     # investor address -> investor
        self.next_address = -1
        self.designers, self.income = [], defaultdict(int)
        self.usd = assumptions.xlm_usd / STROOPS   # USD per stroop
        self.years = protocol.period_days / 365
        self.deposit = round(protocol.commit_deposit_xlm * STROOPS)

    # ── helpers ────────────────────────────────────────────────────────────

    def label(self, name):
        """(length, relative value, demand per year)"""
        if name < 0:
            return PERSONAL_LEN, 1.0, 0.0
        lab = self.w.labels[name]
        return lab.length, lab.value, lab.demand

    def earn(self, source, stroops, day):
        self.revenue[source] += stroops
        self.revenue_by_year[day // 365] += stroops

    def fee_income(self, source, stroops, day, referred):
        """Books a fee, net of the PROPOSED referral share."""
        paid = stroops * self.p.referral_bps // 10_000 if referred else 0
        self.m["referral_paid"] += paid
        self.earn(source, stroops - paid, day)

    def premium(self, name, day):
        lease = self.reg.leases.get(name)
        return auction_premium(self.p, day - lease.expiry - lease.grace) if lease else 0

    def claim(self, owner, name, day, kind):
        lease = self.reg.leases.get(name)
        if lease is not None:
            previous = "same" if lease.owner == owner else ("investor" if kind == "investor" else "other")
            self.m[f"reclaim_{previous}"] += 1
        self.reg.claim(owner, name, self.label(name)[0], day)
        self.dropped.pop(name, None)
        self.m[f"claims_{kind}"] += 1
        self.events[self.reg.leases[name].expiry].append(("expire", name))

    # ── investors ──────────────────────────────────────────────────────────

    def expected_sale(self, inv, name, unsold_years=0):
        """Expected resale income (USD) over one lease period."""
        rate, prize = inv.prospects[name]
        if unsold_years:
            rate *= BELIEF_DECAY ** unsold_years
        return (1 - math.exp(-rate * self.years)) * prize

    def holding_cost(self, length):
        """Fee for one period (USD). Investors refer themselves, so they keep the referral."""
        return self.reg.quote(length) * (1 - self.p.referral_bps / 10_000) * self.usd

    def investor_arrives(self, inv):
        """Ranks every label worth holding, best return first."""
        sybil = self.a.sybil_xlm * self.a.xlm_usd
        margin = 1 + inv.margin
        costs = {n: self.holding_cost(n) + sybil for n, _ in LENGTHS}
        paid, free = [], []
        labels, years, exp = self.w.labels, self.years, math.exp
        for name, (rate, prize) in inv.prospects.items():
            gain = (1 - exp(-rate * years)) * prize
            if gain < sybil * margin:
                continue
            length = labels[name].length
            if gain >= costs[length] * margin:
                paid.append((-gain / costs[length], name))
            if length > self.tier_max:
                free.append((-gain, name))
        paid.sort()
        free.sort()
        return {"inv": inv, "paid": [i for _, i in paid], "free": [i for _, i in free],
                "wanted": {i for _, i in paid}, "at": 0, "free_at": 0,
                "cash": inv.budget, "locked_today": 0.0, "left": 0, "held": Counter()}

    def investor_claims(self, state, name, day, sponsored=False):
        inv, length = state["inv"], self.label(name)[0]
        premium = self.premium(name, day)
        if sponsored:
            cost = 0
        else:
            cost = self.holding_cost(length) + premium * self.usd
        # The 1 XLM reserve and the commit deposit come back, but must be on hand.
        # (`sybil_xlm` prices the reserve's capital cost into the decision.)
        locked = (STROOPS + self.deposit) * self.usd
        if cost + locked > state["cash"]:
            return False
        if premium and self.expected_sale(inv, name) < cost * (1 + inv.margin):
            return False
        address, self.next_address = self.next_address, self.next_address - 1
        self.holder[address] = state
        self.claim(address, name, day, "investor")
        state["cash"] -= cost
        # The deposit is tied up until the reveal, so it caps same-day throughput.
        state["locked_today"] += self.deposit * self.usd
        state["cash"] -= self.deposit * self.usd
        if not sponsored:
            self.fee_income("claims", self.reg.quote(length), day, referred=True)
            self.earn("auction", premium, day)
        return True

    def investors_act(self, active, day):
        for state in active:
            state["cash"] += state["locked_today"]
            state["locked_today"], state["left"] = 0.0, state["inv"].rate
        offset = day % len(active) if active else 0
        order = active[offset:] + active[:offset]
        for name in sorted(self.dropped):
            for state in order:
                if state["left"] and name in state["wanted"] and self.investor_claims(state, name, day):
                    state["left"] -= 1
                    break
            else:
                if day - self.dropped[name] >= self.p.auction_days or not self.p.auction_start_xlm:
                    del self.dropped[name]
        for state in order:
            paid = state["paid"]
            while state["left"] and state["at"] < len(paid):
                name = paid[state["at"]]
                if self.reg.available(name, day):
                    if not self.investor_claims(state, name, day):
                        break
                    state["left"] -= 1
                state["at"] += 1

        # Squatters farm the sponsorship budget: a free first period.
        bots = [s for s in order if s["inv"].kind == "squatter"]
        for slot in range(self.p.sponsor_daily_cap if bots else 0):
            state = bots[slot % len(bots)]
            if uniform(state["inv"].seed ^ day, slot) < self.a.bot_screen:
                continue
            free = state["free"]
            while state["free_at"] < len(free) and not self.reg.available(free[state["free_at"]], day):
                state["free_at"] += 1
            if state["free_at"] < len(free) and self.investor_claims(state, free[state["free_at"]], day, True):
                self.sponsor_used += 1
                self.sponsored_by_year[day // 365] += 1
                self.m["sponsored_investor"] += 1

    # ── users ──────────────────────────────────────────────────────────────

    def affordable(self, user, value, length, extra=0):
        fee = self.reg.quote(length)
        return (fee / self.years * self.usd <= user.wtp * value
                and (fee + extra + self.deposit) * self.usd <= user.upfront * value
                and extra * self.usd <= user.wtp * value * self.a.capital_years)

    def user_claims(self, user, name, day, sponsored=False):
        length = self.label(name)[0]
        premium = 0 if sponsored else self.premium(name, day)
        self.claim(user.id, name, day, "genuine")
        if sponsored:
            self.sponsor_used += 1
            self.sponsored_by_year[day // 365] += 1
            self.m["sponsored_genuine"] += 1
        else:
            self.fee_income("claims", self.reg.quote(length), day, referred=user.referral_rank > 0)
            self.earn("auction", premium, day)
            if self.deposit and uniform(user.seed, REVEAL) < self.a.reveal_fail:
                self.earn("deposits", self.deposit, day)

    def user_arrives(self, user, day, waited=0):
        sponsored = False
        if user.needs_sponsor:
            if self.sponsor_used < self.p.sponsor_daily_cap:
                sponsored = True
            elif waited < SPONSOR_RETRY_DAYS and self.p.sponsor_daily_cap:
                self.events[day + 1].append(("wait", (user, waited + 1)))
                return
        self.m["arrived"] += 1
        can_pay = user.self_funds or not user.needs_sponsor

        first = "priced" if (sponsored or can_pay) else "no_funds"
        served = False
        for rank, name in enumerate(user.wants):
            length, value, _ = self.label(name)
            value *= self.a.fallback_value ** rank
            if self.reg.available(name, day):
                free = sponsored and length > self.tier_max and not self.premium(name, day)
                if free or (can_pay and self.affordable(user, value, length, self.premium(name, day))):
                    self.user_claims(user, name, day, free)
                    served = True
                    if rank == 0:
                        first = "access"
                    break
                continue
            lease = self.reg.leases[name]
            state = self.holder.get(lease.owner)
            if rank == 0:
                first = "blocked" if state else "taken"
            if state and can_pay and self.reg.state(name, day) == ACTIVE:
                ask = state["inv"].ask * self.label(name)[1]
                if user.wtp * value * self.a.capital_years >= ask:
                    self.holder.pop(lease.owner)
                    self.reg.transfer(name, user.id, day)
                    state["cash"] += ask
                    self.m["resales"] += 1
                    self.m["resale_usd_cents"] += round(ask * 100)
                    served = True
                    break
        self.m[f"first_{first}"] += 1
        self.m["served"] += served
        if served:
            self.buy_template(user, day)

    # ── lifecycle ──────────────────────────────────────────────────────────

    def expire(self, name, day):
        lease = self.reg.leases.get(name)
        if lease is None or lease.expiry != day:
            return
        length, value, _ = self.label(name)
        state = self.holder.get(lease.owner)
        renews = False
        if state:
            held = state["held"]
            held[name] += 1
            gain = self.expected_sale(state["inv"], name, held[name] * self.years)
            cost = self.holding_cost(length)
            renews = gain >= cost * (1 + state["inv"].margin) and cost <= state["cash"]
            if renews:
                state["cash"] -= cost
            else:
                state["wanted"].discard(name)   # it has just decided this name is not worth it
        else:
            user = self.w.users[lease.owner]
            if day >= user.leaves:
                self.m["lapse_left"] += 1
            elif self.reg.quote(length) / self.years * self.usd > user.wtp * value:
                self.m["lapse_price"] += 1
            elif uniform(user.seed, FORGET + day) < self.a.forget_prob:
                delay = 1 + int(-math.log(1 - uniform(user.seed, NOTICE + day)) * self.a.notice_days)
                if delay < lease.grace:
                    self.events[day + delay].append(("late", name))
                    return
                self.m["lapse_accident"] += 1
                self.events[day + delay].append(("retry", (user, name)))
            else:
                renews = True
        if renews:
            self.renew(name, day)
        else:
            self.events[day + lease.grace].append(("release", name))

    def renew(self, name, day):
        lease = self.reg.leases[name]
        fee = self.reg.renew(lease.owner, self.label(name)[0], 1, day)
        self.fee_income("renewals", fee, day, referred=False)
        self.m["renewals"] += 1
        self.events[lease.expiry].append(("expire", name))

    def retry(self, user, name, day):
        """An owner notices, too late, that the name lapsed."""
        length, value, _ = self.label(name)
        if self.reg.available(name, day) and self.affordable(user, value, length, self.premium(name, day)):
            self.user_claims(user, name, day)
        else:
            self.m["accident_lost"] += 1
            if not self.reg.available(name, day) and self.reg.leases[name].owner in self.holder:
                self.m["accident_hijacked"] += 1

    # ── designers ──────────────────────────────────────────────────────────

    def designer_enters(self, d, day):
        if self.p.template_xlm <= 0:
            return
        share = self.p.template_xlm * self.a.xlm_usd * self.p.designer_bps / 10_000
        crowd = sum(x.quality for x in self.designers) + d.quality
        guess = self.a.users_per_day * 365 * 0.25 * share * d.quality / crowd
        if guess >= d.needs:
            self.designers.append(d)
            self.events[day + 180].append(("review", d))

    def designer_reviews(self, d, day):
        if self.income.pop(d.id, 0) * self.usd * 365 / 180 < d.needs:
            self.designers.remove(d)
        else:
            self.events[day + 180].append(("review", d))

    def buy_template(self, user, day):
        price = round(self.p.template_xlm * STROOPS)
        found = 1 - math.exp(-len(self.designers) / 8)
        if not price or price * self.usd > user.template_wtp or uniform(user.seed, FIND) >= found:
            return
        point = uniform(user.seed, PICK) * sum(d.quality for d in self.designers)
        for d in self.designers:
            point -= d.quality
            if point <= 0:
                break
        designer, treasury = split(price, self.p.designer_bps)
        self.income[d.id] += designer
        self.m["royalties"] += designer
        self.m["template_sales"] += 1
        self.earn("templates", treasury, day)

    # ── main loop ──────────────────────────────────────────────────────────

    def run(self):
        by_day = {k: defaultdict(list) for k in ("users", "investors", "designers")}
        for kind, index in by_day.items():
            for agent in getattr(self.w, kind):
                index[agent.day].append(agent)
        uplift = self.a.referral_uplift * self.p.referral_bps / 10_000
        active = []
        for day in range(self.a.days):
            self.sponsor_used = 0
            late = []
            queue = self.events.pop(day, [])
            for kind, data in queue:
                if kind == "expire":
                    self.expire(data, day)
                elif kind == "late":
                    self.renew(data, day)
                elif kind == "release":
                    if self.reg.state(data, day) == RELEASED:
                        self.m["releases"] += 1
                        if data >= 0:
                            self.dropped[data] = day
                elif kind == "review":
                    self.designer_reviews(data, day)
                else:
                    late.append((kind, data))
            for d in by_day["designers"][day]:
                self.designer_enters(d, day)
            for inv in by_day["investors"][day]:
                active.append(self.investor_arrives(inv))
            self.investors_act(active, day)
            for kind, data in late:
                if kind == "retry":
                    self.retry(*data, day)
                else:
                    self.user_arrives(data[0], day, data[1])
            for user in by_day["users"][day]:
                if user.referral_rank <= uplift:
                    self.user_arrives(user, day)
            if day % CENSUS_DAYS == 0:
                self.census(day, min(CENSUS_DAYS, self.a.days - day))
        return self.result()

    def census(self, day, weight):
        live = contested = squatted = 0
        for name, lease in self.reg.leases.items():
            if day < lease.expiry + lease.grace:
                live += 1
                if name >= 0:
                    contested += 1
                    squatted += lease.owner in self.holder
        self.name_days_by_year[day // 365] += live * weight
        self.m["contested_days"] += contested * weight
        self.m["squatted_days"] += squatted * weight
        self.live, self.squatted = live, squatted

    def cost_xlm(self, year, state_bytes):
        """Treasury outgoings in one year: rent for every live name, the contract's own
        entries, and network fees of sponsored claims."""
        a = self.a
        per_name = annual_rent_xlm(a.network, a.name_bytes, a.name_entries, state_bytes)
        fixed = annual_rent_xlm(a.network, a.fixed_kb * 1024, 20, state_bytes)
        return (self.name_days_by_year[year] / 365 * per_name + fixed
                + self.sponsored_by_year[year] * a.sponsor_tx_xlm)

    def result(self):
        m, a = self.m, self.a
        last = (a.days - 1) // 365
        # Demand that no policy could satisfy: another genuine user was there first.
        attainable = max(m["arrived"] - m["first_taken"], 1)
        income = self.revenue_by_year[last] / STROOPS
        net = a.network
        now, target = (self.cost_xlm(last, s) for s in (net.state_bytes, net.state_target_bytes))
        name_rent = annual_rent_xlm(net, a.name_bytes, a.name_entries, net.state_target_bytes)
        years = a.days / 365
        return {
            "access": m["first_access"] / attainable,
            "blocked": m["first_blocked"] / attainable,
            "priced_out": m["first_priced"] / attainable,
            "no_funds": m["first_no_funds"] / attainable,
            "served": m["served"] / max(m["arrived"], 1),
            "arrived": m["arrived"],
            "claims_genuine": m["claims_genuine"],
            "claims_investor": m["claims_investor"],
            "squatter_share": m["squatted_days"] / max(m["contested_days"], 1),
            "squatted_end": self.squatted,
            "live_end": self.live,
            "resales": m["resales"],
            "resale_usd": m["resale_usd_cents"] / 100,
            "revenue_xlm_year": sum(self.revenue.values()) / STROOPS / years,
            "revenue_last_year": income,
            "cost_now": now,
            "cost_target": target,
            "coverage_now": income / now,
            "coverage_target": income / target,
            "rent_liability_target": self.live * name_rent,
            "releases": m["releases"],
            "reclaim_same": m["reclaim_same"],
            "reclaim_other": m["reclaim_other"],
            "reclaim_investor": m["reclaim_investor"],
            "lapse_rate": m["lapse_accident"] / max(m["served"], 1),
            "accident_lost": m["accident_lost"],
            "accident_hijacked": m["accident_hijacked"],
            "designers": len(self.designers),
            "template_sales": m["template_sales"],
            "royalties_xlm_year": m["royalties"] / STROOPS / years,
            "sponsored_genuine": m["sponsored_genuine"],
            "sponsored_investor": m["sponsored_investor"],
            "referral_paid_xlm": m["referral_paid"] / STROOPS,
            **{f"revenue_{k}": self.revenue[k] / STROOPS / years
               for k in ("claims", "renewals", "templates", "auction", "deposits")},
        }


def simulate(protocol, assumptions, world):
    return Simulation(protocol, assumptions, world).run()
