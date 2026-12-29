use soroban_sdk::{contract, contractimpl, contracttype, token, Address, Env, String, Symbol};

use crate::access_control::require_admin;
use crate::constants::{FOLDER_SUFFIX, MAX_PRICE_TIERS, MIN_FOLDER_LABEL_LEN};
use crate::errors::ContractError;
use crate::events;
use crate::storage;
use crate::types::{FeeMode, PriceTiers, PricingUnit};
use crate::validation;

/// Maximum number of decimals accepted for a payment token. Anything above
/// this would overflow the fixed-point conversion below.
pub const MAX_PAYMENT_TOKEN_DECIMALS: u32 = 18;

/// Maximum staleness accepted for oracle prices, in seconds (one year).
pub const MAX_ORACLE_STALENESS_SECS: u64 = 31_536_000;

/// Maximum deviation accepted for oracle prices, in basis points (100%).
pub const MAX_ORACLE_DEVIATION_BPS: u32 = 10_000;

/// SEP-40 price data returned by `lastprice`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriceData {
    /// Price in the oracle's base asset, scaled by `10^decimals`.
    pub price: i128,
    /// Ledger timestamp at which the price was recorded.
    pub timestamp: u64,
}

/// Minimal SEP-40 oracle interface used for pricing.
#[contract]
pub struct Sep40Oracle;

#[contractimpl]
impl Sep40Oracle {
    pub fn lastprice(env: Env, asset: Symbol) -> Option<PriceData> {
        let _ = (env, asset);
        None
    }

    pub fn decimals(env: Env) -> u32 {
        let _ = env;
        0
    }
}

/// Validates a `PricingUnit` configuration.
pub fn validate_pricing_unit(unit: &PricingUnit) -> Result<(), ContractError> {
    match unit {
        PricingUnit::Fixed => Ok(()),
        PricingUnit::Usd {
            max_staleness_secs,
            max_deviation_bps,
            ..
        } => {
            if *max_staleness_secs == 0 || *max_staleness_secs > MAX_ORACLE_STALENESS_SECS {
                return Err(ContractError::InvalidPricingUnit);
            }
            if *max_deviation_bps == 0 || *max_deviation_bps > MAX_ORACLE_DEVIATION_BPS {
                return Err(ContractError::InvalidPricingUnit);
            }
            Ok(())
        }
    }
}

/// Sets the pricing unit used to quote claim fees. Admin only.
pub fn set_pricing_unit(
    env: &Env,
    admin: &Address,
    unit: &PricingUnit,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    validate_pricing_unit(unit)?;
    storage::set_pricing_unit(env, unit);
    Ok(())
}

/// Returns the configured pricing unit, defaulting to `PricingUnit::Fixed`.
pub fn get_pricing_unit(env: &Env) -> PricingUnit {
    storage::get_pricing_unit(env).unwrap_or(PricingUnit::Fixed)
}

/// Adds or updates an allowlisted payment token and its decimals. Admin only.
pub fn set_payment_token(
    env: &Env,
    admin: &Address,
    token: &Address,
    decimals: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if decimals > MAX_PAYMENT_TOKEN_DECIMALS {
        return Err(ContractError::InvalidPaymentToken);
    }
    storage::set_payment_token(env, token, decimals);
    Ok(())
}

/// Removes a payment token from the allowlist. Admin only.
pub fn remove_payment_token(env: &Env, admin: &Address, token: &Address) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    storage::remove_payment_token(env, token);
    Ok(())
}

/// Returns the decimals of an allowlisted payment token, if any.
pub fn get_payment_token_decimals(env: &Env, token: &Address) -> Option<u32> {
    storage::get_payment_token_decimals(env, token)
}

/// Converts a USD reference amount (in whole cents, i.e. `10^-2` USD) into
/// `token_decimals` units of a token priced at `price` (scaled by
/// `10^oracle_decimals`).
///
/// `amount = usd_cents * 10^(token_decimals + oracle_decimals) / (100 * price)`,
/// rounded down. Returns `None` on overflow or a non-positive price.
fn convert_usd_cents(
    usd_cents: i128,
    price: i128,
    oracle_decimals: u32,
    token_decimals: u32,
) -> Option<i128> {
    if price <= 0 || usd_cents < 0 {
        return None;
    }
    let scale = token_decimals.checked_add(oracle_decimals)?.checked_add(2)?;
    if scale > 36 {
        return None;
    }
    let numerator = usd_cents.checked_mul(10i128.checked_pow(scale)?)?;
    let denominator = price.checked_mul(100)?;
    if denominator <= 0 {
        return None;
    }
    Some(numerator / denominator)
}

/// Quotes the claim fee for `folder_name` in `token`, converting the
/// configured USD reference price through the SEP-40 oracle.
///
/// Falls back to the fixed-token quote (see [`quote_claim`]) when no oracle
/// pricing unit is configured. When oracle pricing is active:
///
/// - the token must be allowlisted, otherwise `TokenNotAllowed`;
/// - the oracle price must be positive, otherwise `OraclePriceInvalid`;
/// - the price must be no older than `max_staleness_secs`, otherwise
///   `OraclePriceStale`;
/// - the price must not deviate from the stored reference by more than
///   `max_deviation_bps`, otherwise `OraclePriceDeviation`.
pub fn quote_claim_in(
    env: &Env,
    folder_name: &String,
    token: &Address,
) -> Result<i128, ContractError> {
    validation::require_valid_folder_name(folder_name)?;
    let unit = get_pricing_unit(env);
    let PricingUnit::Usd {
        oracle,
        max_staleness_secs,
        max_deviation_bps,
    } = unit
    else {
        return Ok(quote_claim(env, folder_name)?.amount);
    };

    let token_decimals =
        storage::get_payment_token_decimals(env, token).ok_or(ContractError::TokenNotAllowed)?;

    let Some(config) = storage::get_claim_fee(env) else {
        return Ok(0);
    };
    if config.amount <= 0 {
        return Ok(0);
    }
    let label_len = folder_name.len().saturating_sub(FOLDER_SUFFIX.len() as u32);
    let usd_cents = fee_for_label_len(&storage::get_price_tiers(env), config.amount, label_len);

    let oracle_client = Sep40OracleClient::new(env, &oracle);
    let oracle_decimals = oracle_client.decimals();
    let asset = Symbol::new(env, "USD");
    let data = oracle_client
        .lastprice(&asset)
        .ok_or(ContractError::OraclePriceInvalid)?;

    if data.price <= 0 {
        return Err(ContractError::OraclePriceInvalid);
    }

    let now = env.ledger().timestamp();
    if now.saturating_sub(data.timestamp) > max_staleness_secs {
        return Err(ContractError::OraclePriceStale);
    }

    if let Some(reference) = storage::get_oracle_reference_price(env, &oracle) {
        if reference > 0 {
            let diff = (data.price - reference).abs();
            let deviation_bps = diff.saturating_mul(10_000) / reference;
            if deviation_bps > max_deviation_bps as i128 {
                return Err(ContractError::OraclePriceDeviation);
            }
        }
    }

    convert_usd_cents(usd_cents, data.price, oracle_decimals, token_decimals)
        .ok_or(ContractError::OraclePriceInvalid)
}

/// Enforces the `max_amount` slippage guard on a quoted amount.
///
/// Returns `SlippageExceeded` when `quoted` is greater than `max_amount`.
pub fn enforce_max_amount(quoted: i128, max_amount: i128) -> Result<i128, ContractError> {
    if quoted > max_amount {
        return Err(ContractError::SlippageExceeded);
    }
    Ok(quoted)
}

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

/// Numeric fee mode for a specific fee configuration, used by events.
pub fn fee_mode_for(env: &Env, fee: &crate::types::ClaimFee) -> u32 {
    if fee.amount <= 0 {
        FeeMode::Disabled.as_u32()
    } else if storage::get_price_tiers(env).by_len.is_empty() {
        FeeMode::Flat.as_u32()
    } else {
        FeeMode::Tiered.as_u32()
    }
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
    if quote.treasury == env.current_contract_address() {
        storage::increment_tracked_held(env, &quote.token, quote.amount);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ClaimFee, PriceTiers};
    use crate::FolderContract;
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::{vec, Env};

    fn token(env: &Env, admin: &Address) -> Address {
        env.register_stellar_asset_contract_v2(admin.clone()).address()
    }

    fn configure(env: &Env, contract: &Address, token: &Address, treasury: &Address, amount: i128) {
        env.as_contract(contract, || {
            storage::set_claim_fee(
                env,
                &ClaimFee {
                    token: token.clone(),
                    treasury: treasury.clone(),
                    amount,
                },
            );
            storage::set_price_tiers(
                env,
                &PriceTiers {
                    by_len: vec![env, (5, 300), (10, 500)],
                },
            );
        });
    }

    #[test]
    fn flat_fee_quotes_without_tiers() {
        let env = Env::default();
        env.mock_all_auths();
        let contract = env.register(FolderContract, ());
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token = token(&env, &admin);
        env.as_contract(&contract, || {
            storage::set_claim_fee(
                &env,
                &ClaimFee {
                    token: token.clone(),
                    treasury: treasury.clone(),
                    amount: 250,
                },
            );
            let quote = quote_claim(&env, &String::from_str(&env, "alice.folder")).unwrap();
            assert_eq!(quote.amount, 250);
            assert_eq!(quote.treasury, treasury);
        });
    }

    #[test]
    fn tier_fee_overrides_flat_fee() {
        let env = Env::default();
        env.mock_all_auths();
        let contract = env.register(FolderContract, ());
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token = token(&env, &admin);
        configure(&env, &contract, &token, &treasury, 100);
        env.as_contract(&contract, || {
            let short = quote_claim(&env, &String::from_str(&env, "alice.folder")).unwrap();
            assert_eq!(short.amount, 300);
            let long =
                quote_claim(&env, &String::from_str(&env, "alicebobcharlie.folder")).unwrap();
            assert_eq!(long.amount, 100);
        });
    }

    #[test]
    fn no_fee_quotes_zero() {
        let env = Env::default();
        env.mock_all_auths();
        let contract = env.register(FolderContract, ());
        env.as_contract(&contract, || {
            let quote = quote_claim(&env, &String::from_str(&env, "alice.folder")).unwrap();
            assert_eq!(quote.amount, 0);
            assert_eq!(collect_fee(&env, &Address::generate(&env), &quote), 0);
        });
    }

    // ---- SEP-40 oracle pricing ----

    #[contract]
    pub struct MockOracle;

    #[contractimpl]
    impl MockOracle {
        pub fn lastprice(env: Env, asset: Symbol) -> Option<PriceData> {
            let _ = asset;
            env.storage().instance().get(&Symbol::new(&env, "price"))
        }

        pub fn decimals(env: Env) -> u32 {
            env.storage()
                .instance()
                .get(&Symbol::new(&env, "decimals"))
                .unwrap_or(0)
        }
    }

    fn setup_oracle(env: &Env, price: i128, timestamp: u64, decimals: u32) -> Address {
        let oracle_id = env.register(MockOracle, ());
        let client = MockOracleClient::new(env, &oracle_id);
        let _ = client;
        env.as_contract(&oracle_id, || {
            env.storage().instance().set(
                &Symbol::new(env, "price"),
                &PriceData { price, timestamp },
            );
            env.storage()
                .instance()
                .set(&Symbol::new(env, "decimals"), &decimals);
        });
        oracle_id
    }

    fn configure_usd_pricing(
        env: &Env,
        admin: &Address,
        oracle: &Address,
        max_staleness_secs: u64,
        max_deviation_bps: u32,
    ) {
        set_pricing_unit(
            env,
            admin,
            &PricingUnit::Usd {
                oracle: oracle.clone(),
                max_staleness_secs,
                max_deviation_bps,
            },
        )
        .unwrap();
    }

    #[test]
    fn oracle_fresh_price_converts_to_token_decimals() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        // 1 USD = 2.0000000 (7 decimals) units of the payment token.
        let oracle = setup_oracle(&env, 20_000_000, env.ledger().timestamp(), 7);
        configure_fee(&env, &token_id, &treasury, 500); // 5.00 USD
        set_payment_token(&env, &admin, &token_id, 6).unwrap();
        configure_usd_pricing(&env, &admin, &oracle, 3_600, 500);

        let name = folder_name(&env, "alice");
        let amount = quote_claim_in(&env, &name, &token_id).unwrap();
        // 500 cents * 10^(6+7) / (100 * 20_000_000) = 2_500_000
        assert_eq!(amount, 2_500_000);
        assert_eq!(enforce_max_amount(amount, 2_500_000).unwrap(), 2_500_000);
        assert_eq!(
            enforce_max_amount(amount, 2_499_999),
            Err(ContractError::SlippageExceeded)
        );
    }

    #[test]
    fn oracle_stale_price_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        let now = env.ledger().timestamp();
        let oracle = setup_oracle(&env, 10_000_000, now.saturating_sub(7_200), 7);
        configure_fee(&env, &token_id, &treasury, 500);
        set_payment_token(&env, &admin, &token_id, 6).unwrap();
        configure_usd_pricing(&env, &admin, &oracle, 3_600, 500);

        let name = folder_name(&env, "alice");
        assert_eq!(
            quote_claim_in(&env, &name, &token_id),
            Err(ContractError::OraclePriceStale)
        );
    }

    #[test]
    fn oracle_zero_price_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        let oracle = setup_oracle(&env, 0, env.ledger().timestamp(), 7);
        configure_fee(&env, &token_id, &treasury, 500);
        set_payment_token(&env, &admin, &token_id, 6).unwrap();
        configure_usd_pricing(&env, &admin, &oracle, 3_600, 500);

        let name = folder_name(&env, "alice");
        assert_eq!(
            quote_claim_in(&env, &name, &token_id),
            Err(ContractError::OraclePriceInvalid)
        );
    }

    #[test]
    fn oracle_decimal_mismatch_is_handled() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        // Oracle reports 2 decimals, token has 7 decimals.
        let oracle = setup_oracle(&env, 100, env.ledger().timestamp(), 2);
        configure_fee(&env, &token_id, &treasury, 100); // 1.00 USD
        set_payment_token(&env, &admin, &token_id, 7).unwrap();
        configure_usd_pricing(&env, &admin, &oracle, 3_600, 500);

        let name = folder_name(&env, "alice");
        let amount = quote_claim_in(&env, &name, &token_id).unwrap();
        // 100 cents * 10^(7+2) / (100 * 100) = 1_000_000
        assert_eq!(amount, 1_000_000);
    }

    #[test]
    fn oracle_deviating_price_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        let oracle = setup_oracle(&env, 10_000_000, env.ledger().timestamp(), 7);
        configure_fee(&env, &token_id, &treasury, 500);
        set_payment_token(&env, &admin, &token_id, 6).unwrap();
        configure_usd_pricing(&env, &admin, &oracle, 3_600, 500);
        storage::set_oracle_reference_price(&env, &oracle, 10_000_000);

        let name = folder_name(&env, "alice");
        assert!(quote_claim_in(&env, &name, &token_id).is_ok());

        // Price jumps 10%, beyond the 5% deviation cap.
        env.as_contract(&oracle, || {
            env.storage().instance().set(
                &Symbol::new(&env, "price"),
                &PriceData {
                    price: 11_000_000,
                    timestamp: env.ledger().timestamp(),
                },
            );
        });
        assert_eq!(
            quote_claim_in(&env, &name, &token_id),
            Err(ContractError::OraclePriceDeviation)
        );
    }

    #[test]
    fn oracle_pricing_rejects_unlisted_token() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        let other = setup_token(&env, &admin);
        let oracle = setup_oracle(&env, 10_000_000, env.ledger().timestamp(), 7);
        configure_fee(&env, &token_id, &treasury, 500);
        set_payment_token(&env, &admin, &token_id, 6).unwrap();
        configure_usd_pricing(&env, &admin, &oracle, 3_600, 500);

        let name = folder_name(&env, "alice");
        assert_eq!(
            quote_claim_in(&env, &name, &other),
            Err(ContractError::TokenNotAllowed)
        );
    }

    #[test]
    fn quote_claim_in_falls_back_to_fixed_mode() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let treasury = Address::generate(&env);
        let token_id = setup_token(&env, &admin);
        configure_fee(&env, &token_id, &treasury, 250);

        let name = folder_name(&env, "alice");
        assert_eq!(quote_claim_in(&env, &name, &token_id).unwrap(), 250);
    }
}
