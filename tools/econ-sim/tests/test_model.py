"""Mechanics of the populations, the daily engine and the sweeps."""
import math
import pathlib
import sys
import unittest
from collections import Counter
from dataclasses import replace

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from econ_sim import sweep  # noqa: E402
from econ_sim.contract import ACTIVE, STROOPS  # noqa: E402
from econ_sim.engine import Simulation, auction_premium, simulate  # noqa: E402
from econ_sim.params import RECOMMENDED, Assumptions, Protocol, documented  # noqa: E402
from econ_sim.world import Investor, Label, User, World, build, uniform  # noqa: E402

A = Assumptions(days=800, users_per_day=1.5, pool=400, squatters=4, speculators=10, designers=20)
FREE = replace(RECOMMENDED, base_xlm=0.0)
CHEAP = Protocol(base_xlm=10.0, tiers_xlm=(), sponsor_daily_cap=0)


def user(uid=0, day=0, wants=(0, -1), **kw):
    fields = dict(wtp=50.0, upfront=500.0, leaves=10_000, needs_sponsor=False, self_funds=True,
                  template_wtp=0.0, referral_rank=0.0, seed=uid)
    fields.update(kw)
    return User(uid, day, wants, **fields)


def squatter(day=0, budget=1e6, rate=10, sales=5.0, prize=25.0, labels=1):
    return Investor(0, "squatter", day, budget, rate, 0.3, 25.0, 99, 1, {i: (sales, prize) for i in range(labels)})


def run(users=(), investors=(), protocol=CHEAP, days=800, labels=1, **assumptions):
    a = Assumptions(days=days, **{"forget_prob": 0.0, **assumptions})
    world = World([Label(i, 7, 1.0, 1.0) for i in range(labels)], list(users), list(investors), [])
    sim = Simulation(protocol, a, world)
    return sim, sim.run()


class Worlds(unittest.TestCase):
    def test_same_seed_same_world_and_different_seed_differs(self):
        self.assertEqual(build(A, 1), build(A, 1))
        self.assertNotEqual(build(A, 1).users, build(A, 2).users)

    def test_populations_have_independent_streams(self):
        more = build(A.with_(squatters=9), 1)
        self.assertEqual(more.users, build(A, 1).users)

    def test_arrivals_match_the_configured_mean(self):
        base = sum(u.referral_rank == 0 for u in build(Assumptions(), 1).users)
        self.assertAlmostEqual(base / (4 * 1095), 1, delta=0.05)

    def test_demand_adds_up(self):
        a = Assumptions()
        total = sum(lab.demand for lab in build(a, 1).labels)
        self.assertAlmostEqual(total, a.users_per_day * 365 * a.contested_share)

    def test_uniform_is_flat_and_in_range(self):
        draws = [uniform(7, n) for n in range(20_000)]
        self.assertTrue(all(0 <= d < 1 for d in draws))
        self.assertAlmostEqual(sum(draws) / len(draws), 0.5, delta=0.01)


class Users(unittest.TestCase):
    def test_claim_and_two_renewals_are_charged(self):
        _, r = run([user()])
        self.assertEqual((r["access"], r["claims_genuine"], r["live_end"]), (1, 1, 1))
        self.assertAlmostEqual(r["revenue_claims"] * 800 / 365, 10)
        self.assertAlmostEqual(r["revenue_renewals"] * 800 / 365, 20)

    def test_unaffordable_first_choice_is_priced_out(self):
        for broke in ({"wtp": 0.5}, {"upfront": 0.5}):
            _, r = run([user(**broke)])
            self.assertEqual((r["priced_out"], r["served"]), (1, 0))

    def test_taken_by_a_genuine_user_is_not_held_against_the_policy(self):
        _, r = run([user(0), user(1, day=1, wants=(0, -3))])
        self.assertEqual((r["access"], r["served"], r["blocked"]), (1, 1, 0))

    def test_losing_interest_releases_the_name_after_grace(self):
        sim, r = run([user(leaves=100)], days=500)
        self.assertEqual((r["releases"], sim.m["lapse_left"], r["live_end"]), (1, 1, 0))

    def test_forgetful_owner_renews_in_grace_or_reclaims(self):
        sim, r = run([user()], days=400, forget_prob=1.0, notice_days=1e-6)
        self.assertEqual((r["releases"], sim.m["renewals"]), (0, 1))
        sim, r = run([user(seed=3)], days=600, forget_prob=1.0, notice_days=200.0)
        self.assertEqual(sim.m["lapse_accident"], 1)
        self.assertEqual((r["reclaim_same"], r["accident_lost"]), (1, 0))


class Investors(unittest.TestCase):
    def test_takes_profitable_names_up_to_the_daily_rate(self):
        sim, r = run(investors=[squatter(labels=5, rate=2)], labels=5, days=2)
        self.assertEqual(r["claims_investor"], 4)
        self.assertEqual(len({lease.owner for lease in sim.reg.leases.values()}), 4)  # one address each

    def test_leaves_unprofitable_names_alone(self):
        self.assertEqual(run(investors=[squatter(sales=0.01)])[1]["claims_investor"], 0)

    def test_budget_binds(self):
        # Each name costs 10 XLM = 1.10 USD and needs a further 0.11 USD on hand.
        _, r = run(investors=[squatter(labels=5, budget=2.5)], labels=5, days=5)
        self.assertEqual(r["claims_investor"], 2)

    def test_blocks_poorer_users_and_sells_to_richer_ones(self):
        _, r = run([user(wtp=5.0, day=1)], [squatter()], days=30)
        self.assertEqual((r["blocked"], r["resales"], r["served"]), (1, 0, 1))
        sim, r = run([user(wtp=50.0, day=1)], [squatter()], days=30)
        self.assertEqual((r["blocked"], r["resales"], r["resale_usd"]), (1, 1, 25))
        self.assertEqual(sim.reg.leases[0].owner, 0)

    def test_gives_up_when_unsold_and_does_not_buy_it_straight_back(self):
        sim, r = run(investors=[squatter(sales=0.09)], days=1095)
        self.assertEqual((r["claims_investor"], r["releases"], r["reclaim_investor"]), (1, 1, 0))
        self.assertGreater(sim.m["renewals"], 0)

    def test_catches_a_dropped_name(self):
        _, r = run([user(leaves=1)], [squatter(day=5)], days=500)
        self.assertEqual(r["reclaim_investor"], 1)


class Treasury(unittest.TestCase):
    def test_sponsored_claim_is_free_and_capped(self):
        p = replace(CHEAP, sponsor_daily_cap=1)
        poor = [user(i, wants=(-2 * i - 1,), needs_sponsor=True, self_funds=False) for i in range(3)]
        sim, r = run(poor, protocol=p, days=10)
        self.assertEqual((r["sponsored_genuine"], r["revenue_xlm_year"]), (3, 0))  # served over three days
        self.assertEqual(sorted(lease.expiry for lease in sim.reg.leases.values()), [365, 366, 367])

    def test_no_sponsor_means_no_name_for_users_without_funds(self):
        _, r = run([user(needs_sponsor=True, self_funds=False)])
        self.assertEqual((r["no_funds"], r["served"]), (1, 0))

    def test_squatters_farm_unscreened_sponsorship(self):
        p = replace(CHEAP, sponsor_daily_cap=2)
        unprofitable = squatter(sales=0.03, labels=9)
        self.assertEqual(run(investors=[unprofitable], labels=9, days=3, protocol=p, bot_screen=0.0)[1]
                         ["sponsored_investor"], 6)
        self.assertEqual(run(investors=[unprofitable], labels=9, days=3, protocol=p, bot_screen=1.0)[1]
                         ["claims_investor"], 0)

    def test_costs_scale_with_live_names_and_state_size(self):
        r = simulate(RECOMMENDED, A, build(A, 1))
        self.assertGreater(r["cost_target"], 5 * r["cost_now"])
        self.assertAlmostEqual(r["coverage_now"], r["revenue_last_year"] / r["cost_now"])

    def test_first_choice_outcomes_add_up(self):
        r = simulate(RECOMMENDED, A, build(A, 1))
        self.assertAlmostEqual(r["access"] + r["blocked"] + r["priced_out"] + r["no_funds"], 1)

    def test_revenue_sources_add_up(self):
        p = replace(RECOMMENDED, commit_deposit_xlm=5.0, auction_start_xlm=500.0)
        r = simulate(p, A, build(A, 1))
        self.assertAlmostEqual(r["revenue_xlm_year"], sum(v for k, v in r.items() if k in (
            "revenue_claims", "revenue_renewals", "revenue_templates", "revenue_auction", "revenue_deposits")))

    def test_free_names_earn_nothing_from_fees(self):
        r = simulate(FREE, A, build(A, 1))
        self.assertEqual((r["revenue_claims"], r["revenue_renewals"], r["priced_out"]), (0, 0, 0))


class ProposedRules(unittest.TestCase):
    def test_auction_premium_halves_then_ends(self):
        p = Protocol(auction_start_xlm=800.0, auction_halflife_days=2, auction_days=21)
        self.assertEqual([auction_premium(p, d) for d in (0, 2, 4, 21, -1)],
                         [800 * STROOPS, 400 * STROOPS, 200 * STROOPS, 0, 0])
        self.assertEqual(auction_premium(Protocol(), 0), 0)

    def test_auction_delays_the_drop_catcher(self):
        late = {}
        for start in (0.0, 5000.0):
            p = replace(CHEAP, auction_start_xlm=start)
            sim, _ = run([user(leaves=1)], [squatter(day=5)], protocol=p, days=480)
            late[start] = sim.reg.leases[0].expiry
        self.assertGreater(late[5000.0], late[0.0])

    def test_self_referral_cuts_the_squatters_cost(self):
        gain = squatter(sales=0.055)  # worth 1.34 USD against 1.13 USD of cost: not quite enough
        self.assertEqual(run(investors=[gain])[1]["claims_investor"], 0)
        _, r = run(investors=[gain], protocol=replace(CHEAP, referral_bps=3000))
        self.assertEqual(r["claims_investor"], 1)
        self.assertAlmostEqual(r["referral_paid_xlm"], 3)

    def test_deposit_counts_against_the_users_upfront_limit(self):
        p = replace(CHEAP, commit_deposit_xlm=100.0)
        self.assertEqual(run([user(upfront=5.0)], protocol=p)[1]["priced_out"], 1)
        self.assertEqual(run([user(upfront=5.0)])[1]["access"], 1)


class Behaviour(unittest.TestCase):
    """Directions the full model has to get right whatever the magnitudes."""

    @classmethod
    def setUpClass(cls):
        world = build(A, 1)
        cls.cheap, cls.mid, cls.dear = (
            simulate(replace(RECOMMENDED, base_xlm=b, sponsor_daily_cap=0), A, world) for b in (2.0, 20.0, 200.0))

    def test_higher_fees_deter_squatters_and_price_out_users(self):
        # Not `claims_investor`: it counts re-claims, which rise when squatters give up sooner.
        for key, sign in (("squatted_end", -1), ("blocked", -1), ("priced_out", 1), ("served", -1)):
            values = [sign * r[key] for r in (self.cheap, self.mid, self.dear)]
            self.assertEqual(values, sorted(values), key)

    def test_registry_invariants_hold_after_a_full_run(self):
        sim = Simulation(RECOMMENDED, A, build(A, 2))
        sim.run()
        self.assertEqual({n: lease.owner for n, lease in sim.reg.leases.items()},
                         {n: o for o, n in sim.reg.owned.items()})
        overdue = [n for n, lease in sim.reg.leases.items()
                   if sim.reg.state(n, A.days - 1) == ACTIVE and lease.expiry < A.days - 1]
        self.assertEqual(overdue, [])


class Sweeps(unittest.TestCase):
    def test_results_do_not_depend_on_worker_count(self):
        case = [(A, [RECOMMENDED, FREE])]
        self.assertEqual(sweep.evaluate(case, (1, 2), workers=1), sweep.evaluate(case, (1, 2), workers=2))

    def test_summary_mean_and_standard_error(self):
        s = sweep.summarise([{"access": 0.4}, {"access": 0.6}])
        self.assertEqual(s, {"access": 0.5, "access_se": round(math.sqrt(0.02 / 2), 4)})

    def test_selection_rule(self):
        def row(name, access, blocked, coverage=5.0, served=0.9):
            return dict(name=name, access=access, blocked=blocked, coverage_target=coverage, served=served)
        rows = [row("insolvent", 0.9, 0.1, coverage=1.0), row("exclusive", 0.9, 0.1, served=0.5),
                row("best", 0.600, 0.30), row("near tie, less squatting", 0.597, 0.25), row("worse", 0.5, 0.1)]
        self.assertEqual(sweep.select(rows)["name"], "near tie, less squatting")
        self.assertIsNone(sweep.select(rows[:2]))

    def test_recommended_point_is_in_every_sweep(self):
        for name, (field, values) in sweep.SWEEPS.items():
            self.assertIn(getattr(RECOMMENDED, field), values, name)
        self.assertIn(RECOMMENDED.base_xlm, sweep.SENSITIVITY_BASE)

    def test_sensitivity_ranges_bracket_the_defaults(self):
        for name, (low, high) in sweep.SENSITIVITY.items():
            self.assertTrue(low < getattr(Assumptions(), name) < high, name)

    def test_every_assumption_is_documented(self):
        listed = Counter(name for name, *_ in documented())
        self.assertEqual(set(listed) | {"network"}, set(Assumptions.__dataclass_fields__))
        self.assertTrue(all(src in ("measured", "estimate", "judgement") and why for *_, src, why in documented()))


if __name__ == "__main__":
    unittest.main()
