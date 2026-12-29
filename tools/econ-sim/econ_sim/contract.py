"""The contract rules the simulation has to respect, mirrored from `src/`.

| Here                    | Contract source                                  |
|-------------------------|--------------------------------------------------|
| `load_constants`        | `src/constants.rs`                               |
| `validate_tiers`        | `src/pricing.rs::validate_tiers`                 |
| `fee_for_label_len`     | `src/pricing.rs::fee_for_label_len`              |
| `split`                 | `src/royalties.rs::split`                        |
| `Registry.state`        | `src/identity_map.rs::lease_state`               |
| `Registry.claim`        | `src/identity_map.rs::check_claim`/`apply_claim` |
| `Registry.renew`        | `src/identity_map.rs::renew_folder`              |
| `Registry.transfer`     | `src/recovery.rs` (guardian recovery)            |

Time is in whole days and amounts are integer stroops. Rules that the contract
does not implement (auction, referral, commit deposit) are not here: they live in
`engine.py` and are marked as proposed in `params.py`.
"""
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[3]
CONSTANTS = ROOT / "src" / "constants.rs"
STROOPS = 10_000_000
DAY_SECS = 86_400
LEDGERS_PER_DAY = 17_280

ACTIVE, GRACE, RELEASED, UNKNOWN = "active", "grace", "released", "unknown"


class ContractError(Exception):
    """A call the contract would reject; `args[0]` is the ContractError name."""


def load_constants(path=CONSTANTS):
    """Integer `pub const`s of src/constants.rs whose value is a product of literals."""
    out = {}
    for name, expr in re.findall(r"pub const (\w+): [iu]\d+ = ([^;]+);", path.read_text()):
        value = 1
        for factor in expr.split("*"):
            factor = factor.strip().replace("_", "")
            if not factor.isdigit():
                break
            value *= int(factor)
        else:
            out[name] = value
    return out


LIMITS = load_constants()


def validate_tiers(tiers):
    if len(tiers) > LIMITS["MAX_PRICE_TIERS"]:
        raise ContractError("InvalidPriceTiers")
    prev = None
    for max_len, amount in tiers:
        if (max_len < LIMITS["MIN_FOLDER_LABEL_LEN"] or amount < 0
                or (prev is not None and max_len <= prev)):
            raise ContractError("InvalidPriceTiers")
        prev = max_len


def fee_for_label_len(tiers, base_fee, label_len):
    """First tier covering `label_len`, else `base_fee`. A zero base disables tiers."""
    if base_fee <= 0:
        return 0
    for max_len, amount in tiers:
        if label_len <= max_len:
            return amount
    return base_fee


def split(amount, designer_bps):
    """(designer, treasury); the rounding remainder goes to the treasury."""
    if not 0 <= designer_bps <= LIMITS["MAX_BPS"] or amount < 0:
        raise ContractError("InvalidRoyaltyShare")
    designer = amount * designer_bps // LIMITS["MAX_BPS"]
    return designer, amount - designer


def validate_config(base_fee, tiers, period_days, grace_days):
    """Bounds of `set_claim_fee`, `set_price_tiers` and `set_lease_config`."""
    if not 0 <= base_fee <= LIMITS["MAX_CLAIM_FEE"]:
        raise ContractError("InvalidAmount")
    validate_tiers(tiers)
    if (period_days < LIMITS["MIN_LEASE_PERIOD_DAYS"]
            or not LIMITS["MIN_GRACE_DAYS"] <= grace_days <= LIMITS["MAX_GRACE_DAYS"]):
        raise ContractError("InvalidLeaseConfig")


class Lease:
    __slots__ = ("owner", "expiry", "grace")

    def __init__(self, owner, expiry, grace):
        self.owner, self.expiry, self.grace = owner, expiry, grace


class Registry:
    """Name -> lease and owner -> name maps. One address holds at most one name."""

    def __init__(self, base_fee, tiers, period_days, grace_days):
        validate_config(base_fee, tiers, period_days, grace_days)
        self.base_fee, self.tiers = base_fee, tiers
        self.period, self.grace = period_days, grace_days
        self.leases, self.owned = {}, {}

    def quote(self, label_len):
        return fee_for_label_len(self.tiers, self.base_fee, label_len)

    def state(self, name, now):
        lease = self.leases.get(name)
        if lease is None:
            return UNKNOWN
        if now < lease.expiry:
            return ACTIVE
        # Grace is the value stored with the lease, not the current config.
        return GRACE if now < lease.expiry + lease.grace else RELEASED

    def available(self, name, now):
        return self.state(name, now) in (UNKNOWN, RELEASED)

    def claim(self, owner, name, label_len, now):
        """Returns the fee charged. Drops released mappings, as `apply_claim` does."""
        current = self.owned.get(owner)
        if current is not None and self.state(current, now) != RELEASED:
            raise ContractError("FolderAlreadyClaimed")
        if not self.available(name, now):
            raise ContractError("FolderNameTaken")
        if current is not None:
            self._remove(current)
        if name in self.leases:
            self._remove(name)
        self.leases[name] = Lease(owner, now + self.period, self.grace)
        self.owned[owner] = name
        return self.quote(label_len)

    def renew(self, owner, label_len, periods, now):
        """Extends from the current expiry (not from `now`); returns the fee."""
        if periods <= 0:
            raise ContractError("InvalidRenewal")
        name = self.owned.get(owner)
        if name is None or self.state(name, now) == RELEASED:
            raise ContractError("FolderNotFound")
        lease = self.leases[name]
        expiry = lease.expiry + self.period * periods
        if (expiry - now) * DAY_SECS > LIMITS["MAX_LEASE_HORIZON_SECS"]:
            raise ContractError("InvalidRenewal")
        lease.expiry, lease.grace = expiry, self.grace
        return self.quote(label_len) * periods

    def transfer(self, name, new_owner, now):
        """Private sale. There is no transfer entry point, but a seller can name the
        buyer's keys as guardians and let them recover the name; the lease is kept."""
        if self.state(name, now) != ACTIVE:
            raise ContractError("FolderNotFound")
        held = self.owned.get(new_owner)
        if held is not None:
            raise ContractError("FolderAlreadyClaimed")
        lease = self.leases[name]
        del self.owned[lease.owner]
        lease.owner = new_owner
        self.owned[new_owner] = name

    def _remove(self, name):
        del self.owned[self.leases.pop(name).owner]


# ── Soroban rent ────────────────────────────────────────────────────────────

MIN_RENT_FEE_PER_KB = 1_000  # soroban-env-host fees.rs minimum


def rent_fee_per_kb(net, state_bytes):
    """Host `compute_rent_write_fee_per_1kb`: linear up to the target state size,
    then steeper by the growth factor, never below the host minimum."""
    span = net.rent_fee_high - net.rent_fee_low
    if state_bytes <= net.state_target_bytes:
        fee = net.rent_fee_low + span * state_bytes / net.state_target_bytes
    else:
        over = (state_bytes - net.state_target_bytes) / net.state_target_bytes
        fee = net.rent_fee_high + span * over * net.rent_growth_factor
    return max(fee, MIN_RENT_FEE_PER_KB)


def annual_rent_xlm(net, entry_bytes, entries, state_bytes, extensions_per_year=365 / 30):
    """Rent for a year of persistent storage, plus the write fee each TTL extension
    pays per entry. Extensions happen once per (bump - threshold) = 30 days."""
    rent = entry_bytes / 1024 * rent_fee_per_kb(net, state_bytes) \
        * 365 * LEDGERS_PER_DAY / net.persistent_rent_denominator
    writes = entries * net.write_entry_fee * extensions_per_year
    return (rent + writes) / STROOPS
