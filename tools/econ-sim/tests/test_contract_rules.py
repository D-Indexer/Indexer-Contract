"""The mirrored contract rules must behave as src/ does."""
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from econ_sim import contract as c  # noqa: E402
from econ_sim.params import Network, Protocol  # noqa: E402

BASE, TIERS = 100, [(5, 300), (10, 500)]


def registry(period=365, grace=60):
    return c.Registry(BASE, TIERS, period, grace)


class Pricing(unittest.TestCase):
    def test_first_covering_tier_wins_else_base(self):
        # Same table as `tier_fee_overrides_flat_fee` in src/pricing.rs.
        self.assertEqual([c.fee_for_label_len(TIERS, BASE, n) for n in (3, 5, 6, 10, 11)],
                         [300, 300, 500, 500, 100])

    def test_zero_base_disables_tiers(self):
        self.assertEqual(c.fee_for_label_len(TIERS, 0, 3), 0)

    def test_tier_validation(self):
        c.validate_tiers(TIERS)
        for bad in ([(2, 1)], [(5, 1), (5, 2)], [(6, 1), (5, 1)], [(5, -1)], [(n, 1) for n in range(3, 36)]):
            with self.assertRaises(c.ContractError):
                c.validate_tiers(bad)

    def test_split_rounds_in_favour_of_the_treasury(self):
        self.assertEqual(c.split(101, 7000), (70, 31))
        self.assertEqual(c.split(100, 10_000), (100, 0))
        with self.assertRaises(c.ContractError):
            c.split(100, 10_001)

    def test_limits_come_from_constants_rs(self):
        self.assertEqual(c.LIMITS["MAX_CLAIM_FEE"], 10_000 * c.STROOPS)
        self.assertEqual(c.LIMITS["MAX_LEASE_HORIZON_SECS"], 3650 * c.DAY_SECS)
        self.assertNotIn("RECOVERY_DELAY", c.LIMITS)  # not a product of literals: skipped, not misread

    def test_configuration_bounds(self):
        for args in ((-1, [], 365, 60), (c.LIMITS["MAX_CLAIM_FEE"] + 1, [], 365, 60),
                     (1, [], 29, 60), (1, [], 365, 13), (1, [], 365, 91)):
            with self.assertRaises(c.ContractError):
                c.validate_config(*args)

    def test_period_fee_is_pro_rata(self):
        year, month = Protocol(base_xlm=73.0), Protocol(base_xlm=73.0, period_days=30)
        self.assertEqual(year.period_fee(73.0), 73 * c.STROOPS)
        self.assertEqual(month.period_fee(73.0), 6 * c.STROOPS)


class Leases(unittest.TestCase):
    def test_lifecycle_boundaries(self):
        r = registry()
        self.assertEqual(r.state(1, 0), c.UNKNOWN)
        self.assertEqual(r.claim(7, 1, 4, 0), 300)
        self.assertEqual([r.state(1, d) for d in (364, 365, 424, 425)],
                         [c.ACTIVE, c.GRACE, c.GRACE, c.RELEASED])

    def test_one_name_per_address_and_no_double_claim(self):
        r = registry()
        r.claim(7, 1, 4, 0)
        with self.assertRaisesRegex(c.ContractError, "FolderAlreadyClaimed"):
            r.claim(7, 2, 4, 1)
        with self.assertRaisesRegex(c.ContractError, "FolderNameTaken"):
            r.claim(8, 1, 4, 400)  # still in grace

    def test_released_name_can_be_claimed_and_clears_both_mappings(self):
        r = registry()
        r.claim(7, 1, 4, 0)
        r.claim(8, 1, 4, 425)
        self.assertEqual((r.leases[1].owner, r.owned), (8, {8: 1}))
        r.claim(7, 2, 4, 425)  # the old owner is free to claim again

    def test_owner_of_a_released_name_can_move_on(self):
        r = registry()
        r.claim(7, 1, 4, 0)
        r.claim(7, 2, 4, 425)
        self.assertEqual((r.owned, set(r.leases)), ({7: 2}, {2}))

    def test_renewal_extends_from_expiry_and_works_in_grace(self):
        r = registry()
        r.claim(7, 1, 4, 0)
        self.assertEqual(r.renew(7, 4, 2, 400), 600)
        self.assertEqual(r.leases[1].expiry, 3 * 365)

    def test_renewal_limits(self):
        r = registry()
        r.claim(7, 1, 4, 0)
        for periods, now in ((0, 1), (10, 1), (1, 425)):  # none, beyond ten years, released
            with self.assertRaises(c.ContractError):
                r.renew(7, 4, periods, now)
        r.renew(7, 4, 9, 0)  # exactly ten years ahead is allowed

    def test_grace_is_stored_with_the_name(self):
        r = registry(grace=60)
        r.claim(7, 1, 4, 0)
        r.grace = 14
        self.assertEqual(r.state(1, 400), c.GRACE)
        r.renew(7, 4, 1, 400)
        self.assertEqual(r.state(1, 730 + 14), c.RELEASED)

    def test_private_sale_keeps_the_lease(self):
        r = registry()
        r.claim(7, 1, 4, 0)
        r.transfer(1, 9, 10)
        self.assertEqual((r.owned, r.leases[1].expiry), ({9: 1}, 365))
        r.claim(7, 2, 4, 10)
        with self.assertRaisesRegex(c.ContractError, "FolderAlreadyClaimed"):
            r.transfer(2, 9, 11)


class Rent(unittest.TestCase):
    net = Network()

    def test_fee_per_kb_floor_target_and_growth(self):
        self.assertEqual(c.rent_fee_per_kb(self.net, self.net.state_bytes), 1_000)  # host minimum
        self.assertEqual(c.rent_fee_per_kb(self.net, 2.0e9), 1_000)
        self.assertEqual(c.rent_fee_per_kb(self.net, 3.0e9), 10_000)
        self.assertGreater(c.rent_fee_per_kb(self.net, 3.1e9), 1_000_000)

    def test_annual_rent_by_hand(self):
        # 1 KB, a year, minimum fee: 1000 * 6_307_200 / 1215 stroops.
        self.assertAlmostEqual(c.annual_rent_xlm(self.net, 1024, 0, 0), 0.519111, places=5)
        self.assertAlmostEqual(c.annual_rent_xlm(self.net, 0, 8, 0, 12), 0.012)


if __name__ == "__main__":
    unittest.main()
