use soroban_sdk::{token, Address, Env};

use crate::access_control::require_admin;
use crate::constants::{MAX_CLAIM_FEE, MAX_WITHDRAW_PER_CALL};
use crate::errors::ContractError;
use crate::events;
use crate::pricing;
use crate::storage;
use crate::types::ClaimFee;

pub fn set_claim_fee(
    env: &Env,
    admin: &Address,
    token: &Address,
    amount: i128,
    treasury: &Address,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if !(0..=MAX_CLAIM_FEE).contains(&amount) {
        return Err(ContractError::InvalidAmount);
    }
    let fee = ClaimFee {
        token: token.clone(),
        amount,
        treasury: treasury.clone(),
    };
    storage::set_claim_fee(env, &fee);
    let mode = pricing::fee_mode_for(env, &fee);
    events::claim_fee_set(env, admin, &fee, mode);
    Ok(())
}

/// Returns the contract's raw token balance for `token`.
pub fn treasury_balance(env: &Env, token: &Address) -> i128 {
    token::Client::new(env, token).balance(&env.current_contract_address())
}

/// Returns the total accrued liabilities (claimable royalties) held by the
/// contract for `token`. These funds belong to designers and must never be
/// withdrawn by the admin.
pub fn liabilities(env: &Env, token: &Address) -> i128 {
    storage::get_liabilities(env, token)
}

/// Returns the portion of the contract's balance that is free to withdraw,
/// i.e. the raw balance minus accrued liabilities. Never negative.
pub fn withdrawable_balance(env: &Env, token: &Address) -> i128 {
    let balance = treasury_balance(env, token);
    let owed = liabilities(env, token);
    if balance > owed {
        balance - owed
    } else {
        0
    }
}

/// Reconciliation view: protocol revenue (withdrawable) plus accrued royalty
/// liabilities equals the contract's total token balance.
pub fn treasury_reconciliation(env: &Env, token: &Address) -> (i128, i128) {
    (withdrawable_balance(env, token), liabilities(env, token))
}

pub fn withdraw(
    env: &Env,
    admin: &Address,
    token: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if amount <= 0 || amount > MAX_WITHDRAW_PER_CALL {
        return Err(ContractError::InvalidAmount);
    }

    // Liability-aware check: never allow the balance to drop below the sum of
    // claimable balances owed to designers.
    if amount > withdrawable_balance(env, token) {
        return Err(ContractError::InsufficientBalance);
    }

    // Destination allowlist: non-allowlisted destinations require the admin
    // timelock to have elapsed.
    let allowlisted = storage::is_withdraw_destination(env, to);
    let large = amount > crate::constants::WITHDRAW_TIMELOCK_THRESHOLD;
    if !allowlisted || large {
        if !storage::is_withdraw_timelock_elapsed(env, token, to, amount) {
            return Err(ContractError::TimelockNotElapsed);
        }
    }

    // Rolling per-day limit, keyed by ledger day so it resets on rollover.
    let day = env.ledger().sequence() / crate::constants::LEDGER_DAY_SEQUENCE;
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = used.checked_add(amount).ok_or(ContractError::InvalidAmount)?;
    if new_total > crate::constants::MAX_WITHDRAW_PER_DAY {
        return Err(ContractError::DailyLimitExceeded);
    }
    storage::set_daily_withdrawn(env, token, day, new_total);

    token::Client::new(env, token).transfer(&env.current_contract_address(), to, &amount);
    events::withdrawn(env, admin, token, to, amount);
    Ok(())
}