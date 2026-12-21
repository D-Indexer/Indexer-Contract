# Sponsored Onboarding: Security & Wallet UX Requirements

This document describes how sponsored onboarding works in the identity map contract, the security properties it provides, and the requirements that wallets and client applications must satisfy to prevent sponsors from front-running folder names onto unwilling owners.

## Background

`sponsored_claim(sponsor, owner, folder_name, max_fee, deadline_ledger)` requires **both** the `sponsor` and the `owner` to authorise the call. The sponsor pays fees and submits the transaction; the owner receives the folder name.

Because the sponsor controls submission, the owner's authorisation must be scoped tightly enough that a sponsor cannot bind an unexpected name to the owner. Since one address can only ever hold one name, an unwanted claim locks the owner out of the name they actually wanted.

Two mechanisms work together to prevent this:

1. **`deadline_ledger`** — a contract parameter that the owner's signed payload commits to. A claim submitted after the deadline is rejected on-chain.
2. **`signatureExpirationLedger`** — the Soroban auth-entry expiration. The owner's signature is only valid up to this ledger.

## Contract parameter: `deadline_ledger`

`sponsored_claim` takes a `deadline_ledger: u32` argument. The contract rejects the call with `DeadlineExpired` when the current ledger sequence is greater than `deadline_ledger`.

Because `deadline_ledger` is part of the function arguments, it is included in the Soroban auth payload that the owner signs. The owner therefore explicitly authorises *this* folder name *for this* owner *until this* ledger. A sponsor cannot reuse the owner's signature for a different name, a different owner, or after the deadline.

### Choosing a `deadline_ledger`

Set `deadline_ledger` to the ledger at which the sponsorship offer should lapse. Recommended values:

| Scenario | Recommended window |
| --- | --- |
| Interactive onboarding (user present, sponsor submits immediately) | `current_ledger + 60` (~5 minutes at 5s/ledger) |
| Pre-signed onboarding link / QR code | `current_ledger + 720` (~1 hour) |
| Batch / airdrop-style onboarding | `current_ledger + 17280` (~24 hours) |

Do **not** use a deadline far in the future (e.g. weeks). The longer the window, the longer a compromised or malicious sponsor can hold a valid owner signature.

## Auth entry: `signatureExpirationLedger`

Soroban auth entries carry a `signatureExpirationLedger`. The owner's auth entry **must** set this to a value no greater than `deadline_ledger`. Setting it equal to `deadline_ledger` is recommended so the two bounds agree.

If `signatureExpirationLedger` is omitted, the entry is valid until the transaction's own expiration, which may be much longer than intended. Clients must always set it explicitly.

### Recommended values

- `signatureExpirationLedger = deadline_ledger`
- Never exceed `deadline_ledger`; the contract will reject the call anyway, but a tighter bound limits replay surface.
- For interactive flows, `current_ledger + 60` is a good default.

## Wallet UX requirements

Wallets that sign `require_auth` entries on behalf of a user **must**:

1. **Display the folder name.** The signing prompt must show the exact `folder_name` argument being authorised, not just the contract and function name. Users must be able to see which name will be bound to their address.
2. **Display the deadline.** The prompt must show `deadline_ledger` (and ideally the approximate wall-clock time it corresponds to) so the user understands how long the authorisation remains valid.
3. **Display the sponsor.** The prompt must show the `sponsor` address that will submit the transaction.
4. **Display the fee bound.** The prompt must show `max_fee` so the user knows the maximum fee the sponsor may charge.
5. **Refuse to sign without a deadline.** If `deadline_ledger` is absent or unreasonably far in the future (see table above), the wallet should warn the user and require explicit confirmation.
6. **Set `signatureExpirationLedger`.** The wallet must populate `signatureExpirationLedger` on the auth entry, defaulting to `deadline_ledger`.

Wallets that cannot display these fields should not sign `sponsored_claim` auth entries.

## Client SDK requirements

Client applications that pre-sign auth entries (e.g. onboarding links, QR codes) **must**:

- Always pass an explicit `deadline_ledger` to `sponsored_claim`.
- Set `signatureExpirationLedger` on the owner's auth entry to `deadline_ledger` (or earlier).
- Never pre-sign auth entries with an unbounded or long-lived expiration.
- Surface the folder name and deadline to the user before requesting a signature.

## Testing

The test suite includes a test that builds auth entries with a custom `signature_expiration_ledger` and verifies that a claim submitted after `deadline_ledger` is rejected with `DeadlineExpired`. See `src/identity_map.rs` tests and `clients/ts-e2e` for examples.

## Summary of guarantees

- The owner's signature commits to the exact `folder_name`, `owner`, `sponsor`, `max_fee`, and `deadline_ledger`.
- A sponsor cannot substitute a different name or owner without invalidating the signature.
- A claim submitted after `deadline_ledger` is rejected on-chain.
- Wallets and SDKs enforce short expirations and display the relevant fields to the user.