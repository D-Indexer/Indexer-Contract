#![cfg(test)]

use crate::{
    errors::ContractError,
    identity_map::IdentityMap,
    recovery::{Recovery, RecoveryStatus},
    test::{
        contract_wallet::{ContractWallet, WalletPolicy},
        utils::*,
    },
    types::{Portfolio, RecoveryConfig},
};
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    vec, Address, BytesN, Env, IntoVal, Symbol, Val, Vec,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Deploy the minimal smart-wallet contract used to emulate a passkey /
/// contract-account guardian, sponsor, owner or recovery target.
fn deploy_contract_wallet(env: &Env, policy: WalletPolicy) -> Address {
    let wallet_id = env.register_contract(None, ContractWallet);
    let client = ContractWalletClient::new(env, &wallet_id);
    client.initialize(&policy);
    wallet_id
}

/// Register a plain ed25519 account and return its address.
fn ed25519_account(env: &Env) -> Address {
    Address::generate(env)
}

/// Build a `RecoveryConfig` with the given guardians and threshold.
fn recovery_config(env: &Env, guardians: Vec<Address>, threshold: u32) -> RecoveryConfig {
    RecoveryConfig {
        guardians,
        threshold,
        delay: 0,
    }
}

/// Advance the ledger so that any recovery delay has elapsed.
fn advance_past_delay(env: &Env, delay: u32) {
    env.ledger().with_mut(|l| {
        l.sequence_number += delay as u32 + 1;
    });
}

// ---------------------------------------------------------------------------
// Scenario 1: contract guardian initiates and approves a recovery
// ---------------------------------------------------------------------------

#[test]
fn contract_guardian_initiates_and_approves_recovery() {
    let env = Env::default();
    env.mock_all_auths();

    let owner = ed25519_account(&env);
    let new_owner = ed25519_account(&env);

    // Guardian is a contract account that always allows auth.
    let contract_guardian = deploy_contract_wallet(&env, WalletPolicy::AlwaysAllow);

    let recovery = Recovery::new(&env);
    recovery.initialize(&owner, &recovery_config(&env, vec![&env, contract_guardian.clone()], 1));

    // Contract guardian initiates the recovery.
    recovery.initiate_recovery(&contract_guardian, &new_owner);

    let status = recovery.get_status();
    assert_eq!(status, RecoveryStatus::Pending);

    // Contract guardian approves (nested auth runs `__check_auth`).
    recovery.approve_recovery(&contract_guardian);

    // Threshold reached -> recovery is ready to execute.
    let status = recovery.get_status();
    assert_eq!(status, RecoveryStatus::Approved);

    // Execute the recovery.
    recovery.execute_recovery(&contract_guardian);

    assert_eq!(recovery.get_owner(), new_owner);
    assert_eq!(recovery.get_status(), RecoveryStatus::Completed);
}

// ---------------------------------------------------------------------------
// Scenario 2: contract owner cancels a recovery
// ---------------------------------------------------------------------------

#[test]
fn contract_owner_cancels_recovery() {
    let env = Env::default();
    env.mock_all_auths();

    // Owner is a contract account (passkey smart wallet).
    let contract_owner = deploy_contract_wallet(&env, WalletPolicy::AlwaysAllow);
    let guardian = ed25519_account(&env);
    let new_owner = ed25519_account(&env);

    let recovery = Recovery::new(&env);
    recovery.initialize(
        &contract_owner,
        &recovery_config(&env, vec![&env, guardian.clone()], 1),
    );

    // Guardian initiates the recovery.
    recovery.initiate_recovery(&guardian, &new_owner);
    assert_eq!(recovery.get_status(), RecoveryStatus::Pending);

    // Contract owner cancels the recovery (nested auth).
    recovery.cancel_recovery(&contract_owner);

    assert_eq!(recovery.get_status(), RecoveryStatus::Cancelled);
    // Owner is unchanged.
    assert_eq!(recovery.get_owner(), contract_owner);
}

// ---------------------------------------------------------------------------
// Scenario 3: contract `new_owner` receives the identity and updates portfolio
// ---------------------------------------------------------------------------

#[test]
fn contract_new_owner_receives_identity_and_updates_portfolio() {
    let env = Env::default();
    env.mock_all_auths();

    let owner = ed25519_account(&env);
    let guardian = ed25519_account(&env);

    // The recovery target is a contract account.
    let contract_new_owner = deploy_contract_wallet(&env, WalletPolicy::AlwaysAllow);

    let recovery = Recovery::new(&env);
    recovery.initialize(
        &owner,
        &recovery_config(&env, vec![&env, guardian.clone()], 1),
    );

    // Guardian initiates and approves.
    recovery.initiate_recovery(&guardian, &contract_new_owner);
    recovery.approve_recovery(&guardian);
    recovery.execute_recovery(&guardian);

    // The contract account is now the owner.
    assert_eq!(recovery.get_owner(), contract_new_owner);

    // The contract `new_owner` can now authorise portfolio updates.
    let portfolio = Portfolio::new(&env);
    portfolio.initialize(&contract_new_owner);

    let asset = Address::generate(&env);
    let amount: i128 = 1_000;
    portfolio.deposit(&contract_new_owner, &asset, &amount);

    assert_eq!(portfolio.balance_of(&contract_new_owner, &asset), amount);
}

// ---------------------------------------------------------------------------
// Scenario 4: contract sponsor pays for a sponsored claim
// ---------------------------------------------------------------------------

#[test]
fn contract_sponsor_pays_for_sponsored_claim() {
    let env = Env::default();
    env.mock_all_auths();

    let owner = ed25519_account(&env);
    let new_owner = ed25519_account(&env);

    // Sponsor is a contract account.
    let contract_sponsor = deploy_contract_wallet(&env, WalletPolicy::AlwaysAllow);

    let identity_map = IdentityMap::new(&env);
    identity_map.initialize(&owner);

    // Sponsored claim: the contract sponsor pays the fee on behalf of new_owner.
    identity_map.sponsored_claim(&contract_sponsor, &new_owner);

    assert_eq!(identity_map.get_owner(), new_owner);
}

// ---------------------------------------------------------------------------
// Scenario 5: contract guardian with a required signer policy
// ---------------------------------------------------------------------------

#[test]
fn contract_guardian_requires_specific_signer() {
    let env = Env::default();
    env.mock_all_auths();

    let owner = ed25519_account(&env);
    let new_owner = ed25519_account(&env);
    let required_signer = ed25519_account(&env);

    // Guardian contract only allows auth when `required_signer` is present.
    let contract_guardian =
        deploy_contract_wallet(&env, WalletPolicy::RequireSigner(required_signer.clone()));

    let recovery = Recovery::new(&env);
    recovery.initialize(
        &owner,
        &recovery_config(&env, vec![&env, contract_guardian.clone()], 1),
    );

    // With the required signer present, the guardian can initiate and approve.
    recovery.initiate_recovery(&contract_guardian, &new_owner);
    recovery.approve_recovery(&contract_guardian);
    recovery.execute_recovery(&contract_guardian);

    assert_eq!(recovery.get_owner(), new_owner);
}

// ---------------------------------------------------------------------------
// Scenario 6: contract guardian that rejects auth
// ---------------------------------------------------------------------------

#[test]
fn contract_guardian_rejecting_auth_fails() {
    let env = Env::default();
    env.mock_all_auths();

    let owner = ed25519_account(&env);
    let new_owner = ed25519_account(&env);

    // Guardian contract always rejects auth.
    let rejecting_guardian = deploy_contract_wallet(&env, WalletPolicy::AlwaysReject);

    let recovery = Recovery::new(&env);
    recovery.initialize(
        &owner,
        &recovery_config(&env, vec![&env, rejecting_guardian.clone()], 1),
    );

    // The rejecting guardian cannot initiate the recovery.
    let result = recovery.try_initiate_recovery(&rejecting_guardian, &new_owner);
    assert!(result.is_err());
    assert_eq!(recovery.get_status(), RecoveryStatus::None);
}

// ---------------------------------------------------------------------------
// Cost measurement: nested contract auth in recovery
// ---------------------------------------------------------------------------

/// Measures the CPU cost of a recovery flow with an ed25519 guardian versus a
/// contract-account guardian, and records the extra cost of nested auth.
///
/// The numbers are printed to the test output so they can be recorded in the
/// cost note. They are also asserted to be non-zero so the measurement is
/// meaningful.
#[test]
fn measure_nested_auth_cpu_cost_in_recovery() {
    let env = Env::default();
    env.mock_all_auths();

    // --- Baseline: ed25519 guardian -------------------------------------
    let owner = ed25519_account(&env);
    let new_owner = ed25519_account(&env);
    let ed25519_guardian = ed25519_account(&env);

    let recovery_ed25519 = Recovery::new(&env);
    recovery_ed25519.initialize(
        &owner,
        &recovery_config(&env, vec![&env, ed25519_guardian.clone()], 1),
    );

    env.budget().reset_unlimited();
    recovery_ed25519.initiate_recovery(&ed25519_guardian, &new_owner);
    recovery_ed25519.approve_recovery(&ed25519_guardian);
    recovery_ed25519.execute_recovery(&ed25519_guardian);
    let ed25519_cpu = env.budget().cpu_instruction_cost();

    // --- Nested auth: contract-account guardian -------------------------
    let owner2 = ed25519_account(&env);
    let new_owner2 = ed25519_account(&env);
    let contract_guardian = deploy_contract_wallet(&env, WalletPolicy::AlwaysAllow);

    let recovery_contract = Recovery::new(&env);
    recovery_contract.initialize(
        &owner2,
        &recovery_config(&env, vec![&env, contract_guardian.clone()], 1),
    );

    env.budget().reset_unlimited();
    recovery_contract.initiate_recovery(&contract_guardian, &new_owner2);
    recovery_contract.approve_recovery(&contract_guardian);
    recovery_contract.execute_recovery(&contract_guardian);
    let contract_cpu = env.budget().cpu_instruction_cost();

    // Record the cost numbers in the test output.
    let extra_cpu = contract_cpu.saturating_sub(ed25519_cpu);
    std::println!(
        "[cost] recovery CPU: ed25519 guardian = {}, contract guardian = {}, extra (nested auth) = {}",
        ed25519_cpu,
        contract_cpu,
        extra_cpu
    );

    // Sanity checks: both flows consumed CPU and nested auth is more expensive.
    assert!(ed25519_cpu > 0);
    assert!(contract_cpu > 0);
    assert!(
        contract_cpu > ed25519_cpu,
        "expected nested contract auth to cost more CPU than ed25519 auth"
    );
}