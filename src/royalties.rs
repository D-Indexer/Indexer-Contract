use soroban_sdk::{token, Address, Env};

use crate::access_control::{require_admin, require_not_blocked};
use crate::constants::MAX_BPS;
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::types::TemplatePrice;
use crate::validation;

/// A side-effect-free snapshot of a template royalty charge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoyaltyQuote {
    pub token: Option<Address>,
    pub treasury: Option<Address>,
    pub designer: Option<Address>,
    pub amount: i128,
    pub designer_share: i128,
    pub treasury_share: i128,
}

impl RoyaltyQuote {
    pub fn zero() -> Self {
        RoyaltyQuote {
            token: None,
            treasury: None,
            designer: None,
            amount: 0,
            designer_share: 0,
            treasury_share: 0,
        }
    }
}

/// Returns the royalty that would be charged for switching to `template_id`.
/// This performs no transfer or storage write.
pub fn quote_on_switch(
    env: &Env,
    owner: &Address,
    template_id: u32,
) -> Result<RoyaltyQuote, ContractError> {
    if storage::get_user_template(env, owner) == Some(template_id) {
        return Ok(RoyaltyQuote::zero());
    }
    let Some(price) = storage::get_template_price(env, template_id) else {
        return Ok(RoyaltyQuote::zero());
    };
    let treasury = storage::get_treasury(env).ok_or(ContractError::TreasuryNotSet)?;
    let (designer_share, treasury_share) =
        split(price.amount, price.designer_bps).ok_or(ContractError::InvalidRoyaltyShare)?;
    Ok(RoyaltyQuote {
        token: Some(price.token),
        treasury: Some(treasury),
        designer: Some(price.designer),
        amount: price.amount,
        designer_share,
        treasury_share,
    })
}

/// Applies a previously validated royalty quote. The apply phase alone performs
/// the transfer and accounting writes.
pub fn charge_quote(env: &Env, owner: &Address, quote: &RoyaltyQuote) {
    if quote.amount == 0 {
        return;
    }
    let token = match &quote.token {
        Some(token) => token,
        None => return,
    };
    let client = token::TokenClient::new(env, token);
    if quote.amount > 0 {
        client.transfer(owner, &env.current_contract_address(), &quote.amount);
    }
    if quote.designer_share > 0 {
        if let Some(designer) = &quote.designer {
            if require_not_blocked(env, &[designer]).is_ok() {
                let accrued = storage::get_royalty_balance(env, designer, token);
                if let Some(new_balance) = accrued.checked_add(quote.designer_share) {
                    storage::set_royalty_balance(env, designer, token, new_balance);
                    let _ = storage::increment_liabilities(env, token, quote.designer_share);
                }
            }
        }
    }
    if quote.treasury_share > 0 {
        if let Some(treasury) = &quote.treasury {
            client.transfer(
                &env.current_contract_address(),
                treasury,
                &quote.treasury_share,
            );
        }
    }
}

/// Returns the royalties accrued to `designer` for `token` but not yet claimed.
pub fn get_royalty_balance(env: &Env, designer: &Address, token: &Address) -> i128 {
    storage::get_royalty_balance(env, designer, token)
}

/// Claims the royalties accrued to `designer` for `token`.
///
/// Requires `designer` auth. Transfers exactly the accrued balance to the
/// designer, zeroes the balance, decrements the contract's liabilities for
/// `token`, and emits `roy_claim`. Returns the amount transferred; repeated
/// claims return `0` and perform no transfer.
pub fn claim_royalties(
    env: &Env,
    designer: &Address,
    token: &Address,
) -> Result<i128, ContractError> {
    designer.require_auth();
    let amount = storage::get_royalty_balance(env, designer, token);
    if amount <= 0 {
        return Ok(0);
    }
    storage::set_royalty_balance(env, designer, token, 0);
    storage::decrement_liabilities(env, token, amount)?;
    let client = token::TokenClient::new(env, token);
    client.transfer(&env.current_contract_address(), designer, &amount);
    events::roy_claim(env, designer, token, amount);
    Ok(amount)
}

/// Splits `amount` into `(designer_share, treasury_share)`. The designer gets
/// `amount * bps / 10_000` rounded down; the rounding remainder goes to the
/// treasury, so the two shares always sum to `amount`.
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

pub fn set_treasury(env: &Env, admin: &Address, treasury: &Address) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    storage::set_treasury(env, treasury);
    events::treasury_set(env, admin, treasury);
    Ok(())
}

pub fn set_template_price(
    env: &Env,
    admin: &Address,
    template_id: u32,
    price: &TemplatePrice,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    validation::require_valid_template_id(template_id)?;
    storage::get_template(env, template_id).ok_or(ContractError::TemplateNotFound)?;
    if price.designer_bps > MAX_BPS {
        return Err(ContractError::InvalidRoyaltyShare);
    }
    if price.amount <= 0 {
        return Err(ContractError::InvalidPrice);
    }
    storage::set_template_price(env, template_id, price);
    events::template_price_set(env, admin, template_id, Some(price.clone()));
    Ok(())
}

pub fn remove_template_price(
    env: &Env,
    admin: &Address,
    template_id: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    validation::require_valid_template_id(template_id)?;
    storage::remove_template_price(env, template_id);
    events::template_price_set(env, admin, template_id, None);
    Ok(())
}

/// Returns the configured price for `template_id`, if any.
pub fn get_template_price(env: &Env, template_id: u32) -> Option<TemplatePrice> {
    storage::get_template_price(env, template_id)
}

/// Charges `owner` for switching to `template_id`. Free templates and
/// re-selecting the owner's current template cost nothing.
///
/// The full `price.amount` is collected from `owner` into the contract in a
/// single transfer. The designer's share is accrued as a claimable balance
/// (`RoyaltyBalance(designer, token)`) and recorded in `Liabilities(token)`;
/// the designer pulls it later via [`claim_royalties`]. The treasury share is
/// transferred directly to the treasury, so the user's transaction never
/// depends on the designer's token account state (trustline, authorisation,
/// clawback freeze, or contract-account behaviour).
pub fn charge_on_switch(env: &Env, owner: &Address, template_id: u32) -> Result<(), ContractError> {
    if storage::get_user_template(env, owner) == Some(template_id) {
        return Ok(());
    }
    let price = match storage::get_template_price(env, template_id) {
        Some(price) => price,
        None => return Ok(()),
    };
    let treasury = storage::get_treasury(env).ok_or(ContractError::TreasuryNotSet)?;
    let (designer_share, treasury_share) =
        split(price.amount, price.designer_bps).ok_or(ContractError::InvalidRoyaltyShare)?;

    let client = token::TokenClient::new(env, &price.token);
    if price.amount > 0 {
        client.transfer(owner, &env.current_contract_address(), &price.amount);
    }
    if designer_share > 0 {
        // Policy: a blocked designer is never paid. Their share is skipped
        // (it stays with the owner) rather than transferred or escrowed.
        if require_not_blocked(env, &[&price.designer]).is_ok() {
            let accrued = storage::get_royalty_balance(env, &price.designer, &price.token);
            let new_balance = accrued
                .checked_add(designer_share)
                .ok_or(ContractError::InvalidRoyaltyShare)?;
            storage::set_royalty_balance(env, &price.designer, &price.token, new_balance);
            storage::increment_liabilities(env, &price.token, designer_share)?;
        }
    }
    if treasury_share > 0 {
        client.transfer(&env.current_contract_address(), &treasury, &treasury_share);
    }
    Ok(())
}
