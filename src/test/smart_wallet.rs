//! Minimal test-only smart-wallet contract used to exercise contract-account
//! (passkey) guardians, sponsors, recovery targets and cancelling owners.
//!
//! The contract implements `__check_auth` with a configurable policy:
//!
//! * `AlwaysAllow` — every authorization succeeds.
//! * `RequireSigner` — authorization succeeds only when the provided
//!   signature payload matches a configured signer (an ed25519 public key).
//! * `Reject` — every authorization fails.
//!
//! The policy is stored in contract instance storage and can be configured by
//! the test harness through the exported `configure` entry point.
//!
//! This module is compiled only for tests (`#[cfg(test)]` at the module
//! declaration in `src/test/mod.rs`), so it never ships in production builds.

use soroban_sdk::{
    auth::{Context, CustomAccountInterface},
    contract, contracterror, contractimpl, contracttype,
    crypto::Hash,
    Address, BytesN, Env, Vec,
};

/// Policy that governs how `__check_auth` behaves for this wallet.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WalletPolicy {
    /// Every authorization succeeds without inspecting the signature.
    AlwaysAllow,
    /// Authorization succeeds only when the signature payload contains the
    /// configured ed25519 signer public key.
    RequireSigner,
    /// Every authorization fails.
    Reject,
}

/// Storage keys for the smart wallet.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataKey {
    /// The active policy for `__check_auth`.
    Policy,
    /// The ed25519 public key required when the policy is `RequireSigner`.
    Signer,
}

/// Errors returned by the smart wallet.
#[contracterror]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum WalletError {
    /// `__check_auth` rejected the authorization.
    Unauthorized = 1,
    /// The wallet has not been configured with a policy.
    NotConfigured = 2,
}

#[contract]
pub struct SmartWallet;

#[contractimpl]
impl SmartWallet {
    /// Configure the wallet policy.
    ///
    /// When `policy` is `RequireSigner`, `signer` must be provided and is the
    /// ed25519 public key that must appear in the signature payload.
    pub fn configure(env: Env, policy: WalletPolicy, signer: Option<BytesN<32>>) {
        env.storage().instance().set(&DataKey::Policy, &policy);
        match signer {
            Some(key) => env.storage().instance().set(&DataKey::Signer, &key),
            None => env.storage().instance().remove(&DataKey::Signer),
        }
    }

    /// Return the currently configured policy, if any.
    pub fn policy(env: Env) -> Option<WalletPolicy> {
        env.storage().instance().get(&DataKey::Policy)
    }

    /// Return the configured signer, if any.
    pub fn signer(env: Env) -> Option<BytesN<32>> {
        env.storage().instance().get(&DataKey::Signer)
    }
}

#[contractimpl]
impl CustomAccountInterface for SmartWallet {
    type Signature = Vec<BytesN<32>>;
    type Error = WalletError;

    /// Custom authorization hook invoked by the host for every authorization
    /// context that names this contract as the authorizing account.
    fn __check_auth(
        env: Env,
        _signature_payload: Hash<32>,
        signature: Self::Signature,
        _auth_contexts: Vec<Context>,
    ) -> Result<(), Self::Error> {
        let policy: WalletPolicy = env
            .storage()
            .instance()
            .get(&DataKey::Policy)
            .ok_or(WalletError::NotConfigured)?;

        match policy {
            WalletPolicy::AlwaysAllow => Ok(()),
            WalletPolicy::Reject => Err(WalletError::Unauthorized),
            WalletPolicy::RequireSigner => {
                let expected: BytesN<32> = env
                    .storage()
                    .instance()
                    .get(&DataKey::Signer)
                    .ok_or(WalletError::NotConfigured)?;

                for candidate in signature.iter() {
                    if candidate == expected {
                        return Ok(());
                    }
                }

                Err(WalletError::Unauthorized)
            }
        }
    }
}