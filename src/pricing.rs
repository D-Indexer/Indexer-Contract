use soroban_sdk::{token, Address, Env, String};

use crate::access_control::require_admin;
use crate::constants::{FOLDER_SUFFIX, MAX_PRICE_TIERS, MIN_FOLDER_LABEL_LEN};
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::types::{FeeMode, PriceTiers};
use crate::validation;

/// Validates a tier table: at most `MAX_PRICE_TIERS` entries, strictly
/// ascending `max_label_len` values of at least `MIN_FOLDER_LABEL_LEN`, and
/// non-negative amounts.
pub fn validate_tiers(tiers: &PriceTiers) -> Result<(), ContractError> {
    if tiers.by_len.len() > MAX_PRICE_TIERS {
        return Err(ContractError::InvalidPriceTiers);
    }
    let mut prev: Option<u32> = None;
    for (max_len, amount) in tiers.by_len.iter() {
        if max_len < MIN_FOLDER_LABEL_LEN || amount < 0 || prev.is_some_and(|p| max_len <= p) {
            return Err(ContractError::InvalidPriceTiers);
        }
        prev = Some(max_len);
    }
    Ok(())
}

/// Pure fee calculation: the first tier whose `max_label_len` covers
/// `label_len`, otherwise `base_fee`. Assumes `tiers` passed `validate_tiers`.
pub fn fee_for_label_len(tiers: &PriceTiers, base_fee: i128, label_len: u32) -> i128 {
    for (max_len, amount) in tiers.by_len.iter() {
        if label_len <= max_len {
            return amount;
        }
    }
    base_fee
}

/// Effective fee mode derived from the stored configuration:
///
/// | fee configured | `amount` | tiers configured | mode       |
/// |----------------|----------|------------------|------------|
/// | no             | any      | any              | `Disabled` |
/// | yes            | `0`      | any              | `Disabled` |
/// | yes            | `> 0`    | yes              | `Tiered`   |
/// | yes            | `> 0`    | no               | `Flat`     |
///
/// `amount == 0` disables the fee globally, including any configured tiers.
pub fn fee_mode(env: &Env) -> FeeMode {
    let Some(config) = storage::get_claim_fee(env) else {
        return FeeMode::Disabled;
    };
    if config.amount <= 0 {
        return FeeMode::Disabled;
    }
    if storage::get_price_tiers(env).by_len.is_empty() {
        FeeMode::Flat
    } else {
        FeeMode::Tiered
    }
}

/// The effective fee mode, for UIs that need to display whether claiming is
/// free, flat-priced or tiered.
pub fn get_fee_mode(env: &Env) -> FeeMode {
    fee_mode(env)
}

/// Fee for one claim (or one lease period) of a valid Folder name: the
/// matching price tier, otherwise the configured `ClaimFee.amount`. Zero when
/// no fee is configured or the fee is disabled (`amount == 0`), even if price
/// tiers are configured.
pub fn quote_claim(env: &Env, folder_name: &String) -> Result<i128, ContractError> {
    validation::require_valid_folder_name(folder_name)?;
    let Some(config) = storage::get_claim_fee(env) else {
        return Ok(0);
    };
    if config.amount <= 0 {
        return Ok(0);
    }
    // The name was validated above, so it is longer than the suffix.
    let label_len = folder_name.len().saturating_sub(FOLDER_SUFFIX.len() as u32);
    Ok(fee_for_label_len(
        &storage::get_price_tiers(env),
        config.amount,
        label_len,
    ))
}

/// Transfers `amount` of the configured fee token from `payer` to the
/// treasury. Returns the amount actually charged.
pub fn charge(env: &Env, payer: &Address, amount: i128) -> i128 {
    if amount <= 0 {
        return 0;
    }
    if let Some(config) = storage::get_claim_fee(env) {
        token::Client::new(env, &config.token).transfer(payer, &config.treasury, &amount);
        return amount;
    }
    0
}

pub fn set_price_tiers(
    env: &Env,
    admin: &Address,
    tiers: &PriceTiers,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    validate_tiers(tiers)?;
    storage::set_price_tiers(env, tiers);
    events::emit_tiers_set(env, admin, tiers);
    Ok(())
}

/// Sets the treasury address that receives claim and lease fees.
pub fn set_treasury(env: &Env, admin: &Address, treasury: &Address) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    storage::set_treasury(env, treasury);
    Ok(())
}

/// Sets the price for a template, keyed by its label length.
pub fn set_template_price(
    env: &Env,
    admin: &Address,
    max_label_len: u32,
    amount: i128,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if max_label_len < MIN_FOLDER_LABEL_LEN || amount < 0 {
        return Err(ContractError::InvalidPriceTiers);
    }
    storage::set_template_price(env, max_label_len, amount);
    Ok(())
}

/// Removes the price for a template, keyed by its label length.
pub fn remove_template_price(
    env: &Env,
    admin: &Address,
    max_label_len: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    storage::remove_template_price(env, max_label_len);
    Ok(())
}

/// Returns the configured price for a template, if any.
pub fn get_template_price(env: &Env, max_label_len: u32) -> Option<i128> {
    storage::get_template_price(env, max_label_len)
}
