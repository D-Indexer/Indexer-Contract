//! Test-only adversarial token used by the economics security tests.
//!
//! `EvilToken` implements the Soroban token interface (`balance`, `transfer`)
//! and can be switched at runtime to misbehave in all the ways a non-SAC token
//! configured through `set_claim_fee` might: fail every transfer, fail only for
//! one address, report a false balance, or burn the payer's budget while
//! reporting success.

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, panic_with_error, Address, Env,
};

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvilKey {
    Balance(Address),
    FailTransfer,
    FakeBalance,
    BurnBudget,
    FailFor(Address),
}

#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EvilTokenError {
    TransferFailed = 1,
    TransferForbidden = 2,
    InsufficientBalance = 3,
    InvalidAmount = 4,
}

#[contract]
pub struct EvilToken;

#[contractimpl]
impl EvilToken {
    pub fn mint(env: Env, to: Address, amount: i128) {
        let key = EvilKey::Balance(to.clone());
        let current: i128 = env.storage().persistent().get(&key).unwrap_or(0);
        env.storage()
            .persistent()
            .set(&key, &current.saturating_add(amount));
    }

    pub fn set_fail_transfer(env: Env, enabled: bool) {
        env.storage()
            .instance()
            .set(&EvilKey::FailTransfer, &enabled);
    }

    pub fn set_fake_balance(env: Env, fake: Option<i128>) {
        let key = EvilKey::FakeBalance;
        match fake {
            Some(value) => env.storage().instance().set(&key, &value),
            None => env.storage().instance().remove(&key),
        }
    }

    pub fn set_burn_budget(env: Env, enabled: bool) {
        env.storage().instance().set(&EvilKey::BurnBudget, &enabled);
    }

    pub fn fail_for(env: Env, addr: Address) {
        env.storage().instance().set(&EvilKey::FailFor(addr), &true);
    }

    pub fn clear_fail_for(env: Env, addr: Address) {
        env.storage().instance().remove(&EvilKey::FailFor(addr));
    }

    pub fn balance(env: Env, id: Address) -> i128 {
        if let Some(fake) = env
            .storage()
            .instance()
            .get::<EvilKey, i128>(&EvilKey::FakeBalance)
        {
            return fake;
        }
        env.storage()
            .persistent()
            .get(&EvilKey::Balance(id))
            .unwrap_or(0)
    }

    pub fn transfer(env: Env, from: Address, to: Address, amount: i128) {
        from.require_auth();
        if amount <= 0 {
            panic_with_error!(&env, EvilTokenError::InvalidAmount);
        }
        let fail_all: bool = env
            .storage()
            .instance()
            .get(&EvilKey::FailTransfer)
            .unwrap_or(false);
        let fail_from: bool = env
            .storage()
            .instance()
            .get(&EvilKey::FailFor(from.clone()))
            .unwrap_or(false);
        let fail_to: bool = env
            .storage()
            .instance()
            .get(&EvilKey::FailFor(to.clone()))
            .unwrap_or(false);
        if fail_all {
            panic_with_error!(&env, EvilTokenError::TransferFailed);
        }
        if fail_from || fail_to {
            panic_with_error!(&env, EvilTokenError::TransferForbidden);
        }

        let from_key = EvilKey::Balance(from.clone());
        let from_balance: i128 = env.storage().persistent().get(&from_key).unwrap_or(0);
        if from_balance < amount {
            panic_with_error!(&env, EvilTokenError::InsufficientBalance);
        }
        let burn: bool = env
            .storage()
            .instance()
            .get(&EvilKey::BurnBudget)
            .unwrap_or(false);
        if burn {
            // Simulates a token that burns the payer's budget on transfer:
            // the call succeeds but the recipient receives nothing.
            env.storage().persistent().set(&from_key, &0i128);
            return;
        }
        env.storage()
            .persistent()
            .set(&from_key, &from_balance.saturating_sub(amount));
        let to_key = EvilKey::Balance(to);
        let to_balance: i128 = env.storage().persistent().get(&to_key).unwrap_or(0);
        env.storage()
            .persistent()
            .set(&to_key, &to_balance.saturating_add(amount));
    }
}
