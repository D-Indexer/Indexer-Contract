//! Pure arithmetic helpers for value-moving paths.
//!
//! Every function here works on primitives only (no `Env`, storage or Soroban
//! types) so the same code can run in the contract and be exhaustively checked
//! by Kani bounded model checking (`#[cfg(kani)]` proofs at the bottom).

use crate::constants::MAX_BPS;

/// Splits `amount` into `(designer_share, treasury_share)` where the designer
/// receives `floor(amount * designer_bps / 10_000)` and the treasury receives
/// the remainder. Returns `None` for a negative amount, out-of-range bps or
/// arithmetic overflow instead of panicking.
pub fn split(amount: i128, designer_bps: u32) -> Option<(i128, i128)> {
    if designer_bps > MAX_BPS || amount < 0 {
        return None;
    }
    let designer = amount
        .checked_mul(designer_bps as i128)?
        .checked_div(MAX_BPS as i128)?;
    let treasury = amount.checked_sub(designer)?;
    Some((designer, treasury))
}

/// Returns whether a tier table is valid: at most `max_tiers` entries, each
/// `max_label_len >= min_label_len`, non-negative `amount`, and strictly
/// ascending `max_label_len` values. Iteration order is table order.
pub fn validate_tiers<I>(tiers: I, max_tiers: usize, min_label_len: u32) -> bool
where
    I: IntoIterator<Item = (u32, i128)>,
{
    let mut count = 0usize;
    let mut prev: Option<u32> = None;
    for (max_len, amount) in tiers {
        if count >= max_tiers {
            return false;
        }
        count = count.saturating_add(1);
        if max_len < min_label_len || amount < 0 || prev.is_some_and(|p| max_len <= p) {
            return false;
        }
        prev = Some(max_len);
    }
    true
}

/// Picks the amount of the smallest tier with `max_label_len >= label_len`,
/// or `base_fee` when no tier covers `label_len`. For validated tiers this is
/// the first matching entry in table order.
pub fn fee_for_label_len<I>(tiers: I, base_fee: i128, label_len: u32) -> i128
where
    I: IntoIterator<Item = (u32, i128)>,
{
    for (max_len, amount) in tiers {
        if label_len <= max_len {
            return amount;
        }
    }
    base_fee
}

/// Computes `expiry + period_secs * periods`, returning `None` on any
/// overflow. The horizon check is a lease-policy concern and lives in the
/// caller.
pub fn renewal_expiry(expiry: u64, period_secs: u64, periods: u32) -> Option<u64> {
    let delta = period_secs.checked_mul(periods as u64)?;
    expiry.checked_add(delta)
}

/// Adds `amount` to `used`, rejecting non-positive amounts, overflow, or a
/// result above `cap`.
pub fn daily_withdraw_total(used: i128, amount: i128, cap: i128) -> Option<i128> {
    if amount <= 0 || used < 0 || cap < 0 {
        return None;
    }
    let total = used.checked_add(amount)?;
    if total > cap {
        return None;
    }
    Some(total)
}

/// Withdrawable balance (`balance - liabilities`), clamped at zero. The result
/// is always non-negative and never exceeds `balance` when `liabilities >= 0`.
pub fn withdrawable(balance: i128, liabilities: i128) -> i128 {
    if balance > liabilities {
        balance.saturating_sub(liabilities)
    } else {
        0
    }
}

/// Accrues `delta` onto a stored liability balance using checked arithmetic.
pub fn accrue(current: i128, delta: i128) -> Option<i128> {
    if current < 0 || delta < 0 {
        return None;
    }
    current.checked_add(delta)
}

#[cfg(kani)]
mod proofs {
    use super::*;

    const MAX_TIERS: usize = 3;
    type Tier = (u32, i128);
    type TierBuf = [Tier; MAX_TIERS];

    fn tier_slice(buf: &TierBuf) -> &[Tier] {
        let len: usize = kani::any();
        kani::assume(len <= MAX_TIERS);
        &buf[..len]
    }

    #[kani::proof]
    fn split_preserves_total_and_floor() {
        let amount: i128 = kani::any();
        let bps: u32 = kani::any();
        kani::assume(amount >= 0 && amount <= i128::MAX / 10_000);
        kani::assume(bps <= MAX_BPS);
        let (designer, treasury) = split(amount, bps).expect("bounded split cannot overflow");
        assert!(designer >= 0);
        assert!(treasury >= 0);
        assert!(designer <= amount);
        assert!(designer.checked_add(treasury) == Some(amount));
        assert!(designer == (amount * (bps as i128)) / (MAX_BPS as i128));
    }

    #[kani::proof]
    fn split_rejects_invalid_inputs() {
        let amount: i128 = kani::any();
        let bps: u32 = kani::any();
        if amount < 0 || bps > MAX_BPS {
            assert!(split(amount, bps).is_none());
        }
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn validate_tiers_exact() {
        let raw: [(u32, i128); MAX_TIERS] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= MAX_TIERS);
        let mut expected = true;
        let mut prev: Option<u32> = None;
        let mut i = 0usize;
        while i < MAX_TIERS {
            if i < len {
                if let Some(&(max_len, amount)) = raw.get(i) {
                    if max_len < 1 || amount < 0 || prev.is_some_and(|p| max_len <= p) {
                        expected = false;
                    }
                    prev = Some(max_len);
                }
            }
            i = i.saturating_add(1);
        }
        let actual = validate_tiers(raw.get(..len).unwrap_or(&[]).iter().copied(), MAX_TIERS, 1);
        assert!(actual == expected);
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn fee_picks_smallest_covering_tier() {
        let raw: TierBuf = kani::any();
        let tiers = tier_slice(&raw);
        kani::assume(validate_tiers(tiers.iter().copied(), MAX_TIERS, 1));
        let label_len: u32 = kani::any();
        let base_fee: i128 = kani::any();
        let fee = fee_for_label_len(tiers.iter().copied(), base_fee, label_len);
        let mut expected = base_fee;
        let mut found = false;
        for &(max_len, amount) in tiers {
            if !found && label_len <= max_len {
                expected = amount;
                found = true;
            }
        }
        assert!(fee == expected);
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn fee_is_monotonic_for_monotonic_tiers() {
        let raw: TierBuf = kani::any();
        let tiers = tier_slice(&raw);
        kani::assume(validate_tiers(tiers.iter().copied(), MAX_TIERS, 1));
        let mut amounts_ascending = true;
        let mut prev_amount: Option<i128> = None;
        for &(_, amount) in tiers {
            if prev_amount.is_some_and(|p| amount < p) {
                amounts_ascending = false;
            }
            prev_amount = Some(amount);
        }
        kani::assume(amounts_ascending);
        let base_fee: i128 = kani::any();
        let max_tier = tiers.last().map(|(_, amount)| *amount).unwrap_or(base_fee);
        kani::assume(base_fee >= max_tier);
        let short_len: u32 = kani::any();
        let long_len: u32 = kani::any();
        kani::assume(short_len <= long_len);
        let short_fee = fee_for_label_len(tiers.iter().copied(), base_fee, short_len);
        let long_fee = fee_for_label_len(tiers.iter().copied(), base_fee, long_len);
        assert!(short_fee <= long_fee);
    }

    #[kani::proof]
    fn renewal_expiry_is_checked() {
        let expiry: u64 = kani::any();
        let period: u64 = kani::any();
        let periods: u32 = kani::any();
        match renewal_expiry(expiry, period, periods) {
            Some(new_expiry) => {
                let delta = period
                    .checked_mul(periods as u64)
                    .expect("successful renewal implies safe delta");
                assert!(new_expiry == expiry.checked_add(delta).expect("checked sum"));
            }
            None => {
                assert!(
                    period.checked_mul(periods as u64).is_none()
                        || expiry
                            .checked_add(period.checked_mul(periods as u64).unwrap_or(0))
                            .is_none()
                );
            }
        }
    }

    #[kani::proof]
    fn daily_withdraw_total_respects_cap() {
        let used: i128 = kani::any();
        let amount: i128 = kani::any();
        let cap: i128 = kani::any();
        let result = daily_withdraw_total(used, amount, cap);
        let valid_inputs = amount > 0 && used >= 0 && cap >= 0;
        if let Some(total) = result {
            assert!(valid_inputs);
            assert!(total <= cap);
            assert!(total >= used);
            assert!(total == used.checked_add(amount).expect("checked"));
        } else if valid_inputs {
            let sum = used.checked_add(amount);
            assert!(sum.is_none() || sum.unwrap_or(i128::MAX) > cap);
        }
    }

    #[kani::proof]
    fn withdrawable_never_negative_or_above_balance() {
        let balance: i128 = kani::any();
        let liabilities: i128 = kani::any();
        let available = withdrawable(balance, liabilities);
        assert!(available >= 0);
        if balance >= 0 && liabilities >= 0 {
            assert!(available <= balance);
            assert!(available == balance.checked_sub(liabilities).unwrap_or(0).max(0));
        }
    }

    #[kani::proof]
    fn accrue_rejects_overflow_and_negative() {
        let current: i128 = kani::any();
        let delta: i128 = kani::any();
        if let Some(total) = accrue(current, delta) {
            assert!(current >= 0 && delta >= 0);
            assert!(total == current.checked_add(delta).expect("checked"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_rounds_down_and_conserves_total() {
        assert_eq!(split(101, 3333), Some((33, 68)));
        assert_eq!(split(0, 10_000), Some((0, 0)));
        assert_eq!(split(100, 10_000), Some((100, 0)));
        assert_eq!(split(1, 0), Some((0, 1)));
        assert_eq!(split(-1, 1), None);
        assert_eq!(split(10, 10_001), None);
    }

    #[test]
    fn tier_validation_and_lookup() {
        let tiers = [(5u32, 300i128), (10, 500)];
        assert!(validate_tiers(tiers.iter().copied(), 2, 1));
        assert!(!validate_tiers(
            [(5u32, 300i128), (5, 500)].iter().copied(),
            2,
            1
        ));
        assert!(!validate_tiers([(5u32, -1i128)].iter().copied(), 2, 1));
        assert_eq!(fee_for_label_len(tiers.iter().copied(), 100, 1), 300);
        assert_eq!(fee_for_label_len(tiers.iter().copied(), 100, 5), 300);
        assert_eq!(fee_for_label_len(tiers.iter().copied(), 100, 6), 500);
        assert_eq!(fee_for_label_len(tiers.iter().copied(), 100, 11), 100);
    }

    #[test]
    fn renewal_arithmetic_is_checked() {
        assert_eq!(renewal_expiry(100, 30, 2), Some(160));
        assert_eq!(renewal_expiry(u64::MAX, 1, 1), None);
        assert_eq!(renewal_expiry(0, u64::MAX, 2), None);
    }

    #[test]
    fn withdrawal_helpers_are_conservative() {
        assert_eq!(withdrawable(100, 40), 60);
        assert_eq!(withdrawable(40, 100), 0);
        assert_eq!(daily_withdraw_total(0, 10, 10), Some(10));
        assert_eq!(daily_withdraw_total(0, 11, 10), None);
        assert_eq!(daily_withdraw_total(0, 0, 10), None);
        assert_eq!(accrue(i128::MAX, 1), None);
    }
}
