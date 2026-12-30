# Kani formal coverage

The money-moving arithmetic is factored into [`src/money_core.rs`](../src/money_core.rs),
which has no `Env`, storage or Soroban dependency and is linked into the same
`#![no_std]` library as the contract. Production code delegates to these helpers:

- `royalties::split` → `money_core::split`
- `pricing::{validate_tiers, fee_for_label_len}` → `money_core::{validate_tiers, fee_for_label_len}`
- `identity_map::renew_folder` → `money_core::renewal_expiry`
- `economics::{withdrawable_balance, check_withdrawable, perform_withdraw}` →
  `money_core::{withdrawable, daily_withdraw_total}`
- `royalties::charge_quote` liability accrual → `money_core::accrue`

## Harnesses

`#[cfg(kani)] mod proofs` in `src/money_core.rs` contains harnesses for:

| Harness | Property |
|---|---|
| `split_preserves_total_and_floor` | `designer + treasury == amount`, `designer <= amount`, `designer == floor(amount * bps / 10_000)`, no panic for bounded amount and `bps <= 10_000` |
| `split_rejects_invalid_inputs` | negative amounts and `bps > 10_000` return `None` |
| `validate_tiers_exact` | `validate_tiers` returns `true` iff the list has valid entries, length within the cap, and strictly ascending `max_label_len` |
| `fee_picks_smallest_covering_tier` | picks the smallest tier with `max_label_len >= label_len`, otherwise `base_fee` |
| `fee_is_monotonic_for_monotonic_tiers` | with ascending tier amounts (and `base_fee >= last tier`) fees are non-decreasing in label length |
| `renewal_expiry_is_checked` | either `None` on overflow, or `new_expiry == expiry + period * periods` |
| `daily_withdraw_total_respects_cap` | accepted totals never exceed the cap and reject overflow/over-cap; valid inputs below the cap are accepted |
| `withdrawable_never_negative_or_above_balance` | withdrawable is non-negative and never above a non-negative balance |
| `accrue_rejects_overflow_and_negative` | liability accrual rejects negatives/overflow and otherwise equals checked addition |

`.github/workflows/kani.yml` runs all harnesses weekly and on dispatch. Local
runs use `cargo kani --package indexer-contract`.

## Seeded mutants

`scripts/kani-seeded-mutants.sh` applies one seeded bug per proof (rounding
error in `split`, wrong tier comparison, allowing equal tier lengths, unchecked
renewal wrap, off-by-one daily cap, bad liability accrual, etc.) and requires
the corresponding harness to fail. Run it with `make kani-mutants`. Restore is
guaranteed by a shell trap; the script never leaves source changes behind.
