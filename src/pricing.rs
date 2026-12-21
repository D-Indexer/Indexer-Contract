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

/// A fee quote for one claim (or one lease period) of a Folder name.
///
/// The quote is the single source of truth for both the amount and the
/// token/treasury pair that will receive it: `collect_fee` transfers exactly
/// what `quote_claim` produced, so pricing and settlement can never disagree.
///
/// When no `ClaimFee` is configured (or it is disabled with `amount == 0`),
/// the quote is zero and carries no token or treasury; `collect_fee` then
/// performs no transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeeQuote {
    /// Token in which the fee is denominated.
    pub token: Address,
    /// Recipient of the fee. May be the contract's own address, in which case
    /// the transfer is a self-transfer and the contract's balance is unchanged
    /// (the token contract still records the movement).
    pub treasury: Address,
    /// Amount to charge. Zero means "nothing to collect".
    pub amount: i128,
}

/// Fee quote for one claim (or one lease period) of a valid Folder name: the
/// matching price tier, otherwise the configured `ClaimFee.amount`, together
/// with the configured fee token and treasury. Zero when no fee is configured
/// or the fee is disabled (`amount == 0`), even if price tiers are configured.
pub fn quote_claim(env: &Env, folder_name: &String) -> Result<FeeQuote, ContractError> {
    validation::require_valid_folder_name(folder_name)?;
    let Some(config) = storage::get_claim_fee(env) else {
        return Ok(FeeQuote {
            token: env.current_contract_address(),
            treasury: env.current_contract_address(),
            amount: 0,
        });
    };
    if config.amount <= 0 {
        return Ok(FeeQuote {
            token: config.token,
            treasury: config.treasury,
            amount: 0,
        });
    }
    // The name was validated above, so it is longer than the suffix.
    let label_len = folder_name.len().saturating_sub(FOLDER_SUFFIX.len() as u32);
    let amount = fee_for_label_len(&storage::get_price_tiers(env), config.amount, label_len);
    Ok(FeeQuote {
        token: config.token,
        treasury: config.treasury,
        amount,
    })
}

/// Transfers `quote.amount` of `quote.token` from `payer` to `quote.treasury`.
///
/// Returns the amount actually charged, which is `0` when `quote.amount == 0`
/// (no transfer is attempted in that case). Callers must report this returned
/// value in events rather than keeping their own copy of the number.
///
/// Treasury semantics: the fee is always sent to `quote.treasury`. If the
/// treasury is the current contract address, the transfer is a self-transfer:
/// the token contract records the movement but the contract's balance does not
/// change, so the fee is effectively waived while still being reported as
/// charged.
pub fn collect_fee(env: &Env, payer: &Address, quote: &FeeQuote) -> i128 {
    if quote.amount <= 0 {
        return 0;
    }
    token::Client::new(env, &quote.token).transfer(payer, &quote.treasury, &quote.amount);
    quote.amount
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ClaimFee, PriceTiers};
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::{vec, Env};

    fn setup_token(env: &Env, admin: &Address) -> Address {
        let token_id = env.register_stellar_asset_contract_v2(admin.clone()).address();
        token_id
    }

    fn mint(env: &Env, token_id: &Address, to: &Address, amount: i128) {
        token::StellarAssetClient::new(env, token_id).mint(to, &amount);
    }

    fn balance(env: &Env, token_id: &Address, who: &Address) -> i128 {
        token::Client::new(env, token_id).balance(who)
    }

    fn folder_name(env: &Env, label: &str) -> String {
        let mut s = String::from_str(env, label);
        s.append(&String::from_str(env, FOLDER_SUFFIX));
        s
    }

    fn configure_fee(env: &Env, token: &Address, treasury: &Address, amount: i128) {
        storage::set_claim_fee(
            env,
            &ClaimFee {
                token: token.clone(),
                treasury: treasury.clone(),
                amount,
            },
        );
    }

    #[test]
    fn no_fee_quotes_zero_and_collects_nothing() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let payer = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        mint(&env, &token_id, &payer, 1_000);

        let name = folder_name(&env, "alice");
        let quote = quote_claim(&env, &name).unwrap();
        assert_eq!(quote.amount, 0);

        let charged = collect_fee(&env, &payer, &quote);
        assert_eq!(charged, 0);
        assert_eq!(balance(&env, &token_id, &payer), 1_000);
    }

    #[test]
    fn flat_fee_is_quoted_and_transferred() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let payer = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        mint(&env, &token_id, &payer, 1_000);
        configure_fee(&env, &token_id, &treasury, 250);

        let name = folder_name(&env, "alice");
        let quote = quote_claim(&env, &name).unwrap();
        assert_eq!(quote.amount, 250);
        assert_eq!(quote.token, token_id);
        assert_eq!(quote.treasury, treasury);

        let charged = collect_fee(&env, &payer, &quote);
        assert_eq!(charged, 250);
        assert_eq!(balance(&env, &token_id, &payer), 750);
        assert_eq!(balance(&env, &token_id, &treasury), 250);
    }

    #[test]
    fn tier_fee_overrides_flat_fee() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let payer = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        mint(&env, &token_id, &payer, 1_000);
        configure_fee(&env, &token_id, &treasury, 100);
        storage::set_price_tiers(
            &env,
            &PriceTiers {
                by_len: vec![&env, (5, 300), (10, 500)],
            },
        );

        let short = folder_name(&env, "alice");
        let quote = quote_claim(&env, &short).unwrap();
        assert_eq!(quote.amount, 300);
        assert_eq!(collect_fee(&env, &payer, &quote), 300);

        let long = folder_name(&env, "alicebobcharlie");
        let quote = quote_claim(&env, &long).unwrap();
        assert_eq!(quote.amount, 100);
        assert_eq!(collect_fee(&env, &payer, &quote), 100);

        assert_eq!(balance(&env, &token_id, &payer), 600);
        assert_eq!(balance(&env, &token_id, &treasury), 400);
    }

    #[test]
    fn sponsor_payer_is_charged() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let sponsor = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        mint(&env, &token_id, &sponsor, 500);
        configure_fee(&env, &token_id, &treasury, 200);

        let name = folder_name(&env, "alice");
        let quote = quote_claim(&env, &name).unwrap();
        let charged = collect_fee(&env, &sponsor, &quote);
        assert_eq!(charged, 200);
        assert_eq!(balance(&env, &token_id, &sponsor), 300);
        assert_eq!(balance(&env, &token_id, &treasury), 200);
    }

    #[test]
    fn treasury_equal_to_contract_address_is_a_self_transfer() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let payer = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        let contract = env.current_contract_address();
        mint(&env, &token_id, &payer, 1_000);
        mint(&env, &token_id, &contract, 0);
        configure_fee(&env, &token_id, &contract, 150);

        let name = folder_name(&env, "alice");
        let quote = quote_claim(&env, &name).unwrap();
        assert_eq!(quote.treasury, contract);
        let charged = collect_fee(&env, &payer, &quote);
        assert_eq!(charged, 150);
        assert_eq!(balance(&env, &token_id, &payer), 850);
        assert_eq!(balance(&env, &token_id, &contract), 150);
    }
}
