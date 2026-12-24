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
    let new_total = used
        .checked_add(amount)
        .ok_or(ContractError::InvalidAmount)?;
    if new_total > crate::constants::MAX_WITHDRAW_PER_DAY {
        return Err(ContractError::DailyLimitExceeded);
    }
    storage::set_daily_withdrawn(env, token, day, new_total);

    token::Client::new(env, token).transfer(&env.current_contract_address(), to, &amount);
    events::withdrawn(env, admin, token, to, amount);
    Ok(())
}
#[cfg(test)]
mod mutation_tests {
    use super::*;
    use crate::constants::{
        LEDGER_DAY_SEQUENCE, MAX_CLAIM_FEE, MAX_WITHDRAW_PER_DAY, WITHDRAW_TIMELOCK_THRESHOLD,
    };
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::token::{StellarAssetClient, TokenClient};
    use soroban_sdk::vec;

    struct Harness<'a> {
        env: &'a Env,
        contract: Address,
        admin: Address,
        token: Address,
        treasury: Address,
    }

    fn setup(env: &Env) -> Harness<'_> {
        env.mock_all_auths();
        let contract = env.register(crate::FolderContract, ());
        let admin = Address::generate(env);
        let treasury = Address::generate(env);
        let token = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        env.as_contract(&contract, || {
            storage::save_admins(env, &vec![env, admin.clone()]);
        });
        Harness {
            env,
            contract,
            admin,
            token,
            treasury,
        }
    }

    impl Harness<'_> {
        fn mint_to_contract(&self, amount: i128) {
            StellarAssetClient::new(self.env, &self.token).mint(&self.contract, &amount);
        }

        fn balance(&self, who: &Address) -> i128 {
            TokenClient::new(self.env, &self.token).balance(who)
        }

        fn add_liability(&self, amount: i128) {
            self.env.as_contract(&self.contract, || {
                storage::increment_liabilities(self.env, &self.token, amount).unwrap();
            });
        }

        fn liability(&self) -> i128 {
            self.env
                .as_contract(&self.contract, || liabilities(self.env, &self.token))
        }

        fn allow(&self, destination: &Address) {
            self.env.as_contract(&self.contract, || {
                storage::allow_withdraw_destination(self.env, destination);
            });
        }

        fn set_fee(&self, amount: i128) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                set_claim_fee(self.env, &self.admin, &self.token, amount, &self.treasury)
            })
        }

        fn withdraw(
            &self,
            caller: &Address,
            to: &Address,
            amount: i128,
        ) -> Result<(), ContractError> {
            self.env.as_contract(&self.contract, || {
                withdraw(self.env, caller, &self.token, to, amount)
            })
        }

        fn withdrawable(&self) -> i128 {
            self.env.as_contract(&self.contract, || {
                withdrawable_balance(self.env, &self.token)
            })
        }
    }

    #[test]
    fn test_mutants_economics_set_claim_fee_range_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let stranger = Address::generate(&env);
        let result = env.as_contract(&h.contract, || {
            set_claim_fee(&env, &stranger, &h.token, 1, &h.treasury)
        });
        assert_eq!(result, Err(ContractError::Unauthorized));

        assert_eq!(h.set_fee(-1), Err(ContractError::InvalidAmount));
        assert_eq!(
            h.set_fee(MAX_CLAIM_FEE + 1),
            Err(ContractError::InvalidAmount)
        );

        assert_eq!(h.set_fee(0), Ok(()));
        let fee = env
            .as_contract(&h.contract, || storage::get_claim_fee(&env))
            .unwrap();
        assert_eq!(fee.amount, 0);

        assert_eq!(h.set_fee(MAX_CLAIM_FEE), Ok(()));
        let fee = env
            .as_contract(&h.contract, || storage::get_claim_fee(&env))
            .unwrap();
        assert_eq!(
            fee,
            ClaimFee {
                token: h.token.clone(),
                amount: MAX_CLAIM_FEE,
                treasury: h.treasury.clone(),
            }
        );
    }

    #[test]
    fn test_mutants_economics_withdrawable_balance_and_reconciliation() {
        let env = Env::default();
        let h = setup(&env);

        // No balance and no liabilities.
        assert_eq!(h.withdrawable(), 0);

        // Positive balance with no liabilities.
        h.mint_to_contract(1_000);
        assert_eq!(h.withdrawable(), 1_000);

        // Liabilities smaller than the balance.
        h.add_liability(400);
        assert_eq!(h.withdrawable(), 600);

        // Liabilities equal to the balance: nothing is free to withdraw.
        h.add_liability(600);
        assert_eq!(h.withdrawable(), 0);

        // Liabilities larger than the balance: never negative.
        h.add_liability(500);
        assert_eq!(h.withdrawable(), 0);

        // Reconciliation keeps the protocol revenue + liabilities invariant.
        assert_eq!(h.liability(), 1_500);
        h.mint_to_contract(2_000);
        let (withdrawable, owed) =
            env.as_contract(&h.contract, || treasury_reconciliation(&env, &h.token));
        assert_eq!(withdrawable, 1_500);
        assert_eq!(owed, 1_500);
        assert_eq!(withdrawable + owed, h.balance(&h.contract));
    }

    #[test]
    fn test_mutants_economics_withdraw_amount_validation_boundaries() {
        let env = Env::default();
        let h = setup(&env);
        let to = Address::generate(&env);
        let stranger = Address::generate(&env);
        h.mint_to_contract(MAX_WITHDRAW_PER_CALL + 1);

        assert_eq!(
            h.withdraw(&stranger, &to, 1),
            Err(ContractError::Unauthorized)
        );
        assert_eq!(
            h.withdraw(&h.admin, &to, 0),
            Err(ContractError::InvalidAmount)
        );
        assert_eq!(
            h.withdraw(&h.admin, &to, -1),
            Err(ContractError::InvalidAmount)
        );
        assert_eq!(
            h.withdraw(&h.admin, &to, MAX_WITHDRAW_PER_CALL + 1),
            Err(ContractError::InvalidAmount)
        );

        // Exactly MAX_WITHDRAW_PER_CALL passes the per-call cap and reaches
        // the timelock gate (which rejects it before any transfer).
        h.allow(&to);
        assert_eq!(
            h.withdraw(&h.admin, &to, MAX_WITHDRAW_PER_CALL),
            Err(ContractError::TimelockNotElapsed)
        );
    }

    #[test]
    fn test_mutants_economics_withdraw_never_crosses_liabilities() {
        let env = Env::default();
        let h = setup(&env);
        let to = Address::generate(&env);
        h.mint_to_contract(1_000);
        h.add_liability(600);
        h.allow(&to);

        assert_eq!(h.withdrawable(), 400);
        assert_eq!(
            h.withdraw(&h.admin, &to, 401),
            Err(ContractError::InsufficientBalance)
        );
        assert_eq!(h.withdraw(&h.admin, &to, 400), Ok(()));
        assert_eq!(h.balance(&h.contract), 600);
        assert_eq!(h.liability(), 600);
        assert_eq!(h.balance(&to), 400);
        assert_eq!(h.withdrawable(), 0);

        // Zero is no longer withdrawable.
        assert_eq!(
            h.withdraw(&h.admin, &to, 1),
            Err(ContractError::InsufficientBalance)
        );
    }

    #[test]
    fn test_mutants_economics_withdraw_allowlist_and_timelock_branches() {
        let env = Env::default();
        let h = setup(&env);
        let allowed = Address::generate(&env);
        let other = Address::generate(&env);
        h.mint_to_contract(WITHDRAW_TIMELOCK_THRESHOLD * 4);
        h.allow(&allowed);

        // Small withdrawal to a non-allowlisted destination needs the timelock.
        assert_eq!(
            h.withdraw(&h.admin, &other, 1),
            Err(ContractError::TimelockNotElapsed)
        );

        // Large withdrawal to an allowlisted destination still needs the timelock.
        assert_eq!(
            h.withdraw(&h.admin, &allowed, WITHDRAW_TIMELOCK_THRESHOLD + 1),
            Err(ContractError::TimelockNotElapsed)
        );

        // Exactly at the threshold is not "large": allowlisted succeeds.
        assert_eq!(
            h.withdraw(&h.admin, &allowed, WITHDRAW_TIMELOCK_THRESHOLD),
            Ok(())
        );
        assert_eq!(h.balance(&allowed), WITHDRAW_TIMELOCK_THRESHOLD);

        // Small allowlisted withdrawal succeeds.
        assert_eq!(h.withdraw(&h.admin, &allowed, 250), Ok(()));
        assert_eq!(h.balance(&allowed), WITHDRAW_TIMELOCK_THRESHOLD + 250);
    }

    #[test]
    fn test_mutants_economics_withdraw_daily_limit_exact_boundary() {
        let env = Env::default();
        let h = setup(&env);
        let to = Address::generate(&env);
        h.allow(&to);
        let calls = (MAX_WITHDRAW_PER_DAY / WITHDRAW_TIMELOCK_THRESHOLD) as u32;
        assert_eq!(
            calls as i128 * WITHDRAW_TIMELOCK_THRESHOLD,
            MAX_WITHDRAW_PER_DAY
        );
        h.mint_to_contract(MAX_WITHDRAW_PER_DAY + WITHDRAW_TIMELOCK_THRESHOLD);

        env.ledger().set_sequence_number(1);
        for i in 0..calls {
            assert_eq!(
                h.withdraw(&h.admin, &to, WITHDRAW_TIMELOCK_THRESHOLD),
                Ok(()),
                "call {i} within the daily limit must succeed"
            );
        }
        // The exact daily total is allowed; one more call exceeds the limit.
        assert_eq!(
            h.withdraw(&h.admin, &to, WITHDRAW_TIMELOCK_THRESHOLD),
            Err(ContractError::DailyLimitExceeded)
        );
    }

    #[test]
    fn test_mutants_economics_withdraw_daily_limit_resets_on_day_rollover() {
        let env = Env::default();
        let h = setup(&env);
        let to = Address::generate(&env);
        h.allow(&to);
        let calls = (MAX_WITHDRAW_PER_DAY / WITHDRAW_TIMELOCK_THRESHOLD) as u32;
        h.mint_to_contract(MAX_WITHDRAW_PER_DAY + WITHDRAW_TIMELOCK_THRESHOLD);

        // Use the last ledger of day 0, then the first ledger of day 1.
        env.ledger().set_sequence_number(LEDGER_DAY_SEQUENCE - 1);
        for _ in 0..calls {
            h.withdraw(&h.admin, &to, WITHDRAW_TIMELOCK_THRESHOLD)
                .unwrap();
        }
        assert_eq!(
            h.withdraw(&h.admin, &to, WITHDRAW_TIMELOCK_THRESHOLD),
            Err(ContractError::DailyLimitExceeded)
        );

        env.ledger().set_sequence_number(LEDGER_DAY_SEQUENCE);
        assert_eq!(
            h.withdraw(&h.admin, &to, WITHDRAW_TIMELOCK_THRESHOLD),
            Ok(())
        );
    }
}
