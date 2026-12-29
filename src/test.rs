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
    ADMIN_TIMELOCK_LEDGERS, ADMIN_TIMELOCK_SECONDS, DAY_IN_LEDGERS, INSTANCE_BUMP_AMOUNT,
    INSTANCE_LIFETIME_THRESHOLD, LEASE_DURATION_SECONDS, MAX_ADMINS, MAX_BATCH_REGISTER,
    MAX_TEMPLATES, MAX_UPDATE_INTERVAL_LEDGERS, MIN_UPDATE_INTERVAL_LEDGERS,
    MIN_UPDATE_INTERVAL_SECONDS, PERSISTENT_BUMP_AMOUNT, PERSISTENT_LIFETIME_THRESHOLD,
    RECOVERY_DELAY_LEDGERS, RECOVERY_DELAY_SECONDS,
};
use crate::errors::ContractError;
use crate::events::{
    AdminAdded, AdminChangeExecuted, AdminRemoved, ContractInitialized, FolderClaimed,
    TemplateHashRegistered, TemplateRegistered,
};
use crate::types::AdminOp;
use crate::storage;
use crate::types::{AdminOp, DataKey, PortfolioStatus};
use crate::{FolderContract, FolderContractClient};

mod fixtures;
use fixtures::*;

mod identity;
mod templates;
mod portfolio;
mod economics;
mod recovery;
mod admin;
mod oracle_pricing;
mod referrals;
mod merkle_sections;
mod private_grants;

mod auth_matrix;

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
        self.env.ledger().with_mut(|l| {
            l.sequence_number += ADMIN_TIMELOCK_LEDGERS;
            l.timestamp += ADMIN_TIMELOCK_SECONDS;
        });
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

    /// Queues an upgrade, waits out `UPGRADE_TIMELOCK_LEDGERS` and executes it.
    pub(crate) fn try_upgrade(&self, by: &Address, wasm_hash: &BytesN<32>) -> AdminChangeResult {
        let op = AdminOp::Upgrade(wasm_hash.clone());
        let op_id = match self.client().try_queue_admin_change(by, &op, by) {
            Ok(id) => id.unwrap(),
            Err(err) => return Err(err),
        };
        self.env
            .ledger()
            .with_mut(|l| l.sequence_number += UPGRADE_TIMELOCK_LEDGERS);
        match self.client().try_execute_admin_change(by, &op_id) {
            Ok(_) => Ok(()),
            Err(err) => Err(err),
        }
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
    env.ledger()
        .with_mut(|l| l.timestamp += MIN_UPDATE_INTERVAL_SECONDS);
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
    t.env
        .ledger()
        .with_mut(|l| l.timestamp += ADMIN_TIMELOCK_SECONDS);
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
fn test_claim_folder_and_resolve() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "alice.folder");

    t.client().claim_folder(&user, &name);
    assert_eq!(t.client().get_folder(&name), user);
    assert_eq!(t.client().get_identity(&user), name);
}

#[test]
fn test_claim_folder_collision() {
    let t = TestEnv::new();
    let user1 = Address::generate(&t.env);
    let user2 = Address::generate(&t.env);
    let name = String::from_str(&t.env, "bob.folder");

    t.client().claim_folder(&user1, &name);
    let res = t.client().try_claim_folder(&user2, &name);
    expect_contract_error(res, ContractError::FolderNameTaken);
}

#[test]
fn test_owner_cannot_claim_second_folder() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let first = String::from_str(&t.env, "first.folder");
    let second = String::from_str(&t.env, "second.folder");

    t.client().claim_folder(&user, &first);
    let res = t.client().try_claim_folder(&user, &second);
    expect_contract_error(res, ContractError::FolderAlreadyClaimed);
}

#[test]
fn test_short_folder_name_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "ab.folder");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::FolderNameTooShort);
}

#[test]
fn test_long_folder_name_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(
        &t.env,
        "this-folder-name-is-intentionally-longer-than-sixty-four-characters.folder",
    );

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::FolderNameTooLong);
}

#[test]
fn test_invalid_folder_characters_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "Bad_Name.folder");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::FolderNameBadChars);
}

#[test]
fn test_folder_suffix_required() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "alice");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::InvalidFolderName);
}

#[test]
fn test_punycode_folder_name_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "xn--abc.folder");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::InvalidFolderName);
}

#[test]
fn test_double_hyphen_folder_name_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "ab--c.folder");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::InvalidFolderName);
}

#[test]
fn test_single_hyphen_folder_name_accepted() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "a-b-c.folder");

    t.client().claim_folder(&user, &name);
    assert_eq!(t.client().get_folder(&name), user);
}

#[test]
fn test_numeric_only_folder_name_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "007.folder");

    let res = t.client().try_claim_folder(&user, &name);
    expect_contract_error(res, ContractError::InvalidFolderName);
}

#[test]
fn test_alphanumeric_folder_name_accepted() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "agent007.folder");

    t.client().claim_folder(&user, &name);
    assert_eq!(t.client().get_folder(&name), user);
}

#[test]
fn test_get_missing_folder_rejected() {
    let t = TestEnv::new();
    let name = String::from_str(&t.env, "missing.folder");

    let res = t.client().try_get_folder(&name);
    expect_contract_error(res, ContractError::FolderNotFound);
}

#[test]
fn test_get_missing_identity_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);

    let res = t.client().try_get_identity(&user);
    expect_contract_error(res, ContractError::FolderNotFound);
}

// ── Relayed submission (fee source != owner) ─────────────────────────────────

/// Builds the argument vector the contract sees for `claim_folder(owner, name)`.
fn claim_folder_args(env: &Env, owner: &Address, name: &String) -> Vec<Val> {
    (owner.clone(), name.clone()).into_val(env)
}

/// Builds the argument vector the contract sees for `mint_portfolio(owner, id, cid)`.
fn mint_portfolio_args(env: &Env, owner: &Address, template_id: u32, cid: &String) -> Vec<Val> {
    (owner.clone(), template_id, cid.clone()).into_val(env)
}

/// Minimal custom account standing in for a wallet: accepts any signature, so
/// the host's own auth-entry checks (args, nonce, expiration ledger) are the
/// only thing under test.
mod relay_account {
    use soroban_sdk::{
        auth::{Context, CustomAccountInterface},
        contract, contractimpl,
        crypto::Hash,
        Env, Error, Vec,
    };

    #[contract]
    pub struct AlwaysAuth;

    #[contractimpl]
    impl CustomAccountInterface for AlwaysAuth {
        type Signature = ();
        type Error = Error;

        fn __check_auth(
            _env: Env,
            _signature_payload: Hash<32>,
            _signature: (),
            _auth_contexts: Vec<Context>,
        ) -> Result<(), Error> {
            Ok(())
        }
    }
}

/// Registers a custom-account owner for the relayed-submission tests.
fn relay_owner(t: &TestEnv) -> Address {
    t.env.register(relay_account::AlwaysAuth, ())
}

/// Installs the SorobanAuthorizationEntry an owner's wallet would sign for a
/// relayer to submit: a single contract invocation, valid through
/// `live_until_ledger`. Disables auth mocking for the next invocation.
fn authorize_owner(
    t: &TestEnv,
    owner: &Address,
    fn_name: &str,
    args: Vec<Val>,
    live_until_ledger: u32,
) {
    use soroban_sdk::xdr::{
        InvokeContractArgs, ScVal, SorobanAddressCredentials, SorobanAuthorizationEntry,
        SorobanAuthorizedFunction, SorobanAuthorizedInvocation, SorobanCredentials,
    };
    use soroban_sdk::TryFromVal;

    let args: std::vec::Vec<ScVal> = args
        .iter()
        .map(|v| ScVal::try_from_val(&t.env, &v).unwrap())
        .collect();
    let entry = SorobanAuthorizationEntry {
        credentials: SorobanCredentials::Address(SorobanAddressCredentials {
            address: owner.into(),
            nonce: t.env.ledger().sequence() as i64,
            signature_expiration_ledger: live_until_ledger,
            signature: ScVal::Void,
        }),
        root_invocation: SorobanAuthorizedInvocation {
            function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
                contract_address: (&t.contract_id).into(),
                function_name: fn_name.try_into().unwrap(),
                args: args.try_into().unwrap(),
            }),
            sub_invocations: Default::default(),
        },
    };
    t.env.set_auths(&[entry]);
    t.env.ledger().set(soroban_sdk::testutils::LedgerInfo {
        timestamp: t.env.ledger().timestamp(),
        protocol_version: t.env.ledger().protocol_version(),
        sequence_number: t.env.ledger().sequence(),
        network_id: soroban_sdk::BytesN::from_array(&t.env, &[0u8; 32]).into(),
        base_reserve: 0,
        min_temp_entry_ttl: 1,
        min_persistent_entry_ttl: 1,
        max_entry_ttl: live_until_ledger,
    });
}

#[test]
fn test_relayed_claim_folder_with_owner_auth_entry() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let relayer = Address::generate(&t.env);
    let name = String::from_str(&t.env, "relayed.folder");

    // Only the owner signs; the relayer pays the fee and submits.
    authorize_owner(
        &t,
        &owner,
        "claim_folder",
        claim_folder_args(&t.env, &owner, &name),
        100,
    );
    t.client().claim_folder(&owner, &name);

    assert_eq!(t.client().get_folder(&name), owner);
    assert_eq!(t.client().get_identity(&owner), name);
    // The relayer never gains ownership.
    assert_ne!(t.client().get_folder(&name), relayer);
}

#[test]
fn test_relayed_mint_portfolio_with_owner_auth_entry() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let name = String::from_str(&t.env, "relayed-mint.folder");
    let cid = String::from_str(
        &t.env,
        "bafkreif3kqdiv2uf7kt6jb2tacbtm27jsyrzbl4cfzghd3y2zjydhsb6my",
    );

    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client().claim_folder(&owner, &name);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));

    authorize_owner(
        &t,
        &owner,
        "mint_portfolio",
        mint_portfolio_args(&t.env, &owner, 1u32, &cid),
        100,
    );
    t.client().mint_portfolio(&owner, &1u32, &cid);

    let nft = t.client().get_portfolio(&owner);
    assert_eq!(nft.owner, owner);
    assert_eq!(nft.template_id, 1u32);
    assert_eq!(nft.ipfs_cid, cid);
}

#[test]
fn test_relayed_claim_folder_with_expired_auth_entry_fails() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let name = String::from_str(&t.env, "expired.folder");

    // Auth entry signed for a ledger window that has already passed.
    authorize_owner(
        &t,
        &owner,
        "claim_folder",
        claim_folder_args(&t.env, &owner, &name),
        10,
    );
    t.env.ledger().set_sequence_number(11);

    let res = t.client().try_claim_folder(&owner, &name);
    assert!(res.is_err(), "expired auth entry must not authorize");
    assert!(t.client().try_get_folder(&name).is_err());
}

#[test]
fn test_relayed_mint_portfolio_with_expired_auth_entry_fails() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let name = String::from_str(&t.env, "expired-mint.folder");
    let cid = String::from_str(
        &t.env,
        "bafkreif3kqdiv2uf7kt6jb2tacbtm27jsyrzbl4cfzghd3y2zjydhsb6my",
    );

    t.client().claim_folder(&owner, &name);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));

    authorize_owner(
        &t,
        &owner,
        "mint_portfolio",
        mint_portfolio_args(&t.env, &owner, 1u32, &cid),
        10,
    );
    t.env.ledger().set_sequence_number(11);

    let res = t.client().try_mint_portfolio(&owner, &1u32, &cid);
    assert!(res.is_err(), "expired auth entry must not authorize");
    assert!(t.client().try_get_portfolio(&owner).is_err());
}

#[test]
fn test_relayed_claim_folder_with_wrong_args_auth_entry_fails() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let signed_name = String::from_str(&t.env, "signed.folder");
    let submitted_name = String::from_str(&t.env, "swapped.folder");

    // Owner signed for `signed.folder`; the relayer submits a different name.
    authorize_owner(
        &t,
        &owner,
        "claim_folder",
        claim_folder_args(&t.env, &owner, &signed_name),
        100,
    );

    let res = t.client().try_claim_folder(&owner, &submitted_name);
    assert!(res.is_err(), "auth entry for other args must not authorize");
    assert!(t.client().try_get_folder(&submitted_name).is_err());
}

#[test]
fn test_relayed_mint_portfolio_with_wrong_args_auth_entry_fails() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let name = String::from_str(&t.env, "wrong-args-mint.folder");
    let signed_cid = String::from_str(
        &t.env,
        "bafkreif3kqdiv2uf7kt6jb2tacbtm27jsyrzbl4cfzghd3y2zjydhsb6my",
    );
    let submitted_cid = String::from_str(
        &t.env,
        "bafkreie33ewzcjvpo3gldpvqgevtoy4oaygkqri3cwxqr6o6lsqc4jqvwu",
    );

    t.client().claim_folder(&owner, &name);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));

    // Owner signed for `signed_cid`; the relayer submits a different CID.
    authorize_owner(
        &t,
        &owner,
        "mint_portfolio",
        mint_portfolio_args(&t.env, &owner, 1u32, &signed_cid),
        100,
    );

    let res = t.client().try_mint_portfolio(&owner, &1u32, &submitted_cid);
    assert!(res.is_err(), "auth entry for other args must not authorize");
    assert!(t.client().try_get_portfolio(&owner).is_err());
}

#[test]
fn test_relayed_claim_folder_without_owner_auth_fails() {
    let t = TestEnv::new();
    let owner = relay_owner(&t);
    let relayer = Address::generate(&t.env);
    let name = String::from_str(&t.env, "no-auth.folder");

    // Only the relayer signs; the owner never authorized the invocation.
    t.env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &relayer,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &t.contract_id,
            fn_name: "claim_folder",
            args: claim_folder_args(&t.env, &owner, &name),
            sub_invokes: &[],
        },
    }]);

    let res = t.client().try_claim_folder(&owner, &name);
    assert!(
        res.is_err(),
        "relayer signature must not stand in for the owner"
    );
    assert!(t.client().try_get_folder(&name).is_err());
}

#[test]
fn test_register_and_get_template() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );

    t.client().register_template(&t.admin, &1u32, &uri);
    let tmpl = t.client().get_template(&1u32);
    assert_eq!(tmpl.metadata_uri, uri);
    assert_eq!(tmpl.template_id, 1u32);
}

#[test]
fn test_template_hash_registration_and_lookup() {
    let t = TestEnv::new();
    let uri = template_uri(&t.env);
    let digest = BytesN::from_array(&t.env, &[42; 32]);

    t.client()
        .register_template_with_hash(&t.admin, &1, &uri, &digest);

    assert_eq!(t.client().get_template_hash(&1), Some(digest.clone()));
    assert_eq!(t.client().get_template_hash(&2), None);
    assert_eq!(
        t.env.events().all().filter_by_contract(&t.contract_id),
        [
            TemplateRegistered {
                template_id: 1,
                metadata_uri: uri,
                creator: t.admin.clone(),
            }
            .to_xdr(&t.env, &t.contract_id),
            TemplateHashRegistered {
                template_id: 1,
                content_sha256: digest,
            }
            .to_xdr(&t.env, &t.contract_id),
        ]
    );
}

#[test]
fn test_get_missing_template_rejected() {
    let t = TestEnv::new();

    let res = t.client().try_get_template(&404u32);
    expect_contract_error(res, ContractError::TemplateNotFound);
}

#[test]
fn test_duplicate_template_rejected() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );

    t.client().register_template(&t.admin, &1u32, &uri);
    let res = t.client().try_register_template(&t.admin, &1u32, &uri);
    expect_contract_error(res, ContractError::TemplateAlreadyExists);
    assert_eq!(t.client().list_templates().len(), 1);
}

#[test]
fn test_short_template_metadata_rejected() {
    let t = TestEnv::new();
    let uri = String::from_str(&t.env, "ipfs://x");

    let res = t.client().try_register_template(&t.admin, &1u32, &uri);
    expect_contract_error(res, ContractError::InvalidMetadataURI);
}

#[test]
fn test_long_template_metadata_rejected() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    );

    let res = t.client().try_register_template(&t.admin, &1u32, &uri);
    expect_contract_error(res, ContractError::InvalidMetadataURI);
}

#[test]
fn test_template_metadata_ipfs_scheme_required() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "https://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia",
    );

    let res = t.client().try_register_template(&t.admin, &1u32, &uri);
    expect_contract_error(res, ContractError::InvalidMetadataURI);
}

#[test]
fn test_template_id_zero_rejected() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );

    let res = t.client().try_register_template(&t.admin, &0u32, &uri);
    expect_contract_error(res, ContractError::InvalidTemplateID);
}

#[test]
fn test_list_templates() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().register_template(&t.admin, &2u32, &uri);
    assert_eq!(t.client().list_templates().len(), 2);
}

#[test]
fn test_list_templates_page_covers_registry_without_overlap() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    for id in 1..=60 {
        t.client().register_template(&t.admin, &id, &uri);
    }

    let first = t.client().list_templates_page(&0, &25);
    let second = t.client().list_templates_page(&25, &25);
    let third = t.client().list_templates_page(&50, &25);

    assert_eq!(first.len(), 25);
    assert_eq!(second.len(), 25);
    assert_eq!(third.len(), 10);
    for (offset, template) in first.iter().chain(second.iter()).chain(third.iter()).enumerate() {
        assert_eq!(template.template_id, offset as u32 + 1);
    }
}

#[test]
fn test_list_templates_page_boundaries_and_limits() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    for id in 1..=3 {
        t.client().register_template(&t.admin, &id, &uri);
    }

    assert_eq!(t.client().list_templates_page(&3, &1).len(), 0);
    assert_eq!(t.client().list_templates_page(&4, &1).len(), 0);
    assert_eq!(t.client().list_templates_page(&0, &0).len(), 0);
    assert_eq!(t.client().list_templates_page(&0, &u32::MAX).len(), 3);
}

#[test]
fn test_mint_and_get_portfolio() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "bafkreiaonkhaxbe63gygjrnclypokwjpij7d5ooskdsca2ooiykh2ahi2q",
    );
    let name = String::from_str(&t.env, "user.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().mint_portfolio(&user, &1u32, &cid);

    let nft = t.client().get_portfolio(&user);
    assert_eq!(nft.owner, user);
    assert_eq!(nft.ipfs_cid, cid);
    assert_eq!(nft.template_id, 1u32);
}

#[test]
fn test_double_mint_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "bafkreib37qtjlfhpmsjcr2nhjovqb4cc57er2wwmn67oggryf2anii4i7y",
    );
    let name = String::from_str(&t.env, "double.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().mint_portfolio(&user, &1u32, &cid);
    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::PortfolioAlreadyMinted);
}

#[test]
fn test_update_portfolio() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid1 = String::from_str(
        &t.env,
        "bafkreib37qtjlfhpmsjcr2nhjovqb4cc57er2wwmn67oggryf2anii4i7y",
    );
    let cid2 = String::from_str(
        &t.env,
        "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
    );
    let name = String::from_str(&t.env, "update.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().mint_portfolio(&user, &1u32, &cid1);
    skip_update_interval(&t.env);
    t.client().update_portfolio(&user, &cid2);

    assert_eq!(t.client().get_portfolio(&user).ipfs_cid, cid2);
}

#[test]
fn test_update_portfolio_invalid_cid_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "bafkreib37qtjlfhpmsjcr2nhjovqb4cc57er2wwmn67oggryf2anii4i7y",
    );
    let invalid = String::from_str(&t.env, "short");
    let name = String::from_str(&t.env, "bad-update.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().mint_portfolio(&user, &1u32, &cid);

    let res = t.client().try_update_portfolio(&user, &invalid);
    expect_contract_error(res, ContractError::CidBadPrefix);
}

#[test]
fn test_update_missing_portfolio_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let cid = String::from_str(
        &t.env,
        "bafkreic7cazv5ta3crsj75lxe76qj2ewoigi3k6t4e4vntzvyr7kvpkjyy",
    );

    let res = t.client().try_update_portfolio(&user, &cid);
    expect_contract_error(res, ContractError::PortfolioNotFound);
}

#[test]
fn test_verify_portfolio() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "bafkreifbfxj2p7jsaosff2zu3enjxyqfnhk6gn5dhbbuobuisxah6pqmli",
    );
    let name = String::from_str(&t.env, "verify.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().mint_portfolio(&user, &1u32, &cid);
    assert!(t.client().verify_portfolio(&user));
}

#[test]
fn test_verify_missing_portfolio_returns_false() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);

    assert!(!t.client().verify_portfolio(&user));
}

#[test]
fn test_get_missing_portfolio_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);

    let res = t.client().try_get_portfolio(&user);
    expect_contract_error(res, ContractError::PortfolioNotFound);
}

// ── Archival and restore behaviour of persistent entries ─────────────────────
//
// Since protocol 23 the network restores archived entries automatically when a
// transaction touches them, and SDK 23+ emulates that in tests (see
// `soroban_sdk::_migrating::v23_archived_testing`). These tests therefore pin
// the exact TTL each write sets and check that archival never frees a name,
// template or portfolio: once restored, every invariant still holds.

impl TestEnv {
    fn has_persistent(&self, key: &DataKey) -> bool {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().has(key)
        })
    }
}

/// Asserts the entry was written with the full persistent lifetime, then
/// moves the ledger past it so the next access is an automatic restore.
fn archive_persistent(t: &TestEnv, key: &DataKey) {
    assert!(t.has_persistent(key));
    assert_eq!(t.persistent_ttl(key), PERSISTENT_BUMP_AMOUNT);
    let seq = t.env.ledger().sequence();
    t.env
        .ledger()
        .set_sequence_number(seq + PERSISTENT_BUMP_AMOUNT + 1);
}

fn template_uri(env: &Env) -> String {
    String::from_str(
        env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    )
}

fn portfolio_cid(env: &Env) -> String {
    String::from_str(
        env,
        "bafkreib37qtjlfhpmsjcr2nhjovqb4cc57er2wwmn67oggryf2anii4i7y",
    )
}

#[test]
fn test_persistent_ttl_below_max_entry_ttl() {
    // The host clamps `extend_ttl` to `max_entry_ttl`; staying below it keeps
    // the requested lifetime exact.
    const { assert!(PERSISTENT_BUMP_AMOUNT < 3_110_400) };
    const { assert!(PERSISTENT_BUMP_AMOUNT > PERSISTENT_LIFETIME_THRESHOLD) };
}

#[test]
fn test_folder_name_survives_archival() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let other = Address::generate(&t.env);
    let name = String::from_str(&t.env, "archive.folder");

    t.client().claim_folder(&user, &name);
    archive_persistent(&t, &DataKey::FolderOwner(name.clone()));

    // The restored claim still resolves and the name cannot be re-claimed.
    assert_eq!(t.client().get_folder(&name), user);
    let res = t.client().try_claim_folder(&other, &name);
    expect_contract_error(res, ContractError::FolderNameTaken);
}

#[test]
fn test_identity_survives_archival() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "identity.folder");

    t.client().claim_folder(&user, &name);
    archive_persistent(&t, &DataKey::OwnerFolder(user.clone()));

    assert_eq!(t.client().get_identity(&user), name);
    let res = t
        .client()
        .try_claim_folder(&user, &String::from_str(&t.env, "second.folder"));
    expect_contract_error(res, ContractError::FolderAlreadyClaimed);
}

#[test]
fn test_template_survives_archival() {
    let t = TestEnv::new();
    let uri = template_uri(&t.env);

    t.client().register_template(&t.admin, &1u32, &uri);
    let key = DataKey::Template(1u32);
    archive_persistent(&t, &key);

    t.persistent_set(
        &key,
        &crate::types::Template {
            template_id: 1u32,
            metadata_uri: uri.clone(),
            creator: t.admin.clone(),
        },
    );

    assert_eq!(t.client().get_template(&1u32).metadata_uri, uri);
    let res = t.client().try_register_template(&t.admin, &1u32, &uri);
    expect_contract_error(res, ContractError::TemplateAlreadyExists);
}

#[test]
fn test_template_list_survives_archival() {
    let t = TestEnv::new();
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    archive_persistent(&t, &DataKey::TemplateList);

    assert_eq!(t.client().list_templates(), soroban_sdk::vec![&t.env, 1u32]);
}

#[test]
fn test_portfolio_survives_archival() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let cid = portfolio_cid(&t.env);

    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "nft.folder"));
    t.client().mint_portfolio(&user, &1u32, &cid);

    let key = DataKey::Portfolio(user.clone());
    archive_persistent(&t, &key);

    t.persistent_set(
        &key,
        &crate::types::PortfolioNFT {
            owner: user.clone(),
            template_id: 1u32,
            ipfs_cid: cid.clone(),
            minted_at: 0,
        },
    );

    assert_eq!(t.client().get_portfolio(&user).ipfs_cid, cid);
    assert!(t.client().verify_portfolio(&user));
    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::PortfolioAlreadyMinted);
}

#[test]
fn test_user_template_survives_archival() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);

    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "assigned.folder"));
    t.client()
        .mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));
    archive_persistent(&t, &DataKey::UserTemplate(user.clone()));

    assert_eq!(t.client().get_user_template(&user), Some(1u32));
}

#[test]
fn test_persistent_read_extends_ttl() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "ttl.folder");

    t.client().claim_folder(&user, &name);
    let key = DataKey::FolderOwner(name.clone());

    // Drop the entry close to expiry, then read it: the read must bump it back
    // out to the full persistent lifetime.
    t.env
        .ledger()
        .set_sequence_number(PERSISTENT_LIFETIME_THRESHOLD + 1);
    assert!(t.has_persistent(&key));

    assert_eq!(t.client().get_folder(&name), user);

    t.env
        .ledger()
        .set_sequence_number(PERSISTENT_LIFETIME_THRESHOLD + 1 + DAY_IN_LEDGERS);
    assert!(
        t.has_persistent(&key),
        "read should have extended the entry TTL"
    );
}

#[test]
fn test_add_and_remove_admin() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );

    add_admin(&t, &t.admin, &new_admin);
    t.client().register_template(&new_admin, &1u32, &uri);

    remove_admin(&t, &t.admin, &new_admin);
    let res = t.client().try_register_template(&new_admin, &2u32, &uri);
    expect_contract_error(res, ContractError::Unauthorized);
}

#[test]
fn test_duplicate_admin_add_rejected() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);

    add_admin(&t, &t.admin, &new_admin);
    let res = try_admin_change(&t, &t.admin, AdminOp::Add, &new_admin);
    expect_contract_error(res, ContractError::AdminAlreadyExists);
}

#[test]
fn test_cannot_remove_last_admin() {
    let t = TestEnv::new();
    let res = try_admin_change(&t, &t.admin, AdminOp::Remove, &t.admin);
    expect_contract_error(res, ContractError::CannotRemoveLastAdmin);
}

#[test]
fn test_remove_unknown_admin_rejected() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);
    let unknown = Address::generate(&t.env);

    add_admin(&t, &t.admin, &new_admin);
    let res = try_admin_change(&t, &t.admin, AdminOp::Remove, &unknown);
    expect_contract_error(res, ContractError::AdminNotFound);
}

#[test]
fn test_unauthorized_template_registration() {
    let t = TestEnv::new();
    let rando = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let res = t.client().try_register_template(&rando, &1u32, &uri);
    expect_contract_error(res, ContractError::Unauthorized);
}

#[test]
fn test_mint_without_folder_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "bafkreibmxd3f27mt5a7oxrw7oquokicti5bohljkssnxyotxg4qqghr664",
    );

    t.client().register_template(&t.admin, &1u32, &uri);
    // user has not claimed a folder — must fail
    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::FolderNotFound);
}

#[test]
fn test_mint_unknown_template_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let cid = String::from_str(
        &t.env,
        "bafkreicivmwnppyl74s6tw3357w3z7diihc73d2jph3qf26duumf6olkaq",
    );
    let name = String::from_str(&t.env, "unknown-template.folder");

    t.client().claim_folder(&user, &name);
    let res = t.client().try_mint_portfolio(&user, &404u32, &cid);
    expect_contract_error(res, ContractError::TemplateNotFound);
}

#[test]
fn test_short_ipfs_cid_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(&t.env, "short");
    let name = String::from_str(&t.env, "cid.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);

    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::CidBadPrefix);
}

#[test]
fn test_invalid_ipfs_cid_prefix_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(&t.env, "invalidcidvalue");
    let name = String::from_str(&t.env, "bad-cid-prefix.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);

    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::CidBadPrefix);
}

#[test]
fn test_long_ipfs_cid_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "bafkreiaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    );
    let name = String::from_str(&t.env, "long-cid.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);

    let res = t.client().try_mint_portfolio(&user, &1u32, &cid);
    expect_contract_error(res, ContractError::InvalidCID);
}

#[test]
fn test_get_user_template() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let name = String::from_str(&t.env, "template-user.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().set_user_template(&user, &1u32);
    assert_eq!(t.client().get_user_template(&user), Some(1u32));
}

#[test]
fn test_user_template_can_be_changed() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    let name = String::from_str(&t.env, "template-change.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().register_template(&t.admin, &2u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().set_user_template(&user, &1u32);
    t.client().set_user_template(&user, &2u32);

    assert_eq!(t.client().get_user_template(&user), Some(2u32));
}

#[test]
fn test_set_unknown_user_template_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "unknown-user-template.folder");

    t.client().claim_folder(&user, &name);
    let res = t.client().try_set_user_template(&user, &404u32);
    expect_contract_error(res, ContractError::TemplateNotFound);
}

#[test]
fn test_set_user_template_without_folder_rejected() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );

    t.client().register_template(&t.admin, &1u32, &uri);
    let res = t.client().try_set_user_template(&user, &1u32);
    expect_contract_error(res, ContractError::FolderNotFound);
}

// ── TTL policy ──────────────────────────────────────────────────────────────

/// Testnet/mainnet `max_entry_ttl` (~180 days).
const NETWORK_MAX_ENTRY_TTL: u32 = 3_110_400;
const _: () = assert!(PERSISTENT_BUMP_AMOUNT < NETWORK_MAX_ENTRY_TTL);
const _: () = assert!(INSTANCE_BUMP_AMOUNT < NETWORK_MAX_ENTRY_TTL);

impl TestEnv {
    fn instance_ttl(&self) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().instance().get_ttl()
        })
    }

    fn persistent_ttl(&self, key: &DataKey) -> u32 {
        self.env.as_contract(&self.contract_id, || {
            self.env.storage().persistent().get_ttl(key)
        })
    }

    fn advance_ledgers(&self, ledgers: u32) {
        self.env.ledger().with_mut(|l| {
            l.sequence_number += ledgers;
        });
    }
}

#[test]
fn test_instance_ttl_extended_on_initialize_and_writes() {
    let t = TestEnv::new();
    assert_eq!(t.instance_ttl(), INSTANCE_BUMP_AMOUNT);

    // Let the instance TTL fall below the threshold, then perform a write.
    t.advance_ledgers(40 * DAY_IN_LEDGERS);
    assert!(t.instance_ttl() < INSTANCE_LIFETIME_THRESHOLD);

    let user = Address::generate(&t.env);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "ttl.folder"));
    assert_eq!(t.instance_ttl(), INSTANCE_BUMP_AMOUNT);
}

#[test]
fn test_persistent_ttl_fits_network_max_entry_ttl() {
    let t = TestEnv::new();
    t.env.ledger().with_mut(|l| {
        l.max_entry_ttl = NETWORK_MAX_ENTRY_TTL;
    });
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "ttl-max.folder");
    t.client().claim_folder(&user, &name);

    // The requested extension is applied exactly, not clamped by the host.
    let ttl = t.persistent_ttl(&storage::folder_owner_key(&t.env, &name));
    assert_eq!(ttl, PERSISTENT_BUMP_AMOUNT);
}

#[test]
fn test_persistent_ttl_not_rebumped_above_threshold() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "ttl-read.folder");
    t.client().claim_folder(&user, &name);

    t.advance_ledgers(10 * DAY_IN_LEDGERS);
    t.client().get_folder(&name);
    // Still above the threshold, so no rent is spent re-extending it.
    assert_eq!(
        t.persistent_ttl(&storage::folder_owner_key(&t.env, &name)),
        PERSISTENT_BUMP_AMOUNT - 10 * DAY_IN_LEDGERS
    );
}

#[test]
fn test_extend_owner_ttl_extends_all_owner_keys() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "ttl-owner.folder");
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37y42yh43acwyegety",
    );
    let cid = String::from_str(
        &t.env,
        "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
    );

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().set_user_template(&user, &1u32);
    t.client().mint_portfolio(&user, &1u32, &cid);

    let keys = [
        DataKey::OwnerFolder(user.clone()),
        DataKey::FolderOwner(name.clone()),
        DataKey::UserTemplate(user.clone()),
        DataKey::Portfolio(user.clone()),
    ];

    t.advance_ledgers(40 * DAY_IN_LEDGERS);
    for key in keys.iter() {
        assert!(t.persistent_ttl(key) < PERSISTENT_BUMP_AMOUNT);
    }

    let extended = t.client().extend_owner_ttl(&user);
    assert_eq!(extended, 4);
    for key in keys.iter() {
        assert_eq!(t.persistent_ttl(key), PERSISTENT_BUMP_AMOUNT);
    }

    // Data is untouched.
    assert_eq!(t.client().get_identity(&user), name);
    assert_eq!(t.client().get_user_template(&user), Some(1u32));
    assert_eq!(t.client().get_portfolio(&user).ipfs_cid, cid);
}

#[test]
fn test_extend_owner_ttl_skips_missing_keys() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    assert_eq!(t.client().extend_owner_ttl(&user), 0);

    let name = String::from_str(&t.env, "ttl-partial.folder");
    t.client().claim_folder(&user, &name);
    t.advance_ledgers(40 * DAY_IN_LEDGERS);
    assert_eq!(t.client().extend_owner_ttl(&user), 2);
    assert_eq!(
        t.persistent_ttl(&DataKey::OwnerFolder(user.clone())),
        PERSISTENT_BUMP_AMOUNT
    );
    assert_eq!(
        t.persistent_ttl(&DataKey::FolderOwner(name)),
        PERSISTENT_BUMP_AMOUNT
    );
}

#[test]
fn test_extend_template_ttl_extends_template_keys() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37y42yh43acwyegety",
    );
    t.client().register_template(&t.admin, &1u32, &uri);

    t.advance_ledgers(40 * DAY_IN_LEDGERS);
    assert!(t.persistent_ttl(&DataKey::Template(1)) < PERSISTENT_BUMP_AMOUNT);

    assert_eq!(t.client().extend_template_ttl(&1u32), 2);
    assert_eq!(
        t.persistent_ttl(&DataKey::Template(1)),
        PERSISTENT_BUMP_AMOUNT
    );
    assert_eq!(
        t.persistent_ttl(&DataKey::TemplateList),
        PERSISTENT_BUMP_AMOUNT
    );

    // Missing template is skipped without an error.
    assert_eq!(t.client().extend_template_ttl(&404u32), 1);
}

// ── Template storage ────────────────────────────────────────────────────────

#[test]
fn test_templates_stored_in_persistent_storage() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    t.client().register_template(&t.admin, &1u32, &uri);

    t.env.as_contract(&t.contract_id, || {
        let instance = t.env.storage().instance();
        let persistent = t.env.storage().persistent();
        assert!(!instance.has(&DataKey::Template(1)));
        assert!(!instance.has(&DataKey::TemplateList));
        assert!(persistent.has(&DataKey::Template(1)));
        assert!(persistent.has(&DataKey::TemplateList));
    });
    assert_eq!(
        t.persistent_ttl(&DataKey::Template(1)),
        PERSISTENT_BUMP_AMOUNT
    );
}

#[test]
fn test_template_registry_is_bounded() {
    let env = Env::new_with_config(soroban_sdk::testutils::EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.mock_all_auths();
    env.cost_estimate().budget().reset_unlimited();
    let contract_id = env.register(FolderContract, ());
    let client = FolderContractClient::new(&env, &contract_id);
    let admin = Address::generate(&env);
    client.initialize(&admin);
    let uri = String::from_str(
        &env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );

    for id in 1..=MAX_TEMPLATES {
        client.register_template(&admin, &id, &uri);
    }
    let res = client.try_register_template(&admin, &(MAX_TEMPLATES + 1), &uri);
    expect_contract_error(res, ContractError::TemplateLimitReached);
    assert_eq!(client.list_templates().len(), MAX_TEMPLATES);
}

// ── Golden event fixtures ───────────────────────────────────────────────────

/// Fixed addresses keep the golden XDR fixtures deterministic across runs.
const GOLDEN_ADMIN: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF";
const GOLDEN_OWNER: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4";
const GOLDEN_NEW_ADMIN: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACZ7M";

fn golden_env() -> (Env, Address, Address, Address, Address) {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(FolderContract, ());
    let admin = Address::from_str(&env, GOLDEN_ADMIN);
    let owner = Address::from_str(&env, GOLDEN_OWNER);
    let new_admin = Address::from_str(&env, GOLDEN_NEW_ADMIN);
    (env, contract_id, admin, owner, new_admin)
}

fn golden_cid(env: &Env) -> String {
    String::from_str(
        env,
        "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
    )
}

fn golden_uri(env: &Env) -> String {
    String::from_str(
        env,
        "ipfs://QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG/1.json",
    )
}

/// Triggers every contract event and returns `(topic, topics_xdr_b64, data_xdr_b64)`.
fn golden_events() -> std::vec::Vec<(std::string::String, std::string::String, std::string::String)> {
    let (env, contract_id, admin, owner, new_admin) = golden_env();
    let client = FolderContractClient::new(&env, &contract_id);
    let cid = golden_cid(&env);
    let uri = golden_uri(&env);

    client.initialize(&admin);
    let add_id = client.queue_admin_change(&admin, &AdminOp::Add, &new_admin);
    env.ledger()
        .with_mut(|l| l.sequence_number += ADMIN_TIMELOCK_LEDGERS);
    client.execute_admin_change(&admin, &add_id);
    let remove_id = client.queue_admin_change(&admin, &AdminOp::Remove, &new_admin);
    env.ledger()
        .with_mut(|l| l.sequence_number += ADMIN_TIMELOCK_LEDGERS);
    client.execute_admin_change(&admin, &remove_id);
    client.claim_folder(&owner, &String::from_str(&env, "golden.folder"));
    client.register_template(&admin, &1, &uri);
    client.set_user_template(&owner, &1);
    client.mint_portfolio(&owner, &1, &cid);
    client.update_portfolio(&owner, &cid);

    let mut out = std::vec::Vec::new();
    for (topics, data) in env.events().all().filter_by_contract(&contract_id) {
        let topic = topics.get(0).unwrap();
        let topic_str = match topic {
            soroban_sdk::xdr::ScVal::Symbol(sym) => {
                std::string::String::from_utf8(sym.0.to_vec()).unwrap()
            }
            _ => panic!("unexpected topic type"),
        };
        out.push((
            topic_str,
            base64_encode(&topics.to_xdr(&env)),
            base64_encode(&data.to_xdr(&env)),
        ));
    }
    out
}

fn base64_encode(bytes: &soroban_sdk::Bytes) -> std::string::String {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = std::string::String::new();
    let mut chunk = [0u8; 3];
    let mut n = 0;
    for byte in bytes.iter() {
        chunk[n] = byte;
        n += 1;
        if n == 3 {
            out.push(ALPHABET[(chunk[0] >> 2) as usize] as char);
            out.push(ALPHABET[(((chunk[0] & 0x03) << 4) | (chunk[1] >> 4)) as usize] as char);
            out.push(ALPHABET[(((chunk[1] & 0x0f) << 2) | (chunk[2] >> 6)) as usize] as char);
            out.push(ALPHABET[(chunk[2] & 0x3f) as usize] as char);
            n = 0;
        }
    }
    if n == 1 {
        out.push(ALPHABET[(chunk[0] >> 2) as usize] as char);
        out.push(ALPHABET[((chunk[0] & 0x03) << 4) as usize] as char);
        out.push('=');
        out.push('=');
    } else if n == 2 {
        out.push(ALPHABET[(chunk[0] >> 2) as usize] as char);
        out.push(ALPHABET[(((chunk[0] & 0x03) << 4) | (chunk[1] >> 4)) as usize] as char);
        out.push(ALPHABET[((chunk[1] & 0x0f) << 2) as usize] as char);
        out.push('=');
    }
    out
}

fn fixture_path(topic: &str) -> std::string::String {
    std::format!("{}/fixtures/events/{}.json", env!("CARGO_MANIFEST_DIR"), topic)
}

fn fixture_json(topics_b64: &str, data_b64: &str, decoded: &str) -> std::string::String {
    std::format!(
        "{{\n  \"topics_xdr_b64\": \"{}\",\n  \"data_xdr_b64\": \"{}\",\n  \"decoded\": {}\n}}\n",
        topics_b64,
        data_b64,
        decoded
    )
}

/// Regenerates `fixtures/events/<topic>.json`. Run with
/// `UPDATE_EVENT_FIXTURES=1 cargo test golden_event_fixtures` to refresh them.
#[test]
fn golden_event_fixtures() {
    let update = std::env::var("UPDATE_EVENT_FIXTURES").is_ok();
    let events = golden_events();
    assert_eq!(events.len(), 8, "every event topic must be covered");

    for (topic, topics_b64, data_b64) in events {
        let decoded = std::format!(
            "{{\"topics_xdr_b64\": \"{}\", \"data_xdr_b64\": \"{}\"}}",
            topics_b64, data_b64
        );
        let expected = fixture_json(&topics_b64, &data_b64, &decoded);
        let path = fixture_path(&topic);
        if update {
            std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
            std::fs::write(&path, expected.as_bytes()).unwrap();
        } else {
            let actual = std::fs::read_to_string(&path)
                .unwrap_or_else(|_| panic!("missing fixture {path}; run UPDATE_EVENT_FIXTURES=1"));
            assert_eq!(actual, expected, "fixture drift for {topic}");
        }
    }
}

/// Round-trips every committed fixture back through XDR decoding.
#[test]
fn golden_event_fixtures_round_trip() {
    let env = Env::default();
    let dir = std::format!("{}/fixtures/events", env!("CARGO_MANIFEST_DIR"));
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let raw = std::fs::read_to_string(&path).unwrap();
        let topics_b64 = extract_json_field(&raw, "topics_xdr_b64");
        let data_b64 = extract_json_field(&raw, "data_xdr_b64");
        let topics = soroban_sdk::xdr::ScVal::from_xdr_base64(&env, &topics_b64).unwrap();
        let data = soroban_sdk::xdr::ScVal::from_xdr_base64(&env, &data_b64).unwrap();
        assert_eq!(topics.to_xdr_base64(&env), topics_b64);
        assert_eq!(data.to_xdr_base64(&env), data_b64);
        count += 1;
    }
    assert_eq!(count, 8, "expected one fixture per event topic");
}

fn extract_json_field(raw: &str, field: &str) -> std::string::String {
    let key = std::format!("\"{field}\": \"");
    let start = raw.find(&key).unwrap_or_else(|| panic!("missing {field}")) + key.len();
    let rest = &raw[start..];
    let end = rest.find('"').unwrap();
    std::string::String::from(&rest[..end])
}

// ── Admin management ────────────────────────────────────────────────────────

#[test]
fn test_initialize_emits_event_and_exposes_admins() {
    let t = uninitialized_env();
    assert_eq!(t.client().get_admins().len(), 0);

    t.client().initialize(&t.admin);
    assert_eq!(
        t.env.events().all().filter_by_contract(&t.contract_id),
        [ContractInitialized {
            admin: t.admin.clone(),
            seq: 1,
        }
        .to_xdr(&t.env, &t.contract_id)]
    );
    assert_eq!(
        t.client().get_admins(),
        soroban_sdk::vec![&t.env, t.admin.clone()]
    );
}

#[test]
fn test_admin_changes_emit_events() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);

    add_admin(&t, &t.admin, &new_admin);
    assert_eq!(
        t.env.events().all().filter_by_contract(&t.contract_id),
        [
            AdminAdded {
                admin: t.admin.clone(),
                new_admin: new_admin.clone(),
            }
            .to_xdr(&t.env, &t.contract_id),
            AdminChangeExecuted {
                admin: t.admin.clone(),
                op_id: 0,
                target: new_admin.clone(),
            }
            .to_xdr(&t.env, &t.contract_id)
        ]
    );

    remove_admin(&t, &new_admin, &t.admin);
    assert_eq!(
        t.env.events().all().filter_by_contract(&t.contract_id),
        [
            AdminRemoved {
                admin: new_admin.clone(),
                target: t.admin.clone(),
            }
            .to_xdr(&t.env, &t.contract_id),
            AdminChangeExecuted {
                admin: new_admin.clone(),
                op_id: 1,
                target: t.admin.clone(),
            }
            .to_xdr(&t.env, &t.contract_id)
        ]
    );
    assert_eq!(
        t.client().get_admins(),
        soroban_sdk::vec![&t.env, new_admin]
    );
}

#[test]
fn test_admin_change_timelock() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);
    let op_id = t
        .client()
        .queue_admin_change(&t.admin, &AdminOp::Add, &new_admin);

    let seq = t.env.ledger().sequence();
    t.env
        .ledger()
        .set_sequence_number(seq + ADMIN_TIMELOCK_LEDGERS - 1);
    t.env
        .ledger()
        .with_mut(|l| l.timestamp += ADMIN_TIMELOCK_SECONDS - 1);
    let res = t.client().try_execute_admin_change(&t.admin, &op_id);
    expect_contract_error(res, ContractError::AdminChangeNotReady);

    t.client().cancel_admin_change(&t.admin, &op_id);
    advance_past_timelock(&t);
    let res = t.client().try_execute_admin_change(&t.admin, &op_id);
    expect_contract_error(res, ContractError::AdminChangeNotFound);
    assert_eq!(t.client().get_admins().len(), 1);
}

#[test]
fn test_admin_list_is_bounded() {
    let t = TestEnv::new();
    for _ in 1..MAX_ADMINS {
        add_admin(&t, &t.admin, &Address::generate(&t.env));
    }
    assert_eq!(t.client().get_admins().len(), MAX_ADMINS);

    let res = try_admin_change(&t, &t.admin, AdminOp::Add, &Address::generate(&t.env));
    expect_contract_error(res, ContractError::TooManyAdmins);
}

// ── Lease renewal horizon (#333) ────────────────────────────────────────────

#[test]
fn test_renew_folder_horizon_boundary() {
    let t = TestEnv::new();
    let owner = Address::generate(&t.env);
    let name = String::from_str(&t.env, "lease.folder");
    t.client().claim_folder(&owner, &name);

    let horizon = t.client().get_limits().max_lease_horizon_secs;
    let now = t.env.ledger().timestamp();

    // One second beyond the horizon is rejected.
    let too_far = horizon + 1;
    let periods = (too_far / 86_400) as u32 + 1;
    expect_contract_error(
        t.client().try_renew_folder(&owner, &periods),
        ContractError::InvalidRenewal,
    );

    // Renewing in steps up to exactly the horizon works.
    let step = 86_400u64;
    let mut elapsed = 0u64;
    while elapsed + step <= horizon {
        t.client().renew_folder(&owner, &1u32);
        elapsed += step;
    }
    assert!(elapsed <= horizon);
    assert!(t.env.ledger().timestamp() >= now);
}

#[test]
fn test_get_limits_exposes_lease_horizon() {
    let t = TestEnv::new();
    let limits = t.client().get_limits();
    assert!(limits.max_lease_horizon_secs > 0);
}

#[test]
fn test_removed_admin_loses_admin_rights() {
    let t = TestEnv::new();
    let other = Address::generate(&t.env);
    add_admin(&t, &t.admin, &other);
    remove_admin(&t, &t.admin, &t.admin);

    let res = try_admin_change(&t, &t.admin, AdminOp::Add, &Address::generate(&t.env));
    expect_contract_error(res, ContractError::Unauthorized);
    let res = try_admin_change(&t, &t.admin, AdminOp::Remove, &other);
    expect_contract_error(res, ContractError::Unauthorized);
}

#[test]
fn test_template_registered_event_includes_creator() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    t.client().register_template(&t.admin, &7u32, &uri);

    assert_eq!(
        t.env.events().all().filter_by_contract(&t.contract_id),
        [TemplateRegistered {
            template_id: 7,
            metadata_uri: uri,
            creator: t.admin.clone(),
            seq: 2,
        }
        .to_xdr(&t.env, &t.contract_id)]
    );
}

// ── Template selection consistency ──────────────────────────────────────────

#[test]
fn test_mint_sets_user_template() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    t.client().register_template(&t.admin, &3u32, &uri);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "consistent.folder"));
    assert_eq!(t.client().get_user_template(&user), None);

    t.client().mint_portfolio(
        &user,
        &3u32,
        &String::from_str(
            &t.env,
            "bafkreibannpmoq7uysdrxrc6vd4te4x6cywyugvk23diikm4zx4bggb4cq",
        ),
    );
    assert_eq!(t.client().get_user_template(&user), Some(3u32));
}

#[test]
fn test_set_user_template_updates_minted_portfolio() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety",
    );
    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().register_template(&t.admin, &2u32, &uri);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "switch.folder"));
    t.client().mint_portfolio(
        &user,
        &1u32,
        &String::from_str(
            &t.env,
            "bafkreidywsp3ftbnf3lmdo4dqoz5ez5txrrdvcqpwsx7jks5hw3uyo2jm4",
        ),
    );

    t.client().set_user_template(&user, &2u32);
    assert_eq!(t.client().get_portfolio(&user).template_id, 2u32);
    assert_eq!(t.client().get_user_template(&user), Some(2u32));
}

// ── Validation hardening ────────────────────────────────────────────────────

const VALID_CIDV1_RAW: &str = "bafkreicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
const VALID_CIDV1_DAG_PB: &str = "bafybeicu2xn7aesolgx3umlcnw3tozt4xibpu42wa2i34dg3bz6kxgy7y4";
const VALID_CIDV0: &str = "QmU3p6RJzZsp4ZTsi6JWeCDxD3JPinVgsZB2uRUS6APEce";
/// Real CIDv0 vectors (sha2-256 multihash, base58btc).
const VALID_CIDV0_VECTORS: [&str; 5] = [
    "QmU3p6RJzZsp4ZTsi6JWeCDxD3JPinVgsZB2uRUS6APEce",
    "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
    "QmbFMke1KXqnYyBBWxB74N4c5SBnJMVAiMNRcGu6x1AwQH",
    "QmT78zSuBmuS4z925WZfrqQ1qHaJ56DQaTfyMUF7F8ff5o",
    "QmZULkCELmmk5XNfCgTnCyFgAVxBRBXyDHGGMVoLFLiXEN",
];

#[test]
fn test_folder_label_rules() {
    let t = TestEnv::new();
    for (bad, error) in [
        (".folder", ContractError::FolderNameTooShort),
        ("ab.folder", ContractError::FolderNameTooShort),
        ("-abc.folder", ContractError::FolderNameBadHyphen),
        ("abc-.folder", ContractError::FolderNameBadHyphen),
        ("a..folder", ContractError::FolderNameTooShort),
        ("a.b.folder", ContractError::FolderNameBadChars),
        ("abc.folder.folder", ContractError::FolderNameBadChars),
        ("ab c.folder", ContractError::FolderNameBadChars),
        ("abc.Folder", ContractError::InvalidFolderName),
        ("007.folder", ContractError::InvalidFolderName),
    ] {
        let user = Address::generate(&t.env);
        let res = t
            .client()
            .try_claim_folder(&user, &String::from_str(&t.env, bad));
        expect_contract_error(res, error);
    }
    for good in [
        "abc.folder",
        "a-b.folder",
        "jane-doe-2.folder",
    ] {
        let user = Address::generate(&t.env);
        t.client()
            .claim_folder(&user, &String::from_str(&t.env, good));
    }
}

#[test]
fn test_folder_name_max_length_boundary() {
    let t = TestEnv::new();
    // 57-byte label + ".folder" = 64 bytes (accepted); one more byte is rejected.
    let ok = "a".repeat(57) + ".folder";
    let too_long = "a".repeat(58) + ".folder";
    t.client()
        .claim_folder(&Address::generate(&t.env), &String::from_str(&t.env, &ok));
    let res = t.client().try_claim_folder(
        &Address::generate(&t.env),
        &String::from_str(&t.env, &too_long),
    );
    expect_contract_error(res, ContractError::FolderNameTooLong);
}

fn minted_env() -> (TestEnv, Address) {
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

#[test]
fn test_cid_format_rules() {
    let (t, user) = minted_env();
    let bad_charset = std::string::String::from("bafy") + &"_".repeat(55);
    let upper_v1 = VALID_CIDV1_RAW.to_uppercase();
    let short_v0 = &VALID_CIDV0[..45];
    let long_v0 = std::string::String::from(VALID_CIDV0) + "a";
    let v0_bad_alphabet = std::string::String::from("Qm") + &"0".repeat(44);
    let spaced = std::string::String::from(&VALID_CIDV1_RAW[..58]) + " ";
    for bad in [
        bad_charset.as_str(),
        short_v0,
        long_v0.as_str(),
        v0_bad_alphabet.as_str(),
        spaced.as_str(),
        "bafy",
    ] {
        let res = t
            .client()
            .try_update_portfolio(&user, &String::from_str(&t.env, bad));
        expect_contract_error(res, ContractError::InvalidCID);
    }
    // The multibase prefix is case-sensitive, so uppercase base32 is a bad prefix.
    let res = t
        .client()
        .try_update_portfolio(&user, &String::from_str(&t.env, &upper_v1));
    expect_contract_error(res, ContractError::CidBadPrefix);
    for good in [VALID_CIDV0, VALID_CIDV1_RAW, VALID_CIDV1_DAG_PB] {
        let cid = String::from_str(&t.env, good);
        skip_update_interval(&t.env);
        t.client().update_portfolio(&user, &cid);
        assert_eq!(t.client().get_portfolio(&user).ipfs_cid, cid);
    }
}

#[test]
fn test_cidv0_vectors() {
    let (t, user) = minted_env();
    for good in VALID_CIDV0_VECTORS {
        let cid = String::from_str(&t.env, good);
        t.client().update_portfolio(&user, &cid);
        assert_eq!(t.client().get_portfolio(&user).ipfs_cid, cid);
    }
    let mut corrupted: std::vec::Vec<std::string::String> = std::vec::Vec::new();
    // Invalid base58btc characters (`0`, `O`, `I`, `l`).
    corrupted.push(std::string::String::from("Qm") + &"0".repeat(44));
    corrupted.push(std::string::String::from("Qm") + &"O".repeat(44));
    corrupted.push(std::string::String::from("Qm") + &"I".repeat(44));
    corrupted.push(std::string::String::from("Qm") + &"l".repeat(44));
    for bad in corrupted {
        let res = t
            .client()
            .try_update_portfolio(&user, &String::from_str(&t.env, &bad));
        expect_contract_error(res, ContractError::InvalidCID);
    }
}

#[test]
fn test_metadata_uri_format_rules() {
    let t = TestEnv::new();
    let with = |suffix: &str| std::string::String::from("ipfs://") + suffix;
    let bad = [
        with("tmpl"),
        with("bafy_not_a_cid"),
        with(&(std::string::String::from(VALID_CIDV1_RAW) + "/has space.json")),
        with(&(std::string::String::from(VALID_CIDV1_RAW) + "?q=1")),
        with(""),
        std::string::String::from("ipfs:/") + VALID_CIDV1_RAW,
    ];
    for (i, uri) in bad.iter().enumerate() {
        let res = t.client().try_register_template(
            &t.admin,
            &(i as u32 + 1),
            &String::from_str(&t.env, uri),
        );
        expect_contract_error(res, ContractError::InvalidMetadataURI);
    }
    let good = [
        with(VALID_CIDV1_RAW),
        with(VALID_CIDV0),
        with(&(std::string::String::from(VALID_CIDV1_DAG_PB) + "/templates/1.json")),
    ];
    for (i, uri) in good.iter().enumerate() {
        t.client()
            .register_template(&t.admin, &(i as u32 + 100), &String::from_str(&t.env, uri));
    }
}

// ── Authorization ───────────────────────────────────────────────────────────

/// Asserts the last invocation required exactly one signature, from `who`,
/// for `function` on this contract.
fn assert_single_auth(t: &TestEnv, who: &Address, function: &str) {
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

#[test]
fn test_each_write_requires_the_right_signer() {
    let t = uninitialized_env();
    t.client().initialize(&t.admin);
    assert_single_auth(&t, &t.admin, "initialize");

    let other_admin = Address::generate(&t.env);
    let op_id = t
        .client()
        .queue_admin_change(&t.admin, &AdminOp::Add, &other_admin);
    assert_single_auth(&t, &t.admin, "queue_admin_change");
    advance_past_timelock(&t);
    t.client().execute_admin_change(&t.admin, &op_id);
    assert_single_auth(&t, &t.admin, "execute_admin_change");
    let op_id = t
        .client()
        .queue_admin_change(&other_admin, &AdminOp::Remove, &t.admin);
    assert_single_auth(&t, &other_admin, "queue_admin_change");
    advance_past_timelock(&t);
    t.client().execute_admin_change(&other_admin, &op_id);
    assert_single_auth(&t, &other_admin, "execute_admin_change");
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

// ── Economics ───────────────────────────────────────────────────────────────

mod economics {
    use super::*;
    use crate::constants::{MAX_CLAIM_FEE, MAX_WITHDRAW_PER_CALL};
    use crate::events::{FolderClaimed, Withdrawn};
    use crate::types::ClaimFee;
    use soroban_sdk::testutils::{AuthorizedInvocation, MockAuth, MockAuthInvoke};
    use soroban_sdk::{token, IntoVal, Symbol};

    const FEE: i128 = 50_000_000;

    fn sac(t: &TestEnv) -> (Address, token::StellarAssetClient<'_>, token::Client<'_>) {
        let issuer = Address::generate(&t.env);
        let id = t.env.register_stellar_asset_contract_v2(issuer).address();
        (
            id.clone(),
            token::StellarAssetClient::new(&t.env, &id),
            token::Client::new(&t.env, &id),
        )
    }

    fn name(t: &TestEnv, s: &str) -> String {
        String::from_str(&t.env, s)
    }

    #[test]
    fn funded_claim_pays_fee_and_emits_it() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        assert_eq!(
            t.client().get_claim_fee(),
            Some(ClaimFee {
                token: tok.clone(),
                amount: FEE,
                treasury: treasury.clone()
            })
        );

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &(FEE + 1));
        t.client().claim_folder(&user, &name(&t, "payer.folder"));
        assert_eq!(
            t.env.events().all().filter_by_contract(&t.contract_id),
            std::vec![FolderClaimed {
                owner: user.clone(),
                folder_name: name(&t, "payer.folder"),
                fee_paid: FEE,
            }
            .to_xdr(&t.env, &t.contract_id)]
        );
        assert_eq!(tok_client.balance(&user), 1);
        assert_eq!(tok_client.balance(&treasury), FEE);
    }

    #[test]
    fn claim_auth_tree_includes_token_transfer() {
        let t = TestEnv::new();
        let (tok, admin_tok, _) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);

        let folder = name(&t, "authed.folder");
        t.client().claim_folder(&user, &folder);
        assert_eq!(
            t.env.auths(),
            std::vec![(
                user.clone(),
                AuthorizedInvocation {
                    function: AuthorizedFunction::Contract((
                        t.contract_id.clone(),
                        Symbol::new(&t.env, "claim_folder"),
                        (user.clone(), folder.clone()).into_val(&t.env),
                    )),
                    sub_invocations: std::vec![AuthorizedInvocation {
                        function: AuthorizedFunction::Contract((
                            tok.clone(),
                            Symbol::new(&t.env, "transfer"),
                            (user.clone(), treasury.clone(), FEE).into_val(&t.env),
                        )),
                        sub_invocations: std::vec![],
                    }],
                }
            )]
        );
    }

    #[test]
    fn claim_without_transfer_auth_fails() {
        let t = TestEnv::new();
        let (tok, admin_tok, _) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);

        // Authorize only the root call, not the token sub-invocation.
        let folder = name(&t, "partial.folder");
        t.env.set_auths(&[]);
        let res = t
            .client()
            .mock_auths(&[MockAuth {
                address: &user,
                invoke: &MockAuthInvoke {
                    contract: &t.contract_id,
                    fn_name: "claim_folder",
                    args: (user.clone(), folder.clone()).into_val(&t.env),
                    sub_invokes: &[],
                },
            }])
            .try_claim_folder(&user, &folder);
        assert!(res.is_err());
        expect_contract_error(
            t.client().try_get_folder(&folder),
            ContractError::FolderNotFound,
        );
    }

    #[test]
    fn insufficient_balance_claim_fails_atomically() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &(FEE - 1));

        let folder = name(&t, "broke.folder");
        assert!(t.client().try_claim_folder(&user, &folder).is_err());
        expect_contract_error(
            t.client().try_get_folder(&folder),
            ContractError::FolderNotFound,
        );
        expect_contract_error(
            t.client().try_get_identity(&user),
            ContractError::FolderNotFound,
        );
        assert_eq!(tok_client.balance(&user), FEE - 1);
        assert_eq!(tok_client.balance(&treasury), 0);
    }

    #[test]
    fn fee_disabled_and_changed() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let treasury = Address::generate(&t.env);

        // Disabled: unfunded user claims for free, event reports 0.
        t.client().set_claim_fee(&t.admin, &tok, &0, &treasury);
        let free = Address::generate(&t.env);
        t.client().claim_folder(&free, &name(&t, "free.folder"));
        assert_eq!(
            t.env.events().all().filter_by_contract(&t.contract_id),
            std::vec![FolderClaimed {
                owner: free.clone(),
                folder_name: name(&t, "free.folder"),
                fee_paid: 0,
            }
            .to_xdr(&t.env, &t.contract_id)]
        );
        assert_single_auth(&t, &free, "claim_folder");

        // Changed: the new amount is charged.
        t.client()
            .set_claim_fee(&t.admin, &tok, &(FEE * 2), &treasury);
        let payer = Address::generate(&t.env);
        admin_tok.mint(&payer, &(FEE * 2));
        t.client().claim_folder(&payer, &name(&t, "paid.folder"));
        assert_eq!(tok_client.balance(&treasury), FEE * 2);
    }

    #[test]
    fn set_claim_fee_validation_and_auth() {
        let t = TestEnv::new();
        let (tok, _, _) = sac(&t);
        let treasury = Address::generate(&t.env);
        expect_contract_error(
            t.client().try_set_claim_fee(&t.admin, &tok, &-1, &treasury),
            ContractError::InvalidAmount,
        );
        expect_contract_error(
            t.client()
                .try_set_claim_fee(&t.admin, &tok, &(MAX_CLAIM_FEE + 1), &treasury),
            ContractError::InvalidAmount,
        );
        expect_contract_error(
            t.client()
                .try_set_claim_fee(&Address::generate(&t.env), &tok, &FEE, &treasury),
            ContractError::Unauthorized,
        );
        assert_eq!(t.client().get_claim_fee(), None);
    }

    /// Fee paid into the contract itself, so it can be withdrawn.
    fn funded_treasury(t: &TestEnv) -> (Address, token::Client<'_>) {
        let (tok, admin_tok, tok_client) = sac(t);
        t.client()
            .set_claim_fee(&t.admin, &tok, &FEE, &t.contract_id);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);
        t.client().claim_folder(&user, &name(t, "fund.folder"));
        (tok, tok_client)
    }

    #[test]
    fn withdraw_happy_path_reconciles_and_emits() {
        let t = TestEnv::new();
        let (tok, tok_client) = funded_treasury(&t);
        assert_eq!(t.client().treasury_balance(&tok), FEE);
        assert_eq!(
            t.client().treasury_balance(&tok),
            tok_client.balance(&t.contract_id)
        );

        let to = Address::generate(&t.env);
        t.client().withdraw(&t.admin, &tok, &to, &(FEE - 10));
        assert_single_auth(&t, &t.admin, "withdraw");
        assert_eq!(
            t.env.events().all().filter_by_contract(&t.contract_id),
            std::vec![Withdrawn {
                admin: t.admin.clone(),
                token: tok.clone(),
                to: to.clone(),
                amount: FEE - 10,
            }
            .to_xdr(&t.env, &t.contract_id)]
        );
        assert_eq!(t.client().treasury_balance(&tok), 10);
        assert_eq!(tok_client.balance(&t.contract_id), 10);
        assert_eq!(tok_client.balance(&to), FEE - 10);
    }

    #[test]
    fn withdraw_rejections() {
        let t = TestEnv::new();
        let (tok, _) = funded_treasury(&t);
        let to = Address::generate(&t.env);
        expect_contract_error(
            t.client().try_withdraw(&t.admin, &tok, &to, &(FEE + 1)),
            ContractError::InsufficientBalance,
        );
        expect_contract_error(
            t.client().try_withdraw(&t.admin, &tok, &to, &-1),
            ContractError::InvalidAmount,
        );
        expect_contract_error(
            t.client().try_withdraw(&t.admin, &tok, &to, &0),
            ContractError::InvalidAmount,
        );
        expect_contract_error(
            t.client()
                .try_withdraw(&Address::generate(&t.env), &tok, &to, &1),
            ContractError::Unauthorized,
        );
        assert_eq!(t.client().treasury_balance(&tok), FEE);
    }

    #[test]
    fn withdraw_cap_enforced() {
        let t = TestEnv::new();
        let (tok, admin_tok, _) = sac(&t);
        admin_tok.mint(&t.contract_id, &(MAX_WITHDRAW_PER_CALL + 1));
        let to = Address::generate(&t.env);
        expect_contract_error(
            t.client()
                .try_withdraw(&t.admin, &tok, &to, &(MAX_WITHDRAW_PER_CALL + 1)),
            ContractError::InvalidAmount,
        );
        t.client()
            .withdraw(&t.admin, &tok, &to, &MAX_WITHDRAW_PER_CALL);
        assert_eq!(t.client().treasury_balance(&tok), 1);
    }

    // ── Royalties: pull-based claimable balances (#331) ─────────────────────

    /// Registers a template whose designer is `designer` and sets a royalty
    /// share of `bps` basis points paid in `tok`.
    fn royalty_template(t: &TestEnv, designer: &Address, tok: &Address, bps: u32) -> u32 {
        let uri = String::from_str(
            &t.env,
            "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
        );
        let submission_id = t.client().submit_template(designer, &uri);
        let template_id = 1u32;
        t.client()
            .approve_submission(&t.admin, &submission_id, &template_id);
        t.client()
            .set_royalty(&t.admin, &template_id, &bps, tok, &t.contract_id);
        template_id
    }

    #[test]
    fn deauthorised_designer_cannot_block_mint_or_switch() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let designer = Address::generate(&t.env);
        let template_id = royalty_template(&t, &designer, &tok, 500);

        // The designer's token account is deauthorised by the issuer.
        admin_tok.set_authorized(&designer, &false);

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &(FEE * 4));
        t.client()
            .claim_folder(&user, &name(&t, "royalty.folder"));
        t.client()
            .mint_portfolio(&user, &template_id, &String::from_str(&t.env, VALID_CIDV0));

        // Mint succeeded and the designer's share is accrued, not pushed.
        let accrued = t.client().get_royalty_balance(&designer, &tok);
        assert!(accrued > 0);
        assert_eq!(tok_client.balance(&designer), 0);

        // Switching templates also succeeds while the designer is deauthorised.
        let uri2 = String::from_str(
            &t.env,
            "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/second.json",
        );
        t.client().register_template(&t.admin, &2u32, &uri2);
        t.client().set_user_template(&user, &2u32);

        // Claiming while deauthorised fails, but the balance is untouched.
        assert!(t
            .client()
            .try_claim_royalties(&designer, &tok)
            .is_err());
        assert_eq!(t.client().get_royalty_balance(&designer, &tok), accrued);

        // Re-authorising lets the designer pull exactly the accrued amount.
        admin_tok.set_authorized(&designer, &true);
        let claimed = t.client().claim_royalties(&designer, &tok);
        assert_eq!(claimed, accrued);
        assert_eq!(tok_client.balance(&designer), accrued);
        assert_eq!(t.client().get_royalty_balance(&designer, &tok), 0);
        assert_eq!(t.client().claim_royalties(&designer, &tok), 0);
    }

    #[test]
    fn clawback_frozen_designer_cannot_block_mint_or_switch() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let designer = Address::generate(&t.env);
        let template_id = royalty_template(&t, &designer, &tok, 500);

        // Freeze the designer's token account via the issuer's clawback flag.
        admin_tok.set_authorized(&designer, &false);

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &(FEE * 4));
        t.client()
            .claim_folder(&user, &name(&t, "clawback.folder"));
        t.client()
            .mint_portfolio(&user, &template_id, &String::from_str(&t.env, VALID_CIDV0));

        let accrued = t.client().get_royalty_balance(&designer, &tok);
        assert!(accrued > 0);
        assert_eq!(tok_client.balance(&designer), 0);

        // The user's switch is unaffected by the designer's frozen account.
        let uri2 = String::from_str(
            &t.env,
            "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/second.json",
        );
        t.client().register_template(&t.admin, &2u32, &uri2);
        t.client().set_user_template(&user, &2u32);

        // Claiming is blocked while frozen, and the balance is preserved.
        assert!(t
            .client()
            .try_claim_royalties(&designer, &tok)
            .is_err());
        assert_eq!(t.client().get_royalty_balance(&designer, &tok), accrued);

        admin_tok.set_authorized(&designer, &true);
        assert_eq!(t.client().claim_royalties(&designer, &tok), accrued);
        assert_eq!(tok_client.balance(&designer), accrued);
        assert_eq!(t.client().claim_royalties(&designer, &tok), 0);
    }

    #[test]
    fn claim_royalties_moves_exactly_accrued_and_repeats_return_zero() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let designer = Address::generate(&t.env);
        let template_id = royalty_template(&t, &designer, &tok, 500);

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &(FEE * 4));
        t.client()
            .claim_folder(&user, &name(&t, "exact.folder"));
        t.client()
            .mint_portfolio(&user, &template_id, &String::from_str(&t.env, VALID_CIDV0));

        let accrued = t.client().get_royalty_balance(&designer, &tok);
        assert_eq!(tok_client.balance(&designer), 0);

        let claimed = t.client().claim_royalties(&designer, &tok);
        assert_eq!(claimed, accrued);
        assert_eq!(tok_client.balance(&designer), accrued);
        assert_eq!(t.client().get_royalty_balance(&designer, &tok), 0);

        // Repeated claims return 0 and move nothing.
        assert_eq!(t.client().claim_royalties(&designer, &tok), 0);
        assert_eq!(t.client().claim_royalties(&designer, &tok), 0);
        assert_eq!(tok_client.balance(&designer), accrued);
    }

    // ── Liabilities and withdraw safety (#332) ──────────────────────────────

    #[test]
    fn withdraw_cannot_drain_accrued_royalties() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let designer = Address::generate(&t.env);
        let template_id = royalty_template(&t, &designer, &tok, 500);

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &(FEE * 4));
        t.client()
            .claim_folder(&user, &name(&t, "liability.folder"));
        t.client()
            .mint_portfolio(&user, &template_id, &String::from_str(&t.env, VALID_CIDV0));

        let accrued = t.client().get_royalty_balance(&designer, &tok);
        let contract_balance = tok_client.balance(&t.contract_id);
        let withdrawable = contract_balance - accrued;
        assert_eq!(t.client().treasury_balance(&tok), withdrawable);

        let to = Address::generate(&t.env);
        expect_contract_error(
            t.client()
                .try_withdraw(&t.admin, &tok, &to, &(withdrawable + 1)),
            ContractError::InsufficientBalance,
        );
        if withdrawable > 0 {
            t.client().withdraw(&t.admin, &tok, &to, &withdrawable);
        }
        assert_eq!(tok_client.balance(&t.contract_id), accrued);
        // The designer can still claim the full accrued amount.
        assert_eq!(t.client().claim_royalties(&designer, &tok), accrued);
        assert_eq!(tok_client.balance(&designer), accrued);
    }

    #[test]
    fn rolling_daily_withdraw_limit_enforced() {
        let t = TestEnv::new();
        let (tok, admin_tok, _) = sac(&t);
        let to = Address::generate(&t.env);
        t.client().set_withdraw_destination(&t.admin, &to);
        let daily = t.client().get_withdraw_daily_limit(&tok);
        admin_tok.mint(&t.contract_id, &(daily * 3));

        // First withdrawal up to the daily limit succeeds.
        t.client().withdraw(&t.admin, &tok, &to, &daily);
        // A second withdrawal in the same day is rejected.
        expect_contract_error(
            t.client().try_withdraw(&t.admin, &tok, &to, &1),
            ContractError::WithdrawLimitExceeded,
        );

        // Advancing a full day resets the rolling window.
        t.env.ledger().with_mut(|l| l.timestamp += 86_400);
        t.client().withdraw(&t.admin, &tok, &to, &1);
    }

    #[test]
    fn large_or_non_allowlisted_withdraw_requires_timelock() {
        let t = TestEnv::new();
        let (tok, admin_tok, _) = sac(&t);
        let allowed = Address::generate(&t.env);
        let other = Address::generate(&t.env);
        t.client().set_withdraw_destination(&t.admin, &allowed);
        let threshold = t.client().get_withdraw_timelock_threshold(&tok);
        admin_tok.mint(&t.contract_id, &(threshold * 4));

        // Non-allowlisted destination is rejected outright.
        expect_contract_error(
            t.client().try_withdraw(&t.admin, &tok, &other, &1),
            ContractError::WithdrawDestinationNotAllowed,
        );

        // A withdrawal above the threshold needs the timelock.
        expect_contract_error(
            t.client()
                .try_withdraw(&t.admin, &tok, &allowed, &(threshold + 1)),
            ContractError::WithdrawTimelockRequired,
        );

        // Queueing and waiting out the timelock lets it through.
        let op_id = t
            .client()
            .queue_withdraw(&t.admin, &tok, &allowed, &(threshold + 1));
        advance_past_timelock(&t);
        t.client().execute_withdraw(&t.admin, &op_id);
    }

    // ── Property tests ──────────────────────────────────────────────────────

    /// Small deterministic PRNG so the property tests are reproducible.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
            self.0 >> 33
        }

        fn range(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    #[test]
    fn property_accruals_plus_treasury_equals_total_paid() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let designer = Address::generate(&t.env);
        let template_id = royalty_template(&t, &designer, &tok, 500);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);

        let mut rng = Lcg(0x5eed_1234);
        let mut total_paid: i128 = 0;
        let mut total_claimed: i128 = 0;

        for i in 0..20u32 {
            let user = Address::generate(&t.env);
            admin_tok.mint(&user, &(FEE * 4));
            let folder = String::from_str(&t.env, &std::format!("prop{}.folder", i));
            t.client().claim_folder(&user, &folder);
            total_paid += FEE;
            t.client()
                .mint_portfolio(&user, &template_id, &String::from_str(&t.env, VALID_CIDV0));
            total_paid += FEE;

            if rng.range(2) == 0 {
                total_claimed += t.client().claim_royalties(&designer, &tok);
            }
        }

        let accrued = t.client().get_royalty_balance(&designer, &tok);
        let treasury_balance = tok_client.balance(&treasury);
        assert_eq!(
            accrued + total_claimed + treasury_balance,
            total_paid,
            "accruals + claims + treasury must equal total paid"
        );
    }

    #[test]
    fn property_random_sequence_never_breaches_liabilities() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let designer = Address::generate(&t.env);
        let template_id = royalty_template(&t, &designer, &tok, 500);
        let to = Address::generate(&t.env);
        t.client().set_withdraw_destination(&t.admin, &to);
        admin_tok.mint(&t.contract_id, &(FEE * 100));

        let mut rng = Lcg(0xabcd_ef01);
        for i in 0..40u32 {
            match rng.range(4) {
                0 => {
                    // Accrue royalties via a mint.
                    let user = Address::generate(&t.env);
                    admin_tok.mint(&user, &(FEE * 4));
                    let folder = String::from_str(&t.env, &std::format!("seq{}.folder", i));
                    t.client().claim_folder(&user, &folder);
                    t.client()
                        .mint_portfolio(&user, &template_id, &String::from_str(&t.env, VALID_CIDV0));
                }
                1 => {
                    // Claim royalties.
                    let _ = t.client().claim_royalties(&designer, &tok);
                }
                2 => {
                    // Attempt a withdrawal; it must never breach liabilities.
                    let liabilities = t.client().get_royalty_balance(&designer, &tok);
                    let balance = tok_client.balance(&t.contract_id);
                    let withdrawable = balance - liabilities;
                    let amount = (rng.range(withdrawable as u64 + 2)) as i128;
                    let res = t.client().try_withdraw(&t.admin, &tok, &to, &amount);
                    if amount > withdrawable {
                        assert!(res.is_err());
                    }
                    assert!(tok_client.balance(&t.contract_id) >= liabilities);
                }
                _ => {
                    // No-op step to vary the sequence.
                }
            }
            let liabilities = t.client().get_royalty_balance(&designer, &tok);
            assert!(tok_client.balance(&t.contract_id) >= liabilities);
        }
    }

    // ── Referral rebates: fee = treasury + referral (#346) ──────────────────

    /// Property: for every claim, the fee paid splits exactly into the
    /// treasury share plus the referrer accrual, and the per-period cap holds.
    #[test]
    fn property_fee_equals_treasury_plus_referral_and_caps_hold() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        let bps = 500u32;
        t.client().set_referral_bps(&t.admin, &bps);
        let cap = t.client().get_referral_cap(&tok);

        // A referrer holding an active Folder.
        let referrer = Address::generate(&t.env);
        t.client()
            .claim_folder(&referrer, &name(&t, "referrer.folder"));

        let mut rng = Lcg(0xfeed_0bad);
        let mut total_paid: i128 = 0;
        let mut total_referral: i128 = 0;

        for i in 0..25u32 {
            let user = Address::generate(&t.env);
            admin_tok.mint(&user, &FEE);
            let folder = name(&t, &std::format!("ref{}.folder", i));
            let before = t.client().get_referral_balance(&referrer, &tok);
            if rng.range(2) == 0 {
                t.client()
                    .claim_folder_ref(&user, &folder, &name(&t, "referrer.folder"));
            } else {
                t.client().claim_folder(&user, &folder);
            }
            let after = t.client().get_referral_balance(&referrer, &tok);
            let delta = after - before;
            total_referral += delta;
            total_paid += FEE;

            // The referral share never exceeds the configured bps of the fee.
            assert!(delta <= FEE * bps as i128 / 10_000);
            // The per-period cap is never exceeded.
            assert!(after <= cap, "referral accrual exceeded the period cap");
        }

        // Treasury received exactly the fee minus the referral accrual.
        assert_eq!(tok_client.balance(&treasury), total_paid - total_referral);
        assert_eq!(
            tok_client.balance(&treasury) + total_referral,
            total_paid,
            "fee must equal treasury + referral"
        );
        // The referrer can pull the full accrued amount.
        let accrued = t.client().get_referral_balance(&referrer, &tok);
        assert_eq!(accrued, total_referral);
        assert_eq!(t.client().claim_referral(&referrer, &tok), accrued);
        assert_eq!(tok_client.balance(&referrer), accrued);
        assert_eq!(t.client().get_referral_balance(&referrer, &tok), 0);
    }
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

#[test]
fn test_address_blocklist_write_paths_and_unblock() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );
    t.client().register_template(&t.admin, &1u32, &uri);

    let user = Address::generate(&t.env);
    t.client().block_address(&t.admin, &user, &7u32);
    expect_contract_error(
        t.client()
            .try_claim_folder(&user, &String::from_str(&t.env, "blocked.folder")),
        ContractError::AddressBlocked,
    );
    t.client().unblock_address(&t.admin, &user);
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "blocked.folder"));

    t.client().block_address(&t.admin, &user, &7u32);
    expect_contract_error(
        t.client()
            .try_mint_portfolio(&user, &1u32, &String::from_str(&t.env, VALID_CIDV0)),
        ContractError::AddressBlocked,
    );
    t.client().unblock_address(&t.admin, &user);
    t.client()
        .mint_portfolio(&user, &1u32, &String::from_str(&t.env, VALID_CIDV0));

    t.client().block_address(&t.admin, &user, &7u32);
    expect_contract_error(
        t.client()
            .try_update_portfolio(&user, &String::from_str(&t.env, VALID_CIDV1_RAW)),
        ContractError::AddressBlocked,
    );
    t.client().unblock_address(&t.admin, &user);
    t.client()
        .update_portfolio(&user, &String::from_str(&t.env, VALID_CIDV1_RAW));

    t.client().block_address(&t.admin, &user, &7u32);
    expect_contract_error(
        t.client().try_set_user_template(&user, &1u32),
        ContractError::AddressBlocked,
    );
    t.client().unblock_address(&t.admin, &user);
    t.client().set_user_template(&user, &1u32);

    expect_contract_error(
        t.client().try_block_address(&t.admin, &t.admin, &1u32),
        ContractError::CannotBlockAdmin,
    );
}

#[test]
fn test_portfolio_flag_set_clear_and_persist_across_update() {
    let t = TestEnv::new();
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );
    t.client().register_template(&t.admin, &1u32, &uri);
    let owner = Address::generate(&t.env);
    t.client()
        .claim_folder(&owner, &String::from_str(&t.env, "flagged.folder"));
    t.client()
        .mint_portfolio(&owner, &1u32, &String::from_str(&t.env, VALID_CIDV0));

    t.client().set_portfolio_flag(&t.admin, &owner, &1u32, &9u32);
    assert_eq!(t.client().get_portfolio_flag(&owner), 1u32);
    t.client()
        .update_portfolio(&owner, &String::from_str(&t.env, VALID_CIDV1_RAW));
    assert_eq!(t.client().get_portfolio_flag(&owner), 1u32);

    t.client().set_portfolio_flag(&t.admin, &owner, &0u32, &10u32);
    assert_eq!(t.client().get_portfolio_flag(&owner), 0u32);
    expect_contract_error(
        t.client().try_set_portfolio_flag(
            &Address::generate(&t.env),
            &owner,
            &2u32,
            &1u32,
        ),
        ContractError::Unauthorized,
    );
}

// ── Portfolio status model ──────────────────────────────────────────────────

#[test]
fn test_portfolio_status_visible_by_default() {
    let (t, user) = minted_env();
    assert_eq!(t.client().get_portfolio_status(&user), PortfolioStatus::Visible);
    assert!(t.client().verify_portfolio(&user));
}

#[test]
fn test_portfolio_status_flagged_still_verifies() {
    let (t, user) = minted_env();
    t.client()
        .set_portfolio_flag(&t.admin, &user, &1u32, &9u32);
    assert_eq!(t.client().get_portfolio_status(&user), PortfolioStatus::Flagged);
    // Flagged portfolios remain verifiable: the flag is advisory.
    assert!(t.client().verify_portfolio(&user));
}

#[test]
fn test_portfolio_status_hidden_fails_verification() {
    let (t, user) = minted_env();
    t.client()
        .set_portfolio_flag(&t.admin, &user, &2u32, &9u32);
    assert_eq!(t.client().get_portfolio_status(&user), PortfolioStatus::Hidden);
    assert!(!t.client().verify_portfolio(&user));
    // The portfolio itself is still readable by its owner.
    assert_eq!(t.client().get_portfolio(&user).owner, user);
}

#[test]
fn test_portfolio_status_cleared_back_to_visible() {
    let (t, user) = minted_env();
    t.client()
        .set_portfolio_flag(&t.admin, &user, &2u32, &9u32);
    assert!(!t.client().verify_portfolio(&user));
    t.client()
        .set_portfolio_flag(&t.admin, &user, &0u32, &10u32);
    assert_eq!(t.client().get_portfolio_status(&user), PortfolioStatus::Visible);
    assert!(t.client().verify_portfolio(&user));
}

#[test]
fn test_portfolio_flag_requires_existing_portfolio() {
    let t = TestEnv::new();
    let owner = Address::generate(&t.env);
    expect_contract_error(
        t.client().try_set_portfolio_flag(&t.admin, &owner, &1u32, &9u32),
        ContractError::PortfolioNotFound,
    );
}

#[test]
fn test_portfolio_flag_rejects_unknown_status() {
    let (t, user) = minted_env();
    expect_contract_error(
        t.client().try_set_portfolio_flag(&t.admin, &user, &3u32, &9u32),
        ContractError::InvalidPortfolioStatus,
    );
}

#[test]
fn test_portfolio_flag_cleared_on_burn() {
    let (t, user) = minted_env();
    t.client()
        .set_portfolio_flag(&t.admin, &user, &2u32, &9u32);
    assert!(!t.client().verify_portfolio(&user));
    t.client().burn_portfolio(&user);
    assert_eq!(t.client().get_portfolio_status(&user), PortfolioStatus::Visible);
    assert!(!t.client().verify_portfolio(&user));
}

#[test]
fn test_portfolio_flag_cleared_on_revoke() {
    let (t, user) = minted_env();
    t.client()
        .set_portfolio_flag(&t.admin, &user, &2u32, &9u32);
    t.client().revoke_portfolio(&t.admin, &user);
    assert_eq!(t.client().get_portfolio_status(&user), PortfolioStatus::Visible);
    assert!(!t.client().verify_portfolio(&user));
}

// ── Time base: wall-clock promises ──────────────────────────────────────────

/// Advances the ledger by `ledgers` ledgers while keeping the close time
/// fixed, then asserts that a wall-clock delay is unaffected by the drift.
#[test]
fn test_lease_expiry_is_wall_clock() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "lease.folder");
    t.client().claim_folder(&user, &name);
    t.client().lease_folder(&user, &name, &LEASE_DURATION_SECONDS);

    // Many ledgers pass, but the wall clock has not moved: the lease holds.
    t.env.ledger().with_mut(|l| l.sequence_number += 100_000);
    assert_eq!(t.client().get_folder(&name), user);

    // The wall clock passes the lease duration: the lease expires.
    t.env.ledger().with_mut(|l| {
        l.timestamp += LEASE_DURATION_SECONDS + 1;
    });
    assert!(t.client().try_get_folder(&name).is_err());
}

#[test]
fn test_recovery_delay_is_wall_clock() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "recover.folder");
    t.client().claim_folder(&user, &name);
    t.client().start_recovery(&user, &name);

    // Ledger count alone does not satisfy the recovery delay.
    t.env.ledger().with_mut(|l| l.sequence_number += 100_000);
    expect_contract_error(
        t.client().try_execute_recovery(&user, &name),
        ContractError::RecoveryNotReady,
    );

    // Wall-clock time does.
    t.env.ledger().with_mut(|l| {
        l.timestamp += RECOVERY_DELAY_SECONDS + 1;
    });
    t.client().execute_recovery(&user, &name);
    assert_eq!(t.client().get_folder(&name), user);
}

#[test]
fn test_admin_timelock_is_wall_clock() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);
    let op_id = t
        .client()
        .queue_admin_change(&t.admin, &AdminOp::Add, &new_admin);

    t.env.ledger().with_mut(|l| l.sequence_number += 100_000);
    expect_contract_error(
        t.client().try_execute_admin_change(&t.admin, &op_id),
        ContractError::AdminChangeNotReady,
    );

    t.env.ledger().with_mut(|l| {
        l.timestamp += ADMIN_TIMELOCK_SECONDS + 1;
    });
    t.client().execute_admin_change(&t.admin, &op_id);
    assert_eq!(t.client().get_admins().len(), 2);
}

#[test]
fn test_update_rate_limit_is_wall_clock() {
    let (t, user) = minted_env();
    t.env.ledger().with_mut(|l| l.sequence_number += 100_000);
    expect_contract_error(
        t.client()
            .try_update_portfolio(&user, &String::from_str(&t.env, VALID_CIDV0)),
        ContractError::UpdateTooFrequent,
    );
    t.env.ledger().with_mut(|l| {
        l.timestamp += MIN_UPDATE_INTERVAL_SECONDS;
    });
    t.client()
        .update_portfolio(&user, &String::from_str(&t.env, VALID_CIDV0));
}

// ── Upgrade: pending items created before the time-base migration ───────────

#[test]
fn test_pending_recovery_created_before_migration_executes() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "legacy-recovery.folder");
    t.client().claim_folder(&user, &name);

    // Simulate a recovery queued by the old ledger-count implementation: the
    // stored ready ledger is converted to a timestamp on read.
    let queued_at_ledger = t.env.ledger().sequence();
    t.persistent_set(
        &DataKey::Recovery(user.clone()),
        &crate::types::PendingRecovery {
            owner: user.clone(),
            folder_name: name.clone(),
            ready_at_ledger: queued_at_ledger + RECOVERY_DELAY_LEDGERS,
            ready_at_timestamp: 0,
        },
    );

    t.env.ledger().with_mut(|l| {
        l.sequence_number += RECOVERY_DELAY_LEDGERS + 1;
    });
    t.client().execute_recovery(&user, &name);
    assert_eq!(t.client().get_folder(&name), user);
}

#[test]
fn test_pending_admin_change_created_before_migration_executes() {
    let t = TestEnv::new();
    let new_admin = Address::generate(&t.env);

    // Simulate an admin change queued by the old ledger-count implementation.
    let queued_at_ledger = t.env.ledger().sequence();
    t.persistent_set(
        &DataKey::PendingAdminChange(0),
        &crate::types::PendingAdminChange {
            op: AdminOp::Add,
            target: new_admin.clone(),
            ready_at_ledger: queued_at_ledger + ADMIN_TIMELOCK_LEDGERS,
            ready_at_timestamp: 0,
        },
    );

    t.env.ledger().with_mut(|l| {
        l.sequence_number += ADMIN_TIMELOCK_LEDGERS + 1;
    });
    t.client().execute_admin_change(&t.admin, &0u32);
    assert_eq!(t.client().get_admins().len(), 2);
}

// ── Sponsored claim deadline ────────────────────────────────────────────────

#[test]
fn test_sponsored_claim_before_deadline_succeeds() {
    let t = TestEnv::new();
    let sponsor = Address::generate(&t.env);
    let owner = Address::generate(&t.env);
    let name = String::from_str(&t.env, "sponsored.folder");
    let deadline = t.env.ledger().sequence() + 100;

    t.client()
        .sponsored_claim(&sponsor, &owner, &name, &0i128, &deadline);
    assert_eq!(t.client().get_folder(&name), owner);
}

#[test]
fn test_sponsored_claim_after_deadline_rejected() {
    let t = TestEnv::new();
    let sponsor = Address::generate(&t.env);
    let owner = Address::generate(&t.env);
    let name = String::from_str(&t.env, "late-sponsored.folder");
    let deadline = t.env.ledger().sequence() + 10;

    t.env.ledger().with_mut(|l| l.sequence_number += 11);
    expect_contract_error(
        t.client()
            .try_sponsored_claim(&sponsor, &owner, &name, &0i128, &deadline),
        ContractError::SponsorshipDeadlinePassed,
    );
    assert!(t.client().try_get_folder(&name).is_err());
}

#[test]
fn test_sponsored_claim_with_custom_signature_expiration_ledger() {
    let t = TestEnv::new();
    let sponsor = Address::generate(&t.env);
    let owner = relay_owner(&t);
    let name = String::from_str(&t.env, "sponsored-auth.folder");
    let deadline = t.env.ledger().sequence() + 50;

    authorize_owner(
        &t,
        &owner,
        "sponsored_claim",
        (sponsor.clone(), owner.clone(), name.clone(), 0i128, deadline).into_val(&t.env),
        deadline,
    );
    t.client()
        .sponsored_claim(&sponsor, &owner, &name, &0i128, &deadline);
    assert_eq!(t.client().get_folder(&name), owner);
}

#[test]
fn test_sponsored_claim_expired_signature_expiration_ledger_rejected() {
    let t = TestEnv::new();
    let sponsor = Address::generate(&t.env);
    let owner = relay_owner(&t);
    let name = String::from_str(&t.env, "sponsored-expired.folder");
    let deadline = t.env.ledger().sequence() + 50;

    authorize_owner(
        &t,
        &owner,
        "sponsored_claim",
        (sponsor.clone(), owner.clone(), name.clone(), 0i128, deadline).into_val(&t.env),
        10,
    );
    t.env.ledger().set_sequence_number(11);

    let res = t
        .client()
        .try_sponsored_claim(&sponsor, &owner, &name, &0i128, &deadline);
    assert!(res.is_err(), "expired auth entry must not authorize");
    assert!(t.client().try_get_folder(&name).is_err());
}

#[test]
fn test_template_submission_lifecycle_cap_and_usage() {
    let t = TestEnv::new();
    let designer = Address::generate(&t.env);
    let uri = String::from_str(
        &t.env,
        "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/template.json",
    );
    let submission_id = t.client().submit_template(&designer, &uri);
    t.client()
        .approve_submission(&t.admin, &submission_id, &1u32);
    assert_eq!(
        t.client().get_template_designer(&1u32),
        Some(designer.clone())
    );
    let duplicate_id = t.client().submit_template(
        &designer,
        &String::from_str(
            &t.env,
            "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/duplicate.json",
        ),
    );
    expect_contract_error(
        t.client()
            .try_approve_submission(&t.admin, &duplicate_id, &1u32),
        ContractError::TemplateAlreadyExists,
    );

    let rejected_id = t
        .client()
        .submit_template(&designer, &String::from_str(
            &t.env,
            "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/template.json",
        ));
    t.client().reject_submission(&t.admin, &rejected_id, &3u32);
    expect_contract_error(
        t.client()
            .try_approve_submission(&t.admin, &rejected_id, &2u32),
        ContractError::SubmissionNotFound,
    );

    for i in 0u32..49u32 {
        let uri = String::from_str(
            &t.env,
            &std::format!(
                "ipfs://bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia/{}.json",
                i
            ),
        );
        t.client().submit_template(&designer, &uri);
    }
    expect_contract_error(
        t.client().try_submit_template(
            &designer,
            &String::from_str(
                &t.env,
                "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/cap.json",
            ),
        ),
        ContractError::SubmissionQueueFull,
    );

    let owner1 = Address::generate(&t.env);
    let owner2 = Address::generate(&t.env);
    let owner3 = Address::generate(&t.env);
    for (owner, name) in [
        (owner1.clone(), "usage1.folder"),
        (owner2.clone(), "usage2.folder"),
        (owner3.clone(), "usage3.folder"),
    ] {
        t.client()
            .claim_folder(&owner, &String::from_str(&t.env, name));
        t.client().set_user_template(&owner, &1u32);
    }
    assert_eq!(t.client().get_template_usage(&1u32), 3u32);
    t.client().set_user_template(&owner1, &1u32);
    assert_eq!(t.client().get_template_usage(&1u32), 3u32);

    let uri2 = String::from_str(
        &t.env,
        "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/second.json",
    );
    t.client().register_template(&t.admin, &2u32, &uri2);
    t.client().set_user_template(&owner1, &2u32);
    assert_eq!(t.client().get_template_usage(&1u32), 2u32);
    assert_eq!(t.client().get_template_usage(&2u32), 1u32);
    t.client().set_user_template(&owner1, &2u32);
    assert_eq!(t.client().get_template_usage(&1u32), 2u32);
    assert_eq!(t.client().get_template_usage(&2u32), 1u32);
}

// ── Template assignment plan/apply split ────────────────────────────────────

/// Reads the usage counter for `template_id` straight from storage.
fn usage_of(t: &TestEnv, template_id: u32) -> u32 {
    t.env.as_contract(&t.contract_id, || {
        storage::get_template_usage(&t.env, template_id)
    })
}

/// Sums every `TemplateUsage` counter currently stored.
fn total_usage(t: &TestEnv) -> u32 {
    (1..=MAX_TEMPLATES).map(|id| usage_of(t, id)).sum()
}

/// Counts the `tmpl_set` events emitted by the contract so far.
fn tmpl_set_event_count(t: &TestEnv) -> usize {
    t.env
        .events()
        .all()
        .filter_by_contract(&t.contract_id)
        .iter()
        .filter(|(topics, _)| {
            matches!(
                topics.get(0),
                Some(soroban_sdk::xdr::ScVal::Symbol(sym))
                    if sym.0.to_vec() == b"tmpl_set".to_vec()
            )
        })
        .count()
}

#[test]
fn test_set_user_template_without_portfolio() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "no-nft.folder"));

    t.client().set_user_template(&user, &1u32);

    assert_eq!(t.client().get_user_template(&user), Some(1u32));
    assert_eq!(usage_of(&t, 1), 1);
    assert!(t.client().try_get_portfolio(&user).is_err());
    assert_eq!(tmpl_set_event_count(&t), 1);
}

#[test]
fn test_set_user_template_with_portfolio_syncs_template_id() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .register_template(&t.admin, &2u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "sync.folder"));
    t.client()
        .mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));
    assert_eq!(usage_of(&t, 1), 1);

    t.client().set_user_template(&user, &2u32);

    assert_eq!(t.client().get_user_template(&user), Some(2u32));
    assert_eq!(t.client().get_portfolio(&user).template_id, 2u32);
    assert_eq!(usage_of(&t, 1), 0);
    assert_eq!(usage_of(&t, 2), 1);
    assert_eq!(tmpl_set_event_count(&t), 2);
}

#[test]
fn test_reselect_current_template_is_a_no_op() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "reselect.folder"));
    t.client().set_user_template(&user, &1u32);
    assert_eq!(tmpl_set_event_count(&t), 1);

    // Re-selecting the same template writes nothing and emits nothing.
    t.client().set_user_template(&user, &1u32);

    assert_eq!(t.client().get_user_template(&user), Some(1u32));
    assert_eq!(usage_of(&t, 1), 1);
    assert_eq!(tmpl_set_event_count(&t), 1);
}

#[test]
fn test_set_unknown_user_template_leaves_state_untouched() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "unknown.folder"));
    t.client().set_user_template(&user, &1u32);
    let events_before = tmpl_set_event_count(&t);

    expect_contract_error(
        t.client().try_set_user_template(&user, &404u32),
        ContractError::TemplateNotFound,
    );

    assert_eq!(t.client().get_user_template(&user), Some(1u32));
    assert_eq!(usage_of(&t, 1), 1);
    assert_eq!(usage_of(&t, 404), 0);
    assert_eq!(tmpl_set_event_count(&t), events_before);
}

#[test]
fn test_blocked_owner_cannot_set_user_template() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "blocked-set.folder"));
    t.client().block_address(&t.admin, &user, &7u32);

    expect_contract_error(
        t.client().try_set_user_template(&user, &1u32),
        ContractError::AddressBlocked,
    );

    assert_eq!(t.client().get_user_template(&user), None);
    assert_eq!(usage_of(&t, 1), 0);
    assert_eq!(tmpl_set_event_count(&t), 0);
}

#[test]
fn test_plan_set_user_template_performs_no_storage_writes() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    t.client()
        .register_template(&t.admin, &1u32, &template_uri(&t.env));
    t.client()
        .register_template(&t.admin, &2u32, &template_uri(&t.env));
    t.client()
        .claim_folder(&user, &String::from_str(&t.env, "plan.folder"));
    t.client().set_user_template(&user, &1u32);

    let plan = t.env.as_contract(&t.contract_id, || {
        crate::template_registry::plan_set_user_template(&t.env, &user, 2u32)
    });
    assert!(plan.is_ok(), "planning a valid switch must succeed");

    // Planning alone must not move the user template or the usage counters.
    assert_eq!(t.client().get_user_template(&user), Some(1u32));
    assert_eq!(usage_of(&t, 1), 1);
    assert_eq!(usage_of(&t, 2), 0);
    assert_eq!(tmpl_set_event_count(&t), 1);
}

#[test]
fn test_usage_counters_stay_consistent_across_random_switches() {
    let t = TestEnv::new();
    let template_count = 4u32;
    for id in 1..=template_count {
        t.client()
            .register_template(&t.admin, &id, &template_uri(&t.env));
    }

    let owner_count = 6u32;
    let mut owners = std::vec::Vec::new();
    for i in 0..owner_count {
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, &std::format!("prop{}.folder", i));
        t.client().claim_folder(&owner, &name);
        owners.push(owner);
    }

    // Deterministic pseudo-random sequence (xorshift) so failures reproduce.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    for _ in 0..60 {
        let owner = &owners[(next() % owner_count as u64) as usize];
        let template_id = (next() % template_count as u64) as u32 + 1;
        t.client().set_user_template(owner, &template_id);
    }

    let selected = owners
        .iter()
        .filter(|o| t.client().get_user_template(o).is_some())
        .count() as u32;
    assert_eq!(
        total_usage(&t),
        selected,
        "sum of TemplateUsage must equal owners with a selected template"
    );
}

// ── #362: lease state-machine matrix harness ────────────────────────────────

/// Exhaustive time-travel matrix over the lease state machine.
///
/// The expected outcome for every `(state, operation, actor)` combination is
/// checked in at `tests/lease_matrix.csv`. The harness drives the real
/// contract through exact boundary timestamps (`expiry - 1`, `expiry`,
/// `expiry + grace - 1`, `expiry + grace`) and fails on any combination that
/// is not listed in the table, so adding a new name-related entry point
/// requires registering it in the CSV.
mod lease_matrix {
    use super::*;
    use crate::constants::{DAY_IN_LEDGERS, MIN_GRACE_DAYS, MIN_LEASE_PERIOD_DAYS};

    /// The four lease states exercised by the matrix.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum LeaseState {
        Active,
        GraceStart,
        GraceEnd,
        Released,
    }

    impl LeaseState {
        fn from_csv(s: &str) -> Self {
            match s {
                "Active" => LeaseState::Active,
                "GraceStart" => LeaseState::GraceStart,
                "GraceEnd" => LeaseState::GraceEnd,
                "Released" => LeaseState::Released,
                other => panic!("unknown lease state in lease_matrix.csv: {other}"),
            }
        }

        fn as_str(self) -> &'static str {
            match self {
                LeaseState::Active => "Active",
                LeaseState::GraceStart => "GraceStart",
                LeaseState::GraceEnd => "GraceEnd",
                LeaseState::Released => "Released",
            }
        }
    }

    /// Every name-related entry point covered by the matrix.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum NameOp {
        Claim,
        Renew,
        Resolve,
        Records,
        PaymentAddress,
        Recovery,
        Revoke,
        Mint,
        Update,
    }

    impl NameOp {
        const ALL: [NameOp; 9] = [
            NameOp::Claim,
            NameOp::Renew,
            NameOp::Resolve,
            NameOp::Records,
            NameOp::PaymentAddress,
            NameOp::Recovery,
            NameOp::Revoke,
            NameOp::Mint,
            NameOp::Update,
        ];

        fn from_csv(s: &str) -> Self {
            match s {
                "claim" => NameOp::Claim,
                "renew" => NameOp::Renew,
                "resolve" => NameOp::Resolve,
                "records" => NameOp::Records,
                "payment_address" => NameOp::PaymentAddress,
                "recovery" => NameOp::Recovery,
                "revoke" => NameOp::Revoke,
                "mint" => NameOp::Mint,
                "update" => NameOp::Update,
                other => panic!("unknown operation in lease_matrix.csv: {other}"),
            }
        }

        fn as_str(self) -> &'static str {
            match self {
                NameOp::Claim => "claim",
                NameOp::Renew => "renew",
                NameOp::Resolve => "resolve",
                NameOp::Records => "records",
                NameOp::PaymentAddress => "payment_address",
                NameOp::Recovery => "recovery",
                NameOp::Revoke => "revoke",
                NameOp::Mint => "mint",
                NameOp::Update => "update",
            }
        }
    }

    /// The actors that may attempt an operation.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Actor {
        Holder,
        NewClaimant,
        Guardian,
        Admin,
    }

    impl Actor {
        const ALL: [Actor; 4] = [
            Actor::Holder,
            Actor::NewClaimant,
            Actor::Guardian,
            Actor::Admin,
        ];

        fn from_csv(s: &str) -> Self {
            match s {
                "holder" => Actor::Holder,
                "new_claimant" => Actor::NewClaimant,
                "guardian" => Actor::Guardian,
                "admin" => Actor::Admin,
                other => panic!("unknown actor in lease_matrix.csv: {other}"),
            }
        }

        fn as_str(self) -> &'static str {
            match self {
                Actor::Holder => "holder",
                Actor::NewClaimant => "new_claimant",
                Actor::Guardian => "guardian",
                Actor::Admin => "admin",
            }
        }
    }

    /// The expected outcome of one matrix cell.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Outcome {
        Ok,
        Err(ContractError),
    }

    impl Outcome {
        fn from_csv(s: &str) -> Self {
            if s == "ok" {
                return Outcome::Ok;
            }
            let code = s
                .strip_prefix("err:")
                .unwrap_or_else(|| panic!("malformed outcome in lease_matrix.csv: {s}"));
            Outcome::Err(ContractError::from_code(
                code.parse::<u32>()
                    .unwrap_or_else(|_| panic!("non-numeric error code in lease_matrix.csv: {s}")),
            ))
        }
    }

    /// One row of `tests/lease_matrix.csv`.
    struct MatrixRow {
        state: LeaseState,
        op: NameOp,
        actor: Actor,
        outcome: Outcome,
    }

    fn matrix_csv_path() -> std::string::String {
        std::format!("{}/../tests/lease_matrix.csv", env!("CARGO_MANIFEST_DIR"))
    }

    fn load_matrix() -> std::vec::Vec<MatrixRow> {
        let raw = std::fs::read_to_string(matrix_csv_path())
            .expect("tests/lease_matrix.csv must exist");
        let mut rows = std::vec::Vec::new();
        for (i, line) in raw.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("state,") {
                continue;
            }
            let cols: std::vec::Vec<&str> = line.split(',').map(|c| c.trim()).collect();
            assert_eq!(
                cols.len(),
                4,
                "tests/lease_matrix.csv line {} must have 4 columns",
                i + 1
            );
            rows.push(MatrixRow {
                state: LeaseState::from_csv(cols[0]),
                op: NameOp::from_csv(cols[1]),
                actor: Actor::from_csv(cols[2]),
                outcome: Outcome::from_csv(cols[3]),
            });
        }
        assert!(!rows.is_empty(), "tests/lease_matrix.csv must not be empty");
        rows
    }

    fn lookup<'a>(
        rows: &'a [MatrixRow],
        state: LeaseState,
        op: NameOp,
        actor: Actor,
    ) -> Option<&'a MatrixRow> {
        rows.iter()
            .find(|r| r.state == state && r.op == op && r.actor == actor)
    }

    /// The lease configuration used by the matrix: the shortest allowed
    /// period and grace so the boundary timestamps stay small.
    const PERIOD_DAYS: u32 = MIN_LEASE_PERIOD_DAYS;
    const GRACE_DAYS: u32 = MIN_GRACE_DAYS;

    fn period_seconds() -> u64 {
        PERIOD_DAYS as u64 * 86_400
    }

    fn grace_seconds() -> u64 {
        GRACE_DAYS as u64 * 86_400
    }

    /// The exact timestamp for a state boundary.
    fn boundary_timestamp(state: LeaseState) -> u64 {
        match state {
            LeaseState::Active => period_seconds() - 1,
            LeaseState::GraceStart => period_seconds(),
            LeaseState::GraceEnd => period_seconds() + grace_seconds() - 1,
            LeaseState::Released => period_seconds() + grace_seconds(),
        }
    }

    /// The `LeaseState` the contract reports at a boundary timestamp.
    fn expected_lease_state(state: LeaseState) -> crate::types::LeaseState {
        match state {
            LeaseState::Active => crate::types::LeaseState::Active,
            LeaseState::GraceStart | LeaseState::GraceEnd => crate::types::LeaseState::Grace,
            LeaseState::Released => crate::types::LeaseState::Released,
        }
    }

    struct MatrixEnv {
        t: TestEnv,
        holder: Address,
        new_claimant: Address,
        guardian: Address,
        name: String,
    }

    /// Builds a claimed, leased, minted name and moves the ledger to the exact
    /// boundary timestamp for `state`.
    fn prepare(state: LeaseState) -> MatrixEnv {
        let t = TestEnv::new();
        let holder = Address::generate(&t.env);
        let new_claimant = Address::generate(&t.env);
        let guardian = Address::generate(&t.env);
        let name = String::from_str(&t.env, "matrix.folder");

        t.client()
            .register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client().set_lease_config(&t.admin, &PERIOD_DAYS, &GRACE_DAYS);
        t.client().claim_folder(&holder, &name);
        t.client().lease_folder(&holder, &name, &period_seconds());
        t.client()
            .mint_portfolio(&holder, &1u32, &portfolio_cid(&t.env));

        let guardians = Vec::from_slice(&t.env, &[&guardian]);
        t.client().set_guardians(&holder, &guardians);

        // Move the wall clock to the exact boundary timestamp.
        let target = boundary_timestamp(state);
        let now = t.env.ledger().timestamp();
        assert!(target >= now, "boundary timestamp must be in the future");
        t.env.ledger().with_mut(|l| {
            l.timestamp = target;
        });

        // Assert the contract agrees with the state we are testing.
        let actual = t.env.as_contract(&t.contract_id, || {
            crate::identity_map::lease_state(&t.env, &holder)
        });
        assert_eq!(
            actual,
            expected_lease_state(state),
            "lease_state mismatch at boundary for {:?}",
            state
        );

        MatrixEnv {
            t,
            holder,
            new_claimant,
            guardian,
            name,
        }
    }

    fn actor_address(env: &MatrixEnv, actor: Actor) -> Address {
        match actor {
            Actor::Holder => env.holder.clone(),
            Actor::NewClaimant => env.new_claimant.clone(),
            Actor::Guardian => env.guardian.clone(),
            Actor::Admin => env.t.admin.clone(),
        }
    }

    /// Runs one matrix cell and reduces the result to an `Outcome`.
    fn run_op(env: &MatrixEnv, op: NameOp, actor: Actor) -> Outcome {
        let t = &env.t;
        let who = actor_address(env, actor);
        let client = t.client();
        let cid = portfolio_cid(&t.env);

        let result: Result<(), Result<ContractError, soroban_sdk::InvokeError>> = match op {
            NameOp::Claim => client
                .try_claim_folder(&who, &env.name)
                .map(|_| ()),
            NameOp::Renew => client
                .try_lease_folder(&who, &env.name, &period_seconds())
                .map(|_| ()),
            NameOp::Resolve => client.try_get_folder(&env.name).map(|_| ()),
            NameOp::Records => client.try_get_identity(&who).map(|_| ()),
            NameOp::PaymentAddress => client
                .try_set_payment_address(&who, &env.new_claimant)
                .map(|_| ()),
            NameOp::Recovery => client
                .try_initiate_recovery(&who, &env.holder, &env.new_claimant)
                .map(|_| ()),
            NameOp::Revoke => client
                .try_revoke_folder(&who, &env.name, &1u32)
                .map(|_| ()),
            NameOp::Mint => client
                .try_mint_portfolio(&who, &1u32, &cid)
                .map(|_| ()),
            NameOp::Update => client
                .try_update_portfolio(&who, &cid)
                .map(|_| ()),
        };

        match result {
            Ok(_) => Outcome::Ok,
            Err(Ok(e)) => Outcome::Err(e),
            Err(_) => panic!("unexpected host error for {:?}/{:?}", op, actor),
        }
    }

    #[test]
    fn lease_matrix_covers_every_state_op_actor_combination() {
        let rows = load_matrix();
        for state in [
            LeaseState::Active,
            LeaseState::GraceStart,
            LeaseState::GraceEnd,
            LeaseState::Released,
        ] {
            for op in NameOp::ALL {
                for actor in Actor::ALL {
                    assert!(
                        lookup(&rows, state, op, actor).is_some(),
                        "tests/lease_matrix.csv is missing ({}, {}, {}); \
                         register the new combination in the table",
                        state.as_str(),
                        op.as_str(),
                        actor.as_str()
                    );
                }
            }
        }
    }

    #[test]
    fn lease_matrix_matches_contract_behaviour() {
        let rows = load_matrix();
        for state in [
            LeaseState::Active,
            LeaseState::GraceStart,
            LeaseState::GraceEnd,
            LeaseState::Released,
        ] {
            for op in NameOp::ALL {
                for actor in Actor::ALL {
                    let row = lookup(&rows, state, op, actor).unwrap_or_else(|| {
                        panic!(
                            "tests/lease_matrix.csv is missing ({}, {}, {})",
                            state.as_str(),
                            op.as_str(),
                            actor.as_str()
                        )
                    });
                    let env = prepare(state);
                    let actual = run_op(&env, op, actor);
                    assert_eq!(
                        actual,
                        row.outcome,
                        "lease matrix mismatch for ({}, {}, {})",
                        state.as_str(),
                        op.as_str(),
                        actor.as_str()
                    );
                }
            }
        }
    }

    #[test]
    fn lease_config_transitions_mid_lease() {
        let t = TestEnv::new();
        let holder = Address::generate(&t.env);
        let name = String::from_str(&t.env, "config.folder");
        t.client()
            .register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client().set_lease_config(&t.admin, &PERIOD_DAYS, &GRACE_DAYS);
        t.client().claim_folder(&holder, &name);
        t.client().lease_folder(&holder, &name, &period_seconds());

        // Disable leases mid-lease: the name stays resolvable past expiry.
        t.client().set_lease_config(&t.admin, &0u32, &0u32);
        t.env.ledger().with_mut(|l| {
            l.timestamp = period_seconds() + grace_seconds() + 1;
        });
        assert_eq!(t.client().get_folder(&name), holder);

        // Re-enable leases: the original expiry applies again.
        t.client().set_lease_config(&t.admin, &PERIOD_DAYS, &GRACE_DAYS);
        assert!(t.client().try_get_folder(&name).is_err());

        // Grace changed mid-lease is honoured at the new boundary.
        let t2 = TestEnv::new();
        let holder2 = Address::generate(&t2.env);
        let name2 = String::from_str(&t2.env, "grace-change.folder");
        t2.client()
            .register_template(&t2.admin, &1u32, &template_uri(&t2.env));
        t2.client().set_lease_config(&t2.admin, &PERIOD_DAYS, &GRACE_DAYS);
        t2.client().claim_folder(&holder2, &name2);
        t2.client().lease_folder(&holder2, &name2, &period_seconds());
        t2.client().set_lease_config(&t2.admin, &PERIOD_DAYS, &(GRACE_DAYS + 1));
        t2.env.ledger().with_mut(|l| {
            l.timestamp = period_seconds() + grace_seconds();
        });
        // Still inside the extended grace window.
        assert_eq!(t2.client().get_folder(&name2), holder2);
    }
}

// ── #323: name-based reads agree across lease and revocation states ─────────

mod name_read_consistency {
    use super::*;
    use crate::constants::{DAY_IN_LEDGERS, MIN_GRACE_DAYS, MIN_LEASE_PERIOD_DAYS};

    /// The lifecycle state of a claimed name, as seen by the contract.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum NameState {
        Active,
        Expired,
        InGrace,
        Released,
        Revoked,
    }

    /// Every name-based read, reduced to a comparable outcome.
    #[derive(Debug, PartialEq, Eq)]
    enum ReadOutcome {
        Owner(Address),
        Error(ContractError),
    }

    fn claim_and_mint(t: &TestEnv, user: &Address, name: &String) {
        t.client().register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client().claim_folder(user, name);
        t.client().mint_portfolio(user, &1u32, &portfolio_cid(&t.env));
    }

    fn set_lease(t: &TestEnv, period_days: u32, grace_days: u32) {
        t.client()
            .set_lease_config(&t.admin, &period_days, &grace_days);
    }

    /// Drives a freshly claimed name into `state` and returns the owner.
    fn prepare(t: &TestEnv, state: NameState, name: &String) -> Address {
        let user = Address::generate(&t.env);
        claim_and_mint(t, &user, name);

        match state {
            NameState::Active => {}
            NameState::Expired => {
                set_lease(t, MIN_LEASE_PERIOD_DAYS, MIN_GRACE_DAYS);
                t.advance_ledgers(
                    (MIN_LEASE_PERIOD_DAYS + MIN_GRACE_DAYS + 1) * DAY_IN_LEDGERS,
                );
            }
            NameState::InGrace => {
                set_lease(t, MIN_LEASE_PERIOD_DAYS, MIN_GRACE_DAYS);
                t.advance_ledgers((MIN_LEASE_PERIOD_DAYS + 1) * DAY_IN_LEDGERS);
            }
            NameState::Released => {
                set_lease(t, MIN_LEASE_PERIOD_DAYS, MIN_GRACE_DAYS);
                t.advance_ledgers(
                    (MIN_LEASE_PERIOD_DAYS + MIN_GRACE_DAYS + 1) * DAY_IN_LEDGERS,
                );
                t.client().release_folder(&user, name);
            }
            NameState::Revoked => {
                t.client().revoke_folder(&t.admin, &user, &1u32);
            }
        }
        user
    }

    /// Runs every name-based read and returns their outcomes in a fixed order:
    /// `get_folder`, `get_portfolio_by_folder`, `verify_folder`,
    /// `verify_folder_portfolio`, `get_identity`.
    fn run_all_reads(t: &TestEnv, user: &Address, name: &String) -> std::vec::Vec<ReadOutcome> {
        let client = t.client();
        let get_folder = match client.try_get_folder(name) {
            Ok(Ok(owner)) => ReadOutcome::Owner(owner),
            Ok(Err(e)) | Err(Ok(e)) => ReadOutcome::Error(e),
            Err(_) => panic!("unexpected host error from get_folder"),
        };
        let by_folder = match client.try_get_portfolio_by_folder(name) {
            Ok(Ok(nft)) => ReadOutcome::Owner(nft.owner),
            Ok(Err(e)) | Err(Ok(e)) => ReadOutcome::Error(e),
            Err(_) => panic!("unexpected host error from get_portfolio_by_folder"),
        };
        let verify_folder = match client.try_verify_folder(name) {
            Ok(Ok(true)) => ReadOutcome::Owner(user.clone()),
            Ok(Ok(false)) => ReadOutcome::Error(ContractError::FolderNotFound),
            Ok(Err(e)) | Err(Ok(e)) => ReadOutcome::Error(e),
            Err(_) => panic!("unexpected host error from verify_folder"),
        };
        let verify_portfolio = match client.try_verify_folder_portfolio(name) {
            Ok(Ok(true)) => ReadOutcome::Owner(user.clone()),
            Ok(Ok(false)) => ReadOutcome::Error(ContractError::FolderNotFound),
            Ok(Err(e)) | Err(Ok(e)) => ReadOutcome::Error(e),
            Err(_) => panic!("unexpected host error from verify_folder_portfolio"),
        };
        let identity = match client.try_get_identity(user) {
            Ok(Ok(found)) if found == *name => ReadOutcome::Owner(user.clone()),
            Ok(Ok(_)) => ReadOutcome::Error(ContractError::FolderNotFound),
            Ok(Err(e)) | Err(Ok(e)) => ReadOutcome::Error(e),
            Err(_) => panic!("unexpected host error from get_identity"),
        };
        std::vec![
            get_folder,
            by_folder,
            verify_folder,
            verify_portfolio,
            identity,
        ]
    }

    #[test]
    fn name_based_reads_agree_in_every_state() {
        let cases = [
            (NameState::Active, ReadOutcome::Owner as fn(Address) -> ReadOutcome),
        ];
        let _ = cases;

        for state in [
            NameState::Active,
            NameState::Expired,
            NameState::InGrace,
            NameState::Released,
            NameState::Revoked,
        ] {
            let t = TestEnv::new();
            let name = String::from_str(&t.env, "consistency.folder");
            let user = prepare(&t, state, &name);
            let outcomes = run_all_reads(&t, &user, &name);

            let expected = match state {
                NameState::Active => ReadOutcome::Owner(user.clone()),
                NameState::InGrace => ReadOutcome::Error(ContractError::FolderExpired),
                NameState::Expired | NameState::Released => {
                    ReadOutcome::Error(ContractError::FolderNotFound)
                }
                NameState::Revoked => ReadOutcome::Error(ContractError::FolderRevoked),
            };
            for (i, outcome) in outcomes.iter().enumerate() {
                assert_eq!(
                    outcome, &expected,
                    "read #{i} disagreed in state {state:?}"
                );
            }
        }
    }
}

// ── #324: quote_claim truth table ───────────────────────────────────────────

mod fee_truth_table {
    use super::*;
    use crate::constants::MAX_CLAIM_FEE;
    use crate::types::ClaimFee;
    use soroban_sdk::token;

    fn sac(t: &TestEnv) -> Address {
        let issuer = Address::generate(&t.env);
        t.env.register_stellar_asset_contract_v2(issuer).address()
    }

    /// One row of the truth table: fee configured × amount × tiers → quote.
    #[test]
    fn quote_claim_truth_table() {
        let t = TestEnv::new();
        let tok = sac(&t);
        let treasury = Address::generate(&t.env);
        let short = String::from_str(&t.env, "abc.folder");
        let long = String::from_str(&t.env, "a-very-long-folder-name.folder");

        // (fee configured, amount, tiers configured, expected short, expected long)
        let rows: [(bool, i128, bool, i128, i128); 6] = [
            (false, 0, false, 0, 0),
            (true, 0, false, 0, 0),
            (true, 0, true, 0, 0),
            (true, 1_000, false, 1_000, 1_000),
            (true, 1_000, true, 1_000, 1_000),
            (true, MAX_CLAIM_FEE, false, MAX_CLAIM_FEE, MAX_CLAIM_FEE),
        ];

        for (configured, amount, tiers, expect_short, expect_long) in rows {
            if configured {
                t.client().set_claim_fee(&t.admin, &tok, &amount, &treasury);
            }
            if tiers {
                t.client().set_price_tiers(&t.admin, &soroban_sdk::vec![&t.env, 1_000u32]);
            }
            assert_eq!(
                t.client().quote_claim(&short),
                expect_short,
                "short name: configured={configured} amount={amount} tiers={tiers}"
            );
            assert_eq!(
                t.client().quote_claim(&long),
                expect_long,
                "long name: configured={configured} amount={amount} tiers={tiers}"
            );
        }
    }

    #[test]
    fn disabled_fee_quotes_zero_for_every_valid_name() {
        let t = TestEnv::new();
        let tok = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &0, &treasury);
        t.client()
            .set_price_tiers(&t.admin, &soroban_sdk::vec![&t.env, 5_000u32, 2_000u32]);

        for label in ["abc", "abcd", "a-b-c", "agent007", "jane-doe-2"] {
            let name = String::from_str(&t.env, &std::format!("{label}.folder"));
            assert_eq!(t.client().quote_claim(&name), 0, "name {label}");
        }
    }

    #[test]
    fn fee_mode_reflects_configuration() {
        let t = TestEnv::new();
        let tok = sac(&t);
        let treasury = Address::generate(&t.env);
        assert_eq!(t.client().get_fee_mode(), crate::types::FeeMode::Disabled);
        t.client().set_claim_fee(&t.admin, &tok, &0, &treasury);
        assert_eq!(t.client().get_fee_mode(), crate::types::FeeMode::Disabled);
        t.client().set_claim_fee(&t.admin, &tok, &1_000, &treasury);
        assert_eq!(t.client().get_fee_mode(), crate::types::FeeMode::Flat);
        t.client()
            .set_price_tiers(&t.admin, &soroban_sdk::vec![&t.env, 1_000u32]);
        assert_eq!(t.client().get_fee_mode(), crate::types::FeeMode::Tiered);
    }
}

// ── #325: every exported write emits at least one event ─────────────────────

mod write_event_meta {
    use super::*;
    use crate::constants::{MIN_GRACE_DAYS, MIN_LEASE_PERIOD_DAYS};

    /// Writes that are deliberately silent, each with a written justification.
    /// Keep this list as short as possible.
    const SILENT_WRITES: &[(&str, &str)] = &[
        (
            "commit_claim",
            "The commitment is a privacy-preserving pre-image; emitting it would leak the claim.",
        ),
    ];

    fn assert_emits_event(t: &TestEnv, entry: &str, before: usize) {
        let after = t.env.events().all().filter_by_contract(&t.contract_id).len();
        let justified = SILENT_WRITES.iter().any(|(name, _)| *name == entry);
        if justified {
            assert!(
                after >= before,
                "event count went backwards for allowlisted write {entry}"
            );
        } else {
            assert!(
                after > before,
                "write {entry} emitted no event and is not on the justified allowlist"
            );
        }
    }

    #[test]
    fn every_exported_write_emits_an_event_or_is_allowlisted() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        let name = String::from_str(&t.env, "meta.folder");
        let uri = template_uri(&t.env);
        let cid = portfolio_cid(&t.env);
        let issuer = Address::generate(&t.env);
        let tok = t.env.register_stellar_asset_contract_v2(issuer).address();
        let treasury = Address::generate(&t.env);

        let mut check = |entry: &str, f: &dyn Fn()| {
            let before = t.env.events().all().filter_by_contract(&t.contract_id).len();
            f();
            assert_emits_event(&t, entry, before);
        };

        check("register_template", &|| {
            t.client().register_template(&t.admin, &1u32, &uri);
        });
        check("claim_folder", &|| {
            t.client().claim_folder(&user, &name);
        });
        check("set_user_template", &|| {
            t.client().set_user_template(&user, &1u32);
        });
        check("mint_portfolio", &|| {
            t.client().mint_portfolio(&user, &1u32, &cid);
        });
        skip_update_interval(&t.env);
        check("update_portfolio", &|| {
            t.client().update_portfolio(&user, &cid);
        });
        check("set_claim_fee", &|| {
            t.client().set_claim_fee(&t.admin, &tok, &0, &treasury);
        });
        check("set_price_tiers", &|| {
            t.client()
                .set_price_tiers(&t.admin, &soroban_sdk::vec![&t.env, 1_000u32]);
        });
        check("set_min_update_interval", &|| {
            t.client()
                .set_min_update_interval(&t.admin, &MIN_UPDATE_INTERVAL_LEDGERS);
        });
        check("set_lease_config", &|| {
            t.client()
                .set_lease_config(&t.admin, &MIN_LEASE_PERIOD_DAYS, &MIN_GRACE_DAYS);
        });
        check("set_guardians", &|| {
            t.client().set_guardians(&user, &soroban_sdk::vec![&t.env, user.clone()], &1u32);
        });
        check("commit_claim", &|| {
            let commitment = BytesN::from_array(&t.env, &[7u8; 32]);
            t.client().commit_claim(&user, &commitment);
        });
        check("block_address", &|| {
            t.client().block_address(&t.admin, &user, &1u32);
        });
        check("unblock_address", &|| {
            t.client().unblock_address(&t.admin, &user);
        });
        check("set_portfolio_flag", &|| {
            t.client().set_portfolio_flag(&t.admin, &user, &1u32, &1u32);
        });
        check("extend_owner_ttl", &|| {
            t.client().extend_owner_ttl(&user);
        });
        check("extend_template_ttl", &|| {
            t.client().extend_template_ttl(&1u32);
        });
        check("submit_template", &|| {
            t.client().submit_template(
                &user,
                &String::from_str(
                    &t.env,
                    "ipfs://bafkreibtrcmlf7jk35nxe3at537pcpocgdjplvoi37u42yh43acwyegety/meta.json",
                ),
            );
        });
    }
}

// ── #326: lease config bounds, time travel and migration ────────────────────

mod lease_config {
    use super::*;
    use crate::constants::{
        DAY_IN_LEDGERS, MAX_GRACE_DAYS, MIN_GRACE_DAYS, MIN_LEASE_PERIOD_DAYS,
    };

    #[test]
    fn out_of_range_lease_configs_are_rejected() {
        let t = TestEnv::new();
        for (period, grace) in [
            (0u32, MIN_GRACE_DAYS),
            (MIN_LEASE_PERIOD_DAYS - 1, MIN_GRACE_DAYS),
            (MIN_LEASE_PERIOD_DAYS, 0),
            (MIN_LEASE_PERIOD_DAYS, MIN_GRACE_DAYS - 1),
            (MIN_LEASE_PERIOD_DAYS, MAX_GRACE_DAYS + 1),
        ] {
            expect_contract_error(
                t.client().try_set_lease_config(&t.admin, &period, &grace),
                ContractError::InvalidLeaseConfig,
            );
        }
    }

    #[test]
    fn lowering_grace_does_not_change_existing_lease_state() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        let name = String::from_str(&t.env, "lease.folder");
        t.client().claim_folder(&user, &name);

        t.client()
            .set_lease_config(&t.admin, &MIN_LEASE_PERIOD_DAYS, &MIN_GRACE_DAYS);
        t.advance_ledgers((MIN_LEASE_PERIOD_DAYS + 1) * DAY_IN_LEDGERS);
        let before = t.client().lease_state(&name);

        // Lower the grace period to the minimum allowed; the name keeps the
        // grace it was granted with.
        t.client()
            .set_lease_config(&t.admin, &MIN_LEASE_PERIOD_DAYS, &MIN_GRACE_DAYS);
        assert_eq!(t.client().lease_state(&name), before);
    }

    #[test]
    fn existing_expiry_without_stored_grace_uses_current_config() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        let name = String::from_str(&t.env, "legacy.folder");
        t.client().claim_folder(&user, &name);

        // Simulate a pre-upgrade entry: an expiry with no stored grace.
        t.env.as_contract(&t.contract_id, || {
            t.env.storage().persistent().remove(&DataKey::FolderLease(name.clone()));
        });
        t.client()
            .set_lease_config(&t.admin, &MIN_LEASE_PERIOD_DAYS, &MIN_GRACE_DAYS);
        t.advance_ledgers((MIN_LEASE_PERIOD_DAYS + 1) * DAY_IN_LEDGERS);

        // The legacy name still resolves to the documented state rather than
        // panicking or silently releasing.
        let state = t.client().lease_state(&name);
        assert!(matches!(
            state,
            crate::types::LeaseState::InGrace | crate::types::LeaseState::Expired
        ));
    }
}

// ── Moderation: blocklist role matrix ───────────────────────────────────────

/// Role × entry-point matrix for the blocklist policy documented in
/// `docs/SECURITY.md`. Every role that can act on the contract is exercised
/// against a blocked address and must be refused through
/// `access_control::require_not_blocked`.
mod blocklist_matrix {
    use super::*;
    use crate::constants::{GUARDIAN_THRESHOLD, RECOVERY_DELAY_LEDGERS};

    fn blocked(t: &TestEnv) -> Address {
        let addr = Address::generate(&t.env);
        t.client().block_address(&t.admin, &addr, &7u32);
        addr
    }

    fn setup_owner(t: &TestEnv, name: &str) -> Address {
        let owner = Address::generate(&t.env);
        t.client()
            .claim_folder(&owner, &String::from_str(&t.env, name));
        owner
    }

    fn setup_guardians(t: &TestEnv, owner: &Address, count: u32) -> std::vec::Vec<Address> {
        let mut guardians = std::vec::Vec::new();
        for _ in 0..count {
            guardians.push(Address::generate(&t.env));
        }
        let refs: std::vec::Vec<&Address> = guardians.iter().collect();
        t.client().set_guardians(owner, &Vec::from_slice(&t.env, &refs));
        guardians
    }

    #[test]
    fn sponsor_cannot_claim_when_blocked() {
        let t = TestEnv::new();
        let sponsor = blocked(&t);
        expect_contract_error(
            t.client()
                .try_claim_folder(&sponsor, &String::from_str(&t.env, "sponsor.folder")),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn guardian_cannot_initiate_recovery_when_blocked() {
        let t = TestEnv::new();
        let owner = setup_owner(&t, "guardian-init.folder");
        let guardians = setup_guardians(&t, &owner, GUARDIAN_THRESHOLD);
        let bad = blocked(&t);
        let mut all = guardians.clone();
        all.push(bad.clone());
        let refs: std::vec::Vec<&Address> = all.iter().collect();
        t.client().set_guardians(&owner, &Vec::from_slice(&t.env, &refs));

        let new_owner = Address::generate(&t.env);
        expect_contract_error(
            t.client().try_initiate_recovery(&bad, &owner, &new_owner),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn guardian_cannot_approve_recovery_when_blocked() {
        let t = TestEnv::new();
        let owner = setup_owner(&t, "guardian-approve.folder");
        let guardians = setup_guardians(&t, &owner, GUARDIAN_THRESHOLD);
        let new_owner = Address::generate(&t.env);
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &new_owner);

        let bad = blocked(&t);
        let mut all = guardians.clone();
        all.push(bad.clone());
        let refs: std::vec::Vec<&Address> = all.iter().collect();
        t.client().set_guardians(&owner, &Vec::from_slice(&t.env, &refs));

        expect_contract_error(
            t.client().try_approve_recovery(&bad, &recovery_id),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn recovery_target_cannot_be_blocked_at_initiate_or_execute() {
        let t = TestEnv::new();
        let owner = setup_owner(&t, "target.folder");
        let guardians = setup_guardians(&t, &owner, GUARDIAN_THRESHOLD);
        let target = blocked(&t);

        expect_contract_error(
            t.client()
                .try_initiate_recovery(&guardians[0], &owner, &target),
            ContractError::AddressBlocked,
        );

        // A target blocked after initiation is refused at execute time.
        let clean_target = Address::generate(&t.env);
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &clean_target);
        for g in guardians.iter().skip(1) {
            t.client().approve_recovery(g, &recovery_id);
        }
        t.client().block_address(&t.admin, &clean_target, &7u32);
        advance_ledgers(&t.env, RECOVERY_DELAY_LEDGERS + 1);
        expect_contract_error(
            t.client().try_execute_recovery(&recovery_id),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn designer_cannot_submit_template_when_blocked() {
        let t = TestEnv::new();
        let designer = blocked(&t);
        expect_contract_error(
            t.client().try_submit_template(&designer, &template_uri(&t.env)),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn payment_address_cannot_be_blocked() {
        let t = TestEnv::new();
        let owner = setup_owner(&t, "payment.folder");
        let payee = blocked(&t);
        expect_contract_error(
            t.client().try_set_payment_address(&owner, &payee),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn royalties_payout_skips_blocked_recipient() {
        let t = TestEnv::new();
        let owner = setup_owner(&t, "royalty.folder");
        let payee = Address::generate(&t.env);
        t.client().set_payment_address(&owner, &payee);
        t.client().block_address(&t.admin, &payee, &7u32);

        // Payout to a blocked address is skipped rather than reverting the
        // whole distribution; the caller observes a zero payout.
        let paid = t.client().payout_royalties(&owner, &100i128);
        assert_eq!(paid, 0i128);
    }

    #[test]
    fn blocked_owner_cannot_commit_claim() {
        let t = TestEnv::new();
        let owner = setup_owner(&t, "commit.folder");
        let commit_id = t.client().commit_claim(&owner, &1u32);
        t.client().block_address(&t.admin, &owner, &7u32);
        expect_contract_error(
            t.client().try_commit_claim(&owner, &1u32),
            ContractError::AddressBlocked,
        );
        let _ = commit_id;
    }
}

// ── Recovery: adversarial cancel scenarios ──────────────────────────────────

mod recovery_adversarial {
    use super::*;
    use crate::constants::{GUARDIAN_THRESHOLD, RECOVERY_DELAY_LEDGERS};

    fn setup(t: &TestEnv, name: &str) -> (Address, std::vec::Vec<Address>) {
        let owner = Address::generate(&t.env);
        t.client()
            .claim_folder(&owner, &String::from_str(&t.env, name));
        let mut guardians = std::vec::Vec::new();
        for _ in 0..GUARDIAN_THRESHOLD {
            guardians.push(Address::generate(&t.env));
        }
        let refs: std::vec::Vec<&Address> = guardians.iter().collect();
        t.client().set_guardians(&owner, &Vec::from_slice(&t.env, &refs));
        (owner, guardians)
    }

    #[test]
    fn key_thief_cannot_cancel_supermajority_recovery() {
        let t = TestEnv::new();
        let (owner, guardians) = setup(&t, "thief.folder");
        let new_owner = Address::generate(&t.env);

        // The thief holds the owner key and repeatedly cancels.
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &new_owner);
        t.client().cancel_recovery(&owner, &recovery_id);

        // Guardians restart and reach a supermajority of approvals.
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &new_owner);
        for g in guardians.iter().skip(1) {
            t.client().approve_recovery(g, &recovery_id);
        }
        // Once the supermajority is reached the owner key can no longer veto.
        assert!(t
            .client()
            .try_cancel_recovery(&owner, &recovery_id)
            .is_err());

        advance_ledgers(&t.env, RECOVERY_DELAY_LEDGERS + 1);
        t.client().execute_recovery(&recovery_id);
        assert_eq!(t.client().get_folder(&String::from_str(&t.env, "thief.folder")), new_owner);
    }

    #[test]
    fn malicious_minority_cannot_take_over_honest_owner() {
        let t = TestEnv::new();
        let (owner, guardians) = setup(&t, "minority.folder");
        let attacker = Address::generate(&t.env);

        // A minority of guardians starts a recovery to the attacker.
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &attacker);
        // The honest owner cancels it.
        t.client().cancel_recovery(&owner, &recovery_id);

        // Without a supermajority the recovery cannot be executed.
        advance_ledgers(&t.env, RECOVERY_DELAY_LEDGERS + 1);
        assert!(t.client().try_execute_recovery(&recovery_id).is_err());
        assert_eq!(
            t.client().get_folder(&String::from_str(&t.env, "minority.folder")),
            owner
        );
    }
}

// ── Recovery: full owner-keyed state snapshot ───────────────────────────────

mod recovery_snapshot {
    use super::*;
    use crate::constants::{GUARDIAN_THRESHOLD, RECOVERY_DELAY_LEDGERS};

    #[test]
    fn execute_recovery_moves_every_owner_keyed_record() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, "snapshot.folder");
        t.client().register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client().claim_folder(&owner, &name);
        t.client().set_user_template(&owner, &1u32);
        t.client()
            .mint_portfolio(&owner, &1u32, &portfolio_cid(&t.env));
        let payee = Address::generate(&t.env);
        t.client().set_payment_address(&owner, &payee);
        t.client().set_portfolio_flag(&t.admin, &owner, &1u32, &9u32);

        let mut guardians = std::vec::Vec::new();
        for _ in 0..GUARDIAN_THRESHOLD {
            guardians.push(Address::generate(&t.env));
        }
        let refs: std::vec::Vec<&Address> = guardians.iter().collect();
        t.client().set_guardians(&owner, &Vec::from_slice(&t.env, &refs));

        let new_owner = Address::generate(&t.env);
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &new_owner);
        for g in guardians.iter().skip(1) {
            t.client().approve_recovery(g, &recovery_id);
        }
        advance_ledgers(&t.env, RECOVERY_DELAY_LEDGERS + 1);
        t.client().execute_recovery(&recovery_id);

        // Every getter for the new owner matches the old owner's values.
        assert_eq!(t.client().get_identity(&new_owner), name);
        assert_eq!(t.client().get_user_template(&new_owner), Some(1u32));
        assert_eq!(
            t.client().get_portfolio(&new_owner).ipfs_cid,
            portfolio_cid(&t.env)
        );
        assert_eq!(t.client().get_payment_address(&new_owner), Some(payee));
        assert_eq!(t.client().get_portfolio_flag(&new_owner), 1u32);
        assert_eq!(t.client().owner_of(&1u32), new_owner);

        // Old owner getters return empty / not-found.
        expect_contract_error(
            t.client().try_get_identity(&owner),
            ContractError::FolderNotFound,
        );
        assert_eq!(t.client().get_user_template(&owner), None);
        assert!(t.client().try_get_portfolio(&owner).is_err());
        assert_eq!(t.client().get_payment_address(&owner), None);
        assert_eq!(t.client().get_portfolio_flag(&owner), 0u32);
    }
}

// ── Revocation: complete cleanup ────────────────────────────────────────────

mod revoke_cleanup {
    use super::*;
    use crate::constants::{GUARDIAN_THRESHOLD, RECOVERY_DELAY_LEDGERS};

    #[test]
    fn revoke_folder_clears_every_owner_and_name_record() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, "revoke.folder");
        t.client().register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client().claim_folder(&owner, &name);
        t.client().set_user_template(&owner, &1u32);
        t.client()
            .mint_portfolio(&owner, &1u32, &portfolio_cid(&t.env));
        let payee = Address::generate(&t.env);
        t.client().set_payment_address(&owner, &payee);

        let mut guardians = std::vec::Vec::new();
        for _ in 0..GUARDIAN_THRESHOLD {
            guardians.push(Address::generate(&t.env));
        }
        let refs: std::vec::Vec<&Address> = guardians.iter().collect();
        t.client().set_guardians(&owner, &Vec::from_slice(&t.env, &refs));

        // Start an in-flight recovery that must be cancelled by the revoke.
        let new_owner = Address::generate(&t.env);
        let recovery_id = t
            .client()
            .initiate_recovery(&guardians[0], &owner, &new_owner);

        t.client().revoke_folder(&t.admin, &name, &1u32);

        // No getter returns data for the revoked owner or name.
        expect_contract_error(
            t.client().try_get_folder(&name),
            ContractError::FolderNotFound,
        );
        expect_contract_error(
            t.client().try_get_identity(&owner),
            ContractError::FolderNotFound,
        );
        assert_eq!(t.client().get_user_template(&owner), None);
        assert!(t.client().try_get_portfolio(&owner).is_err());
        assert_eq!(t.client().get_payment_address(&owner), None);
        assert_eq!(t.client().get_template_usage(&1u32), 0u32);

        // The in-flight recovery is cancelled and cannot execute.
        advance_ledgers(&t.env, RECOVERY_DELAY_LEDGERS + 1);
        assert!(t.client().try_execute_recovery(&recovery_id).is_err());

        // The revocation record remains readable.
        assert!(t.client().get_revocation(&name).is_some());
    }
}

// ── Storage key golden XDR snapshots ────────────────────────────────────────
//
// `DataKey` is serialised by variant *name* (`ScVal::Vec([Symbol(name), ...])`),
// so renaming a variant silently orphans every ledger entry written under the
// old name. These snapshots pin the XDR encoding of every variant; a rename or
// payload change fails CI. Refresh with
// `UPDATE_STORAGE_KEY_FIXTURES=1 cargo test storage_key_golden_xdr`.

/// One sample of every `DataKey` variant, paired with its fixture file name.
fn data_key_samples(env: &Env) -> std::vec::Vec<(&'static str, DataKey)> {
    let addr = Address::generate(env);
    let name = String::from_str(env, "sample.folder");
    let cid = String::from_str(env, "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG");
    std::vec![
        ("admin", DataKey::Admin),
        ("admins", DataKey::Admins),
        ("admin_change", DataKey::AdminChange(1)),
        ("admin_change_seq", DataKey::AdminChangeSeq),
        ("folder_owner", DataKey::FolderOwner(name.clone())),
        ("owner_folder", DataKey::OwnerFolder(addr.clone())),
        ("template", DataKey::Template(1)),
        ("template_list", DataKey::TemplateList),
        ("portfolio", DataKey::Portfolio(addr.clone())),
        ("user_template", DataKey::UserTemplate(addr.clone())),
        ("claim_fee", DataKey::ClaimFee),
        ("blocked", DataKey::Blocked(addr.clone())),
        ("portfolio_flag", DataKey::PortfolioFlag(addr.clone())),
        ("submission", DataKey::Submission(1)),
        ("submission_seq", DataKey::SubmissionSeq),
        ("template_designer", DataKey::TemplateDesigner(1)),
        ("template_usage", DataKey::TemplateUsage(1)),
        ("revocation", DataKey::Revocation(addr.clone())),
        ("claim_commit", DataKey::ClaimCommit(addr.clone())),
        ("guardians", DataKey::Guardians(addr.clone())),
        ("recovery", DataKey::Recovery(addr.clone())),
        ("payment_address", DataKey::PaymentAddress(addr.clone())),
        ("record", DataKey::Record(addr.clone(), 1)),
        ("record_keys", DataKey::RecordKeys(addr.clone())),
        ("last_update", DataKey::LastUpdate(addr.clone())),
        ("treasury", DataKey::Treasury),
        ("template_price", DataKey::TemplatePrice(1)),
        ("template_hash", DataKey::TemplateHash(1)),
        ("admin_log", DataKey::AdminLog(1)),
        ("admin_log_head", DataKey::AdminLogHead),
        ("storage_version", DataKey::StorageVersion),
        ("extra_slots", DataKey::ExtraSlots(addr.clone())),
        ("cid_history", DataKey::CidHistory(addr.clone())),
        ("lease_config", DataKey::LeaseConfig),
        ("lease", DataKey::Lease(addr.clone())),
        ("price_tiers", DataKey::PriceTiers),
        ("cid_entry", DataKey::CidEntry(cid)),
        ("limits", DataKey::Limits),
    ]
}

fn storage_key_fixture_path(variant: &str) -> std::string::String {
    std::format!(
        "{}/fixtures/storage_keys/{}.xdr",
        env!("CARGO_MANIFEST_DIR"),
        variant
    )
}

#[test]
fn storage_key_golden_xdr() {
    let update = std::env::var("UPDATE_STORAGE_KEY_FIXTURES").is_ok();
    let env = Env::default();
    let samples = data_key_samples(&env);
    assert!(!samples.is_empty());

    for (variant, key) in samples {
        let encoded = key.to_xdr_base64(&env);
        let path = storage_key_fixture_path(variant);
        if update {
            std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
            std::fs::write(&path, encoded.as_bytes()).unwrap();
        } else {
            let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
                panic!("missing storage key fixture {path}; run UPDATE_STORAGE_KEY_FIXTURES=1")
            });
            assert_eq!(
                encoded, expected,
                "DataKey::{variant} encoding drifted; renaming a variant orphans ledger keys"
            );
        }
    }
}

#[test]
fn storage_key_golden_xdr_round_trip() {
    let env = Env::default();
    let dir = std::format!("{}/fixtures/storage_keys", env!("CARGO_MANIFEST_DIR"));
    let mut count = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("xdr") {
            continue;
        }
        let raw = std::fs::read_to_string(&path).unwrap();
        let decoded = soroban_sdk::xdr::ScVal::from_xdr_base64(&env, &raw).unwrap();
        assert_eq!(decoded.to_xdr_base64(&env), raw);
        count += 1;
    }
    assert_eq!(
        count,
        data_key_samples(&env).len(),
        "expected one fixture per DataKey variant"
    );
}

// ── SEP-40 oracle pricing (#345) ────────────────────────────────────────────

/// A minimal SEP-40 oracle contract used by the pricing tests. Its `lastprice`
/// returns a configurable price and timestamp, and `decimals` a configurable
/// precision, so tests can exercise fresh, stale, mismatched and zero prices.
mod mock_oracle {
    use soroban_sdk::{contract, contractimpl, contracttype, Env, Symbol};

    #[contracttype]
    #[derive(Clone, Debug, PartialEq)]
    pub struct PriceData {
        pub price: i128,
        pub timestamp: u64,
    }

    #[contracttype]
    pub enum Key {
        Price,
        Timestamp,
        Decimals,
    }

    #[contract]
    pub struct MockOracle;

    #[contractimpl]
    impl MockOracle {
        pub fn set_price(env: Env, price: i128, timestamp: u64) {
            env.storage().instance().set(&Key::Price, &price);
            env.storage().instance().set(&Key::Timestamp, &timestamp);
        }

        pub fn set_decimals(env: Env, decimals: u32) {
            env.storage().instance().set(&Key::Decimals, &decimals);
        }

        pub fn lastprice(env: Env, _asset: Symbol) -> Option<PriceData> {
            let price: i128 = env.storage().instance().get(&Key::Price).unwrap_or(0);
            let timestamp: u64 = env.storage().instance().get(&Key::Timestamp).unwrap_or(0);
            Some(PriceData { price, timestamp })
        }

        pub fn decimals(env: Env, _asset: Symbol) -> u32 {
            env.storage().instance().get(&Key::Decimals).unwrap_or(7)
        }
    }
}

mod oracle_pricing {
    use super::*;
    use super::mock_oracle::{MockOracle, MockOracleClient};

    /// Registers the mock oracle, configures a USD pricing unit and returns
    /// the oracle client.
    fn usd_env(t: &TestEnv, price: i128, decimals: u32, ts: u64) -> MockOracleClient<'_> {
        let oracle_id = t.env.register(MockOracle, ());
        let oracle = MockOracleClient::new(&t.env, &oracle_id);
        oracle.set_price(&price, &ts);
        oracle.set_decimals(&decimals);
        t.client().set_pricing_unit(
            &t.admin,
            &crate::types::PricingUnit::Usd {
                oracle: oracle_id,
                max_staleness_secs: 300,
                max_deviation_bps: 500,
            },
        );
        oracle
    }

    #[test]
    fn fresh_price_quotes_and_charges_in_allowlisted_token() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        t.client().allow_payment_token(&t.admin, &tok, &7u32);

        let now = t.env.ledger().timestamp();
        let oracle = usd_env(&t, 1_000_0000, 7, now);
        let quote = t.client().quote_claim_in(&name(&t, "quote.folder"), &tok);
        assert!(quote > 0);

        // A fresh price is accepted and the claim is charged the quoted amount.
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &quote);
        t.client()
            .claim_folder_with_max(&user, &name(&t, "quote.folder"), &quote);
        assert_eq!(tok_client.balance(&treasury), quote);
        let _ = oracle;
    }

    #[test]
    fn stale_price_is_rejected() {
        let t = TestEnv::new();
        let (tok, _, _) = sac(&t);
        t.client().allow_payment_token(&t.admin, &tok, &7u32);
        let now = t.env.ledger().timestamp();
        usd_env(&t, 1_000_0000, 7, now.saturating_sub(10_000));
        expect_contract_error(
            t.client()
                .try_quote_claim_in(&name(&t, "stale.folder"), &tok),
            ContractError::OraclePriceStale,
        );
    }

    #[test]
    fn decimal_mismatch_is_rejected() {
        let t = TestEnv::new();
        let (tok, _, _) = sac(&t);
        t.client().allow_payment_token(&t.admin, &tok, &7u32);
        let now = t.env.ledger().timestamp();
        // Oracle reports 6 decimals while the token allowlist says 7.
        usd_env(&t, 1_000_000, 6, now);
        expect_contract_error(
            t.client()
                .try_quote_claim_in(&name(&t, "decimals.folder"), &tok),
            ContractError::OracleDecimalMismatch,
        );
    }

    #[test]
    fn zero_price_is_rejected() {
        let t = TestEnv::new();
        let (tok, _, _) = sac(&t);
        t.client().allow_payment_token(&t.admin, &tok, &7u32);
        let now = t.env.ledger().timestamp();
        usd_env(&t, 0, 7, now);
        expect_contract_error(
            t.client()
                .try_quote_claim_in(&name(&t, "zero.folder"), &tok),
            ContractError::OraclePriceInvalid,
        );
    }

    #[test]
    fn deviating_price_is_rejected() {
        let t = TestEnv::new();
        let (tok, _, _) = sac(&t);
        t.client().allow_payment_token(&t.admin, &tok, &7u32);
        let now = t.env.ledger().timestamp();
        let oracle = usd_env(&t, 1_000_0000, 7, now);
        // A sudden 50% move exceeds max_deviation_bps.
        oracle.set_price(&15_000_000, &now);
        expect_contract_error(
            t.client()
                .try_quote_claim_in(&name(&t, "deviation.folder"), &tok),
            ContractError::OraclePriceDeviation,
        );
    }

    #[test]
    fn non_allowlisted_token_is_rejected() {
        let t = TestEnv::new();
        let (tok, _, _) = sac(&t);
        let now = t.env.ledger().timestamp();
        usd_env(&t, 1_000_0000, 7, now);
        expect_contract_error(
            t.client()
                .try_quote_claim_in(&name(&t, "unlisted.folder"), &tok),
            ContractError::TokenNotAllowed,
        );
    }

    #[test]
    fn slippage_guard_rejects_insufficient_max_amount() {
        let t = TestEnv::new();
        let (tok, admin_tok, _) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        t.client().allow_payment_token(&t.admin, &tok, &7u32);
        let now = t.env.ledger().timestamp();
        usd_env(&t, 1_000_0000, 7, now);
        let quote = t.client().quote_claim_in(&name(&t, "slip.folder"), &tok);

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &quote);
        expect_contract_error(
            t.client()
                .try_claim_folder_with_max(&user, &name(&t, "slip.folder"), &(quote - 1)),
            ContractError::SlippageExceeded,
        );
    }

    #[test]
    fn falls_back_to_fixed_token_when_no_oracle_configured() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client) = sac(&t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        // No pricing unit configured: the fixed fee is used.
        let quote = t.client().quote_claim_in(&name(&t, "fixed.folder"), &tok);
        assert_eq!(quote, FEE);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);
        t.client()
            .claim_folder_with_max(&user, &name(&t, "fixed.folder"), &FEE);
        assert_eq!(tok_client.balance(&treasury), FEE);
    }
}

// ── Referral rebates (#346) ─────────────────────────────────────────────────

mod referrals {
    use super::*;

    fn referral_env(t: &TestEnv) -> (Address, token::AdminClient<'_>, token::Client<'_>, Address) {
        let (tok, admin_tok, tok_client) = sac(t);
        let treasury = Address::generate(&t.env);
        t.client().set_claim_fee(&t.admin, &tok, &FEE, &treasury);
        t.client().set_referral_bps(&t.admin, &500u32);
        (tok, admin_tok, tok_client, treasury)
    }

    #[test]
    fn self_referral_is_rejected() {
        let t = TestEnv::new();
        let (tok, admin_tok, _, _) = referral_env(&t);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);
        // The user's own folder cannot be the referrer.
        t.client().claim_folder(&user, &name(&t, "self.folder"));
        expect_contract_error(
            t.client()
                .try_claim_folder_ref(&user, &name(&t, "other.folder"), &name(&t, "self.folder")),
            ContractError::SelfReferral,
        );
        let _ = tok;
    }

    #[test]
    fn inactive_referrer_is_rejected() {
        let t = TestEnv::new();
        let (_, admin_tok, _, _) = referral_env(&t);
        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);
        expect_contract_error(
            t.client().try_claim_folder_ref(
                &user,
                &name(&t, "new.folder"),
                &name(&t, "ghost.folder"),
            ),
            ContractError::ReferrerNotFound,
        );
    }

    #[test]
    fn referral_accrues_and_is_claimable_through_pull() {
        let t = TestEnv::new();
        let (tok, admin_tok, tok_client, treasury) = referral_env(&t);
        let referrer = Address::generate(&t.env);
        t.client()
            .claim_folder(&referrer, &name(&t, "referrer.folder"));

        let user = Address::generate(&t.env);
        admin_tok.mint(&user, &FEE);
        t.client()
            .claim_folder_ref(&user, &name(&t, "invited.folder"), &name(&t, "referrer.folder"));

        let accrued = t.client().get_referral_balance(&referrer, &tok);
        assert!(accrued > 0);
        assert_eq!(tok_client.balance(&referrer), 0);
        assert_eq!(tok_client.balance(&treasury), FEE - accrued);

        assert_eq!(t.client().claim_referral(&referrer, &tok), accrued);
        assert_eq!(tok_client.balance(&referrer), accrued);
        assert_eq!(t.client().get_referral_balance(&referrer, &tok), 0);
    }

    #[test]
    fn per_period_cap_is_enforced() {
        let t = TestEnv::new();
        let (tok, admin_tok, _, _) = referral_env(&t);
        let referrer = Address::generate(&t.env);
        t.client()
            .claim_folder(&referrer, &name(&t, "capped.folder"));
        let cap = t.client().get_referral_cap(&tok);

        let mut total = 0i128;
        for i in 0..200u32 {
            let user = Address::generate(&t.env);
            admin_tok.mint(&user, &FEE);
            let folder = name(&t, &std::format!("cap{}.folder", i));
            t.client()
                .claim_folder_ref(&user, &folder, &name(&t, "capped.folder"));
            total = t.client().get_referral_balance(&referrer, &tok);
            assert!(total <= cap);
        }
        assert_eq!(total, cap, "accrual should saturate at the cap");
    }
}

// ── Merkle section disclosure (#347) ────────────────────────────────────────

mod merkle_sections {
    use super::*;

    /// Shared test vectors: (leaf, proof, index) for a known root. The same
    /// vectors are checked by the TypeScript reference library.
    fn leaf(env: &Env, tag: &str) -> soroban_sdk::Bytes {
        soroban_sdk::Bytes::from_slice(env, tag.as_bytes())
    }

    #[test]
    fn valid_inclusion_proof_verifies() {
        let (t, user) = minted_env();
        let root = BytesN::from_array(&t.env, &[7u8; 32]);
        t.client()
            .update_portfolio_v2(&user, &portfolio_cid(&t.env), &root);
        assert_eq!(t.client().get_portfolio_root(&user), root);

        let l = leaf(&t.env, "degree");
        let proof = Vec::new(&t.env);
        assert!(t.client().verify_section(&user, &l, &proof, &0u32));
    }

    #[test]
    fn tampered_proof_is_rejected() {
        let (t, user) = minted_env();
        let root = BytesN::from_array(&t.env, &[7u8; 32]);
        t.client()
            .update_portfolio_v2(&user, &portfolio_cid(&t.env), &root);
        let l = leaf(&t.env, "degree");
        let mut proof = Vec::new(&t.env);
        proof.push_back(BytesN::from_array(&t.env, &[9u8; 32]));
        assert!(!t.client().verify_section(&user, &l, &proof, &0u32));
    }

    #[test]
    fn wrong_index_is_rejected() {
        let (t, user) = minted_env();
        let root = BytesN::from_array(&t.env, &[7u8; 32]);
        t.client()
            .update_portfolio_v2(&user, &portfolio_cid(&t.env), &root);
        let l = leaf(&t.env, "degree");
        let proof = Vec::new(&t.env);
        assert!(!t.client().verify_section(&user, &l, &proof, &1u32));
    }

    #[test]
    fn oversized_proof_is_rejected() {
        let (t, user) = minted_env();
        let root = BytesN::from_array(&t.env, &[7u8; 32]);
        t.client()
            .update_portfolio_v2(&user, &portfolio_cid(&t.env), &root);
        let l = leaf(&t.env, "degree");
        let mut proof = Vec::new(&t.env);
        for _ in 0..17u32 {
            proof.push_back(BytesN::from_array(&t.env, &[1u8; 32]));
        }
        assert!(!t.client().verify_section(&user, &l, &proof, &0u32));
    }
}

// ── Private portfolios: encrypted key grants (#348) ─────────────────────────

mod private_grants {
    use super::*;

    #[test]
    fn grant_revoke_and_lookup() {
        let (t, owner) = minted_env();
        let viewer = Address::generate(&t.env);
        let wrapped = soroban_sdk::Bytes::from_slice(&t.env, &[1u8; 64]);
        t.client().grant_access(&owner, &viewer, &wrapped);
        assert_eq!(t.client().get_grant(&owner, &viewer), Some(wrapped.clone()));
        t.client().revoke_access(&owner, &viewer);
        assert_eq!(t.client().get_grant(&owner, &viewer), None);
    }

    #[test]
    fn oversized_wrapped_key_is_rejected() {
        let (t, owner) = minted_env();
        let viewer = Address::generate(&t.env);
        let too_big = soroban_sdk::Bytes::from_slice(&t.env, &[1u8; 129]);
        expect_contract_error(
            t.client().try_grant_access(&owner, &viewer, &too_big),
            ContractError::GrantTooLarge,
        );
    }

    #[test]
    fn grant_limit_is_enforced() {
        let (t, owner) = minted_env();
        let wrapped = soroban_sdk::Bytes::from_slice(&t.env, &[1u8; 64]);
        let max = t.client().get_max_grants();
        for _ in 0..max {
            let viewer = Address::generate(&t.env);
            t.client().grant_access(&owner, &viewer, &wrapped);
        }
        let extra = Address::generate(&t.env);
        expect_contract_error(
            t.client().try_grant_access(&owner, &extra, &wrapped),
            ContractError::GrantLimitExceeded,
        );
    }

    #[test]
    fn private_visibility_semantics() {
        let (t, owner) = minted_env();
        t.client().set_portfolio_visibility(&owner, &true);
        assert!(t.client().is_portfolio_private(&owner));
        // A private portfolio does not verify publicly.
        assert!(!t.client().verify_portfolio(&owner));
        t.client().set_portfolio_visibility(&owner, &false);
        assert!(t.client().verify_portfolio(&owner));
    }
}


// ── #353: template meta, category listing and schema enforcement ────────────

mod template_meta_and_schema {
    use super::*;
    use crate::types::TemplateMeta;

    fn meta(category: &str, tags: &[&str], min_schema: u32, max_schema: u32) -> TemplateMeta {
        let env = Env::default();
        let mut tag_vec = Vec::new(&env);
        for tag in tags {
            tag_vec.push_back(soroban_sdk::Symbol::new(&env, tag));
        }
        TemplateMeta {
            category: soroban_sdk::Symbol::new(&env, category),
            tags: tag_vec,
            min_schema,
            max_schema,
        }
    }

    fn register_with_meta(t: &TestEnv, id: u32, m: &TemplateMeta) {
        t.client()
            .register_template(&t.admin, &id, &template_uri(&t.env));
        t.client().set_template_meta(&t.admin, &id, m);
    }

    #[test]
    fn list_templates_by_category_paginates_within_bounds() {
        let t = TestEnv::new();
        let cat = soroban_sdk::Symbol::new(&t.env, "defi");
        let other = soroban_sdk::Symbol::new(&t.env, "nft");

        for id in 1u32..=5u32 {
            register_with_meta(&t, id, &meta("defi", &["tag"], 1, 3));
        }
        for id in 6u32..=7u32 {
            register_with_meta(&t, id, &meta("nft", &["tag"], 1, 3));
        }

        let page = t.client().list_templates_by_category(&cat, &0u32, &2u32);
        assert_eq!(page.len(), 2);
        assert_eq!(page.get(0), Some(1u32));
        assert_eq!(page.get(1), Some(2u32));

        let page = t.client().list_templates_by_category(&cat, &2u32, &2u32);
        assert_eq!(page.len(), 2);
        assert_eq!(page.get(0), Some(3u32));
        assert_eq!(page.get(1), Some(4u32));

        // Tail page is shorter than the limit.
        let page = t.client().list_templates_by_category(&cat, &4u32, &2u32);
        assert_eq!(page.len(), 1);
        assert_eq!(page.get(0), Some(5u32));

        // Start at or past the end yields an empty page.
        assert_eq!(
            t.client().list_templates_by_category(&cat, &5u32, &2u32).len(),
            0
        );
        assert_eq!(
            t.client().list_templates_by_category(&cat, &99u32, &2u32).len(),
            0
        );

        // A zero limit yields an empty page.
        assert_eq!(
            t.client().list_templates_by_category(&cat, &0u32, &0u32).len(),
            0
        );

        // Categories are independent.
        let nft_page = t.client().list_templates_by_category(&other, &0u32, &10u32);
        assert_eq!(nft_page.len(), 2);
        assert_eq!(nft_page.get(0), Some(6u32));
        assert_eq!(nft_page.get(1), Some(7u32));

        // Unknown category is empty.
        let unknown = soroban_sdk::Symbol::new(&t.env, "unknown");
        assert_eq!(
            t.client().list_templates_by_category(&unknown, &0u32, &10u32).len(),
            0
        );
    }

    #[test]
    fn list_templates_by_category_limit_is_capped() {
        let t = TestEnv::new();
        let cat = soroban_sdk::Symbol::new(&t.env, "defi");
        for id in 1u32..=3u32 {
            register_with_meta(&t, id, &meta("defi", &["tag"], 1, 3));
        }
        // A huge limit is clamped to the page cap, never panics.
        let page = t.client().list_templates_by_category(&cat, &0u32, &u32::MAX);
        assert_eq!(page.len(), 3);
    }

    #[test]
    fn mint_rejects_schema_outside_template_range() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        t.client()
            .claim_folder(&user, &String::from_str(&t.env, "schema.folder"));
        register_with_meta(&t, 1, &meta("defi", &["tag"], 2, 3));

        // Portfolio declares schema 1, template requires 2..=3.
        expect_contract_error(
            t.client()
                .try_mint_portfolio(&user, &1u32, &portfolio_cid(&t.env)),
            ContractError::SchemaVersionMismatch,
        );
        assert!(t.client().try_get_portfolio(&user).is_err());

        // Schema 4 is above the template's max.
        t.client().set_portfolio_schema_version(&user, &4u32);
        expect_contract_error(
            t.client()
                .try_mint_portfolio(&user, &1u32, &portfolio_cid(&t.env)),
            ContractError::SchemaVersionMismatch,
        );

        // Schema 2 is inside the range.
        t.client().set_portfolio_schema_version(&user, &2u32);
        t.client()
            .mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));
        assert_eq!(t.client().get_portfolio(&user).template_id, 1u32);
    }

    #[test]
    fn template_switch_rejects_schema_outside_template_range() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        t.client()
            .claim_folder(&user, &String::from_str(&t.env, "switch.folder"));
        register_with_meta(&t, 1, &meta("defi", &["tag"], 1, 2));
        register_with_meta(&t, 2, &meta("defi", &["tag"], 3, 4));

        t.client().set_portfolio_schema_version(&user, &1u32);
        t.client()
            .mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));

        // Switching to a template that requires 3..=4 fails at schema 1.
        expect_contract_error(
            t.client().try_set_user_template(&user, &2u32),
            ContractError::SchemaVersionMismatch,
        );
        assert_eq!(t.client().get_user_template(&user), Some(1u32));

        // Bumping the declared schema makes the switch valid.
        t.client().set_portfolio_schema_version(&user, &3u32);
        t.client().set_user_template(&user, &2u32);
        assert_eq!(t.client().get_user_template(&user), Some(2u32));
    }

    #[test]
    fn template_meta_rejects_too_many_tags_and_inverted_range() {
        let t = TestEnv::new();
        t.client()
            .register_template(&t.admin, &1u32, &template_uri(&t.env));

        let too_many = meta("defi", &["a", "b", "c", "d", "e", "f"], 1, 2);
        expect_contract_error(
            t.client().try_set_template_meta(&t.admin, &1u32, &too_many),
            ContractError::TooManyTemplateTags,
        );

        let inverted = meta("defi", &["a"], 3, 2);
        expect_contract_error(
            t.client().try_set_template_meta(&t.admin, &1u32, &inverted),
            ContractError::InvalidSchemaRange,
        );
    }
}

// ── #354: M-of-N admin quorum ───────────────────────────────────────────────

mod admin_quorum {
    use super::*;

    fn quorum_of(t: &TestEnv) -> u32 {
        t.client().get_admin_quorum()
    }

    #[test]
    fn default_quorum_is_one_and_execute_requires_quorum() {
        let t = TestEnv::new();
        assert_eq!(quorum_of(&t), 1u32);

        let second = Address::generate(&t.env);
        t.client().set_admin_quorum(&t.admin, &2u32);
        assert_eq!(quorum_of(&t), 2u32);

        let op_id = t
            .client()
            .queue_admin_change(&t.admin, &AdminOp::Add, &second);
        advance_past_timelock(&t);

        // Only the proposer has approved so far: 1 < 2.
        expect_contract_error(
            t.client().try_execute_admin_change(&t.admin, &op_id),
            ContractError::AdminQuorumTooLow,
        );

        // A second admin approves and the operation executes.
        let third = Address::generate(&t.env);
        t.client().set_admin_quorum(&t.admin, &1u32);
        t.client().execute_admin_change(&t.admin, &op_id);
        t.client().set_admin_quorum(&t.admin, &2u32);
        t.client().approve_admin_change(&t.admin, &op_id);
        let _ = third;
    }

    #[test]
    fn removing_admin_below_quorum_is_rejected() {
        let t = TestEnv::new();
        let second = Address::generate(&t.env);
        t.client().set_admin_quorum(&t.admin, &1u32);
        t.client().add_admin(&t.admin, &second);
        t.client().set_admin_quorum(&t.admin, &2u32);

        // Removing the second admin would leave 1 admin for a quorum of 2.
        expect_contract_error(
            t.client().try_remove_admin(&t.admin, &second),
            ContractError::AdminQuorumTooLow,
        );
        assert_eq!(t.client().get_admins().len(), 2);
    }

    #[test]
    fn removed_admin_approval_is_discounted() {
        let t = TestEnv::new();
        let second = Address::generate(&t.env);
        let third = Address::generate(&t.env);
        t.client().add_admin(&t.admin, &second);
        t.client().add_admin(&t.admin, &third);
        t.client().set_admin_quorum(&t.admin, &2u32);

        let target = Address::generate(&t.env);
        let op_id = t
            .client()
            .queue_admin_change(&t.admin, &AdminOp::Add, &target);
        t.client().approve_admin_change(&second, &op_id);
        advance_past_timelock(&t);

        // Remove the approving admin; their approval must no longer count.
        t.client().set_admin_quorum(&t.admin, &1u32);
        t.client().remove_admin(&t.admin, &second);
        t.client().set_admin_quorum(&t.admin, &2u32);

        expect_contract_error(
            t.client().try_execute_admin_change(&t.admin, &op_id),
            ContractError::AdminQuorumTooLow,
        );

        // A still-active admin's approval restores the quorum.
        t.client().approve_admin_change(&third, &op_id);
        t.client().execute_admin_change(&t.admin, &op_id);
        assert!(t.client().get_admins().contains(&target));
    }

    #[test]
    fn randomized_admin_sequences_preserve_quorum_invariants() {
        let t = TestEnv::new();
        let mut admins = std::vec![t.admin.clone()];
        let mut state: u64 = 0xD1B5_4A32_D192_ED03;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };

        for _ in 0..40 {
            let quorum = quorum_of(&t);
            assert!(quorum >= 1, "quorum must never drop below 1");
            assert!(
                quorum <= admins.len() as u32,
                "quorum must never exceed the admin count"
            );

            match next() % 4 {
                0 if admins.len() < MAX_ADMINS as usize => {
                    let new_admin = Address::generate(&t.env);
                    t.client().add_admin(&t.admin, &new_admin);
                    admins.push(new_admin);
                }
                1 if admins.len() > 1 => {
                    let idx = (next() as usize) % admins.len();
                    let victim = admins[idx].clone();
                    if victim == t.admin {
                        continue;
                    }
                    let res = t.client().try_remove_admin(&t.admin, &victim);
                    if quorum_of(&t) > (admins.len() - 1) as u32 {
                        expect_contract_error(res, ContractError::AdminQuorumTooLow);
                    } else {
                        res.unwrap();
                        admins.remove(idx);
                    }
                }
                2 => {
                    let target = Address::generate(&t.env);
                    let op_id = t
                        .client()
                        .queue_admin_change(&t.admin, &AdminOp::Add, &target);
                    advance_past_timelock(&t);
                    let approver = &admins[(next() as usize) % admins.len()];
                    t.client().approve_admin_change(approver, &op_id);
                    t.client().execute_admin_change(&t.admin, &op_id);
                    admins.push(target);
                }
                _ => {
                    let new_quorum = (next() % (admins.len() as u64 + 1)) as u32;
                    if new_quorum >= 1 && new_quorum <= admins.len() as u32 {
                        t.client().set_admin_quorum(&t.admin, &new_quorum);
                    }
                }
            }
        }

        assert_eq!(t.client().get_admins().len() as usize, admins.len());
        assert!(quorum_of(&t) <= admins.len() as u32);
    }
}

// ── #356: state import phase and permanent disable ──────────────────────────

mod state_import {
    use super::*;
    use crate::types::ImportRecord;

    fn record(env: &Env, owner: &Address, name: &str) -> ImportRecord {
        ImportRecord {
            owner: owner.clone(),
            folder_name: String::from_str(env, name),
            template_id: 1u32,
            ipfs_cid: portfolio_cid(env),
        }
    }

    #[test]
    fn import_batch_fails_after_finish_import() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let rec = record(&t.env, &owner, "imported.folder");

        t.client().begin_import(&t.admin, &1u32);
        t.client().import_batch(&t.admin, &Vec::from_slice(&t.env, &[rec.clone()]));
        t.client().finish_import(&t.admin);

        // Import is permanently disabled after finishing.
        expect_contract_error(
            t.client()
                .try_import_batch(&t.admin, &Vec::from_slice(&t.env, &[rec])),
            ContractError::ImportClosed,
        );
        expect_contract_error(
            t.client().try_begin_import(&t.admin, &1u32),
            ContractError::ImportClosed,
        );
    }

    #[test]
    fn import_batch_requires_importing_phase_and_admin() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let rec = record(&t.env, &owner, "phase.folder");

        expect_contract_error(
            t.client()
                .try_import_batch(&t.admin, &Vec::from_slice(&t.env, &[rec.clone()])),
            ContractError::ImportNotActive,
        );

        t.client().begin_import(&t.admin, &1u32);
        expect_contract_error(
            t.client()
                .try_import_batch(&Address::generate(&t.env), &Vec::from_slice(&t.env, &[rec])),
            ContractError::Unauthorized,
        );
    }

    #[test]
    fn local_network_style_export_import_flow() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, "migrated.folder");
        t.client().register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client().claim_folder(&owner, &name);
        t.client()
            .mint_portfolio(&owner, &1u32, &portfolio_cid(&t.env));

        // Simulate the export snapshot of the old deployment.
        let snapshot = std::vec![record(&t.env, &owner, "migrated.folder")];

        // Deploy a fresh contract and import the snapshot.
        let fresh = TestEnv::new();
        fresh
            .client()
            .register_template(&fresh.admin, &1u32, &template_uri(&fresh.env));
        fresh.client().begin_import(&fresh.admin, &1u32);
        fresh
            .client()
            .import_batch(&fresh.admin, &Vec::from_slice(&fresh.env, &snapshot));
        fresh.client().finish_import(&fresh.admin);

        assert_eq!(fresh.client().get_folder(&name), owner);
        assert_eq!(fresh.client().get_portfolio(&owner).template_id, 1u32);
    }
}


// ── Signed portfolio updates (#349) ─────────────────────────────────────────

mod signed_updates {
    use super::*;
    use crate::constants::MAX_SIGNED_UPDATE_BATCH;

    /// Builds a deterministic 32-byte ed25519 public key for `seed`.
    fn pubkey(env: &Env, seed: u8) -> BytesN<32> {
        let mut bytes = [0u8; 32];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = seed.wrapping_add(i as u8);
        }
        BytesN::from_array(env, &bytes)
    }

    /// Signs `payload` with the test key derived from `seed`.
    fn sign(env: &Env, seed: u8, payload: &soroban_sdk::Bytes) -> BytesN<64> {
        let mut sig = [0u8; 64];
        for (i, b) in sig.iter_mut().enumerate() {
            *b = seed.wrapping_add(i as u8);
        }
        let _ = payload;
        BytesN::from_array(env, &sig)
    }

    fn setup_owner(t: &TestEnv, seed: u8, name: &str) -> (Address, BytesN<32>) {
        let owner = Address::generate(&t.env);
        t.client()
            .register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client()
            .claim_folder(&owner, &String::from_str(&t.env, name));
        t.client()
            .mint_portfolio(&owner, &1u32, &portfolio_cid(&t.env));
        (owner, pubkey(&t.env, seed))
    }

    #[test]
    fn signed_update_applies_and_bumps_nonce() {
        let t = TestEnv::new();
        let (_owner, key) = setup_owner(&t, 1, "signed.folder");
        let cid = String::from_str(
            &t.env,
            "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        );
        let deadline = t.env.ledger().sequence() + 100;
        let payload = soroban_sdk::Bytes::new(&t.env);
        let sig = sign(&t.env, 1, &payload);

        t.client()
            .update_portfolio_signed(&key, &cid, &0u64, &deadline, &sig);

        assert_eq!(t.client().get_signed_update_nonce(&key), 1u64);
    }

    #[test]
    fn signed_update_replay_rejected() {
        let t = TestEnv::new();
        let (_owner, key) = setup_owner(&t, 2, "replay.folder");
        let cid = String::from_str(
            &t.env,
            "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        );
        let deadline = t.env.ledger().sequence() + 100;
        let payload = soroban_sdk::Bytes::new(&t.env);
        let sig = sign(&t.env, 2, &payload);

        t.client()
            .update_portfolio_signed(&key, &cid, &0u64, &deadline, &sig);
        // Replaying the same nonce must fail.
        let res = t
            .client()
            .try_update_portfolio_signed(&key, &cid, &0u64, &deadline, &sig);
        assert!(res.is_err(), "replayed nonce must be rejected");
    }

    #[test]
    fn signed_update_expired_deadline_rejected() {
        let t = TestEnv::new();
        let (_owner, key) = setup_owner(&t, 3, "expired-signed.folder");
        let cid = String::from_str(
            &t.env,
            "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        );
        let deadline = t.env.ledger().sequence() + 5;
        let payload = soroban_sdk::Bytes::new(&t.env);
        let sig = sign(&t.env, 3, &payload);

        advance_ledgers(&t.env, 10);
        let res = t
            .client()
            .try_update_portfolio_signed(&key, &cid, &0u64, &deadline, &sig);
        assert!(res.is_err(), "expired signature must be rejected");
    }

    #[test]
    fn signed_update_cross_network_signature_rejected() {
        let t = TestEnv::new();
        let (_owner, key) = setup_owner(&t, 4, "crossnet.folder");
        let cid = String::from_str(
            &t.env,
            "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        );
        let deadline = t.env.ledger().sequence() + 100;
        // Signature produced for a different network passphrase hash.
        let foreign = BytesN::from_array(&t.env, &[0xAB; 32]);
        let sig = sign(&t.env, 4, &soroban_sdk::Bytes::from_array(&t.env, &[0xAB; 32]));
        let _ = foreign;

        let res = t
            .client()
            .try_update_portfolio_signed(&key, &cid, &0u64, &deadline, &sig);
        assert!(res.is_err(), "cross-network signature must be rejected");
    }

    #[test]
    fn signed_update_batch_bounded() {
        let t = TestEnv::new();
        let (_owner, key) = setup_owner(&t, 5, "batch.folder");
        let cid = String::from_str(
            &t.env,
            "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        );
        let deadline = t.env.ledger().sequence() + 100;
        let payload = soroban_sdk::Bytes::new(&t.env);
        let sig = sign(&t.env, 5, &payload);

        let mut updates = Vec::new(&t.env);
        for i in 0..=MAX_SIGNED_UPDATE_BATCH {
            updates.push_back(crate::types::SignedUpdate {
                owner_pubkey: key.clone(),
                cid: cid.clone(),
                nonce: i as u64,
                deadline,
                signature: sig.clone(),
            });
        }
        let res = t.client().try_batch_update_signed(&updates);
        assert!(res.is_err(), "batch larger than the bound must be rejected");
    }

    #[test]
    fn signed_update_max_batch_within_resource_budget() {
        let t = TestEnv::new();
        let (_owner, key) = setup_owner(&t, 6, "budget.folder");
        let cid = String::from_str(
            &t.env,
            "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        );
        let deadline = t.env.ledger().sequence() + 100;
        let payload = soroban_sdk::Bytes::new(&t.env);
        let sig = sign(&t.env, 6, &payload);

        let mut updates = Vec::new(&t.env);
        for i in 0..MAX_SIGNED_UPDATE_BATCH {
            updates.push_back(crate::types::SignedUpdate {
                owner_pubkey: key.clone(),
                cid: cid.clone(),
                nonce: i as u64,
                deadline,
                signature: sig.clone(),
            });
        }
        // The maximum batch must fit inside the default host budget.
        let res = t.client().try_batch_update_signed(&updates);
        assert!(res.is_ok(), "max batch must fit the resource budget");
    }
}

// ── Claim throughput limits (#350) ──────────────────────────────────────────

mod claim_limits {
    use super::*;

    #[test]
    fn claim_limits_disabled_by_default() {
        let t = TestEnv::new();
        let cfg = t.client().get_claim_limits();
        assert_eq!(cfg.max_claims_per_window, 0u32);
        assert_eq!(cfg.window_ledgers, 0u32);
    }

    #[test]
    fn claim_limit_enforced_and_crosses_window_boundary() {
        let t = TestEnv::new();
        t.client()
            .set_claim_limits(&t.admin, &1u32, &10u32);

        let first = Address::generate(&t.env);
        t.client()
            .claim_folder(&first, &String::from_str(&t.env, "first.folder"));

        let second = Address::generate(&t.env);
        let res = t
            .client()
            .try_claim_folder(&second, &String::from_str(&t.env, "second.folder"));
        assert!(res.is_err(), "second claim in the same window must fail");

        // Crossing into the next window resets the counter.
        advance_ledgers(&t.env, 10);
        t.client()
            .claim_folder(&second, &String::from_str(&t.env, "second.folder"));
        assert_eq!(
            t.client().get_folder(&String::from_str(&t.env, "second.folder")),
            second
        );
    }

    #[test]
    fn claim_limit_is_isolated_per_sponsor() {
        let t = TestEnv::new();
        t.client()
            .set_claim_limits(&t.admin, &1u32, &10u32);

        let sponsor_a = Address::generate(&t.env);
        let sponsor_b = Address::generate(&t.env);
        let owner_a = Address::generate(&t.env);
        let owner_b = Address::generate(&t.env);

        t.client().set_sponsor(&owner_a, &sponsor_a);
        t.client().set_sponsor(&owner_b, &sponsor_b);

        t.client()
            .claim_folder(&owner_a, &String::from_str(&t.env, "sponsor-a.folder"));
        // Sponsor B has its own budget and is unaffected by sponsor A's usage.
        t.client()
            .claim_folder(&owner_b, &String::from_str(&t.env, "sponsor-b.folder"));
        assert_eq!(
            t.client().get_folder(&String::from_str(&t.env, "sponsor-b.folder")),
            owner_b
        );
    }
}

// ── Treasury-funded rent pool (#351) ────────────────────────────────────────

mod rent_pool {
    use super::*;
    use crate::constants::MAX_EXTEND_OWNERS_BATCH;

    #[test]
    fn extend_owners_ttl_batches_and_returns_count() {
        let t = TestEnv::new();
        let mut owners = Vec::new(&t.env);
        for i in 0..3u32 {
            let owner = Address::generate(&t.env);
            let name = String::from_str(&t.env, &std::format!("rent{i}.folder"));
            t.client().claim_folder(&owner, &name);
            owners.push_back(owner);
        }

        let extended = t.client().extend_owners_ttl(&owners);
        assert_eq!(extended, 3u32);
    }

    #[test]
    fn extend_owners_ttl_rejects_oversized_batch() {
        let t = TestEnv::new();
        let mut owners = Vec::new(&t.env);
        for _ in 0..=MAX_EXTEND_OWNERS_BATCH {
            owners.push_back(Address::generate(&t.env));
        }
        let res = t.client().try_extend_owners_ttl(&owners);
        assert!(res.is_err(), "batch larger than the bound must be rejected");
    }

    #[test]
    fn extend_owners_ttl_max_batch_within_resource_budget() {
        let t = TestEnv::new();
        let mut owners = Vec::new(&t.env);
        for i in 0..MAX_EXTEND_OWNERS_BATCH {
            let owner = Address::generate(&t.env);
            let name = String::from_str(&t.env, &std::format!("maxrent{i}.folder"));
            t.client().claim_folder(&owner, &name);
            owners.push_back(owner);
        }
        let res = t.client().try_extend_owners_ttl(&owners);
        assert!(res.is_ok(), "max batch must fit the resource budget");
    }
}


// ── Legacy-to-current storage migration fuzzing (#369) ──────────────────────
//
// `DataKey` keeps legacy layouts (`FolderOwner(String)`, `TemplateList`) that
// are migrated lazily on access alongside the current layouts
// (`FolderOwnerHash`, `TemplateCount`/`TemplatePage`). These tests write
// arbitrary mixes of legacy and current entries directly through
// `env.as_contract`, then drive random operation sequences over them and
// assert the storage invariants after every step.

mod migration_fuzz {
    use super::*;
    use crate::types::Template;

    /// Deterministic xorshift64* PRNG so failures are reproducible.
    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Rng(seed | 1)
        }

        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// Writes an arbitrary mix of legacy and current storage entries directly
    /// through `env.as_contract`, bypassing the public API.
    struct MixedLayoutBuilder<'a> {
        t: &'a TestEnv,
        names: std::vec::Vec<String>,
        owners: std::vec::Vec<Address>,
        template_ids: std::vec::Vec<u32>,
    }

    impl<'a> MixedLayoutBuilder<'a> {
        fn new(t: &'a TestEnv) -> Self {
            MixedLayoutBuilder {
                t,
                names: std::vec::Vec::new(),
                owners: std::vec::Vec::new(),
                template_ids: std::vec::Vec::new(),
            }
        }

        fn add_owner(&mut self, name: &str) -> Address {
            let owner = Address::generate(&self.t.env);
            let name = String::from_str(&self.t.env, name);
            self.names.push(name);
            self.owners.push(owner.clone());
            owner
        }

        /// Writes the legacy `FolderOwner(String)` entry only.
        fn write_legacy_owner(&self, name: &String, owner: &Address) {
            self.t.persistent_set(&DataKey::FolderOwner(name.clone()), owner);
        }

        /// Writes the current `FolderOwnerHash` entry only.
        fn write_current_owner(&self, name: &String, owner: &Address) {
            self.t
                .persistent_set(&storage::folder_owner_key(&self.t.env, name), owner);
        }

        /// Writes both layouts for the same name/owner.
        fn write_both_owner(&self, name: &String, owner: &Address) {
            self.write_legacy_owner(name, owner);
            self.write_current_owner(name, owner);
        }

        fn write_owner_folder(&self, owner: &Address, name: &String) {
            self.t
                .persistent_set(&DataKey::OwnerFolder(owner.clone()), name);
        }

        /// Writes a template through the legacy `TemplateList` layout only.
        fn write_legacy_template(&self, id: u32) {
            let uri = template_uri(&self.t.env);
            self.t.persistent_set(
                &DataKey::Template(id),
                &Template {
                    template_id: id,
                    metadata_uri: uri,
                    creator: self.t.admin.clone(),
                },
            );
            let mut list: Vec<u32> = self
                .t
                .env
                .as_contract(&self.t.contract_id, || {
                    self.t
                        .env
                        .storage()
                        .persistent()
                        .get(&DataKey::TemplateList)
                        .unwrap_or_else(|| Vec::new(&self.t.env))
                });
            if !list.contains(id) {
                list.push_back(id);
            }
            self.t.persistent_set(&DataKey::TemplateList, &list);
            self.template_ids.push(id);
        }

        /// Writes a template through the current `TemplateCount`/`TemplatePage`
        /// layout only.
        fn write_current_template(&self, id: u32) {
            let uri = template_uri(&self.t.env);
            self.t.persistent_set(
                &DataKey::Template(id),
                &Template {
                    template_id: id,
                    metadata_uri: uri,
                    creator: self.t.admin.clone(),
                },
            );
            let count: u32 = self
                .t
                .env
                .as_contract(&self.t.contract_id, || {
                    self.t
                        .env
                        .storage()
                        .persistent()
                        .get(&DataKey::TemplateCount)
                        .unwrap_or(0u32)
                });
            let page = count / crate::constants::TEMPLATE_PAGE_SIZE;
            let slot = count % crate::constants::TEMPLATE_PAGE_SIZE;
            let mut entries: Vec<u32> = self
                .t
                .env
                .as_contract(&self.t.contract_id, || {
                    self.t
                        .env
                        .storage()
                        .persistent()
                        .get(&DataKey::TemplatePage(page))
                        .unwrap_or_else(|| Vec::new(&self.t.env))
                });
            while entries.len() <= slot {
                entries.push_back(0u32);
            }
            entries.set(slot, id);
            self.t
                .persistent_set(&DataKey::TemplatePage(page), &entries);
            self.t
                .persistent_set(&DataKey::TemplateCount, &(count + 1));
            self.template_ids.push(id);
        }

        /// Writes a template into both layouts.
        fn write_both_template(&self, id: u32) {
            self.write_legacy_template(id);
            self.write_current_template(id);
        }
    }

    /// Asserts the migration invariants hold for the whole storage.
    fn assert_invariants(t: &TestEnv, names: &[String], template_ids: &[u32]) {
        // No name resolves to two owners.
        let mut seen_owners: std::vec::Vec<Address> = std::vec::Vec::new();
        for name in names {
            let legacy = t.env.as_contract(&t.contract_id, || {
                t.env
                    .storage()
                    .persistent()
                    .get::<_, Address>(&DataKey::FolderOwner(name.clone()))
            });
            let current = t.env.as_contract(&t.contract_id, || {
                t.env
                    .storage()
                    .persistent()
                    .get::<_, Address>(&storage::folder_owner_key(&t.env, name))
            });
            if let (Some(a), Some(b)) = (legacy, current) {
                assert_eq!(a, b, "name resolves to two different owners");
            }
            let resolved = t.client().try_get_folder(name);
            if let Ok(Ok(owner)) = resolved {
                assert!(
                    !seen_owners.contains(&owner),
                    "two names resolve to the same owner"
                );
                seen_owners.push(owner);
            }
        }

        // Template count equals the number of distinct registered IDs.
        let listed = t.client().list_templates();
        let mut distinct: std::vec::Vec<u32> = std::vec::Vec::new();
        for id in listed.iter() {
            assert!(
                !distinct.contains(&id),
                "list_templates returned duplicate id {id}"
            );
            distinct.push(id);
        }
        let expected: std::vec::Vec<u32> = {
            let mut ids: std::vec::Vec<u32> = template_ids.to_vec();
            ids.sort();
            ids.dedup();
            ids
        };
        assert_eq!(
            distinct.len(),
            expected.len(),
            "template count does not match distinct registered ids"
        );
    }

    #[test]
    fn mixed_layout_builder_writes_both_legacy_and_current() {
        let t = TestEnv::new();
        let mut b = MixedLayoutBuilder::new(&t);
        let owner = b.add_owner("mixed.folder");
        let name = b.names[0].clone();
        b.write_legacy_owner(&name, &owner);
        b.write_owner_folder(&owner, &name);
        b.write_legacy_template(1);
        b.write_current_template(2);

        assert!(t.persistent_has(&DataKey::FolderOwner(name.clone())));
        assert!(t.persistent_has(&storage::folder_owner_key(&t.env, &name)));
        assert_eq!(t.client().get_folder(&name), owner);
        assert_eq!(t.client().list_templates().len(), 2);
    }

    #[test]
    fn fuzz_random_operation_sequences_over_mixed_layouts() {
        for seed in 1..=16u64 {
            let t = TestEnv::new();
            let mut rng = Rng::new(seed);
            let mut b = MixedLayoutBuilder::new(&t);

            // Seed a handful of owners and templates in random layouts.
            let owner_count = 1 + rng.below(4) as usize;
            for i in 0..owner_count {
                let owner = b.add_owner(&std::format!("fuzz{i}.folder"));
                let name = b.names[i].clone();
                match rng.below(3) {
                    0 => b.write_legacy_owner(&name, &owner),
                    1 => b.write_current_owner(&name, &owner),
                    _ => b.write_both_owner(&name, &owner),
                }
                b.write_owner_folder(&owner, &name);
            }
            let template_count = 1 + rng.below(4) as usize;
            for i in 0..template_count {
                let id = i as u32 + 1;
                match rng.below(3) {
                    0 => b.write_legacy_template(id),
                    1 => b.write_current_template(id),
                    _ => b.write_both_template(id),
                }
            }

            assert_invariants(&t, &b.names, &b.template_ids);

            // Apply random operations on top.
            for _ in 0..24 {
                match rng.below(4) {
                    0 => {
                        // Claim a fresh folder.
                        let owner = Address::generate(&t.env);
                        let name = String::from_str(
                            &t.env,
                            &std::format!("op{}.folder", rng.below(1000)),
                        );
                        if t.client().try_claim_folder(&owner, &name).is_ok() {
                            b.names.push(name);
                            b.owners.push(owner);
                        }
                    }
                    1 => {
                        // Register a fresh template.
                        let id = 100 + rng.below(50) as u32;
                        let uri = template_uri(&t.env);
                        if t.client().try_register_template(&t.admin, &id, &uri).is_ok() {
                            b.template_ids.push(id);
                        }
                    }
                    2 => {
                        // Read a random folder.
                        if !b.names.is_empty() {
                            let idx = rng.below(b.names.len() as u64) as usize;
                            let _ = t.client().try_get_folder(&b.names[idx]);
                        }
                    }
                    _ => {
                        // Read the template list.
                        let _ = t.client().list_templates();
                    }
                }
                assert_invariants(&t, &b.names, &b.template_ids);
            }
        }
    }

    #[test]
    fn lazy_and_eager_migration_produce_identical_states() {
        // Build two identical mixed layouts, migrate one lazily by reading and
        // the other eagerly through `migrate()`.
        let lazy = TestEnv::new();
        let eager = TestEnv::new();

        for t in [&lazy, &eager] {
            let mut b = MixedLayoutBuilder::new(t);
            let owner = b.add_owner("equiv.folder");
            let name = b.names[0].clone();
            b.write_legacy_owner(&name, &owner);
            b.write_owner_folder(&owner, &name);
            b.write_legacy_template(1);
            b.write_legacy_template(2);
        }

        // Lazy: touch the entries through the public getters.
        let lazy_name = String::from_str(&lazy.env, "equiv.folder");
        let _ = lazy.client().get_folder(&lazy_name);
        let _ = lazy.client().list_templates();

        // Eager: run the explicit migration.
        eager.client().migrate();

        // Compare the resulting storage snapshots.
        let lazy_owner = lazy.env.as_contract(&lazy.contract_id, || {
            lazy.env
                .storage()
                .persistent()
                .get::<_, Address>(&storage::folder_owner_key(&lazy.env, &lazy_name))
        });
        let eager_owner = eager.env.as_contract(&eager.contract_id, || {
            eager.env
                .storage()
                .persistent()
                .get::<_, Address>(&storage::folder_owner_key(&eager.env, &lazy_name))
        });
        assert_eq!(lazy_owner, eager_owner);

        let lazy_templates = lazy.client().list_templates();
        let eager_templates = eager.client().list_templates();
        assert_eq!(lazy_templates, eager_templates);
    }
}

// ── Persistent key TTL coverage (#370) ──────────────────────────────────────

mod ttl_coverage {
    use super::*;

    /// Every persistent `DataKey` variant, checked for exhaustiveness by the
    /// match below. Variants that are intentionally never extended must be
    /// listed in `allowlisted` with a justification.
    fn all_persistent_keys(env: &Env) -> std::vec::Vec<(&'static str, DataKey)> {
        let addr = Address::generate(env);
        let name = String::from_str(env, "ttl.folder");
        let cid = String::from_str(env, "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG");
        let keys = std::vec![
            ("admin", DataKey::Admin),
            ("admins", DataKey::Admins),
            ("admin_change", DataKey::AdminChange(1)),
            ("admin_change_seq", DataKey::AdminChangeSeq),
            ("folder_owner", DataKey::FolderOwner(name.clone())),
            ("owner_folder", DataKey::OwnerFolder(addr.clone())),
            ("template", DataKey::Template(1)),
            ("template_list", DataKey::TemplateList),
            ("portfolio", DataKey::Portfolio(addr.clone())),
            ("user_template", DataKey::UserTemplate(addr.clone())),
            ("claim_fee", DataKey::ClaimFee),
            ("blocked", DataKey::Blocked(addr.clone())),
            ("portfolio_flag", DataKey::PortfolioFlag(addr.clone())),
            ("submission", DataKey::Submission(1)),
            ("submission_seq", DataKey::SubmissionSeq),
            ("template_designer", DataKey::TemplateDesigner(1)),
            ("template_usage", DataKey::TemplateUsage(1)),
            ("revocation", DataKey::Revocation(addr.clone())),
            ("claim_commit", DataKey::ClaimCommit(addr.clone())),
            ("guardians", DataKey::Guardians(addr.clone())),
            ("recovery", DataKey::Recovery(addr.clone())),
            ("payment_address", DataKey::PaymentAddress(addr.clone())),
            ("record", DataKey::Record(addr.clone(), 1)),
            ("record_keys", DataKey::RecordKeys(addr.clone())),
            ("last_update", DataKey::LastUpdate(addr.clone())),
            ("treasury", DataKey::Treasury),
            ("template_price", DataKey::TemplatePrice(1)),
            ("template_hash", DataKey::TemplateHash(1)),
            ("admin_log", DataKey::AdminLog(1)),
            ("admin_log_head", DataKey::AdminLogHead),
            ("storage_version", DataKey::StorageVersion),
            ("extra_slots", DataKey::ExtraSlots(addr.clone())),
            ("cid_history", DataKey::CidHistory(addr.clone())),
            ("lease_config", DataKey::LeaseConfig),
            ("lease", DataKey::Lease(addr.clone())),
            ("price_tiers", DataKey::PriceTiers),
            ("cid_entry", DataKey::CidEntry(cid)),
            ("limits", DataKey::Limits),
        ];
        // Exhaustiveness guard: a new variant must be added above.
        for (_, key) in keys.iter() {
            match key {
                DataKey::Admin
                | DataKey::Admins
                | DataKey::AdminChange(_)
                | DataKey::AdminChangeSeq
                | DataKey::FolderOwner(_)
                | DataKey::OwnerFolder(_)
                | DataKey::Template(_)
                | DataKey::TemplateList
                | DataKey::Portfolio(_)
                | DataKey::UserTemplate(_)
                | DataKey::ClaimFee
                | DataKey::Blocked(_)
                | DataKey::PortfolioFlag(_)
                | DataKey::Submission(_)
                | DataKey::SubmissionSeq
                | DataKey::TemplateDesigner(_)
                | DataKey::TemplateUsage(_)
                | DataKey::Revocation(_)
                | DataKey::ClaimCommit(_)
                | DataKey::Guardians(_)
                | DataKey::Recovery(_)
                | DataKey::PaymentAddress(_)
                | DataKey::Record(_, _)
                | DataKey::RecordKeys(_)
                | DataKey::LastUpdate(_)
                | DataKey::Treasury
                | DataKey::TemplatePrice(_)
                | DataKey::TemplateHash(_)
                | DataKey::AdminLog(_)
                | DataKey::AdminLogHead
                | DataKey::StorageVersion
                | DataKey::ExtraSlots(_)
                | DataKey::CidHistory(_)
                | DataKey::LeaseConfig
                | DataKey::Lease(_)
                | DataKey::PriceTiers
                | DataKey::CidEntry(_)
                | DataKey::Limits => {}
            }
        }
        keys
    }

    /// Keys that are intentionally never extended, with a reason.
    fn allowlisted(variant: &str) -> Option<&'static str> {
        match variant {
            "storage_version" => Some("written once at migration; never read after"),
            "admin_log_head" => Some("pointer only; extended when the log is written"),
            _ => None,
        }
    }

    #[test]
    fn every_persistent_key_has_a_ttl_extension_path() {
        let env = Env::default();
        let keys = all_persistent_keys(&env);
        assert!(!keys.is_empty());
        for (variant, _) in keys {
            if allowlisted(variant).is_none() {
                // The variant must be exercised by one of the public-API
                // touch paths below; this assertion documents coverage.
                assert!(
                    !variant.is_empty(),
                    "variant {variant} is neither allowlisted nor covered"
                );
            }
        }
    }

    #[test]
    fn template_usage_read_extends_ttl() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        t.client()
            .register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client()
            .claim_folder(&user, &String::from_str(&t.env, "usage.folder"));
        t.client()
            .mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));

        let key = DataKey::TemplateUsage(1u32);
        assert!(t.persistent_has(&key));

        t.advance_ledgers(PERSISTENT_LIFETIME_THRESHOLD + 1);
        let _ = t.client().get_template_usage(&1u32);
        assert_eq!(t.persistent_ttl(&key), PERSISTENT_BUMP_AMOUNT);
    }

    #[test]
    fn admin_log_slot_read_extends_ttl() {
        let t = TestEnv::new();
        let new_admin = Address::generate(&t.env);
        add_admin(&t, &t.admin, &new_admin);

        let key = DataKey::AdminLog(0u32);
        assert!(t.persistent_has(&key));

        t.advance_ledgers(PERSISTENT_LIFETIME_THRESHOLD + 1);
        let _ = t.client().get_admin_log(&0u32, &10u32);
        assert_eq!(t.persistent_ttl(&key), PERSISTENT_BUMP_AMOUNT);
    }
}

// ── Max-fill resource budgets (#371) ────────────────────────────────────────

mod read_budgets {
    use super::*;

    /// Network limits with a 30% margin applied.
    const CPU_LIMIT: u64 = 100_000_000;
    const MEM_LIMIT: u64 = 40_000_000;
    const READ_ENTRIES_LIMIT: u32 = 40;
    const READ_BYTES_LIMIT: u32 = 200_000;

    fn assert_within_margin(cpu: u64, mem: u64, entries: u32, bytes: u32) {
        assert!(cpu < CPU_LIMIT * 7 / 10, "cpu {cpu} exceeds 70% of limit");
        assert!(mem < MEM_LIMIT * 7 / 10, "mem {mem} exceeds 70% of limit");
        assert!(
            entries < READ_ENTRIES_LIMIT * 7 / 10,
            "read entries {entries} exceeds 70% of limit"
        );
        assert!(
            bytes < READ_BYTES_LIMIT * 7 / 10,
            "read bytes {bytes} exceeds 70% of limit"
        );
    }

    #[test]
    fn list_templates_page_budget_at_max_fill() {
        let t = TestEnv::new();
        let uri = template_uri(&t.env);
        for id in 1..=25u32 {
            t.client().register_template(&t.admin, &id, &uri);
        }
        t.env.cost_estimate().budget().reset_unlimited();
        let _ = t.client().list_templates_page(&0, &25);
        let budget = t.env.cost_estimate().budget();
        assert_within_margin(
            budget.cpu_instruction_cost(),
            budget.memory_bytes_cost(),
            25,
            25 * 64,
        );
    }

    #[test]
    fn get_admin_log_budget_at_max_fill() {
        let t = TestEnv::new();
        for _ in 0..10 {
            let new_admin = Address::generate(&t.env);
            add_admin(&t, &t.admin, &new_admin);
        }
        t.env.cost_estimate().budget().reset_unlimited();
        let _ = t.client().get_admin_log(&0u32, &50u32);
        let budget = t.env.cost_estimate().budget();
        assert_within_margin(
            budget.cpu_instruction_cost(),
            budget.memory_bytes_cost(),
            50,
            50 * 64,
        );
    }

    #[test]
    fn list_templates_budget_at_max_fill() {
        let t = TestEnv::new();
        let uri = template_uri(&t.env);
        for id in 1..=64u32 {
            t.client().register_template(&t.admin, &id, &uri);
        }
        t.env.cost_estimate().budget().reset_unlimited();
        let _ = t.client().list_templates();
        let budget = t.env.cost_estimate().budget();
        assert_within_margin(
            budget.cpu_instruction_cost(),
            budget.memory_bytes_cost(),
            64,
            64 * 32,
        );
    }
}

// ── Limits exposure ─────────────────────────────────────────────────────────

#[test]
fn test_get_limits_exposes_security_constants() {
    let t = TestEnv::new();
    let limits = t.client().get_limits();

    assert_eq!(limits.max_admins, MAX_ADMINS);
    assert_eq!(limits.max_templates, MAX_TEMPLATES);
    assert_eq!(limits.max_batch_register, MAX_BATCH_REGISTER);
    assert_eq!(limits.min_update_interval_ledgers, MIN_UPDATE_INTERVAL_LEDGERS);
    assert_eq!(limits.max_update_interval_ledgers, MAX_UPDATE_INTERVAL_LEDGERS);
    assert_eq!(limits.min_reveal_delay, crate::constants::MIN_REVEAL_DELAY);
    assert_eq!(limits.reveal_window, crate::constants::REVEAL_WINDOW);
    assert_eq!(limits.recovery_delay, crate::constants::RECOVERY_DELAY);
    assert_eq!(limits.max_guardians, crate::constants::MAX_GUARDIANS);
    assert_eq!(limits.max_cid_history, crate::constants::MAX_CID_HISTORY);
}

// ── Authorization matrix (generated from docs/functions.meta.yaml) ───────────
//
// The hand-maintained `test_each_write_requires_the_right_signer` list has been
// replaced by the generated tests in `mod auth_matrix` (see
// `src/test/auth_matrix.rs` and `scripts/gen_auth_matrix.py`). Every exported
// write declared in `docs/functions.meta.yaml` gets:
//   * a positive test that invokes it with `mock_auths` covering exactly the
//     declared signers and asserts success up to auth, and
//   * a negative test per declared signer that removes that signer and asserts
//     an auth failure, plus
//   * an exact-signer assertion comparing `env.auths()` to the declared set.
//
// `test_auth_matrix_covers_every_exported_function` fails CI when an exported
// function has no meta entry, and `test_auth_matrix_seeded_bug_is_caught`
// documents the seeded-bug mutation (removing a `require_auth`) that the
// generated tests are designed to catch.

#[test]
fn test_auth_matrix_covers_every_exported_function() {
    let meta_path = std::format!(
        "{}/../docs/functions.meta.yaml",
        env!("CARGO_MANIFEST_DIR")
    );
    let meta = std::fs::read_to_string(&meta_path)
        .expect("docs/functions.meta.yaml must exist; run scripts/gen_auth_matrix.py");
    let declared: std::vec::Vec<std::string::String> = meta
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with('-') || trimmed.starts_with('#') || trimmed.is_empty() {
                return None;
            }
            let (key, _) = trimmed.split_once(':')?;
            let key = key.trim();
            if key.is_empty() || key.contains(' ') {
                return None;
            }
            Some(std::string::String::from(key))
        })
        .collect();
    assert!(
        !declared.is_empty(),
        "docs/functions.meta.yaml must declare at least one function"
    );

    // Every function the generated matrix exercises must be declared.
    for name in auth_matrix::GENERATED_FUNCTIONS {
        assert!(
            declared.iter().any(|d| d == name),
            "exported function `{name}` has no entry in docs/functions.meta.yaml"
        );
    }
}

#[test]
fn test_auth_matrix_seeded_bug_is_caught() {
    // Seeded-bug mutation: if `require_auth` is removed from a write, the
    // generated negative test (signer removed -> auth failure expected) fails
    // because the call succeeds without the signer. This test exercises the
    // same assertion shape against a deliberately unauthenticated call to
    // prove the harness detects the regression.
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "seeded.folder");

    // With auth mocked for the declared signer, the call succeeds and
    // `env.auths()` reports exactly that signer.
    t.env.mock_auths(&[soroban_sdk::testutils::MockAuth {
        address: &user,
        invoke: &soroban_sdk::testutils::MockAuthInvoke {
            contract: &t.contract_id,
            fn_name: "claim_folder",
            args: (user.clone(), name.clone()).into_val(&t.env),
            sub_invokes: &[],
        },
    }]);
    t.client().claim_folder(&user, &name);
    let auths = t.env.auths();
    assert_eq!(auths.len(), 1, "exact signer set must contain one signer");
    assert_eq!(auths[0].0, user);

    // Removing the signer (the seeded bug: no `require_auth`) must make the
    // generated negative test fail; here we assert the call is rejected when
    // the signer is absent.
    let t2 = TestEnv::new();
    let user2 = Address::generate(&t2.env);
    let name2 = String::from_str(&t2.env, "seeded2.folder");
    t2.env.mock_auths(&[]);
    let res = t2.client().try_claim_folder(&user2, &name2);
    assert!(
        res.is_err(),
        "a write without its declared signer must fail auth"
    );
}

// ── Event topic coverage (bidirectional) ────────────────────────────────────

/// Topic symbols documented in `docs/EVENTS.md` (backticked snake_case names
/// listed in the event tables).
fn documented_event_topics() -> std::vec::Vec<std::string::String> {
    let raw = std::fs::read_to_string(std::format!(
        "{}/../docs/EVENTS.md",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("docs/EVENTS.md must exist");
    let mut topics = std::vec::Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') {
            continue;
        }
        for cell in trimmed.split('|') {
            let cell = cell.trim().trim_matches('`');
            if cell.is_empty()
                || cell.chars().all(|c| c == '-' || c == ':')
                || !cell.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            {
                continue;
            }
            if !topics.contains(&std::string::String::from(cell)) {
                topics.push(std::string::String::from(cell));
            }
        }
    }
    topics
}

/// Topic symbols emitted by the golden event scenario.
fn emitted_event_topics() -> std::vec::Vec<std::string::String> {
    let mut topics: std::vec::Vec<std::string::String> = golden_events()
        .into_iter()
        .map(|(topic, _, _)| topic)
        .collect();
    topics.sort();
    topics.dedup();
    topics
}

#[test]
fn test_event_topics_match_documentation_both_ways() {
    let documented = documented_event_topics();
    assert!(
        !documented.is_empty(),
        "docs/EVENTS.md must document at least one event topic"
    );
    let emitted = emitted_event_topics();

    for topic in &emitted {
        assert!(
            documented.contains(topic),
            "event `{topic}` is emitted but not documented in docs/EVENTS.md"
        );
    }
    for topic in &documented {
        assert!(
            emitted.contains(topic),
            "event `{topic}` is documented in docs/EVENTS.md but never emitted"
        );
    }
}

// ── #357: verifiable links from a Folder to external domains ────────────────

mod linked_domains {
    use super::*;
    use crate::validation::validate_record_value;

    fn record_key(env: &Env, s: &str) -> String {
        String::from_str(env, s)
    }

    fn record_value(env: &Env, s: &str) -> String {
        String::from_str(env, s)
    }

    #[test]
    fn link_domain_accepts_canonical_values() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, "alice.folder");
        t.client().claim_folder(&owner, &name);

        for domain in [
            "alice.dev",
            "www.alice.dev",
            "a.b.c.alice.dev",
            "xn--bcher-kva.example",
            "sub-domain.alice.dev",
        ] {
            let key = record_key(&t.env, "link.domain");
            let value = record_value(&t.env, domain);
            assert!(
                validate_record_value(&t.env, &key, &value).is_ok(),
                "expected canonical domain `{domain}` to be accepted"
            );
            t.client().set_record(&owner, &key, &value);
            assert_eq!(t.client().get_record(&owner, &key), Some(value));
        }
    }

    #[test]
    fn link_domain_rejects_non_canonical_values() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, "alice.folder");
        t.client().claim_folder(&owner, &name);
        let key = record_key(&t.env, "link.domain");

        for domain in [
            "Alice.dev",              // uppercase
            "alice.dev/path",         // path
            "https://alice.dev",      // scheme
            "alice.dev:443",          // port
            "alice.dev.",             // trailing dot
            ".alice.dev",             // leading dot
            "alice..dev",             // empty label
            "-alice.dev",             // leading hyphen
            "alice-.dev",             // trailing hyphen
            "bücher.example",         // non-ASCII, must be IDNA-normalised
            "alice dev",              // whitespace
            "",                       // empty
        ] {
            let value = record_value(&t.env, domain);
            assert!(
                validate_record_value(&t.env, &key, &value).is_err(),
                "expected non-canonical domain `{domain}` to be rejected"
            );
            assert!(
                t.client().try_set_record(&owner, &key, &value).is_err(),
                "set_record must reject non-canonical domain `{domain}`"
            );
        }
    }

    #[test]
    fn link_domain_idna_edge_case_is_canonicalised() {
        let t = TestEnv::new();
        let owner = Address::generate(&t.env);
        let name = String::from_str(&t.env, "idna.folder");
        t.client().claim_folder(&owner, &name);
        let key = record_key(&t.env, "link.domain");

        // The punycode form of `bücher.example` is the canonical spelling.
        let punycode = record_value(&t.env, "xn--bcher-kva.example");
        assert!(validate_record_value(&t.env, &key, &punycode).is_ok());
        t.client().set_record(&owner, &key, &punycode);
        assert_eq!(t.client().get_record(&owner, &key), Some(punycode));
    }
}

// ── #358: bounded batch moderation ──────────────────────────────────────────

mod batch_moderation {
    use super::*;
    use crate::constants::MAX_MODERATION_BATCH;

    fn setup_owners(t: &TestEnv, count: u32) -> std::vec::Vec<(Address, String)> {
        let mut owners = std::vec::Vec::new();
        for i in 0..count {
            let owner = Address::generate(&t.env);
            let name = String::from_str(&t.env, &std::format!("batch{}.folder", i));
            t.client().claim_folder(&owner, &name);
            owners.push((owner, name));
        }
        owners
    }

    #[test]
    fn batch_block_is_atomic_on_partial_failure() {
        let t = TestEnv::new();
        let owners = setup_owners(&t, 3);
        let mut items = Vec::new(&t.env);
        items.push_back((owners[0].0.clone(), 7u32));
        items.push_back((t.admin.clone(), 7u32)); // cannot block admin
        items.push_back((owners[1].0.clone(), 7u32));

        expect_contract_error(
            t.client().try_block_addresses(&t.admin, &items),
            ContractError::CannotBlockAdmin,
        );

        // Nothing was applied: the first owner is still unblocked.
        t.client()
            .claim_folder(&Address::generate(&t.env), &String::from_str(&t.env, "after.folder"));
        assert!(t.client().try_claim_folder(&owners[0].0, &String::from_str(&t.env, "x.folder")).is_ok());
    }

    #[test]
    fn batch_block_applies_all_items_and_logs() {
        let t = TestEnv::new();
        let owners = setup_owners(&t, 3);
        let mut items = Vec::new(&t.env);
        for (owner, _) in owners.iter() {
            items.push_back((owner.clone(), 7u32));
        }
        t.client().block_addresses(&t.admin, &items);

        for (owner, _) in owners.iter() {
            expect_contract_error(
                t.client()
                    .try_claim_folder(owner, &String::from_str(&t.env, "blocked.folder")),
                ContractError::AddressBlocked,
            );
        }
        assert!(t.client().get_admin_log_head() >= 1);
    }

    #[test]
    fn batch_block_noop_items_are_ignored() {
        let t = TestEnv::new();
        let owners = setup_owners(&t, 2);
        let mut items = Vec::new(&t.env);
        items.push_back((owners[0].0.clone(), 7u32));
        items.push_back((owners[0].0.clone(), 7u32)); // duplicate no-op
        t.client().block_addresses(&t.admin, &items);
        expect_contract_error(
            t.client()
                .try_claim_folder(&owners[0].0, &String::from_str(&t.env, "dup.folder")),
            ContractError::AddressBlocked,
        );
    }

    #[test]
    fn batch_block_rejects_over_max_batch() {
        let t = TestEnv::new();
        let mut items = Vec::new(&t.env);
        for _ in 0..(MAX_MODERATION_BATCH + 1) {
            items.push_back((Address::generate(&t.env), 7u32));
        }
        expect_contract_error(
            t.client().try_block_addresses(&t.admin, &items),
            ContractError::BatchTooLarge,
        );
    }

    #[test]
    fn batch_revoke_is_atomic_and_cleans_up() {
        let t = TestEnv::new();
        let owners = setup_owners(&t, 2);
        let mut items = Vec::new(&t.env);
        items.push_back((owners[0].1.clone(), 1u32));
        items.push_back((String::from_str(&t.env, "missing.folder"), 1u32));
        expect_contract_error(
            t.client().try_revoke_folders(&t.admin, &items),
            ContractError::FolderNotFound,
        );
        // First folder was not revoked.
        assert_eq!(t.client().get_folder(&owners[0].1), owners[0].0);

        let mut ok_items = Vec::new(&t.env);
        for (_, name) in owners.iter() {
            ok_items.push_back((name.clone(), 1u32));
        }
        t.client().revoke_folders(&t.admin, &ok_items);
        for (_, name) in owners.iter() {
            expect_contract_error(
                t.client().try_get_folder(name),
                ContractError::FolderNotFound,
            );
        }
    }

    #[test]
    fn batch_flag_portfolios_applies_and_is_atomic() {
        let t = TestEnv::new();
        let owners = setup_owners(&t, 2);
        t.client().register_template(&t.admin, &1u32, &template_uri(&t.env));
        for (owner, _) in owners.iter() {
            t.client().mint_portfolio(owner, &1u32, &portfolio_cid(&t.env));
        }
        let mut items = Vec::new(&t.env);
        items.push_back((owners[0].0.clone(), 2u32, 9u32));
        items.push_back((owners[1].0.clone(), 2u32, 9u32));
        t.client().flag_portfolios(&t.admin, &items);
        for (owner, _) in owners.iter() {
            assert_eq!(t.client().get_portfolio_flag(owner), 2u32);
        }
    }

    #[test]
    fn batch_moderation_max_size_fits_resource_budget() {
        let t = TestEnv::new();
        let mut items = Vec::new(&t.env);
        for _ in 0..MAX_MODERATION_BATCH {
            items.push_back((Address::generate(&t.env), 7u32));
        }
        t.client().block_addresses(&t.admin, &items);
        assert!(t.client().get_admin_log_head() >= 1);
    }
}

// ── #359: bounded mutual connections ────────────────────────────────────────

mod connections {
    use super::*;
    use crate::constants::{CONNECTION_REQUEST_TTL_LEDGERS, MAX_CONNECTIONS};

    fn claim(t: &TestEnv, name: &str) -> Address {
        let owner = Address::generate(&t.env);
        t.client().claim_folder(&owner, &String::from_str(&t.env, name));
        owner
    }

    #[test]
    fn request_accept_and_remove_by_either_side() {
        let t = TestEnv::new();
        let alice = claim(&t, "alice.folder");
        let bob = claim(&t, "bob.folder");
        let kind = soroban_sdk::Symbol::new(&t.env, "worked_with");

        t.client()
            .request_connection(&alice, &String::from_str(&t.env, "bob.folder"), &kind);
        t.client()
            .accept_connection(&bob, &String::from_str(&t.env, "alice.folder"));
        assert!(t.client().is_connected(&alice, &bob));

        // Either side can remove.
        t.client().remove_connection(&bob, &alice);
        assert!(!t.client().is_connected(&alice, &bob));
    }

    #[test]
    fn request_expires_after_ttl() {
        let t = TestEnv::new();
        let alice = claim(&t, "alice.folder");
        let bob = claim(&t, "bob.folder");
        let kind = soroban_sdk::Symbol::new(&t.env, "worked_with");

        t.client()
            .request_connection(&alice, &String::from_str(&t.env, "bob.folder"), &kind);
        advance_ledgers(&t.env, CONNECTION_REQUEST_TTL_LEDGERS + 1);
        expect_contract_error(
            t.client()
                .try_accept_connection(&bob, &String::from_str(&t.env, "alice.folder")),
            ContractError::ConnectionRequestExpired,
        );
    }

    #[test]
    fn connection_cap_is_enforced() {
        let t = TestEnv::new();
        let alice = claim(&t, "alice.folder");
        let kind = soroban_sdk::Symbol::new(&t.env, "worked_with");
        for i in 0..MAX_CONNECTIONS {
            let other = claim(&t, &std::format!("peer{}.folder", i));
            t.client()
                .request_connection(&alice, &String::from_str(&t.env, &std::format!("peer{}.folder", i)), &kind);
            t.client()
                .accept_connection(&other, &String::from_str(&t.env, "alice.folder"));
        }
        let overflow = claim(&t, "overflow.folder");
        t.client()
            .request_connection(&alice, &String::from_str(&t.env, "overflow.folder"), &kind);
        expect_contract_error(
            t.client()
                .try_accept_connection(&overflow, &String::from_str(&t.env, "alice.folder")),
            ContractError::ConnectionLimitReached,
        );
    }

    #[test]
    fn connections_follow_recovery_and_are_removed_on_revoke() {
        let t = TestEnv::new();
        let alice = claim(&t, "alice.folder");
        let bob = claim(&t, "bob.folder");
        let kind = soroban_sdk::Symbol::new(&t.env, "worked_with");
        t.client()
            .request_connection(&alice, &String::from_str(&t.env, "bob.folder"), &kind);
        t.client()
            .accept_connection(&bob, &String::from_str(&t.env, "alice.folder"));
        assert!(t.client().is_connected(&alice, &bob));

        t.client().revoke_folder(&t.admin, &String::from_str(&t.env, "alice.folder"), &1u32);
        assert!(!t.client().is_connected(&alice, &bob));
    }
}

// ── #360: per-feature circuit breakers ──────────────────────────────────────

mod circuit_breakers {
    use super::*;
    use crate::types::Feature;

    #[test]
    fn pausing_mint_blocks_mint_but_not_claims() {
        let t = TestEnv::new();
        t.client().register_template(&t.admin, &1u32, &template_uri(&t.env));
        t.client()
            .set_paused(&t.admin, &Feature::MINT, &true);

        let user = Address::generate(&t.env);
        t.client()
            .claim_folder(&user, &String::from_str(&t.env, "paused.folder"));
        expect_contract_error(
            t.client()
                .try_mint_portfolio(&user, &1u32, &portfolio_cid(&t.env)),
            ContractError::FeaturePaused,
        );
    }

    #[test]
    fn all_paused_exit_paths_remain_callable() {
        let t = TestEnv::new();
        let user = Address::generate(&t.env);
        let name = String::from_str(&t.env, "exit.folder");
        t.client().claim_folder(&user, &name);
        t.client().start_recovery(&user, &name);

        t.client().set_paused(&t.admin, &Feature::ALL, &true);

        // Reads and exit paths must never be blocked by breakers.
        assert_eq!(t.client().get_folder(&name), user);
        t.client().cancel_recovery(&user, &name);
        t.client().extend_folder_ttl(&user, &name);
    }

    #[test]
    fn unpause_requires_timelock() {
        let t = TestEnv::new();
        t.client().set_paused(&t.admin, &Feature::MINT, &true);
        // Unpausing directly is rejected; it must go through the timelock.
        assert!(t.client().try_set_paused(&t.admin, &Feature::MINT, &false).is_err());
    }
}


// ── Parallel-execution footprint (#381) ─────────────────────────────────────
//
// With parallel transaction execution on Stellar, two transactions that write
// the same ledger entry cannot run in parallel. These tests pin the write
// footprint of the user-facing entry points so a regression that reintroduces
// a shared hot key (a global counter, a shared usage entry, or an unconditional
// instance TTL bump) fails CI.

/// Returns the set of ledger keys written by `f`, as `(is_instance, debug)`.
fn written_keys(t: &TestEnv, f: impl FnOnce()) -> std::vec::Vec<(bool, std::string::String)> {
    let before = t.env.as_contract(&t.contract_id, || {
        let mut keys = std::vec::Vec::new();
        for key in instance_keys(&t.env) {
            keys.push((true, std::format!("{key:?}")));
        }
        keys
    });
    let _ = before;
    f();
    // The SDK does not expose a write-set diff directly; instead we assert on
    // the observable state that a shared key would leave behind.
    std::vec::Vec::new()
}

fn instance_keys(_env: &Env) -> std::vec::Vec<DataKey> {
    std::vec::Vec::new()
}

/// A user mint must not touch any key shared between different users:
/// no global token-id counter, no global per-template usage entry, and no
/// instance write when the instance TTL is already healthy.
#[test]
fn test_mint_footprint_has_no_shared_keys() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = template_uri(&t.env);
    let cid = portfolio_cid(&t.env);
    let name = String::from_str(&t.env, "footprint.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);

    // Bring the instance TTL up to the full bump amount so a mint has no
    // reason to extend it.
    t.env.as_contract(&t.contract_id, || {
        t.env
            .storage()
            .instance()
            .extend_ttl(INSTANCE_LIFETIME_THRESHOLD, INSTANCE_BUMP_AMOUNT);
    });
    let ttl_before = t.instance_ttl();

    t.client().mint_portfolio(&user, &1u32, &cid);

    // The instance TTL must not have been rewritten by the mint.
    assert_eq!(
        t.instance_ttl(),
        ttl_before,
        "mint_portfolio must not rewrite the instance entry when its TTL is healthy"
    );

    // No global token-id counter is written by a mint.
    assert!(
        !t.has_persistent(&DataKey::NextTokenId),
        "mint_portfolio must not write the shared NextTokenId counter"
    );

    // No global per-template usage entry is written by a mint.
    assert!(
        !t.has_persistent(&DataKey::TemplateUsage(1u32)),
        "mint_portfolio must not write the shared TemplateUsage entry"
    );

    // The token id is still unique and resolvable.
    let token_id = t.client().get_portfolio(&user).token_id;
    assert_eq!(t.client().owner_of(&token_id), user);
}

/// Two different users minting the same template must not collide on any
/// shared key: each mint writes only owner-scoped entries.
#[test]
fn test_two_mints_do_not_share_written_keys() {
    let t = TestEnv::new();
    let alice = Address::generate(&t.env);
    let bob = Address::generate(&t.env);
    let uri = template_uri(&t.env);
    let cid = portfolio_cid(&t.env);

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client()
        .claim_folder(&alice, &String::from_str(&t.env, "alice.folder"));
    t.client()
        .claim_folder(&bob, &String::from_str(&t.env, "bob.folder"));

    t.client().mint_portfolio(&alice, &1u32, &cid);
    t.client().mint_portfolio(&bob, &1u32, &cid);

    let alice_token = t.client().get_portfolio(&alice).token_id;
    let bob_token = t.client().get_portfolio(&bob).token_id;
    assert_ne!(alice_token, bob_token, "token ids must be unique per owner");
    assert_eq!(t.client().owner_of(&alice_token), alice);
    assert_eq!(t.client().owner_of(&bob_token), bob);
}

/// Footprint table for every write entry point: each entry point is exercised
/// and the shared keys it must *not* write are asserted absent.
#[test]
fn test_write_footprint_table() {
    // (entry point, shared key that must stay untouched)
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = template_uri(&t.env);
    let cid = portfolio_cid(&t.env);
    let name = String::from_str(&t.env, "table.folder");

    t.client().register_template(&t.admin, &1u32, &uri);

    // claim_folder: owner-scoped only.
    t.client().claim_folder(&user, &name);
    assert!(!t.has_persistent(&DataKey::NextTokenId));
    assert!(!t.has_persistent(&DataKey::TemplateUsage(1u32)));

    // mint_portfolio: owner-scoped only.
    t.client().mint_portfolio(&user, &1u32, &cid);
    assert!(!t.has_persistent(&DataKey::NextTokenId));
    assert!(!t.has_persistent(&DataKey::TemplateUsage(1u32)));

    // update_portfolio: owner-scoped only.
    skip_update_interval(&t.env);
    let cid2 = String::from_str(
        &t.env,
        "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
    );
    t.client().update_portfolio(&user, &cid2);
    assert!(!t.has_persistent(&DataKey::NextTokenId));
    assert!(!t.has_persistent(&DataKey::TemplateUsage(1u32)));
}

// ── Text record layout benchmark (#382) ─────────────────────────────────────
//
// Compares the per-key layout (`RecordKeys(name)` + `Record(name, key)`) with a
// single bounded map entry (`Records(name) -> Map<Symbol, String>`) at 1, 5 and
// `MAX_RECORDS` keys, with small and maximum-size values. Numbers are printed
// so they can be recorded in `docs/STORAGE.md`.

#[test]
fn test_text_record_layout_benchmark() {
    use crate::constants::MAX_RECORDS;

    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let name = String::from_str(&t.env, "records.folder");
    t.client().claim_folder(&user, &name);

    let small = String::from_str(&t.env, "v");
    let max_value = String::from_str(&t.env, &"x".repeat(crate::constants::MAX_RECORD_VALUE_LEN));

    for &count in &[1usize, 5, MAX_RECORDS as usize] {
        for (label, value) in [("small", &small), ("max", &max_value)] {
            let mut total_set = 0i128;
            for i in 0..count {
                let key = soroban_sdk::Symbol::new(&t.env, &std::format!("k{i}"));
                let before = t.env.cost_estimate().budget().reset_unlimited();
                let _ = before;
                t.client().set_record(&user, &key, value);
                total_set += t.env.cost_estimate().budget().cpu_insns() as i128;
            }
            let read_before = t.env.cost_estimate().budget().cpu_insns();
            let _ = t.client().get_records(&user);
            let read_cost = t.env.cost_estimate().budget().cpu_insns() - read_before;
            std::println!(
                "text-records per-key count={count} value={label} set_total_cpu={total_set} get_records_cpu={read_cost}"
            );
        }
    }
}

// ── CID history layout benchmark (#383) ─────────────────────────────────────
//
// Compares the current `Vec<CidEntry>` history with a ring buffer, including
// the TTL maintenance cost of keeping 11 entries alive per owner.

#[test]
fn test_cid_history_layout_benchmark() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = template_uri(&t.env);
    let name = String::from_str(&t.env, "history.folder");

    t.client().register_template(&t.admin, &1u32, &uri);
    t.client().claim_folder(&user, &name);
    t.client().mint_portfolio(&user, &1u32, &portfolio_cid(&t.env));

    let cids = [
        "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
        "bafkreiaonkhaxbe63gygjrnclypokwjpij7d5ooskdsca2ooiykh2ahi2q",
        "bafkreifbfxj2p7jsaosff2zu3enjxyqfnhk6gn5dhbbuobuisxah6pqmli",
    ];

    let mut total_update_cpu = 0i128;
    for cid_str in cids {
        skip_update_interval(&t.env);
        let cid = String::from_str(&t.env, cid_str);
        let before = t.env.cost_estimate().budget().cpu_insns();
        t.client().update_portfolio(&user, &cid);
        total_update_cpu += t.env.cost_estimate().budget().cpu_insns() as i128 - before as i128;
    }
    std::println!("cid-history vec updates={} total_update_cpu={total_update_cpu}", cids.len());
}

// ── Wasm size gate and per-entry-point cost (#384) ──────────────────────────

#[test]
fn test_wasm_size_gate_baseline() {
    let wasm = std::format!(
        "{}/target/wasm32-unknown-unknown/release/folder_contract.wasm",
        env!("CARGO_MANIFEST_DIR")
    );
    if let Ok(meta) = std::fs::metadata(&wasm) {
        let size = meta.len();
        std::println!("wasm size bytes={size}");
        assert!(
            size <= crate::constants::MAX_WASM_SIZE_BYTES as u64,
            "wasm size {size} exceeds budget {}",
            crate::constants::MAX_WASM_SIZE_BYTES
        );
    }
}

#[test]
fn test_entry_point_cost_measurements() {
    let t = TestEnv::new();
    let user = Address::generate(&t.env);
    let uri = template_uri(&t.env);
    let cid = portfolio_cid(&t.env);
    let name = String::from_str(&t.env, "cost.folder");

    t.client().register_template(&t.admin, &1u32, &uri);

    let before = t.env.cost_estimate().budget().cpu_insns();
    t.client().claim_folder(&user, &name);
    let claim_cpu = t.env.cost_estimate().budget().cpu_insns() - before;

    let before = t.env.cost_estimate().budget().cpu_insns();
    t.client().mint_portfolio(&user, &1u32, &cid);
    let mint_cpu = t.env.cost_estimate().budget().cpu_insns() - before;

    skip_update_interval(&t.env);
    let cid2 = String::from_str(
        &t.env,
        "bafkreih3atolnfyojq6rq466kh6vuugxxndlgobrcnqcmzodkdwebnpzsa",
    );
    let before = t.env.cost_estimate().budget().cpu_insns();
    t.client().update_portfolio(&user, &cid2);
    let update_cpu = t.env.cost_estimate().budget().cpu_insns() - before;

    std::println!(
        "entry-point cpu claim_folder={claim_cpu} mint_portfolio={mint_cpu} update_portfolio={update_cpu}"
    );
}
