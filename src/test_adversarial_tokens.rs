//! Issue #367: adversarial fee-token behaviour on every money path.

extern crate std;

use soroban_sdk::testutils::{Address as _, IssuerFlags, Ledger as _};
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::{Address, Env, String};

use crate::constants::{ADMIN_TIMELOCK_LEDGERS, DAY_IN_LEDGERS};
use crate::errors::ContractError;
use crate::test_utils::{EvilToken, EvilTokenClient};
use crate::types::TemplatePrice;
use crate::{FolderContract, FolderContractClient};

const CID: &str = "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi";
const URI: &str = "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi";

fn setup(env: &Env) -> (Address, Address, FolderContractClient<'_>) {
    env.mock_all_auths();
    let contract = env.register(FolderContract, ());
    let admin = Address::generate(env);
    let client = FolderContractClient::new(env, &contract);
    client.initialize(&admin);
    (admin, contract, client)
}

fn evil(env: &Env) -> (Address, EvilTokenClient<'_>) {
    let token = env.register(EvilToken, ());
    (token.clone(), EvilTokenClient::new(env, &token))
}

fn folder(env: &Env, label: &str) -> String {
    match label {
        "alice" => String::from_str(env, "alice.folder"),
        "bob" => String::from_str(env, "bob.folder"),
        "carol" => String::from_str(env, "carol.folder"),
        _ => String::from_str(env, "unknown.folder"),
    }
}

fn cid(env: &Env) -> String {
    String::from_str(env, CID)
}

fn advance_admin_timelock(env: &Env) {
    env.ledger().with_mut(|l| {
        l.sequence_number = l.sequence_number.saturating_add(ADMIN_TIMELOCK_LEDGERS);
        l.timestamp = l.timestamp.saturating_add(3 * 86_400);
    });
}

fn allow_destination(
    env: &Env,
    client: &FolderContractClient<'_>,
    admin: &Address,
    destination: &Address,
) {
    let id = client.queue_withdraw_destination(admin, destination, &true);
    advance_admin_timelock(env);
    client.execute_withdraw_destination(admin, &id);
}

fn configure_fee(
    client: &FolderContractClient<'_>,
    admin: &Address,
    token: &Address,
    amount: i128,
    treasury: &Address,
) {
    client.set_claim_fee(admin, token, &amount, treasury);
}

#[test]
fn claim_fails_closed_for_each_evil_behaviour() {
    let env = Env::default();
    let (admin, _contract, client) = setup(&env);
    let (token_id, evil_token) = evil(&env);
    let treasury = Address::generate(&env);
    let owner = Address::generate(&env);
    configure_fee(&client, &admin, &token_id, 100, &treasury);
    evil_token.mint(&owner, &1_000);
    let name = folder(&env, "alice");

    // fail every transfer
    evil_token.set_fail_transfer(&true);
    assert!(client.try_claim_folder(&owner, &name).is_err());
    assert_eq!(client.resolve(&name), None);
    assert!(client.try_get_identity(&owner).is_err());
    evil_token.set_fail_transfer(&false);

    // fail only for the payer
    evil_token.fail_for(&owner);
    assert!(client.try_claim_folder(&owner, &name).is_err());
    assert_eq!(client.resolve(&name), None);
    evil_token.clear_fail_for(&owner);

    // fail only for the treasury
    evil_token.fail_for(&treasury);
    assert!(client.try_claim_folder(&owner, &name).is_err());
    assert_eq!(client.resolve(&name), None);
    evil_token.clear_fail_for(&treasury);

    // honest path finally succeeds and records the owner
    client.claim_folder(&owner, &name);
    assert_eq!(client.resolve(&name), Some(owner));
}

#[test]
fn claim_with_burn_budget_does_not_credit_withdrawable_balance() {
    let env = Env::default();
    let (admin, contract, client) = setup(&env);
    let (token_id, evil_token) = evil(&env);
    let owner = Address::generate(&env);
    configure_fee(&client, &admin, &token_id, 100, &contract);
    evil_token.mint(&owner, &1_000);
    evil_token.set_burn_budget(&true);

    let name = folder(&env, "alice");
    client.claim_folder(&owner, &name);
    assert_eq!(client.resolve(&name), Some(owner));
    // The call succeeded but the token burned the budget: the recipient
    // received nothing. Tracked accounting must not pretend otherwise.
    assert_eq!(evil_token.balance(&contract), 0);
    assert_eq!(client.treasury_balance(&token_id), 0);
    assert_eq!(client.withdrawable_balance(&token_id), 0);

    let destination = Address::generate(&env);
    allow_destination(&env, &client, &admin, &destination);
    let err = client
        .try_withdraw(&admin, &token_id, &destination, &10)
        .err()
        .expect("withdraw must fail")
        .unwrap();
    assert_eq!(err, ContractError::InsufficientBalance);
}

#[test]
fn renewal_fails_closed_and_preserves_expiry() {
    let env = Env::default();
    let (admin, contract, client) = setup(&env);
    let (token_id, evil_token) = evil(&env);
    let owner = Address::generate(&env);
    configure_fee(&client, &admin, &token_id, 100, &contract);
    client.set_lease_config(&admin, &30, &14);
    evil_token.mint(&owner, &1_000);
    let name = folder(&env, "alice");
    client.claim_folder(&owner, &name);
    let expiry = client.get_folder_expiry(&name).expect("lease enabled");

    evil_token.set_fail_transfer(&true);
    assert!(client.try_renew_folder(&owner, &1).is_err());
    assert_eq!(client.get_folder_expiry(&name), Some(expiry));
    assert_eq!(client.tracked_balance(&token_id), 100);
    evil_token.set_fail_transfer(&false);

    evil_token.fail_for(&owner);
    assert!(client.try_renew_folder(&owner, &1).is_err());
    assert_eq!(client.get_folder_expiry(&name), Some(expiry));
    evil_token.clear_fail_for(&owner);

    let renewed = client.renew_folder(&owner, &1);
    assert!(renewed > expiry);
    assert_eq!(client.tracked_balance(&token_id), 200);
}

#[test]
fn royalty_paths_fail_closed_for_evil_token() {
    let env = Env::default();
    let (admin, contract, client) = setup(&env);
    let (token_id, evil_token) = evil(&env);
    let owner = Address::generate(&env);
    let designer = Address::generate(&env);
    let treasury = Address::generate(&env);
    configure_fee(&client, &admin, &token_id, 0, &treasury);
    client.register_template(&admin, &1, &String::from_str(&env, URI));
    client.set_treasury(&admin, &treasury);
    client.set_template_price(
        &admin,
        &1,
        &TemplatePrice {
            designer: designer.clone(),
            token: token_id.clone(),
            amount: 1_000,
            designer_bps: 5_000,
        },
    );
    let name = folder(&env, "alice");
    client.claim_folder(&owner, &name);
    evil_token.mint(&owner, &5_000);

    // Fail on the owner->contract transfer.
    evil_token.set_fail_transfer(&true);
    assert!(client.try_mint_portfolio(&owner, &1, &cid(&env)).is_err());
    assert!(client.try_get_portfolio(&owner).is_err());
    assert_eq!(client.get_royalty_balance(&designer, &token_id), 0);
    assert_eq!(client.get_liabilities(&token_id), 0);
    evil_token.set_fail_transfer(&false);

    // Fail only on the contract->treasury share.
    evil_token.fail_for(&treasury);
    assert!(client.try_mint_portfolio(&owner, &1, &cid(&env)).is_err());
    assert!(client.try_get_portfolio(&owner).is_err());
    assert_eq!(client.get_royalty_balance(&designer, &token_id), 0);
    assert_eq!(client.get_liabilities(&token_id), 0);
    evil_token.clear_fail_for(&treasury);

    client.mint_portfolio(&owner, &1, &cid(&env));
    assert_eq!(client.get_royalty_balance(&designer, &token_id), 500);
    assert_eq!(client.get_liabilities(&token_id), 500);
    assert_eq!(client.tracked_balance(&token_id), 500);
    assert_eq!(client.withdrawable_balance(&token_id), 0);
    let _ = contract;

    // Designer payout fails for the designer address: balance preserved.
    evil_token.fail_for(&designer);
    assert!(client.try_claim_royalties(&designer, &token_id).is_err());
    assert_eq!(client.get_royalty_balance(&designer, &token_id), 500);
    assert_eq!(client.get_liabilities(&token_id), 500);
    assert_eq!(client.tracked_balance(&token_id), 500);
    evil_token.clear_fail_for(&designer);

    assert_eq!(client.claim_royalties(&designer, &token_id), 500);
    assert_eq!(client.get_royalty_balance(&designer, &token_id), 0);
    assert_eq!(client.get_liabilities(&token_id), 0);
    assert_eq!(client.tracked_balance(&token_id), 0);
    assert_eq!(evil_token.balance(&designer), 500);
}

#[test]
fn withdraw_ignores_lying_balance_and_uses_tracked_accounting() {
    let env = Env::default();
    let (admin, contract, client) = setup(&env);
    let (token_id, evil_token) = evil(&env);
    let owner = Address::generate(&env);
    let destination = Address::generate(&env);
    configure_fee(&client, &admin, &token_id, 100, &contract);
    evil_token.mint(&owner, &1_000);
    client.claim_folder(&owner, &folder(&env, "alice"));
    assert_eq!(client.tracked_balance(&token_id), 100);
    assert_eq!(client.withdrawable_balance(&token_id), 100);
    allow_destination(&env, &client, &admin, &destination);

    // Token claims a huge balance; tracked accounting still caps withdrawals.
    evil_token.set_fake_balance(&Some(1_000_000));
    assert_eq!(client.treasury_balance(&token_id), 1_000_000);
    assert_eq!(client.withdrawable_balance(&token_id), 100);
    let err = client
        .try_withdraw(&admin, &token_id, &destination, &101)
        .err()
        .expect("lying balance must not allow over-withdraw")
        .unwrap();
    assert_eq!(err, ContractError::InsufficientBalance);

    // Token lies low: withdrawable falls to the reported balance too.
    evil_token.set_fake_balance(&Some(0));
    assert_eq!(client.withdrawable_balance(&token_id), 0);
    evil_token.set_fake_balance(&None);

    client.withdraw(&admin, &token_id, &destination, &40);
    assert_eq!(evil_token.balance(&destination), 40);
    assert_eq!(client.tracked_balance(&token_id), 60);
    assert_eq!(client.withdrawable_balance(&token_id), 60);
}

#[test]
fn queued_withdraw_failure_rolls_back_budget_and_pending_state() {
    let env = Env::default();
    let (admin, contract, client) = setup(&env);
    let (token_id, evil_token) = evil(&env);
    let owner = Address::generate(&env);
    let destination = Address::generate(&env);
    configure_fee(&client, &admin, &token_id, 100, &contract);
    evil_token.mint(&owner, &1_000);
    client.claim_folder(&owner, &folder(&env, "alice"));

    // Destination is not allowlisted, so this queues withdrawal id 1.
    client.withdraw(&admin, &token_id, &destination, &50);
    advance_admin_timelock(&env);
    evil_token.fail_for(&destination);
    assert!(client.try_execute_withdrawal(&admin, &1).is_err());
    assert_eq!(client.tracked_balance(&token_id), 100);
    assert_eq!(client.withdrawable_balance(&token_id), 100);
    assert_eq!(evil_token.balance(&destination), 0);

    // Failure rolled back: same pending withdrawal can execute once fixed.
    evil_token.clear_fail_for(&destination);
    client.execute_withdrawal(&admin, &1);
    assert_eq!(evil_token.balance(&destination), 50);
    assert_eq!(client.tracked_balance(&token_id), 50);
}

fn sac_setup(
    env: &Env,
) -> (
    Address,
    Address,
    Address,
    FolderContractClient<'_>,
    StellarAssetClient<'_>,
    TokenClient<'_>,
) {
    env.mock_all_auths();
    let contract = env.register(FolderContract, ());
    let admin = Address::generate(env);
    let client = FolderContractClient::new(env, &contract);
    client.initialize(&admin);
    let issuer = Address::generate(env);
    let sac = env.register_stellar_asset_contract_v2(issuer.clone());
    sac.issuer().set_flag(IssuerFlags::RevocableFlag);
    sac.issuer().set_flag(IssuerFlags::ClawbackEnabledFlag);
    let token = sac.address();
    let asset_admin = StellarAssetClient::new(env, &token);
    let token_client = TokenClient::new(env, &token);
    (admin, contract, token, client, asset_admin, token_client)
}

#[test]
fn sac_deauthorised_payer_and_treasury_fail_closed() {
    let env = Env::default();
    let (admin, _contract, token, client, asset_admin, _token_client) = sac_setup(&env);
    let treasury = Address::generate(&env);
    let owner = Address::generate(&env);
    client.set_claim_fee(&admin, &token, &100, &treasury);
    asset_admin.mint(&owner, &1_000);
    let name = folder(&env, "alice");

    asset_admin.set_authorized(&owner, &false);
    assert!(client.try_claim_folder(&owner, &name).is_err());
    assert_eq!(client.resolve(&name), None);
    asset_admin.set_authorized(&owner, &true);

    asset_admin.set_authorized(&treasury, &false);
    assert!(client.try_claim_folder(&owner, &name).is_err());
    assert_eq!(client.resolve(&name), None);
    asset_admin.set_authorized(&treasury, &true);

    client.claim_folder(&owner, &name);
    assert_eq!(client.resolve(&name), Some(owner));
}

#[test]
fn sac_deauthorised_designer_cannot_claim_royalty() {
    let env = Env::default();
    let (admin, _contract, token, client, asset_admin, _token_client) = sac_setup(&env);
    let owner = Address::generate(&env);
    let designer = Address::generate(&env);
    let treasury = Address::generate(&env);
    client.register_template(&admin, &1, &String::from_str(&env, URI));
    client.set_treasury(&admin, &treasury);
    client.set_template_price(
        &admin,
        &1,
        &TemplatePrice {
            designer: designer.clone(),
            token: token.clone(),
            amount: 1_000,
            designer_bps: 5_000,
        },
    );
    client.claim_folder(&owner, &folder(&env, "alice"));
    asset_admin.mint(&owner, &1_000);
    client.mint_portfolio(&owner, &1, &cid(&env));
    assert_eq!(client.get_royalty_balance(&designer, &token), 500);

    asset_admin.set_authorized(&designer, &false);
    assert!(client.try_claim_royalties(&designer, &token).is_err());
    assert_eq!(client.get_royalty_balance(&designer, &token), 500);
    assert_eq!(client.get_liabilities(&token), 500);
    asset_admin.set_authorized(&designer, &true);
    assert_eq!(client.claim_royalties(&designer, &token), 500);
}

#[test]
fn sac_clawback_after_payment_reduces_actual_and_withdrawable() {
    let env = Env::default();
    let (admin, contract, token, client, asset_admin, token_client) = sac_setup(&env);
    let owner = Address::generate(&env);
    let destination = Address::generate(&env);
    client.set_claim_fee(&admin, &token, &100, &contract);
    asset_admin.mint(&owner, &1_000);
    client.claim_folder(&owner, &folder(&env, "alice"));
    allow_destination(&env, &client, &admin, &destination);
    assert_eq!(client.tracked_balance(&token), 100);
    assert_eq!(client.withdrawable_balance(&token), 100);

    asset_admin.clawback(&contract, &100);
    assert_eq!(token_client.balance(&contract), 0);
    assert_eq!(client.tracked_balance(&token), 100);
    assert_eq!(client.withdrawable_balance(&token), 0);
    let err = client
        .try_withdraw(&admin, &token, &destination, &10)
        .err()
        .expect("clawed-back funds are not withdrawable")
        .unwrap();
    assert_eq!(err, ContractError::InsufficientBalance);
}
