# Security Notes

## Authorization

| Function | Signer |
|---|---|
| `initialize` | `admin` (the first admin) |
| `register_template` | `admin` argument, which must be in the admin list |
| `queue_admin_change`, `cancel_admin_change`, `execute_admin_change` | `admin` argument, which must be in the admin list |
| `claim_folder`, `set_user_template`, `mint_portfolio`, `update_portfolio` | `owner` |
| `set_payment_address`, `clear_payment_address`, `set_record`, `remove_record` | `owner`, who must hold a Folder |
| All `get_*`, `list_templates`, `verify_portfolio`, `resolve_payment` | none |

Tests assert the exact signer for every write and check that writes fail when nobody has signed
(`test_each_write_requires_the_right_signer`, `test_writes_fail_without_signature`).
`claim_and_mint` takes exactly one `owner` signature, which also covers the claim fee transfer
(`onboarding::claim_and_mint_requires_exactly_one_owner_signature`).

## State invariants

- The contract can be initialized only once, and at least one admin must always remain.
- The admin set changes only through `execute_admin_change`, after a queued change's ETA has
  passed. There is no direct `add_admin` or `remove_admin` entry point.
- Contract code changes only through `execute_admin_change` on a queued `AdminOp::Upgrade`
  carrying the committed wasm hash; there is no single-transaction upgrade path.
- The admin list holds at most 10 entries; the template registry holds at most 256.
- One address holds at most one Folder name, and each name belongs to at most one address.
  Names are permanent: there is no release or transfer.
- An address mints at most one portfolio. A portfolio always shows the owner's currently selected
  template.
- Template IDs are non-zero and registered once.

## Blocklist policy

`block_address` marks an address as blocked. Every entry point that accepts an address in a
privileged role calls `access_control::require_not_blocked(env, &[...])`, which returns
`Error::AddressBlocked` if any listed address is blocked. The policy is:

| Role | Entry points | Blocked address | Rationale |
|---|---|---|---|
| Sponsor / claimer | `claim_folder`, `claim_and_mint`, `commit_claim` | Refused | A blocked address must not acquire a new Folder name or reserve one through a pending commit. |
| Guardian | `initiate_recovery`, `approve_recovery` | Refused | A blocked address must not be able to drive or veto recovery of someone else's identity. |
| Recovery target (`new_owner`) | `initiate_recovery`, `approve_recovery`, `execute_recovery` | Refused (re-checked at execute) | Blocking must stop an abusive address from receiving a recovered Folder, even if it was blocked after the recovery started. |
| Designer | `submit_template` | Refused | A blocked address must not publish templates into the shared registry. |
| Payment address | `set_payment_address` | Refused | Payments must not be routed to a blocked address. |
| Royalty recipient | royalty payout | Ignored (skipped) | Royalties owed to a blocked address are not paid out; the payout is skipped rather than reverting unrelated mints. |
| Template owner / usage | `set_user_template`, `mint_portfolio`, `update_portfolio` | Refused | A blocked owner cannot switch templates or mint/update a portfolio. |

## Fee token policy

`set_claim_fee` accepts any Soroban token contract address, not only Stellar Asset Contracts
(SACs) on an allowlist. This is deliberate: the contract has no reliable on-chain way to
distinguish a SAC from a custom token, and a hardcoded allowlist would make it impossible to add
new assets without an upgrade. Admins are expected to vet a token before configuring it as the fee
or template payment token.

All money paths fail closed and do not rely on the token telling the truth:

- Transfers are checked for success and any failure aborts the whole call before state is
  committed, so a malicious token cannot leave half-applied claims, renewals, mints, royalty
  claims or withdrawals.
- Inflows to the contract-held treasury are tracked separately from the token's reported balance
  (`tracked_balance`). `withdrawable_balance` is `min(reported balance, tracked inflows) -
  liabilities`, so a token that lies about its balance cannot inflate withdrawals, and a token
  that burns the payer's budget without crediting the contract cannot credit the treasury.
- Royalty liabilities are still recorded independently of the token transfer, and a designer
  payout failure leaves the accrued balance intact.
- SAC issuer deauthorisation (payer, treasury or designer) and clawback after payment surface as
  failed transfers or reduced reported balances; tracked accounting and the spend paths reject
  over-withdrawal.

Tests covering these behaviours live in `src/test_adversarial_tokens.rs`, backed by the
switchable `EvilToken` in `src/test_utils.rs` and the SAC issuer flags in the SDK test environment.

## Known risks

- **Recovery cancellation by a compromised owner key.** `cancel_recovery` requires only the
  owner signature, so a key thief could cancel every guardian-initiated recovery. The contract
  therefore allows a supermajority of guardians (see `docs/adr/` and the recovery constants) to
  override a cancellation: once enough guardians approve, the owner key can no longer cancel the
  recovery, and the recovery executes after the delay. A minority of malicious guardians still
  cannot take over an identity while the owner is honest, because the owner can cancel any
  recovery that has not reached the override threshold.
- **Revocation cleanup.** `revoke_folder` removes the owner's name mappings, portfolio token
  ownership (`port_burn`), pending claim commits, guardian configuration, in-flight recovery
  (cancelled with an event), text records, payment address and template usage counters, and
  emits a single `folder_rv` audit event listing what was removed. After revocation no getter
  returns data for the revoked owner or name except `get_revocation`.
- **Initialization front-running.** `initialize` is a separate transaction from deploy.
  `scripts/deploy.sh` checks `get_admins() == [admin]` afterwards and fails loudly if not; in that
  case, discard the contract. A constructor-based fix is tracked in [#138](https://github.com/D-Indexer/Indexer-Contract/issues/138).
- **Single-signature admins.** Any one admin can queue an admin change or an upgrade, but the
  change only takes effect after the timelock, giving other admins and monitors time to cancel it.
  Use multisig accounts as admins until a threshold is implemented.
- **Payment routing follows the owner key.** `resolve_payment` returns whatever address the
  Folder owner last set. Anyone who controls the owner key can redirect payments to themselves,
  so wallets should resolve right before paying and never cache the result. The payment address
  itself has no rights over the Folder.
- **Timelocked upgrades.** Upgrades are queued as `AdminOp::Upgrade(wasm_hash)` and only applied
  by `execute_admin_change` once the upgrade timelock has elapsed. The wasm must be uploaded
  before queueing; the hash is emitted in `adm_q` so monitors and users can fetch and verify the
  wasm before it goes live. A queued upgrade can be cancelled with `cancel_admin_change`.
- **Time bases.** Delays are split between wall-clock seconds and ledger counts; see
  [ADR 0001](adr/0001-time-bases.md) for the classification and the migration plan for
  pending recoveries and admin changes.
- **Commit-reveal front-running residual risk.** `commit_claim` reserves a name by storing a
  commitment (`sha256(name || salt || owner)`) in a temporary entry, and `reveal_claim` only
  succeeds once `MIN_REVEAL_DELAY` ledgers have passed since the commit and before
  `REVEAL_WINDOW` ledgers have elapsed (`now < ledger + MIN_REVEAL_DELAY` fails,
  `now > ledger + REVEAL_WINDOW` fails). An observer of an honest reveal therefore cannot win
  the name by committing and revealing themselves: their own reveal is at least
  `MIN_REVEAL_DELAY` ledgers away, by which time the honest reveal has already claimed the
  name. Replaying the honest commitment from another address also fails, because the owner is
  bound into the commitment. The temporary commit entry's TTL is set to at least
  `REVEAL_WINDOW + 1` ledgers at commit time, so an honest reveal at exactly
  `ledger + REVEAL_WINDOW` still finds its commitment.
  The remaining risk is a **single-step `claim_folder` racing the honest reveal in the same
  ledger**: `claim_folder` needs no delay, so an attacker who sees the reveal (or the name)
  can submit a plain claim in the same ledger and win if it is ordered first. Protecting a
  committed name against plain claims during the reveal window would require storing the name
  (or a reversible hash of it) alongside the commitment so `claim_folder` can check it. That
  would reveal the name before the reveal step and defeat the privacy the commit-reveal scheme
  exists to provide, so the contract deliberately does not do it. Users who need protection
  against same-ledger races should treat the reveal as public once submitted and rely on
  fee/priority ordering; the adversarial boundary tests in the identity test suite pin the
  exact off-by-one behaviour of both windows.

## Threat model: private portfolios

Private portfolios are encrypted off-chain with a symmetric key. The contract never sees the
plaintext portfolio or the symmetric key; it only stores, per `(owner, viewer)` pair, a
ciphertext blob (`wrapped_key`) that the owner produced by encrypting the symmetric key to the
viewer's public key. The on-chain registry is therefore an auditable record of *who was granted
access*, not a confidentiality boundary by itself.

| Threat | Mitigation |
|---|---|
| Contract or indexer operator reads portfolio content | Impossible from on-chain data: only ciphertext blobs are stored, and the symmetric key never leaves the owner's client. |
| Wrapped key bloats state or is used as a data channel | `grant_access` rejects blobs larger than the fixed bound (128 bytes) with a dedicated error. |
| Wrapped key leaks through logs or events | Grant and revoke events carry only the owner, viewer and a flag; the wrapped key is never emitted. |
| One owner spams grants to exhaust storage | The number of grants per owner is capped; exceeding the cap fails with a dedicated error. |
| Stale grants linger forever | Grants carry a TTL policy and expire unless refreshed; expired grants are treated as absent by `get_grant`. |
| Revocation is assumed to un-share content | **It does not.** A viewer who already downloaded the ciphertext and unwrapped the key keeps a copy. `revoke_access` only stops future key grants and removes the on-chain record. The real revocation is **key rotation**: the owner generates a new symmetric key, re-encrypts the portfolio, and re-grants to the remaining viewers. |
| Viewer key compromise | Grants are bound to the viewer's registered public key; a compromised viewer key exposes only the content that viewer was granted. Rotate the portfolio key and revoke the viewer. |
| Verification of private portfolios | `verify_portfolio` semantics for a private portfolio attest to ownership and grant state only; it must not be read as proof that a viewer is authorized to decrypt. Clients must check `get_grant` before unwrapping. |

## Threat model: oracle-priced claim fees

When claim fees are priced in a reference unit (USD) and paid in an allowlisted token, the
contract converts the price through a SEP-40 oracle (`lastprice`, `decimals`). Oracle data is
untrusted input and is validated on every quote:

| Threat | Mitigation |
|---|---|
| Stale price (oracle not updated) | `lastprice` timestamps older than `max_staleness_secs` are rejected with a dedicated error; the quote fails rather than using an old price. |
| Price manipulation / deviation | A quote whose price deviates from the configured reference by more than `max_deviation_bps` is rejected with a dedicated error. |
| Decimal mismatch | The oracle's `decimals` and the payment token's configured decimals are both applied explicitly when scaling the quote; a mismatch is handled by scaling, never by assuming 7 decimals. |
| Zero or negative price | A non-positive oracle price is rejected with a dedicated error. |
| Slippage between quote and payment | Claims take a `max_amount` guard; the transfer fails if the computed amount exceeds it. |
| Oracle unavailable or misconfigured | With no oracle configured the contract falls back to the fixed-token fee mode, so claims never depend on a live oracle. |

## Operations

- Deploy keys are Stellar CLI identities stored in `~/.config/stellar`. Never commit them or
  pass secret keys on the command line.
- Add a new admin before removing an old one, using the queued admin change flow.
- Monitor `adm_add` / `adm_rm` events: any admin-set change not preceded by a matching `adm_ex`
  is flagged by `scripts/admin_monitor.py`.
# Event privacy

Contract events are permanently public. Integrators must never place email addresses, phone
numbers, secrets, or other personal data in record values. The event payload classification is:

| Payload | Classification | Guidance |
| --- | --- | --- |
| Folder owner and payment address | Public by design | Treat as permanently public. |
| Record values and metadata | Sensitive | Store a digest in events; retrieve current values through getters. |
| Guardian and recovery relationships | Sensitive | Emit counts/status, not complete social graphs. |

