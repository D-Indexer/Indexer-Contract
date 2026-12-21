# Security Notes

## Authorization

| Function | Signer |
|---|---|
| `initialize` | `admin` (the first admin) |
| `add_admin`, `remove_admin`, `register_template` | `admin` argument, which must be in the admin list |
| `claim_folder`, `set_user_template`, `mint_portfolio`, `update_portfolio` | `owner` |
| `set_payment_address`, `clear_payment_address`, `set_record`, `remove_record` | `owner`, who must hold a Folder |
| All `get_*`, `list_templates`, `verify_portfolio`, `resolve_payment` | none |

Tests assert the exact signer for every write and check that writes fail when nobody has signed
(`test_each_write_requires_the_right_signer`, `test_writes_fail_without_signature`).
`claim_and_mint` takes exactly one `owner` signature, which also covers the claim fee transfer
(`onboarding::claim_and_mint_requires_exactly_one_owner_signature`).

## State invariants

- The contract can be initialized only once, and at least one admin must always remain.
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
- **Single-signature admins.** Any one admin can add or remove other admins. Use multisig accounts
  as admins until two-step admin addition ([#140](https://github.com/D-Indexer/Indexer-Contract/issues/140)) or a threshold is implemented.
- **Payment routing follows the owner key.** `resolve_payment` returns whatever address the
  Folder owner last set. Anyone who controls the owner key can redirect payments to themselves,
  so wallets should resolve right before paying and never cache the result. The payment address
  itself has no rights over the Folder.
- **No upgrade path.** The contract has no `upgrade` entry point. A new version is a new
  contract ID.
- **Time bases.** Delays are split between wall-clock seconds and ledger counts; see
  [ADR 0001](adr/0001-time-bases.md) for the classification and the migration plan for
  pending recoveries and admin changes.

## Operations

- Deploy keys are Stellar CLI identities stored in `~/.config/stellar`. Never commit them or
  pass secret keys on the command line.
- Add a new admin before removing an old one.
