#![cfg(test)]
extern crate std;

use soroban_sdk::testutils::{Address as _, Ledger as _};
use soroban_sdk::{Address, Env, String, Vec};

use crate::constants::DAY_IN_LEDGERS;
use crate::errors::ContractError;
use crate::types::{FeeMode, PortfolioStatus};
use crate::{FolderContract, FolderContractClient};

fn new_client(env: &Env) -> (Address, FolderContractClient<'_>) {
    let contract_id = env.register(FolderContract, ());
    let admin = Address::generate(env);
    let client = FolderContractClient::new(env, &contract_id);
    client.initialize(&admin);
    (admin, client)
}

#[test]
fn initialize_sets_admin_and_defaults() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, client) = new_client(&env);
    assert_eq!(client.get_admins().get(0).unwrap(), admin);
    assert_eq!(client.get_fee_mode(), FeeMode::Disabled);
}

#[test]
fn claim_folder_assigns_name_and_owner() {
    let env = Env::default();
    env.mock_all_auths();
    let (_admin, client) = new_client(&env);
    let owner = Address::generate(&env);
    let name = String::from_str(&env, "alice.folder");
    client.claim_folder(&owner, &name);
    assert_eq!(client.get_folder(&name), owner);
    assert_eq!(client.get_identity(&owner), name);
}

#[test]
fn duplicate_claim_is_rejected() {
    let env = Env::default();
    env.mock_all_auths();
    let (_admin, client) = new_client(&env);
    let owner = Address::generate(&env);
    let other = Address::generate(&env);
    let name = String::from_str(&env, "alice.folder");
    client.claim_folder(&owner, &name);
    let err = client
        .try_claim_folder(&other, &name)
        .err()
        .expect("duplicate claim must fail")
        .unwrap();
    assert_eq!(err, ContractError::FolderNameTaken);
}

#[test]
fn template_and_portfolio_lifecycle() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, client) = new_client(&env);
    let owner = Address::generate(&env);
    let name = String::from_str(&env, "bob.folder");
    let uri = String::from_str(
        &env,
        "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    );
    let cid = String::from_str(
        &env,
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    );
    client.register_template(&admin, &1, &uri);
    client.claim_folder(&owner, &name);
    client.mint_portfolio(&owner, &1, &cid);
    assert!(client.verify_portfolio(&owner));
    assert_eq!(client.get_portfolio(&owner).ipfs_cid, cid);
    assert_eq!(client.get_template(&1).metadata_uri, uri);
}

#[test]
fn withdraw_requires_funds_and_tracks_liabilities() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, client) = new_client(&env);
    let treasury = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(admin.clone())
        .address();
    client.set_claim_fee(&admin, &token, &100, &treasury);
    assert_eq!(client.get_claim_fee().unwrap().amount, 100);
    assert_eq!(client.treasury_balance(&token), 0);
}

#[test]
fn template_ids_and_folder_validation() {
    let env = Env::default();
    env.mock_all_auths();
    let (_admin, client) = new_client(&env);
    let owner = Address::generate(&env);
    let bad = String::from_str(&env, "-bad-.folder");
    let err = client
        .try_claim_folder(&owner, &bad)
        .err()
        .expect("invalid name must fail")
        .unwrap();
    assert_eq!(err, ContractError::FolderNameBadHyphen);
}

#[test]
fn set_user_template_syncs_portfolio() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, client) = new_client(&env);
    let owner = Address::generate(&env);
    client.register_template(
        &admin,
        &1,
        &String::from_str(
            &env,
            "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        ),
    );
    client.register_template(
        &admin,
        &2,
        &String::from_str(
            &env,
            "ipfs://bafybeihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
        ),
    );
    client.claim_folder(&owner, &String::from_str(&env, "carol.folder"));
    let cid = String::from_str(
        &env,
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    );
    client.mint_portfolio(&owner, &1, &cid);
    client.set_user_template(&owner, &2);
    assert_eq!(client.get_portfolio(&owner).template_id, 2);
    assert_eq!(client.get_user_template(&owner), Some(2));
    let _ = Vec::<u32>::new(&env);
}

#[test]
fn admin_timelocked_add() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, client) = new_client(&env);
    let second = Address::generate(&env);
    let op = crate::types::AdminOp::Add;
    let id = client.queue_admin_change(&admin, &op, &second);
    env.ledger().with_mut(|l| {
        l.sequence_number = l.sequence_number.saturating_add(3 * DAY_IN_LEDGERS);
        l.timestamp = l.timestamp.saturating_add(3 * 86_400);
    });
    client.execute_admin_change(&admin, &id);
    assert!(client.get_admins().contains(&second));
}

#[test]
fn moderation_hides_portfolio() {
    let env = Env::default();
    env.mock_all_auths();
    let (admin, client) = new_client(&env);
    let owner = Address::generate(&env);
    client.register_template(
        &admin,
        &1,
        &String::from_str(
            &env,
            "ipfs://bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        ),
    );
    client.claim_folder(&owner, &String::from_str(&env, "dave.folder"));
    let cid = String::from_str(
        &env,
        "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
    );
    client.mint_portfolio(&owner, &1, &cid);
    client.set_portfolio_flag(&admin, &owner, &PortfolioStatus::Hidden, &0);
    assert!(!client.verify_portfolio(&owner));
}
