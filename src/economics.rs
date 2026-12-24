use soroban_sdk::{token, Address, Env};

use crate::access_control::require_admin;
use crate::constants::{
    ADMIN_TIMELOCK_LEDGERS, LEDGER_DAY_SEQUENCE, MAX_CLAIM_FEE, MAX_WITHDRAW_PER_CALL,
    MAX_WITHDRAW_PER_DAY, WITHDRAW_TIMELOCK_THRESHOLD,
};
use crate::errors::ContractError;
use crate::events;
use crate::pricing;
use crate::storage;
use crate::types::{ClaimFee, PendingWithdrawal, WithdrawAllowlistChange};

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

pub fn treasury_balance(env: &Env, token: &Address) -> i128 {
    token::Client::new(env, token).balance(&env.current_contract_address())
}

pub fn liabilities(env: &Env, token: &Address) -> i128 {
    storage::get_liabilities(env, token)
}

/// Amount the admin can withdraw: the smaller of the token-reported balance
/// and the contract's tracked inflows, minus accrued liabilities. A token that
/// lies about its balance cannot inflate this value.
pub fn withdrawable_balance(env: &Env, token: &Address) -> i128 {
    let reported = treasury_balance(env, token);
    let tracked = storage::get_tracked_held(env, token);
    let effective = if reported < tracked { reported } else { tracked };
    let owed = liabilities(env, token);
    if effective > owed {
        effective.saturating_sub(owed)
    } else {
        0
    }
}

/// Contract-tracked token balance (inflows through fee and royalty paths).
pub fn tracked_balance(env: &Env, token: &Address) -> i128 {
    storage::get_tracked_held(env, token)
}

pub fn treasury_reconciliation(env: &Env, token: &Address) -> (i128, i128) {
    (withdrawable_balance(env, token), liabilities(env, token))
}

fn day_window(env: &Env) -> u32 {
    env.ledger().sequence() / LEDGER_DAY_SEQUENCE
}

fn check_withdrawable(
    env: &Env,
    token: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    if amount <= 0 || amount > MAX_WITHDRAW_PER_CALL {
        return Err(ContractError::InvalidAmount);
    }
    if amount > withdrawable_balance(env, token) {
        return Err(ContractError::InsufficientBalance);
    }
    let day = day_window(env);
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = used.checked_add(amount).ok_or(ContractError::InvalidAmount)?;
    if new_total > MAX_WITHDRAW_PER_DAY {
        return Err(ContractError::DailyWithdrawLimitExceeded);
    }
    Ok(())
}

fn perform_withdraw(
    env: &Env,
    token: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    check_withdrawable(env, token, amount)?;
    let day = day_window(env);
    let used = storage::get_daily_withdrawn(env, token, day);
    let new_total = used.checked_add(amount).ok_or(ContractError::InvalidAmount)?;
    let contract = env.current_contract_address();
    // Transfer first so a failing token leaves the daily budget and tracked
    // accounting unchanged even before host rollback.
    token::Client::new(env, token).transfer(&contract, to, &amount);
    storage::set_daily_withdrawn(env, token, day, new_total);
    if to != &contract {
        storage::decrement_tracked_held(env, token, amount);
    }
    Ok(())
}

fn timelock_eta(env: &Env) -> u32 {
    env.ledger()
        .sequence()
        .saturating_add(ADMIN_TIMELOCK_LEDGERS)
}

pub fn withdraw(
    env: &Env,
    admin: &Address,
    token: &Address,
    to: &Address,
    amount: i128,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    check_withdrawable(env, token, amount)?;
    let allowlisted = storage::is_withdraw_destination_allowed(env, to);
    let needs_timelock = !allowlisted || amount > WITHDRAW_TIMELOCK_THRESHOLD;
    if !needs_timelock {
        perform_withdraw(env, token, to, amount)?;
        events::withdrawn(env, admin, token, to, amount);
        return Ok(());
    }
    let id = storage::next_pending_withdrawal_id(env);
    let eta_ledger = timelock_eta(env);
    storage::set_pending_withdrawal(
        env,
        id,
        &PendingWithdrawal {
            token: token.clone(),
            destination: to.clone(),
            amount,
            eta_ledger,
        },
    );
    events::withdraw_queued(env, admin, token, to, amount, eta_ledger);
    Ok(())
}

pub fn execute_withdrawal(
    env: &Env,
    admin: &Address,
    withdrawal_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_withdrawal(env, withdrawal_id)
        .ok_or(ContractError::AdminChangeNotFound)?;
    if env.ledger().sequence() < pending.eta_ledger {
        return Err(ContractError::TimelockNotElapsed);
    }
    perform_withdraw(env, &pending.token, &pending.destination, pending.amount)?;
    storage::remove_pending_withdrawal(env, withdrawal_id);
    events::withdraw_executed(
        env,
        admin,
        &pending.token,
        &pending.destination,
        pending.amount,
    );
    Ok(())
}

pub fn cancel_withdrawal(
    env: &Env,
    admin: &Address,
    withdrawal_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let pending = storage::get_pending_withdrawal(env, withdrawal_id)
        .ok_or(ContractError::AdminChangeNotFound)?;
    storage::remove_pending_withdrawal(env, withdrawal_id);
    events::withdraw_cancelled(
        env,
        admin,
        &pending.token,
        &pending.destination,
        pending.amount,
    );
    Ok(())
}

pub fn queue_withdraw_destination(
    env: &Env,
    admin: &Address,
    destination: &Address,
    allowed: bool,
) -> Result<u32, ContractError> {
    require_admin(env, admin)?;
    let id = storage::next_withdraw_allowlist_change_id(env);
    let eta_ledger = timelock_eta(env);
    storage::set_withdraw_allowlist_change(
        env,
        id,
        &WithdrawAllowlistChange {
            destination: destination.clone(),
            allowed,
            eta_ledger,
        },
    );
    events::withdraw_destination_set(env, admin, destination, allowed);
    Ok(id)
}

pub fn execute_withdraw_destination(
    env: &Env,
    admin: &Address,
    op_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    let change = storage::get_withdraw_allowlist_change(env, op_id)
        .ok_or(ContractError::AdminChangeNotFound)?;
    if env.ledger().sequence() < change.eta_ledger {
        return Err(ContractError::TimelockNotElapsed);
    }
    storage::remove_withdraw_allowlist_change(env, op_id);
    if change.allowed {
        storage::allow_withdraw_destination(env, &change.destination);
    } else {
        storage::disallow_withdraw_destination(env, &change.destination);
    }
    events::withdraw_destination_set(env, admin, &change.destination, change.allowed);
    Ok(())
}

pub fn is_withdraw_destination_allowed(env: &Env, destination: &Address) -> bool {
    storage::is_withdraw_destination_allowed(env, destination)
}
