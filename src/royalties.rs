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
    // Transfer first: a failing token cannot leave the balance zeroed or the
    // liability decremented, even if the caller inspects state directly.
    let client = token::TokenClient::new(env, token);
    client.transfer(&env.current_contract_address(), designer, &amount);
    storage::decrement_liabilities(env, token, amount)?;
    storage::set_royalty_balance(env, designer, token, 0);
    storage::decrement_tracked_held(env, token, amount);
    events::roy_claim(env, designer, token, amount);
    Ok(amount)
}

/// Splits `amount` into `(designer_share, treasury_share)`. The designer gets
/// `amount * bps / 10_000` rounded down; the rounding remainder goes to the
/// treasury, so the two shares always sum to `amount`.
pub fn split(amount: i128, designer_bps: u32) -> Option<(i128, i128)> {
    crate::money_core::split(amount, designer_bps)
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

/// Validated royalty charge produced during the planning phase. `zero()`
/// represents a no-op switch (free template, same template, or no price).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoyaltyQuote {
    pub token: Option<Address>,
    pub designer: Option<Address>,
    pub treasury: Option<Address>,
    pub amount: i128,
    pub designer_share: i128,
    pub treasury_share: i128,
}

impl RoyaltyQuote {
    pub fn zero() -> Self {
        Self {
            token: None,
            designer: None,
            treasury: None,
            amount: 0,
            designer_share: 0,
            treasury_share: 0,
        }
    }
}

/// Computes the royalty owed when `owner` switches to `template_id`, without
/// performing any transfer or write.
pub fn quote_on_switch(
    env: &Env,
    owner: &Address,
    template_id: u32,
) -> Result<RoyaltyQuote, ContractError> {
    if storage::get_user_template(env, owner) == Some(template_id) {
        return Ok(RoyaltyQuote::zero());
    }
    let price = match storage::get_template_price(env, template_id) {
        Some(price) => price,
        None => return Ok(RoyaltyQuote::zero()),
    };
    if price.amount <= 0 {
        return Ok(RoyaltyQuote::zero());
    }
    let treasury = storage::get_treasury(env).ok_or(ContractError::TreasuryNotSet)?;
    let (designer_share, treasury_share) =
        split(price.amount, price.designer_bps).ok_or(ContractError::InvalidRoyaltyShare)?;
    Ok(RoyaltyQuote {
        token: Some(price.token.clone()),
        designer: Some(price.designer.clone()),
        treasury: Some(treasury),
        amount: price.amount,
        designer_share,
        treasury_share,
    })
}

/// Applies a validated royalty quote: collects the full amount from `owner`,
/// accrues the designer share as a liability and forwards the treasury share.
pub fn charge_quote(env: &Env, owner: &Address, quote: &RoyaltyQuote) {
    let (Some(token), Some(designer), Some(treasury)) =
        (&quote.token, &quote.designer, &quote.treasury)
    else {
        return;
    };
    if quote.amount <= 0 {
        return;
    }
    let client = token::TokenClient::new(env, token);
    client.transfer(owner, &env.current_contract_address(), &quote.amount);
    if quote.designer_share > 0 && require_not_blocked(env, &[designer]).is_ok() {
        let accrued = storage::get_royalty_balance(env, designer, token);
        if let Some(new_balance) = crate::money_core::accrue(accrued, quote.designer_share) {
            storage::set_royalty_balance(env, designer, token, new_balance);
            let _ = storage::increment_liabilities(env, token, quote.designer_share);
        }
    }
    if quote.treasury_share > 0 {
        client.transfer(
            &env.current_contract_address(),
            treasury,
            &quote.treasury_share,
        );
    }
}

pub fn charge_on_switch(env: &Env, owner: &Address, template_id: u32) -> Result<(), ContractError> {
    let quote = quote_on_switch(env, owner, template_id)?;
    charge_quote(env, owner, &quote);
    Ok(())
}

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use crate::constants::MAX_BPS;
    use crate::types::{Template, TemplatePrice};
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::token::{StellarAssetClient, TokenClient};
    use soroban_sdk::{vec, String, Vec};

    struct Harness<'a> {
        env: &'a Env,
        contract: Address,
        admin: Address,
        designer: Address,
        treasury: Address,
        token: Address,
    }

    fn setup(env: &Env) -> Harness<'_> {
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let admin = Address::generate(env);
        let designer = Address::generate(env);
        let treasury = Address::generate(env);
        let token = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        env.as_contract(&contract, || {
            storage::save_admins(env, &vec![env, admin.clone()]);
            storage::save_template_with_list(
                env,
                &Template {
                    template_id: 1,
                    metadata_uri: String::from_str(env, "ipfs://template"),
                    creator: designer.clone(),
                },
                Vec::new(env),
            );
        });
        Harness {
            env,
            contract,
            admin,
            designer,
            treasury,
            token,
        }
    }

    impl Harness<'_> {
        fn mint(&self, to: &Address, amount: i128) {
            StellarAssetClient::new(self.env, &self.token).mint(to, &amount);
        }

        fn balance(&self, who: &Address) -> i128 {
            TokenClient::new(self.env, &self.token).balance(who)
        }

        fn set_treasury(&self, caller: &Address, treasury: &Address) -> Result<(), ContractError> {
            self.env
                .as_contract(&self.contract, || set_treasury(self.env, caller, treasury))
        }

        fn set_price(
            &self,
            caller: &Address,
            template_id: u32,
            price: &TemplatePrice,
        ) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                set_template_price(self.env, caller, template_id, price)
            })
        }

        fn remove_price(&self, caller: &Address, template_id: u32) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                remove_template_price(self.env, caller, template_id)
            })
        }

        fn price(&self, template_id: u32) -> Option<TemplatePrice> {
            self.env
                .as_contract(&self.contract, || get_template_price(self.env, template_id))
        }

        fn price_for(&self, amount: i128, bps: u32) -> TemplatePrice {
            TemplatePrice {
                designer: self.designer.clone(),
                token: self.token.clone(),
                amount,
                designer_bps: bps,
            }
        }

        fn charge(&self, owner: &Address, template_id: u32) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                charge_on_switch(self.env, owner, template_id)
            })
        }

        fn royalty(&self) -> i128 {
            self.env.as_contract(&self.contract, || {
                get_royalty_balance(self.env, &self.designer, &self.token)
            })
        }

        fn liabilities(&self) -> i128 {
            self.env.as_contract(&self.contract, || {
                storage::get_liabilities(self.env, &self.token)
            })
        }

        fn add_liability(&self, amount: i128) {
            self.env.as_contract(&self.contract, || {
                storage::increment_liabilities(self.env, &self.token, amount).unwrap();
            });
        }

        fn set_royalty(&self, amount: i128) {
            self.env.as_contract(&self.contract, || {
                storage::set_royalty_balance(self.env, &self.designer, &self.token, amount);
            });
        }

        fn claim(&self) -> Result<i128, ContractError> {
            self.env.as_contract(&self.contract, || {
                claim_royalties(self.env, &self.designer, &self.token)
            })
        }
    }

    #[test]
    fn test_mutants_royalties_split_boundaries_and_rounding() {
        assert_eq!(split(0, 0), Some((0, 0)));
        assert_eq!(split(0, MAX_BPS), Some((0, 0)));
        assert_eq!(split(1_000, 0), Some((0, 1_000)));
        assert_eq!(split(1_000, MAX_BPS), Some((1_000, 0)));
        assert_eq!(split(1_000, MAX_BPS + 1), None);
        assert_eq!(split(-1, 0), None);
        assert_eq!(split(10_001, 2_500), Some((2_500, 7_501)));
        assert_eq!(split(1, 3_333), Some((0, 1)));
        // checked_mul must reject a product that overflows i128.
        assert_eq!(split(i128::MAX, MAX_BPS), None);
    }

    #[test]
    fn test_mutants_royalties_set_treasury_requires_admin() {
        let env = Env::default();
        let h = setup(&env);
        let stranger = Address::generate(&env);
        assert_eq!(
            h.set_treasury(&stranger, &h.treasury),
            Err(ContractError::Unauthorized)
        );
        assert_eq!(h.set_treasury(&h.admin, &h.treasury), Ok(()));
    }

    #[test]
    fn test_mutants_royalties_set_template_price_validation_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let stranger = Address::generate(&env);

        let invalid_bps = h.price_for(1_000, MAX_BPS + 1);
        let invalid_amount = h.price_for(0, 2_500);
        let negative_amount = h.price_for(-1, 2_500);
        let valid = h.price_for(1_000, 2_500);

        assert_eq!(
            h.set_price(&stranger, 1, &valid),
            Err(ContractError::Unauthorized)
        );
        assert_eq!(
            h.set_price(&h.admin, 0, &valid),
            Err(ContractError::InvalidTemplateID)
        );
        assert_eq!(
            h.set_price(&h.admin, 99, &valid),
            Err(ContractError::TemplateNotFound)
        );
        assert_eq!(
            h.set_price(&h.admin, 1, &invalid_bps),
            Err(ContractError::InvalidRoyaltyShare)
        );
        // Share validation runs before amount validation.
        let both_invalid = h.price_for(0, MAX_BPS + 1);
        assert_eq!(
            h.set_price(&h.admin, 1, &both_invalid),
            Err(ContractError::InvalidRoyaltyShare)
        );
        assert_eq!(
            h.set_price(&h.admin, 1, &invalid_amount),
            Err(ContractError::InvalidPrice)
        );
        assert_eq!(
            h.set_price(&h.admin, 1, &negative_amount),
            Err(ContractError::InvalidPrice)
        );

        // Both ends of the valid share range are accepted.
        assert_eq!(h.set_price(&h.admin, 1, &valid), Ok(()));
        assert_eq!(h.price(1), Some(valid));
        let full = h.price_for(1, MAX_BPS);
        assert_eq!(h.set_price(&h.admin, 1, &full), Ok(()));
        assert_eq!(h.price(1), Some(full));
    }

    #[test]
    fn test_mutants_royalties_remove_template_price_requires_admin_and_clears() {
        let env = Env::default();
        let h = setup(&env);
        let stranger = Address::generate(&env);
        let valid = h.price_for(1_000, 2_500);
        h.set_price(&h.admin, 1, &valid).unwrap();

        assert_eq!(
            h.remove_price(&stranger, 1),
            Err(ContractError::Unauthorized)
        );
        assert_eq!(
            h.remove_price(&h.admin, 0),
            Err(ContractError::InvalidTemplateID)
        );
        assert_eq!(h.remove_price(&h.admin, 1), Ok(()));
        assert_eq!(h.price(1), None);
    }

    #[test]
    fn test_mutants_royalties_claim_zero_balance_returns_zero() {
        let env = Env::default();
        let h = setup(&env);
        h.mint(&h.contract, 1_000);
        assert_eq!(h.claim(), Ok(0));
        assert_eq!(h.balance(&h.designer), 0);
        assert_eq!(h.balance(&h.contract), 1_000);
        assert_eq!(h.liabilities(), 0);
    }

    #[test]
    fn test_mutants_royalties_claim_pays_once_and_updates_liabilities() {
        let env = Env::default();
        let h = setup(&env);
        h.mint(&h.contract, 1_000);
        h.set_royalty(400);
        h.add_liability(400);

        assert_eq!(h.claim(), Ok(400));
        assert_eq!(h.balance(&h.designer), 400);
        assert_eq!(h.balance(&h.contract), 600);
        assert_eq!(h.royalty(), 0);
        assert_eq!(h.liabilities(), 0);

        // A second claim pays nothing and moves no tokens.
        assert_eq!(h.claim(), Ok(0));
        assert_eq!(h.balance(&h.designer), 400);
        assert_eq!(h.balance(&h.contract), 600);
    }

    #[test]
    fn test_mutants_royalties_claim_propagates_liability_underflow() {
        let env = Env::default();
        let h = setup(&env);
        h.mint(&h.contract, 1_000);
        // Royalty recorded without matching liabilities makes the payable
        // inconsistent; the claim must fail instead of silently overpaying.
        h.set_royalty(100);
        assert!(h.claim().is_err());
        assert_eq!(h.balance(&h.designer), 0);
        assert_eq!(h.balance(&h.contract), 1_000);
    }

    #[test]
    fn test_mutants_royalties_charge_same_template_and_missing_price_are_noops() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 10_000);
        env.as_contract(&h.contract, || {
            storage::set_user_template(&env, &buyer, 1);
        });

        // Missing price: no-op even though the treasury is also unset.
        assert_eq!(h.charge(&buyer, 1), Ok(()));
        assert_eq!(h.balance(&buyer), 10_000);

        // Configured price but owner already selected this template: no-op.
        h.set_price(&h.admin, 1, &h.price_for(1_000, 2_500))
            .unwrap();
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        assert_eq!(h.charge(&buyer, 1), Ok(()));
        assert_eq!(h.balance(&buyer), 10_000);
        assert_eq!(h.balance(&h.treasury), 0);
        assert_eq!(h.royalty(), 0);
        assert_eq!(h.liabilities(), 0);
    }

    #[test]
    fn test_mutants_royalties_charge_requires_treasury_when_price_exists() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 1_000);
        h.set_price(&h.admin, 1, &h.price_for(1_000, 2_500))
            .unwrap();
        assert_eq!(h.charge(&buyer, 1), Err(ContractError::TreasuryNotSet));
        assert_eq!(h.balance(&buyer), 1_000);
    }

    #[test]
    fn test_mutants_royalties_charge_splits_and_transfers_exact_shares() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 10_000);
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        h.set_price(&h.admin, 1, &h.price_for(10_000, 2_500))
            .unwrap();

        assert_eq!(h.charge(&buyer, 1), Ok(()));
        assert_eq!(h.balance(&buyer), 0);
        assert_eq!(h.balance(&h.contract), 2_500);
        assert_eq!(h.balance(&h.treasury), 7_500);
        assert_eq!(h.royalty(), 2_500);
        assert_eq!(h.liabilities(), 2_500);
    }

    #[test]
    fn test_mutants_royalties_charge_rounding_remainder_goes_to_treasury() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 10_001);
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        h.set_price(&h.admin, 1, &h.price_for(10_001, 2_500))
            .unwrap();

        assert_eq!(h.charge(&buyer, 1), Ok(()));
        assert_eq!(h.balance(&buyer), 0);
        assert_eq!(h.balance(&h.contract), 2_500);
        assert_eq!(h.balance(&h.treasury), 7_501);
        assert_eq!(h.royalty(), 2_500);
        assert_eq!(h.liabilities(), 2_500);
    }

    #[test]
    fn test_mutants_royalties_charge_zero_and_full_designer_share() {
        let env = Env::default();
        let h = setup(&env);
        h.set_treasury(&h.admin, &h.treasury).unwrap();

        // 0 bps: the treasury receives the entire price, no royalty accrues.
        let zero_buyer = Address::generate(&env);
        h.mint(&zero_buyer, 1_000);
        h.set_price(&h.admin, 1, &h.price_for(1_000, 0)).unwrap();
        assert_eq!(h.charge(&zero_buyer, 1), Ok(()));
        assert_eq!(h.balance(&h.treasury), 1_000);
        assert_eq!(h.balance(&h.contract), 0);
        assert_eq!(h.royalty(), 0);
        assert_eq!(h.liabilities(), 0);

        // 10_000 bps: the designer accrues everything; the treasury gets 0.
        let full_buyer = Address::generate(&env);
        h.mint(&full_buyer, 1_000);
        h.set_price(&h.admin, 1, &h.price_for(1_000, MAX_BPS))
            .unwrap();
        assert_eq!(h.charge(&full_buyer, 1), Ok(()));
        assert_eq!(h.balance(&h.treasury), 1_000);
        assert_eq!(h.balance(&h.contract), 1_000);
        assert_eq!(h.royalty(), 1_000);
        assert_eq!(h.liabilities(), 1_000);
    }

    #[test]
    fn test_mutants_royalties_charge_skips_blocked_designer_accrual() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 10_000);
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        h.set_price(&h.admin, 1, &h.price_for(10_000, 2_500))
            .unwrap();
        env.as_contract(&h.contract, || {
            storage::block_address(&env, &h.designer);
        });

        assert_eq!(h.charge(&buyer, 1), Ok(()));
        assert_eq!(h.balance(&buyer), 0);
        assert_eq!(h.balance(&h.treasury), 7_500);
        // The skipped designer share is not accrued and not a liability.
        assert_eq!(h.royalty(), 0);
        assert_eq!(h.liabilities(), 0);
        assert_eq!(h.balance(&h.contract), 2_500);
    }

    #[test]
    fn test_mutants_royalties_charge_accumulates_across_buyers() {
        let env = Env::default();
        let h = setup(&env);
        let first = Address::generate(&env);
        let second = Address::generate(&env);
        h.mint(&first, 10_000);
        h.mint(&second, 10_000);
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        h.set_price(&h.admin, 1, &h.price_for(10_000, 2_500))
            .unwrap();

        assert_eq!(h.charge(&first, 1), Ok(()));
        assert_eq!(h.charge(&second, 1), Ok(()));
        assert_eq!(h.royalty(), 5_000);
        assert_eq!(h.liabilities(), 5_000);
        assert_eq!(h.balance(&h.contract), 5_000);
        assert_eq!(h.balance(&h.treasury), 15_000);
    }

    #[test]
    fn test_mutants_royalties_charge_rejects_invalid_stored_price() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 1_000);
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        let invalid = h.price_for(1_000, MAX_BPS + 1);
        env.as_contract(&h.contract, || {
            storage::set_template_price(&env, 1, &invalid);
        });
        assert_eq!(h.charge(&buyer, 1), Err(ContractError::InvalidRoyaltyShare));
        assert_eq!(h.balance(&buyer), 1_000);
    }

    #[test]
    fn test_mutants_royalties_charge_rejects_accrual_overflow() {
        let env = Env::default();
        let h = setup(&env);
        let buyer = Address::generate(&env);
        h.mint(&buyer, 1_000);
        h.set_treasury(&h.admin, &h.treasury).unwrap();
        h.set_price(&h.admin, 1, &h.price_for(1_000, MAX_BPS))
            .unwrap();
        h.set_royalty(i128::MAX);
        assert_eq!(h.charge(&buyer, 1), Err(ContractError::InvalidRoyaltyShare));
    }
}
