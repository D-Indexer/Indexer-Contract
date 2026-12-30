#![cfg(test)]
extern crate std;

use soroban_sdk::{
    testutils::{Address as _, Ledger as _},
    token, Address, Env, String, Vec,
};

use indexer_contract::{
    FolderContract, FolderContractClient, MAX_RECORDS, MAX_TEMPLATES, MAX_TEMPLATE_PAGE,
    MAX_ADMIN_LOG,
};

use crate::{FolderPay, FolderPayClient, FolderPayError};

/// Network limits (per transaction) used as the budget baseline.
const MAX_CPU_INSN: u64 = 100_000_000;
const MAX_MEM_BYTES: u64 = 40 * 1024 * 1024;
const MAX_READ_ENTRIES: u64 = 40;
const MAX_READ_BYTES: u64 = 200_000;

/// Assert that a measured cost stays at least 30% under the network limit.
fn assert_budget(label: &str, used: u64, limit: u64) {
    let ceiling = limit - (limit * 30 / 100);
    assert!(
        used <= ceiling,
        "{label}: used {used} exceeds 70% of limit {limit} (ceiling {ceiling})"
    );
}

fn assert_within_budget(label: &str, env: &Env) {
    let budget = env.cost_estimate().budget();
    assert_budget(&std::format!("{label} cpu"), budget.cpu_instruction_cost(), MAX_CPU_INSN);
    assert_budget(&std::format!("{label} mem"), budget.memory_bytes_cost(), MAX_MEM_BYTES);
    assert_budget(
        &std::format!("{label} read entries"),
        budget.read_entries() as u64,
        MAX_READ_ENTRIES,
    );
    assert_budget(
        &std::format!("{label} read bytes"),
        budget.read_bytes() as u64,
        MAX_READ_BYTES,
    );
}

struct Setup {
    env: Env,
    resolver: Address,
    token: Address,
    payer: Address,
    owner: Address,
    pay: Address,
}

fn setup() -> Setup {
    let env = Env::default();
    env.mock_all_auths();

    let resolver = env.register(FolderContract, ());
    let admin = Address::generate(&env);
    FolderContractClient::new(&env, &resolver).initialize(&admin);

    let owner = Address::generate(&env);
    FolderContractClient::new(&env, &resolver)
        .claim_folder(&owner, &String::from_str(&env, "bob.folder"));

    let payer = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(admin.clone());
    let token = sac.address();
    token::StellarAssetClient::new(&env, &token).mint(&payer, &1_000);

    let pay = env.register(FolderPay, ());
    Setup {
        env,
        resolver,
        token,
        payer,
        owner,
        pay,
    }
}

#[test]
fn resolve_existing_and_missing_names() {
    let s = setup();
    let client = FolderPayClient::new(&s.env, &s.pay);

    assert_eq!(
        client.resolve(&s.resolver, &String::from_str(&s.env, "bob.folder")),
        Some(s.owner.clone())
    );
    assert_eq!(
        client.resolve(&s.resolver, &String::from_str(&s.env, "nobody.folder")),
        None
    );
}

#[test]
fn reverse_existing_and_missing_owners() {
    let s = setup();
    let client = FolderPayClient::new(&s.env, &s.pay);

    assert_eq!(
        client.reverse(&s.resolver, &s.owner),
        Some(String::from_str(&s.env, "bob.folder"))
    );
    assert_eq!(
        client.reverse(&s.resolver, &Address::generate(&s.env)),
        None
    );
}

#[test]
fn pays_token_to_resolved_name() {
    let s = setup();
    let client = FolderPayClient::new(&s.env, &s.pay);
    let token_client = token::Client::new(&s.env, &s.token);

    let recipient = client.pay(
        &s.resolver,
        &s.token,
        &s.payer,
        &String::from_str(&s.env, "bob.folder"),
        &250,
    );

    assert_eq!(recipient, s.owner);
    assert_eq!(token_client.balance(&s.owner), 250);
    assert_eq!(token_client.balance(&s.payer), 750);
}

#[test]
fn pay_unknown_name_fails() {
    let s = setup();
    let client = FolderPayClient::new(&s.env, &s.pay);

    let result = client.try_pay(
        &s.resolver,
        &s.token,
        &s.payer,
        &String::from_str(&s.env, "nobody.folder"),
        &250,
    );

    assert_eq!(result, Err(Ok(FolderPayError::NameNotFound)));
}

#[test]
fn expired_name_does_not_resolve_or_pay() {
    let s = setup();
    let client = FolderPayClient::new(&s.env, &s.pay);
    let name = String::from_str(&s.env, "bob.folder");

    // Advance the ledger well past the lease expiry and grace period so the
    // name is no longer in the Active state.
    s.env.ledger().with_mut(|l| {
        l.sequence_number += 10_000_000;
        l.timestamp += 10_000_000;
    });

    assert_eq!(client.resolve(&s.resolver, &name), None);
    assert_eq!(client.reverse(&s.resolver, &s.owner), None);

    let result = client.try_pay(&s.resolver, &s.token, &s.payer, &name, &250);
    assert_eq!(result, Err(Ok(FolderPayError::NameNotFound)));
}

/// Fill the folder contract's records collection to its cap and return the
/// keys that were stored.
fn fill_records(env: &Env, resolver: &Address, owner: &Address) -> Vec<String> {
    let folder = FolderContractClient::new(env, resolver);
    let mut keys = Vec::new(env);
    for i in 0..MAX_RECORDS {
        let key = String::from_str(env, &std::format!("rec{i}"));
        folder.set_record(owner, &key, &String::from_str(env, "value"));
        keys.push_back(key);
    }
    keys
}

#[test]
fn cross_contract_get_records_at_max_fill_within_budget() {
    let s = setup();
    let keys = fill_records(&s.env, &s.resolver, &s.owner);
    let client = FolderPayClient::new(&s.env, &s.pay);

    s.env.cost_estimate().budget().reset_unlimited();
    let records = client.get_records(&s.resolver, &s.owner, &keys);
    assert_eq!(records.len(), MAX_RECORDS as u32);
    assert_within_budget("cross-contract get_records", &s.env);
}

#[test]
fn cross_contract_list_templates_page_at_max_fill_within_budget() {
    let s = setup();
    let folder = FolderContractClient::new(&s.env, &s.resolver);
    for i in 0..MAX_TEMPLATES {
        folder.create_template(
            &s.owner,
            &String::from_str(&s.env, &std::format!("tpl{i}")),
            &String::from_str(&s.env, "body"),
        );
    }
    let client = FolderPayClient::new(&s.env, &s.pay);

    s.env.cost_estimate().budget().reset_unlimited();
    let page = client.list_templates_page(&s.resolver, &s.owner, &0, &MAX_TEMPLATE_PAGE);
    assert_eq!(page.len(), MAX_TEMPLATE_PAGE as u32);
    assert_within_budget("cross-contract list_templates_page", &s.env);
}

#[test]
fn cross_contract_list_templates_at_max_fill_within_budget() {
    let s = setup();
    let folder = FolderContractClient::new(&s.env, &s.resolver);
    for i in 0..MAX_TEMPLATES {
        folder.create_template(
            &s.owner,
            &String::from_str(&s.env, &std::format!("tpl{i}")),
            &String::from_str(&s.env, "body"),
        );
    }
    let client = FolderPayClient::new(&s.env, &s.pay);

    s.env.cost_estimate().budget().reset_unlimited();
    let templates = client.list_templates(&s.resolver, &s.owner);
    assert_eq!(templates.len(), MAX_TEMPLATES as u32);
    assert_within_budget("cross-contract list_templates", &s.env);
}

#[test]
fn cross_contract_get_admin_log_at_max_fill_within_budget() {
    let s = setup();
    let folder = FolderContractClient::new(&s.env, &s.resolver);
    for i in 0..MAX_ADMIN_LOG {
        folder.append_admin_log(&s.owner, &String::from_str(&s.env, &std::format!("entry{i}")));
    }
    let client = FolderPayClient::new(&s.env, &s.pay);

    s.env.cost_estimate().budget().reset_unlimited();
    let log = client.get_admin_log(&s.resolver, &s.owner);
    assert_eq!(log.len(), MAX_ADMIN_LOG as u32);
    assert_within_budget("cross-contract get_admin_log", &s.env);
}

#[test]
fn cross_contract_get_portfolio_history_at_max_fill_within_budget() {
    let s = setup();
    let folder = FolderContractClient::new(&s.env, &s.resolver);
    for i in 0..10 {
        folder.record_portfolio_entry(&s.owner, &i);
    }
    let client = FolderPayClient::new(&s.env, &s.pay);

    s.env.cost_estimate().budget().reset_unlimited();
    let history = client.get_portfolio_history(&s.resolver, &s.owner);
    assert_eq!(history.len(), 10);
    assert_within_budget("cross-contract get_portfolio_history", &s.env);
}
