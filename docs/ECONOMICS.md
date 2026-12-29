# Economics

<!-- BEGIN GENERATED:economics -->
<!-- END GENERATED:economics -->

# Economics

This document describes the economic model of the contract: how fees are priced and paid, how referral rebates are funded, and the privacy model for portfolio disclosure and private portfolios.

## Fee pricing

### Fixed-token mode (default)

By default, fees are fixed in a single token. The contract stores the fee amount in that token's smallest unit and claims are paid in it. This mode is always available and is used as a fallback whenever no oracle is configured.

### USD pricing through a SEP-40 oracle

When an oracle is configured, fees are priced in a reference unit (USD) and may be paid in any allowlisted token. The configuration is:

```rust
PricingUnit::Usd {
    oracle: Address,          // SEP-40 price oracle contract (e.g. Reflector)
    max_staleness_secs: u64,  // maximum age of an oracle price
    max_deviation_bps: u32,   // maximum deviation from the reference price
}
```

Alongside the pricing unit, the contract keeps an allowlist of payment tokens, each with its `decimals` value. A token that is not on the allowlist cannot be used to pay a claim.

#### SEP-40 interface

The oracle is queried through the SEP-40 interface:

- `lastprice(asset) -> Option<Price>` returns the most recent price for an asset. `Price` carries the price value and a timestamp.
- `decimals() -> u32` returns the number of decimals used by the oracle's price values.

The contract converts the reference price into the payment token's smallest unit using the oracle's `decimals` and the token's own `decimals`. A decimal mismatch between the oracle and the token is handled explicitly: the conversion scales by the difference, and a mismatch that cannot be represented exactly is rejected rather than rounded silently.

#### Quote

`quote_claim_in(folder_name, token) -> i128` returns the amount of `token` (in its smallest unit) required to pay the claim fee for `folder_name`. It:

1. Resolves the reference price for the claim.
2. Fetches the oracle price for `token` via `lastprice`.
3. Rejects the quote if the price is missing, stale, or deviating.
4. Converts the reference price into `token` units using the oracle and token decimals.

#### Staleness and deviation rejection

Oracle data is untrusted input. The contract rejects:

- **Stale prices**: a price whose timestamp is older than `max_staleness_secs` relative to the current ledger time.
- **Deviating prices**: a price that deviates from the reference price by more than `max_deviation_bps` basis points.
- **Zero or missing prices**: a `lastprice` that returns `None` or a non-positive value.

Each rejection returns a dedicated error so callers can distinguish stale data from manipulation attempts.

#### Slippage guard

Claims accept a `max_amount` parameter. The claim fails if the amount required at execution time exceeds `max_amount`. This protects users from price movement between quoting and execution, and from oracle manipulation within the deviation bound.

#### Fallback

When no oracle is configured (`PricingUnit` is not `Usd`), the contract falls back to fixed-token mode: the fee is charged in the configured fee token and `quote_claim_in` returns the fixed amount for that token. No oracle call is made.

## Referral rebates

Claims may name a `referrer` Folder. The referrer's owner receives a share of the claim fee, expressed in basis points by the admin-configured `referral_bps` (0 disables referrals). The value is bounded by a constant.

`claim_folder_ref(owner, folder_name, referrer_name)`:

1. Resolves the referrer through `active_owner`, rejecting referrers that are inactive or that would resolve to the claimant (self-referral).
2. Splits the fee using `royalties::split`: the treasury receives the remainder and the referrer's share is accrued as a claimable balance.
3. Emits `ref_paid [referrer, owner, amount]`.

The split is exact: `fee = treasury + referral`, with no funds created or lost.

### Sybil limitations and caps

Referral rewards are always gameable to some degree: an attacker can create multiple identities and refer themselves through them. The contract mitigates this by:

- Rejecting self-referral (same address, or an address that would become the owner).
- Requiring the referrer to hold an active Folder.
- Enforcing a per-referrer, per-period cap on accrued referral rewards.

The cap bounds the damage from sybil farming; it does not eliminate it. Operators should treat referral spend as a marketing budget with a hard ceiling.

## Portfolio disclosure privacy

### Merkle root of portfolio sections

`update_portfolio_v2(owner, cid, root)` stores a Merkle root over the canonical portfolio sections atomically with the CID. `verify_section(owner, leaf, proof, index) -> bool` checks a single section's inclusion against the on-chain root, so a verifier can check one section without receiving the whole document.

Hashing is domain-separated: leaves are hashed with a `0x00` prefix and internal nodes with a `0x01` prefix. This prevents second-preimage attacks where an internal node is presented as a leaf. Proof length is bounded at 16.

### Salted leaves

Leaves are salted before hashing. Without salts, a verifier could confirm a guessed section (for example, a common degree or employer) by hashing the guess and checking it against the root — a dictionary attack. Salts make each leaf unpredictable to anyone who does not already know the section content. The salt is shared with the verifier alongside the leaf and proof.

## Private portfolios and key grants

A portfolio may be marked `Private`. Its content is encrypted off-chain with a symmetric key; the contract never sees the plaintext or the key. Sharing is recorded on-chain as grants:

- `grant_access(owner, viewer, wrapped_key)` stores a wrapped key (bounded size, e.g. 128 bytes) encrypted to the viewer's public key.
- `revoke_access(owner, viewer)` removes the grant.
- `get_grant(owner, viewer)` returns the wrapped key to the viewer.

The number of grants per owner is capped, and grants follow a TTL policy. Events emitted for grants and revocations do **not** include the wrapped key.

Revocation does not un-share content that a viewer has already downloaded. The only real revocation is key rotation: re-encrypt the content with a new symmetric key and re-grant to the remaining viewers. See `SECURITY.md` for the threat model.
