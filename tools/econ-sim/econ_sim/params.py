"""Everything the model can be told: protocol parameters (what we choose),
network settings (what we measured) and assumptions (what we guess)."""
from dataclasses import dataclass, field, replace

from .contract import STROOPS


@dataclass(frozen=True)
class Protocol:
    """Launch parameters. Prices are per YEAR in XLM; the contract charges per lease
    period, so `period_fee` converts. That keeps lease-length sweeps price-neutral."""
    base_xlm: float = 20.0
    tiers_xlm: tuple = ((3, 1500.0), (4, 400.0))  # (max_label_len, XLM per year)
    period_days: int = 365
    grace_days: int = 60
    template_xlm: float = 20.0
    designer_bps: int = 7000
    sponsor_daily_cap: int = 3       # treasury-sponsored claims per ~1 day window
    # Proposed rules: NOT implemented by the contract. Off by default.
    commit_deposit_xlm: float = 0.0
    referral_bps: int = 0
    auction_start_xlm: float = 0.0   # premium on just-released names; 0 = no auction
    auction_days: int = 21
    auction_halflife_days: float = 1.5

    def period_fee(self, xlm_per_year):
        return round(xlm_per_year * STROOPS * self.period_days / 365)

    def contract_args(self):
        return (self.period_fee(self.base_xlm),
                [(n, self.period_fee(x)) for n, x in self.tiers_xlm],
                self.period_days, self.grace_days)


@dataclass(frozen=True)
class Network:
    """Mainnet `stellar network settings --internal`, read 2026-12-22."""
    rent_fee_low: int = -17_000
    rent_fee_high: int = 10_000
    rent_growth_factor: int = 5_000
    state_target_bytes: float = 3.0e9
    state_bytes: float = 1.679e9
    persistent_rent_denominator: int = 1_215
    write_entry_fee: int = 1_250


def assume(default, source, why):
    """An assumption field. `source`: measured, estimate (from repo data) or judgement."""
    return field(default=default, metadata={"source": source, "why": why})


@dataclass(frozen=True)
class Assumptions:
    days: int = assume(1095, "judgement", "Simulated horizon: three years from launch")
    xlm_usd: float = assume(0.11, "measured", "XLM spot price, late December 2026")

    # Genuine users
    users_per_day: float = assume(4.0, "judgement", "Mean genuine arrivals per day over the horizon")
    launch_boost: float = assume(2.0, "judgement", "Arrival-rate multiplier at launch, decaying over ~60 days")
    wtp_usd: float = assume(8.0, "judgement", "Median willingness to pay per year for an ordinary name")
    wtp_sigma: float = assume(1.1, "judgement", "Log-normal spread of that willingness (price sensitivity)")
    upfront_usd: float = assume(30.0, "judgement", "Median most a user will pay in one transaction")
    short_value_3: float = assume(20.0, "judgement", "Value of a 3-character name relative to an ordinary one")
    short_value_4: float = assume(6.0, "judgement", "Value of a 4-character name relative to an ordinary one")
    contested_share: float = assume(0.6, "judgement", "Users whose first choice is in the contested pool")
    fallback_value: float = assume(0.8, "judgement", "Value kept each time a user falls back to another name")
    lifetime_years: float = assume(2.5, "judgement", "Mean time until a user loses interest")
    forget_prob: float = assume(0.10, "judgement", "Chance of missing one renewal by accident")
    notice_days: float = assume(20.0, "judgement", "Mean delay before noticing an accidental lapse")
    needs_sponsor: float = assume(0.35, "judgement", "Users with no XLM who would use a sponsored claim")
    onboard_without: float = assume(0.5, "judgement", "Of those, share who fund themselves if not sponsored")
    referral_uplift: float = assume(1.0, "judgement", "Relative extra arrivals per unit of referral share")

    # Names
    pool: int = assume(5000, "judgement", "Contested labels (dictionary words, first names, brands)")
    zipf: float = assume(0.8, "judgement", "Skew of demand across the contested pool")

    # Squatters (bulk) and speculators (few, short, dear)
    squatters: int = assume(25, "judgement", "Bulk squatters over the horizon")
    squatter_budget_usd: float = assume(1500.0, "judgement", "Median squatter budget")
    squatter_rate: int = assume(40, "judgement", "Claims per squatter per day; each needs a fresh address")
    speculators: int = assume(100, "judgement", "Speculators over the horizon")
    speculator_budget_usd: float = assume(400.0, "judgement", "Median speculator budget")
    ask_usd: float = assume(25.0, "judgement", "Squatter asking price for an ordinary name (speculators ask 3x)")
    capital_years: float = assume(2.0, "judgement", "Years of value a buyer pays up front in a private sale")
    sybil_xlm: float = assume(0.3, "estimate", "Per-name cost of a fresh address: tx fees plus capital cost of the 1 XLM reserve")
    bot_screen: float = assume(0.5, "judgement", "Share of sponsored slots that screening keeps out of squatters' hands")
    reveal_fail: float = assume(0.03, "judgement", "Genuine users who commit but never reveal, losing any deposit")

    # Designers
    designers: int = assume(80, "judgement", "Potential template designers")
    designer_income_usd: float = assume(60.0, "judgement", "Median yearly royalty income a designer needs to stay")
    template_wtp_usd: float = assume(4.0, "judgement", "Median willingness to pay for a template")

    # Costs carried by the treasury
    name_bytes: int = assume(1200, "estimate", "Persistent bytes per name (owner, reverse, lease, portfolio, CIDs), from docs/STORAGE.md")
    name_entries: int = assume(8, "estimate", "Persistent entries per name")
    fixed_kb: float = assume(120.0, "estimate", "Contract code, instance and templates kept alive")
    sponsor_tx_xlm: float = assume(0.25, "estimate", "Network fee of a sponsored claim and mint; testnet runs show 0.09 + 0.13 XLM")
    network: Network = Network()

    def with_(self, **kw):
        return replace(self, **kw)


def documented(assumptions=Assumptions):
    """(name, default, source, why) for every assumption field."""
    return [(f.name, f.default, f.metadata["source"], f.metadata["why"])
            for f in assumptions.__dataclass_fields__.values() if f.metadata]


RECOMMENDED = Protocol()
