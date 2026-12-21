#![cfg(test)]
extern crate std;

use soroban_sdk::{
    testutils::{
        storage::{Instance as _, Persistent as _, Temporary as _},
        Address as _, AuthorizedFunction, Events as _, Ledger as _,
    },
    Address, BytesN, Env, Event as _, IntoVal, String, Val, Vec,
};
use soroban_sdk::xdr::ToXdr;

use crate::constants::{
    DAY_IN_LEDGERS, INSTANCE_BUMP_AMOUNT, INSTANCE_LIFETIME_THRESHOLD, MAX_ADMINS,
    MAX_BATCH_REGISTER, MAX_TEMPLATES, MAX_UPDATE_INTERVAL_LEDGERS, MIN_UPDATE_INTERVAL_LEDGERS,
    PERSISTENT_BUMP_AMOUNT,
};
use crate::errors::ContractError;
use crate::events::{AdminAdded, AdminRemoved, ContractInitialized, TemplateRegistered};
use crate::storage;
use crate::types::DataKey;
use crate::{FolderContract, FolderContractClient};

mod fixtures;
use fixtures::*;

mod identity;
mod templates;
mod portfolio;
mod economics;
mod recovery;
mod admin;

// ── Shared fixtures ─────────────────────────────────────────────────────────

pub(crate) struct TestEnv {
    pub(crate) env: Env,
    pub(crate) admin: Address,
    pub(crate) contract_id: Address,
}

impl TestEnv {
    pub(crate) fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(FolderContract, ());
        let admin = Address::generate(&env);
        FolderContractClient::new(&env, &contract_id).initialize(&admin);
        TestEnv {
            env,
            admin,
            contract_id,
        }
    }

    pub(crate) fn client(&self) -> FolderContractClient<'_> {
        FolderContractClient::new(&self.env, &self.contract_id)
    }

    pub(crate) fn persistent_has(&self, key: &DataKey) -> bool {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().has(key)
        })
    }

    /// Writes a persistent entry directly, as `stellar contract restore` would
    /// bring it back.
    pub(crate) fn persistent_set<V: soroban_sdk::IntoVal<Env, Val>>(
        &self,
        key: &DataKey,
        value: &V,
    ) {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().set(key, value)
        });
    }

    /// Runs an admin change through the timelock: queue, wait out
    /// `ADMIN_TIMELOCK_LEDGERS`, execute. Errors come from whichever step fails.
    pub(crate) fn try_admin_change(
        &self,
        by: &Address,
        op: AdminOp,
        target: &Address,
    ) -> AdminChangeResult {
        let op_id = match self.client().try_queue_admin_change(by, &op, target) {
            Ok(id) => id.unwrap(),
            Err(err) => return Err(err),
        };
        self.env
            .ledger()
            .with_mut(|l| l.sequence_number += ADMIN_TIMELOCK_LEDGERS);
        match self.client().try_execute_admin_change(by, &op_id) {
            Ok(_) => Ok(()),
            Err(err) => Err(err),
        }
    }

    pub(crate) fn try_add_admin(&self, by: &Address, target: &Address) -> AdminChangeResult {
        self.try_admin_change(by, AdminOp::Add, target)
    }

    pub(crate) fn try_remove_admin(&self, by: &Address, target: &Address) -> AdminChangeResult {
        self.try_admin_change(by, AdminOp::Remove, target)
    }

    pub(crate) fn add_admin(&self, by: &Address, target: &Address) {
        self.try_add_admin(by, target).unwrap();
    }

    pub(crate) fn remove_admin(&self, by: &Address, target: &Address) {
        self.try_remove_admin(by, target).unwrap();
    }

    pub(crate) fn has_persistent(&self, key: &DataKey) -> bool {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().has(key)
        })
    }

    pub(crate) fn instance_ttl(&self) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().instance().get_ttl()
        })
    }

    pub(crate) fn persistent_ttl(&self, key: &DataKey) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().get_ttl(key)
        })
    }

    pub(crate) fn advance_ledgers(&self, ledgers: u32) {
        self.env.ledger().with_mut(|l| {
            l.sequence_number += ledgers;
        });
    }
}

pub(crate) type AdminChangeResult =
    Result<(), Result<ContractError, soroban_sdk::InvokeError>>;

/// Moves the ledger past the default portfolio update interval.
pub(crate) fn skip_update_interval(env: &Env) {
    advance_ledgers(env, MIN_UPDATE_INTERVAL_LEDGERS);
}

pub(crate) fn advance_ledgers(env: &Env, ledgers: u32) {
    env.ledger().with_mut(|li| li.sequence_number += ledgers);
}

pub(crate) fn uninitialized_env() -> TestEnv {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(FolderContract, ());
    let admin = Address::generate(&env);
    TestEnv {
        env,
        admin,
        contract_id,
    }
}

pub(crate) fn expect_contract_error<T>(
    result: Result<T, Result<ContractError, soroban_sdk::InvokeError>>,
    expected: ContractError,
) {
    assert_eq!(result.err(), Some(Ok(expected)));
}

/// Moves the ledger past `ADMIN_TIMELOCK_LEDGERS`.
pub(crate) fn advance_past_timelock(t: &TestEnv) {
    let seq = t.env.ledger().sequence();
    t.env
        .ledger()
        .set_sequence_number(seq + ADMIN_TIMELOCK_LEDGERS);
}

/// Queues an admin change, waits out the timelock and executes it.
pub(crate) fn try_admin_change(
    t: &TestEnv,
    by: &Address,
    op: AdminOp,
    target: &Address,
) -> Result<(), Result<ContractError, soroban_sdk::InvokeError>> {
    let op_id = t.client().try_queue_admin_change(by, &op, target)?.unwrap();
    advance_past_timelock(t);
    t.client()
        .try_execute_admin_change(by, &op_id)
        .map(|r| r.unwrap())
}

pub(crate) fn add_admin(t: &TestEnv, by: &Address, target: &Address) {
    try_admin_change(t, by, AdminOp::Add, target).unwrap();
}

pub(crate) fn remove_admin(t: &TestEnv, by: &Address, target: &Address) {
    try_admin_change(t, by, AdminOp::Remove, target).unwrap();
}

pub(crate) fn template_uri(env: &Env) -> String {
    String::from_str(
        env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    )
}

pub(crate) fn portfolio_cid(env: &Env) -> String {
    String::from_str(
        env,
        "bafkreib37qtjlfhpmsjcr2nhjovqb4cc57er2wwmn67oggryf2anii4i7y",
    )
}

pub(crate) const VALID_CIDV1_RAW: &str = "bafkreicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
pub(crate) const VALID_CIDV1_DAG_PB: &str = "bafybeicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
pub(crate) const VALID_CIDV0: &str = "QmU3p6RJzZsp4ZTsi6JWeCDxD3JPinVgsZB2uRUS6APEce";
/// Real CIDv0 vectors (sha2-256 multihash, base58btc).
pub(crate) const VALID_CIDV0_VECTORS: [&str; 5] = [
    "QmU3p6RJzZsp4ZTsi6JWeCDxD3JPinVgsZB2uRUS6APEce",
    "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
    "QmbFMke1KXqnYyBBWxB74N4c5SBnJMVAiMNRcGu6x1AwQH",
    "QmT78zSuBmuS4z925WZfrqQ1qHaJ56DQaTfyMUF7F8ff5o",
    "QmZULkCELmmk5XNfCgTnCyFgAVxBRBXyDHGGMVoLFLiXEN",
];

/// Asserts the last invocation required exactly one signature, from `who`,
/// for `function` on this contract.
pub(crate) fn assert_single_auth(t: &TestEnv, who: &Address, function: &str) {
    let auths = t.env.auths();
    assert_eq!(auths.len(), 1, "expected exactly one authorizer");
    let (addr, invocation) = &auths[0];
    assert_eq!(addr, who);
    match &invocation.function {
        AuthorizedFunction::Contract((contract, name, _)) => {
            assert_eq!(contract, &t.contract_id);
            assert_eq!(name, &soroban_sdk::Symbol::new(&t.env, function));
        }
        _ => panic!("unexpected authorized function"),
    }
}

pub(crate) fn minted_env() -> (TestEnv, Address) {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        &(std::string::String::from("ipfs://") + VALID_CIDV1_RAW),
    );
    t.client().register_template(&t.admin, &1u32, &uri);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "cidcheck.folder"));
    t.client()
        .mint_portfolio(&user, &1u32, &String::from_str(&t.env, VALID_CIDV1_RAW));
    (t, user)
}

// ── Cross-cutting tests ─────────────────────────────────────────────────────

#[test]
fn test_initialize() {
    let t = TestEnv::new();
    let res = t.client().try_initialize(&t.admin);
    expect_contract_error(res, ContractError::AlreadyInitialized);
}

#[test]
fn test_claim_requires_initialization() {
    let t = uninitialized_env();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "init.folder");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::NotInitialized);
}

#[test]
fn test_template_registration_requires_initialization() {
    let t = uninitialized_env();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );

    let res = t.client().try_register_template(&t.admin, &1u32, &uri);
    expect_contract_error(res, ContractError::NotInitialized);
}

#[test]
fn test_mint_requires_initialization() {
    let t = uninitialized_env();
    let user = Address::generate(&t.env);
    let cid = String::from_str(
        &t.env,
        "bafkreif3kqdiv2uf7kt6jb2tacbtm27jsyrzbl4cfzghd3y2zjydhsb6my",
    );

    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::NotInitialized);
}

#[test]
fn test_persistent_ttl_below_max_entry_ttl() {
    // The host clamps `extend_ttl` to `max_entry_ttl`; staying below it keeps
    // the requested lifetime exact.
    const { assert!(PERSISTENT_BUMP_AMOUNT < 3_110_400) };
    const { assert!(PERSISTENT_BUMP_AMOUNT > PERSISTENT_LIFETIME_THRESHOLD) };
}

#[test]
fn test_each_write_requires_the_right_signer() {
    let t = uninitialized_env();
    t.client().initialize(&t.admin);
    assert_single_auth(&t, &t.admin, "initialize");

    let other_admin = Address::generate(&t.env);
    t.client().add_admin(&t.admin, &other_admin);
    assert_single_auth(&t, &t.admin, "execute_admin_change");
    t.client().remove_admin(&other_admin, &t.admin);
    assert_single_auth(&t, &other_admin, "remove_admin");

    // Re-exported writes: each must require the documented signer.
    let user = Address::generate(&t.env);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "signer.folder"));
    assert_single_auth(&t, &user, "claim_folder");

    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    assert_single_auth(&t, &t.admin, "register_template");

    t.client().set_user_template(&user, &1u32);
    assert_single_auth(&t, &user, "set_user_template");

    t.client()
        .mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));
    assert_single_auth(&t, &user, "mint_portfolio");

    skip_update_interval(&t.env);
    t.client()
        .update_portfolio(&user, &String::from_str(&t.env, VALID_CIDV1_RAW));
    assert_single_auth(&t, &user, "update_portfolio");

    // Recovery: guardian management is owner-signed.
    let guardian = Address::generate(&t.env);
    t.client().set_guardians(&user, &soroban_sdk::vec![&t.env, guardian.clone()]);
    assert_single_auth(&t, &user, "set_guardians");

    // Royalties: admin-signed.
    let treasury = Address::generate(&t.env);
    t.client().set_treasury(&t.admin, &treasury);
    assert_single_auth(&t, &t.admin, "set_treasury");

    t.client().set_template_price(&t.admin, &1u32, &100i128);
    assert_single_auth(&t, &t.admin, "set_template_price");

    // Records and payment address: owner-signed.
    t.client()
        .set_text_record(&user, &String::from_str(&t.env, "url"), &String::from_str(&t.env, "https://example.com"));
    assert_single_auth(&t, &user, "set_text_record");

    let pay = Address::generate(&t.env);
    t.client().set_payment_address(&user, &pay);
    assert_single_auth(&t, &user, "set_payment_address");

    // Leases: owner-signed.
    t.client().set_lease(&user, &100u32);
    assert_single_auth(&t, &user, "set_lease");
}

#[test]
fn test_writes_fail_without_signature() {
    let (t, user) = minted_env();
    t.env.set_auths(&[]);

    let name = String::from_str(&t.env, "nosig.folder");
    let cid = String::from_str(&t.env, VALID_CIDV0);
    let uri = String::from_str(
        &t.env,
        &(std::string::String::from("ipfs://") + VALID_CIDV0),
    );
    assert!(t
        .client()
        .try_claim_folder(&Address::generate(&t.env), &name)
        .is_err());
    assert!(t.client().try_update_portfolio(&user, &cid).is_err());
    assert!(t.client().try_set_user_template(&user, &1u32).is_err());
    assert!(t
        .client()
        .try_register_template(&t.admin, &2u32, &uri)
        .is_err());
    assert!(try_admin_change(&t, &t.admin, AdminOp::Add, &Address::generate(&t.env)).is_err());
    assert_eq!(
        t.client().get_portfolio(&user).ipfs_cid,
        String::from_str(&t.env, VALID_CIDV1_RAW)
    );
}

// ── Budgets (used by scripts/sdk-compat.sh) ─────────────────────────────────

/// Prints CPU instructions and memory bytes per entry point. Run with
/// `cargo test budget_report -- --ignored --nocapture`.
#[test]
#[ignore]
fn budget_report() {
    fn report(t: &TestEnv, entry: &str) {
        let b = t.env.cost_estimate().budget();
        std::println!(
            "BUDGET {entry} cpu={} mem={}",
            b.cpu_instruction_cost(),
            b.memory_bytes_cost()
        );
    }
    let t = uninitialized_env();
    t.client().initialize(&t.admin);
    report(&t, "initialize");
    let other = Address::generate(&t.env);
    let op_id = t
        .client()
        .queue_admin_change(&t.admin, &AdminOp::Add, &other);
    report(&t, "queue_admin_change");
    advance_past_timelock(&t);
    t.client().execute_admin_change(&t.admin, &op_id);
    report(&t, "execute_admin_change");
    let uri = String::from_str(
        &t.env,
        &(std::string::String::from("ipfs://") + VALID_CIDV0),
    );
    t.client().register_template(&t.admin, &1u32, &uri);
    report(&t, "register_template");
    let user = Address::generate(&t.env);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "budget.folder"));
    report(&t, "claim_folder");
    t.client().set_user_template(&user, &1u32);
    report(&t, "set_user_template");
    t.client()
        .mint_portfolio(&user, &1u32, &String::from_str(&t.env, VALID_CIDV0));
    report(&t, "mint_portfolio");
    t.client()
        .update_portfolio(&user, &String::from_str(&t.env, VALID_CIDV1_RAW));
    report(&t, "update_portfolio");
}
</｜｜DSML｜｜ parameter>
</｜｜DSML｜｜ invoke>
</｜｜DSML｜｜ calls>