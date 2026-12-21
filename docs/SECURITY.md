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

## Known risks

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

## Operations

- Deploy keys are Stellar CLI identities stored in `~/.config/stellar`. Never commit them or
  pass secret keys on the command line.
- Add a new admin before removing an old one, using the queued admin change flow.
- Monitor `adm_add` / `adm_rm` events: any admin-set change not preceded by a matching `adm_ex`
  is flagged by `scripts/admin_monitor.py`.
