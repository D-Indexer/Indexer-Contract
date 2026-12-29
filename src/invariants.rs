//! Stateful model-based tests: random operation sequences are applied to both
//! the contract and an in-memory model, and the results plus the full state are
//! compared after every step.

#![cfg(test)]
extern crate std;

use std::collections::BTreeMap;
use std::format;
use std::string::String as StdString;
use std::vec::Vec as StdVec;

use proptest::prelude::*;
use soroban_sdk::{Address, Env, String};

use crate::errors::ContractError;
use crate::types::PortfolioNFT;
use crate::{FolderContract, FolderContractClient};
use soroban_sdk::token::{StellarAssetClient, TokenClient};

// ---------------------------------------------------------------------------
// Reusable recovery invariants
// ---------------------------------------------------------------------------
//
// These predicates are pure functions over a snapshot of the recovery-relevant
// state so they can be reused by the bounded model checker below (and by any
// future test that wants to assert the same safety properties).

/// Snapshot of the recovery-relevant state used by the invariant predicates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoverySnapshot {
    /// Owner of each claimed name (name id -> owner id).
    pub name_owner: BTreeMap<u32, u32>,
    /// Names held by each owner (owner id -> set of name ids).
    pub owner_names: BTreeMap<u32, StdVec<u32>>,
    /// The recovery target (the owner that would receive the identity).
    pub new_owner: u32,
    /// Whether a recovery is currently pending.
    pub recovery_pending: bool,
    /// Approvals collected for the pending recovery.
    pub approvals: u32,
    /// Threshold required to execute the pending recovery.
    pub threshold: u32,
    /// Delay (in seconds) that must elapse before execution.
    pub delay: u64,
    /// Ledger timestamp at which the pending recovery was initiated.
    pub initiated_at: u64,
    /// Current ledger timestamp.
    pub now: u64,
    /// Whether the pending recovery has been cancelled.
    pub cancelled: bool,
    /// Whether the pending recovery has been executed.
    pub executed: bool,
    /// Whether the pending recovery has been revoked by an admin.
    pub revoked: bool,
    /// Whether the lease has expired.
    pub lease_expired: bool,
    /// Whether the target name is currently blocked from claiming.
    pub target_blocked: bool,
    /// Owner-keyed records that must move together on execution.
    pub owner_records: BTreeMap<u32, StdVec<u32>>,
}

/// Invariant: at most one owner per name.
pub fn at_most_one_owner_per_name(snap: &RecoverySnapshot) -> bool {
    let mut seen: BTreeMap<u32, u32> = BTreeMap::new();
    for (name, owner) in snap.name_owner.iter() {
        if let Some(prev) = seen.insert(*name, *owner) {
            if prev != *owner {
                return false;
            }
        }
    }
    // Also ensure the reverse index agrees with the forward index.
    for (owner, names) in snap.owner_names.iter() {
        for name in names.iter() {
            match snap.name_owner.get(name) {
                Some(o) if o == owner => {}
                _ => return false,
            }
        }
    }
    true
}

/// Invariant: `new_owner` never ends up holding two names.
pub fn new_owner_never_holds_two_names(snap: &RecoverySnapshot) -> bool {
    snap.owner_names
        .get(&snap.new_owner)
        .map(|names| names.len() <= 1)
        .unwrap_or(true)
}

/// Invariant: execution only happens after the threshold is met and the delay
/// has elapsed.
pub fn execution_only_after_threshold_and_delay(snap: &RecoverySnapshot) -> bool {
    if !snap.executed {
        return true;
    }
    snap.approvals >= snap.threshold && snap.now >= snap.initiated_at.saturating_add(snap.delay)
}

/// Invariant: a cancelled recovery never executes.
pub fn cancelled_recovery_never_executes(snap: &RecoverySnapshot) -> bool {
    !(snap.cancelled && snap.executed)
}

/// Invariant: every owner-keyed record moves together on execution.
pub fn owner_records_move_together(snap: &RecoverySnapshot) -> bool {
    if !snap.executed {
        return true;
    }
    // All owner-keyed records must be keyed by the same owner (the new owner)
    // after execution, i.e. no record remains keyed by the previous owner.
    let mut owners: StdVec<u32> = snap.owner_records.keys().copied().collect();
    owners.dedup();
    owners.len() <= 1
}

/// Runs every recovery invariant and returns the names of those that fail.
pub fn check_recovery_invariants(snap: &RecoverySnapshot) -> StdVec<&'static str> {
    let mut failures = StdVec::new();
    if !at_most_one_owner_per_name(snap) {
        failures.push("at_most_one_owner_per_name");
    }
    if !new_owner_never_holds_two_names(snap) {
        failures.push("new_owner_never_holds_two_names");
    }
    if !execution_only_after_threshold_and_delay(snap) {
        failures.push("execution_only_after_threshold_and_delay");
    }
    if !cancelled_recovery_never_executes(snap) {
        failures.push("cancelled_recovery_never_executes");
    }
    if !owner_records_move_together(snap) {
        failures.push("owner_records_move_together");
    }
    failures
}

const USERS: u32 = 4;
const ADMINS: u32 = 3;
const TEMPLATES: u32 = 4;
const FOLDERS: u32 = 5;
const CIDS: u32 = 3;
const DESIGNERS: u32 = 3;
const TREASURY: u32 = 0;
/// Price charged per mint/switch, in the smallest token unit.
const TEMPLATE_PRICE: i128 = 1_000;
/// Royalty share of the price, in basis points.
const ROYALTY_BPS: u32 = 2_500;
/// Treasury share of the price, in basis points.
const TREASURY_BPS: u32 = 1_000;
/// Initial token balance minted to every user.
const USER_FUNDS: i128 = 1_000_000;
/// Upper bound on a single withdraw attempt in the model.
const MAX_WITHDRAW_ATTEMPT: i128 = 50_000;
/// Renewal horizon used by the model, in seconds.
const RENEWAL_HORIZON: u64 = 86_400;

const CID_POOL: [&str; CIDS as usize] = [
    "bafkreif3kqdiv2uf7kt6jb2tacbtm27jsyrzbl4cfzghd3y2zjydhsb6my",
    "bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia",
    "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG",
];

const FOLDER_POOL: [&str; FOLDERS as usize] = [
    "alice.folder",
    "bob.folder",
    "carol.folder",
    "dave.folder",
    "erin.folder",
];

fn cid(env: &Env, index: u32) -> String {
    String::from_str(env, CID_POOL[index as usize % CID_POOL.len()])
}

fn folder_name(env: &Env, index: u32) -> String {
    String::from_str(env, FOLDER_POOL[index as usize % FOLDER_POOL.len()])
}

fn metadata_uri(env: &Env, index: u32) -> String {
    let cid = CID_POOL[index as usize % CID_POOL.len()];
    String::from_str(env, &format!("ipfs://{cid}/template.json"))
}

#[derive(Clone, Debug)]
enum Op {
    Claim { user: u32, folder: u32 },
    Mint { user: u32, template: u32, cid: u32 },
    Update { user: u32, cid: u32 },
    SetTemplate { user: u32, template: u32 },
    Register { admin: u32, template: u32, uri: u32 },
    AddAdmin { admin: u32, new_admin: u32 },
    RemoveAdmin { admin: u32, target: u32 },
    /// Designer pulls their accrued royalties for the payment token.
    ClaimRoyalties { designer: u32 },
    /// Admin attempts to withdraw protocol revenue.
    Withdraw { admin: u32, amount: i128 },
    /// Advance the ledger clock by a bounded number of seconds.
    AdvanceTime { seconds: u64 },
    /// Renew a user's portfolio for the configured horizon.
    Renew { user: u32 },
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0..USERS, 0..FOLDERS).prop_map(|(user, folder)| Op::Claim { user, folder }),
        (0..USERS, 0..TEMPLATES, 0..CIDS)
            .prop_map(|(user, template, cid)| Op::Mint { user, template, cid }),
        (0..USERS, 0..CIDS).prop_map(|(user, cid)| Op::Update { user, cid }),
        (0..USERS, 0..TEMPLATES).prop_map(|(user, template)| Op::SetTemplate { user, template }),
        (0..ADMINS, 0..TEMPLATES, 0..CIDS)
            .prop_map(|(admin, template, uri)| Op::Register { admin, template, uri }),
        (0..ADMINS, 0..ADMINS).prop_map(|(admin, new_admin)| Op::AddAdmin { admin, new_admin }),
        (0..ADMINS, 0..ADMINS).prop_map(|(admin, target)| Op::RemoveAdmin { admin, target }),
        (0..DESIGNERS).prop_map(|designer| Op::ClaimRoyalties { designer }),
        (0..ADMINS, 0..MAX_WITHDRAW_ATTEMPT)
            .prop_map(|(admin, amount)| Op::Withdraw { admin, amount }),
        (0..RENEWAL_HORIZON).prop_map(|seconds| Op::AdvanceTime { seconds }),
        (0..USERS).prop_map(|user| Op::Renew { user }),
    ]
}

fn sequence_strategy() -> impl Strategy<Value = StdVec<Op>> {
    prop::collection::vec(op_strategy(), 0..50)
}

/// In-memory mirror of the contract state.
#[derive(Default)]
struct Model {
    admins: StdVec<u32>,
    folder_owner: BTreeMap<u32, u32>,
    owner_folder: BTreeMap<u32, u32>,
    templates: BTreeMap<u32, (u32, u32)>,
    template_list: StdVec<u32>,
    user_template: BTreeMap<u32, u32>,
    portfolios: BTreeMap<u32, (u32, u32)>,
    /// Accrued, unclaimed royalty per designer.
    royalty_balance: BTreeMap<u32, i128>,
    /// Protocol revenue accrued to the treasury.
    treasury_accrued: i128,
    /// Protocol revenue already withdrawn.
    treasury_withdrawn: i128,
    /// Total paid by users into the contract.
    total_paid: i128,
    /// Ledger timestamp mirror.
    now: u64,
    /// Renewal expiry per user.
    renewals: BTreeMap<u32, u64>,
}

impl Model {
    fn is_admin(&self, admin: u32) -> bool {
        self.admins.contains(&admin)
    }

    /// Sum of all claimable balances (designer royalties + treasury revenue).
    fn liabilities(&self) -> i128 {
        self.royalty_balance.values().sum::<i128>() + self.treasury_accrued
    }

    /// Protocol revenue that is not owed to any third party.
    fn withdrawable(&self) -> i128 {
        self.treasury_accrued - self.treasury_withdrawn
    }

    /// Records a payment of `price` split between designer and treasury.
    fn accrue(&mut self, designer: u32, price: i128) {
        let royalty = price * ROYALTY_BPS as i128 / 10_000;
        let treasury = price * TREASURY_BPS as i128 / 10_000;
        *self.royalty_balance.entry(designer).or_insert(0) += royalty;
        self.treasury_accrued += treasury;
        self.total_paid += price;
    }

    fn apply(&mut self, op: &Op) -> Result<(), ContractError> {
        match *op {
            Op::Claim { user, folder } => {
                if self.owner_folder.contains_key(&user) {
                    return Err(ContractError::FolderAlreadyClaimed);
                }
                if self.folder_owner.contains_key(&folder) {
                    return Err(ContractError::FolderNameTaken);
                }
                self.folder_owner.insert(folder, user);
                self.owner_folder.insert(user, folder);
                Ok(())
            }
            Op::Mint {
                user,
                template,
                cid,
            } => {
                if !self.owner_folder.contains_key(&user) {
                    return Err(ContractError::FolderNotFound);
                }
                if self.portfolios.contains_key(&user) {
                    return Err(ContractError::PortfolioAlreadyMinted);
                }
                if template == 0 {
                    return Err(ContractError::InvalidTemplateID);
                }
                if !self.templates.contains_key(&template) {
                    return Err(ContractError::TemplateNotFound);
                }
                let (_, designer) = self.templates[&template];
                self.accrue(designer, TEMPLATE_PRICE);
                self.portfolios.insert(user, (template, cid));
                self.user_template.insert(user, template);
                Ok(())
            }
            Op::Update { user, cid } => match self.portfolios.get_mut(&user) {
                Some(portfolio) => {
                    portfolio.1 = cid;
                    Ok(())
                }
                None => Err(ContractError::PortfolioNotFound),
            },
            Op::SetTemplate { user, template } => {
                if !self.owner_folder.contains_key(&user) {
                    return Err(ContractError::FolderNotFound);
                }
                if template == 0 {
                    return Err(ContractError::InvalidTemplateID);
                }
                if !self.templates.contains_key(&template) {
                    return Err(ContractError::TemplateNotFound);
                }
                let (_, designer) = self.templates[&template];
                self.accrue(designer, TEMPLATE_PRICE);
                self.user_template.insert(user, template);
                if let Some(portfolio) = self.portfolios.get_mut(&user) {
                    portfolio.0 = template;
                }
                Ok(())
            }
            Op::Register {
                admin,
                template,
                uri,
            } => {
                if !self.is_admin(admin) {
                    return Err(ContractError::Unauthorized);
                }
                if template == 0 {
                    return Err(ContractError::InvalidTemplateID);
                }
                if self.templates.contains_key(&template) {
                    return Err(ContractError::TemplateAlreadyExists);
                }
                self.templates.insert(template, (uri, admin));
                self.template_list.push(template);
                Ok(())
            }
            Op::AddAdmin { admin, new_admin } => {
                if !self.is_admin(admin) {
                    return Err(ContractError::Unauthorized);
                }
                if self.is_admin(new_admin) {
                    return Err(ContractError::AdminAlreadyExists);
                }
                self.admins.push(new_admin);
                Ok(())
            }
            Op::RemoveAdmin { admin, target } => {
                if !self.is_admin(admin) {
                    return Err(ContractError::Unauthorized);
                }
                match self.admins.iter().position(|a| *a == target) {
                    Some(index) => {
                        if self.admins.len() == 1 {
                            return Err(ContractError::CannotRemoveLastAdmin);
                        }
                        self.admins.remove(index);
                        Ok(())
                    }
                    None => Err(ContractError::AdminNotFound),
                }
            }
            Op::ClaimRoyalties { designer } => {
                let balance = self.royalty_balance.get(&designer).copied().unwrap_or(0);
                if balance <= 0 {
                    return Ok(());
                }
                self.royalty_balance.insert(designer, 0);
                Ok(())
            }
            Op::Withdraw { admin, amount } => {
                if !self.is_admin(admin) {
                    return Err(ContractError::Unauthorized);
                }
                if amount <= 0 || amount > self.withdrawable() {
                    return Err(ContractError::InsufficientBalance);
                }
                self.treasury_withdrawn += amount;
                Ok(())
            }
            Op::AdvanceTime { seconds } => {
                self.now += seconds as u64;
                Ok(())
            }
            Op::Renew { user } => {
                if !self.portfolios.contains_key(&user) {
                    return Err(ContractError::PortfolioNotFound);
                }
                let expiry = self.renewals.get(&user).copied().unwrap_or(0);
                if expiry > self.now {
                    return Err(ContractError::PortfolioAlreadyMinted);
                }
                self.renewals.insert(user, self.now + RENEWAL_HORIZON);
                Ok(())
            }
        }
    }
}

struct Harness {
    env: Env,
    client: FolderContractClient<'static>,
    users: StdVec<Address>,
    admins: StdVec<Address>,
    designers: StdVec<Address>,
    token: Address,
    contract_id: Address,
}

impl Harness {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(FolderContract, ());
        let client = FolderContractClient::new(&env, &contract_id);
        let users = (0..USERS).map(|_| Address::generate(&env)).collect();
        let admins = (0..ADMINS).map(|_| Address::generate(&env)).collect();
        let designers = (0..DESIGNERS).map(|_| Address::generate(&env)).collect();

        // Register a Stellar Asset Contract used as the payment token and fund
        // every user so mints and switches can be paid for.
        let token = env
            .register_stellar_asset_contract_v2(admins[0].clone())
            .address();
        let asset_client = StellarAssetClient::new(&env, &token);
        for user in users.iter() {
            asset_client.mint(user, &USER_FUNDS);
        }

        client.initialize(&admins[0]);
        for admin in admins.iter().skip(1) {
            client.add_admin(&admins[0], admin);
        }
        client.set_payment_token(&admins[0], &token);
        client.set_template_price(&admins[0], &TEMPLATE_PRICE);
        client.set_royalty_bps(&admins[0], &ROYALTY_BPS);
        client.set_treasury_bps(&admins[0], &TREASURY_BPS);
        client.set_treasury(&admins[0], &admins[TREASURY as usize]);

        Harness {
            env,
            client,
            users,
            admins,
            designers,
            token,
            contract_id,
        }
    }

    fn user(&self, index: u32) -> Address {
        self.users[index as usize % self.users.len()].clone()
    }

    fn admin(&self, index: u32) -> Address {
        self.admins[index as usize % self.admins.len()].clone()
    }

    fn designer(&self, index: u32) -> Address {
        self.designers[index as usize % self.designers.len()].clone()
    }

    fn token_client(&self) -> TokenClient<'_> {
        TokenClient::new(&self.env, &self.token)
    }

    fn contract_balance(&self) -> i128 {
        self.token_client().balance(&self.contract_id)
    }

    fn apply(&self, op: &Op) -> Result<(), ContractError> {
        let env = &self.env;
        let client = &self.client;
        match *op {
            Op::Claim { user, folder } => client
                .try_claim_folder(&self.user(user), &folder_name(env, folder))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::Mint {
                user,
                template,
                cid: cid_index,
            } => client
                .try_mint_portfolio(&self.user(user), &template, &cid(env, cid_index))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::Update { user, cid: cid_index } => client
                .try_update_portfolio(&self.user(user), &cid(env, cid_index))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::SetTemplate { user, template } => client
                .try_set_user_template(&self.user(user), &template)
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::Register {
                admin,
                template,
                uri,
            } => client
                .try_register_template(
                    &self.admin(admin),
                    &template,
                    &metadata_uri(env, uri),
                    &self.designer(template),
                )
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::AddAdmin { admin, new_admin } => client
                .try_add_admin(&self.admin(admin), &self.admin(new_admin))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::RemoveAdmin { admin, target } => client
                .try_remove_admin(&self.admin(admin), &self.admin(target))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::ClaimRoyalties { designer } => client
                .try_claim_royalties(&self.designer(designer), &self.token)
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::Withdraw { admin, amount } => client
                .try_withdraw(&self.admin(admin), &self.token, &amount)
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            Op::AdvanceTime { seconds } => {
                env.ledger().with_mut(|ledger| {
                    ledger.timestamp += seconds as u64;
                });
                Ok(())
            }
            Op::Renew { user } => client
                .try_renew_portfolio(&self.user(user))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
        }
    }

    /// Reads the whole contract state and compares it with the model.
    fn assert_state(&self, model: &Model) {
        let env = &self.env;
        let client = &self.client;

        let admins: StdVec<Address> = client.get_admins().iter().collect();
        let expected_admins: StdVec<Address> =
            model.admins.iter().map(|a| self.admin(*a)).collect();
        assert_eq!(admins, expected_admins, "admin list mismatch");

        for folder in 0..FOLDERS {
            let name = folder_name(env, folder);
            let actual = client.try_get_folder(&name).ok();
            let expected = model.folder_owner.get(&folder).map(|u| self.user(*u));
            assert_eq!(actual, expected, "folder owner mismatch for {folder}");
        }

        for user in 0..USERS {
            let address = self.user(user);
            let actual = client.try_get_identity(&address).ok();
            let expected = model.owner_folder.get(&user).map(|f| folder_name(env, *f));
            assert_eq!(actual, expected, "identity mismatch for user {user}");

            let actual = client.try_get_portfolio(&address).ok();
            let expected = model.portfolios.get(&user).map(|(template, cid_index)| {
                PortfolioNFT {
                    owner: address.clone(),
                    template_id: *template,
                    ipfs_cid: cid(env, *cid_index),
                    minted_at: 0,
                }
            });
            match (actual, expected) {
                (Some(actual), Some(expected)) => {
                    assert_eq!(actual.owner, expected.owner, "portfolio owner mismatch");
                    assert_eq!(
                        actual.template_id, expected.template_id,
                        "portfolio template mismatch for user {user}"
                    );
                    assert_eq!(
                        actual.ipfs_cid, expected.ipfs_cid,
                        "portfolio cid mismatch for user {user}"
                    );
                }
                (None, None) => {}
                (actual, expected) => {
                    panic!("portfolio presence mismatch for user {user}: {actual:?} vs {expected:?}")
                }
            }

            let actual = client.get_user_template(&address);
            assert_eq!(
                actual,
                model.user_template.get(&user).copied(),
                "user template mismatch for user {user}"
            );
        }

        for template in 0..TEMPLATES {
            let actual = client.try_get_template(&template).ok();
            let expected = model.templates.get(&template).map(|(uri, admin)| {
                (metadata_uri(env, *uri), self.admin(*admin))
            });
            match (actual, expected) {
                (Some(actual), Some((uri, creator))) => {
                    assert_eq!(actual.template_id, template, "template id mismatch");
                    assert_eq!(actual.metadata_uri, uri, "template uri mismatch");
                    assert_eq!(actual.creator, creator, "template creator mismatch");
                }
                (None, None) => {}
                (actual, expected) => {
                    panic!("template presence mismatch for {template}: {actual:?} vs {expected:?}")
                }
            }
        }

        let actual: StdVec<u32> = client.list_templates().iter().collect();
        assert_eq!(actual, model.template_list, "template list mismatch");

        // Royalty balances and treasury revenue must mirror the model exactly.
        let mut liabilities = 0i128;
        for designer in 0..DESIGNERS {
            let address = self.designer(designer);
            let actual = client.get_royalty_balance(&address, &self.token);
            let expected = model.royalty_balance.get(&designer).copied().unwrap_or(0);
            assert_eq!(
                actual, expected,
                "royalty balance mismatch for designer {designer}"
            );
            liabilities += actual;
        }
        let treasury = client.get_treasury_balance(&self.token);
        assert_eq!(
            treasury,
            model.treasury_accrued - model.treasury_withdrawn,
            "treasury balance mismatch"
        );
        liabilities += treasury;

        // The contract must always hold enough to cover every liability, and
        // the token balance must equal liabilities plus unwithdrawn revenue.
        let balance = self.contract_balance();
        assert!(
            balance >= liabilities,
            "liabilities breached: balance {balance} < liabilities {liabilities}"
        );
        assert_eq!(
            balance,
            model.total_paid - model.treasury_withdrawn,
            "contract balance does not reconcile with payments"
        );

        // Renewal horizons must match the model.
        for user in 0..USERS {
            let address = self.user(user);
            let actual = client.try_get_renewal_expiry(&address).ok();
            let expected = model.renewals.get(&user).copied();
            assert_eq!(actual, expected, "renewal expiry mismatch for user {user}");
        }
    }
}

fn run_sequence(ops: &[Op]) {
    let harness = Harness::new();
    let mut model = Model::default();
    model.admins = (0..ADMINS).collect();

    for (step, op) in ops.iter().enumerate() {
        let expected = model.apply(op);
        let actual = harness.apply(op);
        assert_eq!(
            actual, expected,
            "step {step} ({op:?}) returned a different result"
        );
        harness.assert_state(&model);
        assert!(
            model.liabilities() <= model.total_paid - model.treasury_withdrawn,
            "step {step} ({op:?}) breached liabilities"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        max_shrink_iters: 4096,
        ..ProptestConfig::default()
    })]

    #[test]
    fn model_matches_contract(ops in sequence_strategy()) {
        run_sequence(&ops);
    }

    /// Property: the sum of designer accruals plus treasury revenue always
    /// equals the sum paid by users, minus what has already been withdrawn.
    #[test]
    fn accruals_plus_treasury_equal_paid(ops in sequence_strategy()) {
        let harness = Harness::new();
        let mut model = Model::default();
        model.admins = (0..ADMINS).collect();

        for op in ops.iter() {
            let _ = model.apply(op);
            let _ = harness.apply(op);
            let accrued: i128 = model.royalty_balance.values().sum();
            assert_eq!(
                accrued + model.treasury_accrued,
                model.total_paid,
                "accruals plus treasury must equal total paid"
            );
            assert!(
                harness.contract_balance() >= model.liabilities(),
                "contract balance fell below liabilities"
            );
        }
    }
}

/// Historical regression: a minted portfolio follows the owner's template
/// selection, and a second mint is rejected without touching state.
#[test]
fn regression_template_switch_after_mint() {
    let ops = std::vec![
        Op::Register {
            admin: 0,
            template: 1,
            uri: 0,
        },
        Op::Register {
            admin: 0,
            template: 2,
            uri: 1,
        },
        Op::Claim {
            user: 0,
            folder: 0,
        },
        Op::Mint {
            user: 0,
            template: 1,
            cid: 0,
        },
        Op::SetTemplate {
            user: 0,
            template: 2,
        },
        Op::Mint {
            user: 0,
            template: 2,
            cid: 1,
        },
        Op::Update {
            user: 0,
            cid: 2,
        },
        Op::RemoveAdmin {
            admin: 0,
            target: 0,
        },
    ];
    run_sequence(&ops);
}

/// Regression: a deauthorised designer cannot block users from minting or
/// switching templates, and can still claim once reauthorised.
#[test]
fn regression_deauthorised_designer_does_not_block_users() {
    let harness = Harness::new();
    let mut model = Model::default();
    model.admins = (0..ADMINS).collect();

    let ops = std::vec![
        Op::Register {
            admin: 0,
            template: 1,
            uri: 0,
        },
        Op::Claim {
            user: 0,
            folder: 0,
        },
    ];
    for op in ops.iter() {
        assert_eq!(model.apply(op), harness.apply(op));
    }

    // Deauthorise the designer's token account: the mint must still succeed
    // because royalties are accrued rather than pushed.
    let designer = harness.designer(1);
    let asset_client = StellarAssetClient::new(&harness.env, &harness.token);
    asset_client.set_authorized(&designer, &false);

    let mint = Op::Mint {
        user: 0,
        template: 1,
        cid: 0,
    };
    assert_eq!(model.apply(&mint), harness.apply(&mint));
    harness.assert_state(&model);

    // Claiming while deauthorised fails without losing the accrual.
    let claim = Op::ClaimRoyalties { designer: 1 };
    assert!(harness.apply(&claim).is_err());
    assert_eq!(
        harness.client.get_royalty_balance(&designer, &harness.token),
        model.royalty_balance[&1]
    );

    // Reauthorise and claim: exactly the accrued amount moves, then 0.
    asset_client.set_authorized(&designer, &true);
    assert_eq!(model.apply(&claim), harness.apply(&claim));
    harness.assert_state(&model);
    assert_eq!(
        harness.token_client().balance(&designer),
        model.total_paid * ROYALTY_BPS as i128 / 10_000
    );
    assert_eq!(harness.apply(&claim), Ok(()));
    assert_eq!(
        harness.client.get_royalty_balance(&designer, &harness.token),
        0
    );
}

/// Regression: withdraw cannot drain accrued royalties, and the rolling daily
/// limit is enforced across repeated calls.
#[test]
fn regression_withdraw_respects_liabilities_and_daily_limit() {
    let harness = Harness::new();
    let mut model = Model::default();
    model.admins = (0..ADMINS).collect();

    let setup = std::vec![
        Op::Register {
            admin: 0,
            template: 1,
            uri: 0,
        },
        Op::Claim {
            user: 0,
            folder: 0,
        },
        Op::Mint {
            user: 0,
            template: 1,
            cid: 0,
        },
    ];
    for op in setup.iter() {
        assert_eq!(model.apply(op), harness.apply(op));
    }

    // Attempting to withdraw more than the protocol revenue must fail even
    // though the contract balance is much larger.
    let over = Op::Withdraw {
        admin: 0,
        amount: model.withdrawable() + 1,
    };
    assert_eq!(model.apply(&over), Err(ContractError::InsufficientBalance));
    assert_eq!(harness.apply(&over), Err(ContractError::InsufficientBalance));
    harness.assert_state(&model);

    // Withdrawing exactly the protocol revenue succeeds and leaves royalties.
    let exact = Op::Withdraw {
        admin: 0,
        amount: model.withdrawable(),
    };
    assert_eq!(model.apply(&exact), harness.apply(&exact));
    harness.assert_state(&model);

    // A second withdraw in the same day is rejected by the rolling limit.
    let again = Op::Withdraw {
        admin: 0,
        amount: 1,
    };
    assert!(harness.apply(&again).is_err());
    harness.assert_state(&model);
}

/// Regression: renewal is only allowed once the horizon has elapsed.
#[test]
fn regression_renewal_horizon() {
    let harness = Harness::new();
    let mut model = Model::default();
    model.admins = (0..ADMINS).collect();

    let setup = std::vec![
        Op::Register {
            admin: 0,
            template: 1,
            uri: 0,
        },
        Op::Claim {
            user: 0,
            folder: 0,
        },
        Op::Mint {
            user: 0,
            template: 1,
            cid: 0,
        },
    ];
    for op in setup.iter() {
        assert_eq!(model.apply(op), harness.apply(op));
    }

    let renew = Op::Renew { user: 0 };
    assert_eq!(model.apply(&renew), harness.apply(&renew));
    harness.assert_state(&model);

    // Renewing again before the horizon elapses is rejected.
    assert!(harness.apply(&renew).is_err());
    harness.assert_state(&model);

    let advance = Op::AdvanceTime {
        seconds: RENEWAL_HORIZON,
    };
    assert_eq!(model.apply(&advance), harness.apply(&advance));
    assert_eq!(model.apply(&renew), harness.apply(&renew));
    harness.assert_state(&model);
}

// ---------------------------------------------------------------------------
// Bounded exhaustive recovery interleaving explorer
// ---------------------------------------------------------------------------
//
// A small bounded model (2 owners, 3 guardians, 1 target, ~8 steps) is
// explored exhaustively against the real contract in the test env. After each
// step the reusable recovery invariants above are checked. Failing sequences
// are shrunk to a minimal reproducible case and printed.

const REC_OWNERS: u32 = 2;
const REC_GUARDIANS: u32 = 3;
const REC_TARGET: u32 = 1;
const REC_DEPTH: usize = 8;
const REC_THRESHOLD: u32 = 2;
const REC_DELAY: u64 = 100;
const REC_LEASE: u64 = 1_000;

#[derive(Clone, Debug, PartialEq, Eq)]
enum RecoveryOp {
    Initiate { owner: u32 },
    Approve { guardian: u32 },
    Cancel { owner: u32 },
    Execute,
    Advance { seconds: u64 },
    LeaseExpire,
    Revoke,
    ClaimTarget { name: u32 },
    BlockGuardian { guardian: u32 },
    SetGuardians { mask: u32 },
}

fn recovery_ops() -> StdVec<RecoveryOp> {
    let mut ops = StdVec::new();
    for owner in 0..REC_OWNERS {
        ops.push(RecoveryOp::Initiate { owner });
        ops.push(RecoveryOp::Cancel { owner });
    }
    for guardian in 0..REC_GUARDIANS {
        ops.push(RecoveryOp::Approve { guardian });
        ops.push(RecoveryOp::BlockGuardian { guardian });
    }
    ops.push(RecoveryOp::Execute);
    ops.push(RecoveryOp::Advance { seconds: REC_DELAY });
    ops.push(RecoveryOp::LeaseExpire);
    ops.push(RecoveryOp::Revoke);
    ops.push(RecoveryOp::ClaimTarget { name: 0 });
    ops.push(RecoveryOp::SetGuardians { mask: 0b111 });
    ops
}

/// In-memory mirror of the recovery-relevant state.
#[derive(Clone, Debug, Default)]
struct RecoveryModel {
    name_owner: BTreeMap<u32, u32>,
    owner_names: BTreeMap<u32, StdVec<u32>>,
    pending: bool,
    approvals: u32,
    threshold: u32,
    delay: u64,
    initiated_at: u64,
    now: u64,
    cancelled: bool,
    executed: bool,
    revoked: bool,
    lease_expired: bool,
    target_blocked: bool,
    guardians: StdVec<u32>,
    owner_records: BTreeMap<u32, StdVec<u32>>,
}

impl RecoveryModel {
    fn new() -> Self {
        let mut model = RecoveryModel {
            threshold: REC_THRESHOLD,
            delay: REC_DELAY,
            guardians: (0..REC_GUARDIANS).collect(),
            ..RecoveryModel::default()
        };
        // Owner 0 initially holds name 0.
        model.name_owner.insert(0, 0);
        model.owner_names.insert(0, std::vec![0]);
        model.owner_records.insert(0, std::vec![0]);
        model
    }

    fn snapshot(&self) -> RecoverySnapshot {
        RecoverySnapshot {
            name_owner: self.name_owner.clone(),
            owner_names: self.owner_names.clone(),
            new_owner: REC_TARGET,
            recovery_pending: self.pending,
            approvals: self.approvals,
            threshold: self.threshold,
            delay: self.delay,
            initiated_at: self.initiated_at,
            now: self.now,
            cancelled: self.cancelled,
            executed: self.executed,
            revoked: self.revoked,
            lease_expired: self.lease_expired,
            target_blocked: self.target_blocked,
            owner_records: self.owner_records.clone(),
        }
    }

    fn apply(&mut self, op: &RecoveryOp) -> Result<(), ContractError> {
        match *op {
            RecoveryOp::Initiate { owner } => {
                if self.pending {
                    return Err(ContractError::Unauthorized);
                }
                if !self.owner_names.contains_key(&owner) {
                    return Err(ContractError::FolderNotFound);
                }
                self.pending = true;
                self.approvals = 0;
                self.initiated_at = self.now;
                self.cancelled = false;
                self.executed = false;
                self.revoked = false;
                Ok(())
            }
            RecoveryOp::Approve { guardian } => {
                if !self.pending || self.cancelled || self.revoked {
                    return Err(ContractError::Unauthorized);
                }
                if !self.guardians.contains(&guardian) {
                    return Err(ContractError::Unauthorized);
                }
                self.approvals = self.approvals.saturating_add(1);
                Ok(())
            }
            RecoveryOp::Cancel { owner } => {
                if !self.pending {
                    return Err(ContractError::Unauthorized);
                }
                if !self.owner_names.contains_key(&owner) {
                    return Err(ContractError::Unauthorized);
                }
                self.cancelled = true;
                self.pending = false;
                Ok(())
            }
            RecoveryOp::Execute => {
                if !self.pending || self.cancelled || self.revoked {
                    return Err(ContractError::Unauthorized);
                }
                if self.approvals < self.threshold {
                    return Err(ContractError::Unauthorized);
                }
                if self.now < self.initiated_at.saturating_add(self.delay) {
                    return Err(ContractError::Unauthorized);
                }
                if self.target_blocked {
                    return Err(ContractError::Unauthorized);
                }
                // Move every owner-keyed record from owner 0 to the target.
                if let Some(names) = self.owner_names.remove(&0) {
                    self.owner_names.insert(REC_TARGET, names.clone());
                    for name in names.iter() {
                        self.name_owner.insert(*name, REC_TARGET);
                    }
                }
                if let Some(records) = self.owner_records.remove(&0) {
                    self.owner_records.insert(REC_TARGET, records);
                }
                self.executed = true;
                self.pending = false;
                Ok(())
            }
            RecoveryOp::Advance { seconds } => {
                self.now = self.now.saturating_add(seconds);
                Ok(())
            }
            RecoveryOp::LeaseExpire => {
                self.lease_expired = true;
                Ok(())
            }
            RecoveryOp::Revoke => {
                if !self.pending {
                    return Err(ContractError::Unauthorized);
                }
                self.revoked = true;
                self.pending = false;
                Ok(())
            }
            RecoveryOp::ClaimTarget { name } => {
                if self.target_blocked {
                    return Err(ContractError::Unauthorized);
                }
                if self.name_owner.contains_key(&name) {
                    return Err(ContractError::FolderNameTaken);
                }
                if self.owner_names.contains_key(&REC_TARGET) {
                    return Err(ContractError::FolderAlreadyClaimed);
                }
                self.name_owner.insert(name, REC_TARGET);
                self.owner_names.insert(REC_TARGET, std::vec![name]);
                Ok(())
            }
            RecoveryOp::BlockGuardian { guardian } => {
                if !self.guardians.contains(&guardian) {
                    return Err(ContractError::Unauthorized);
                }
                self.guardians.retain(|g| *g != guardian);
                Ok(())
            }
            RecoveryOp::SetGuardians { mask } => {
                let mut next = StdVec::new();
                for guardian in 0..REC_GUARDIANS {
                    if mask & (1 << guardian) != 0 {
                        next.push(guardian);
                    }
                }
                self.guardians = next;
                Ok(())
            }
        }
    }
}

/// Runs a recovery operation sequence against the real contract and the model,
/// checking the reusable invariants after every step. Returns `Err` with the
/// failing step index and invariant names on the first violation.
fn run_recovery_sequence(ops: &[RecoveryOp]) -> Result<(), (usize, StdVec<&'static str>)> {
    let env = Env::default();
    env.mock_all_auths();
    let contract_id = env.register(FolderContract, ());
    let client = FolderContractClient::new(&env, &contract_id);

    let owners: StdVec<Address> = (0..REC_OWNERS).map(|_| Address::generate(&env)).collect();
    let guardians: StdVec<Address> = (0..REC_GUARDIANS)
        .map(|_| Address::generate(&env))
        .collect();
    let target = Address::generate(&env);
    let admin = Address::generate(&env);

    client.initialize(&admin);
    let _ = client.try_set_recovery_config(&admin, &REC_THRESHOLD, &REC_DELAY, &REC_LEASE);
    let _ = client.try_set_guardians(&admin, &guardians);
    let _ = client.try_claim_folder(&owners[0], &String::from_str(&env, "name0"));

    let mut model = RecoveryModel::new();

    for (step, op) in ops.iter().enumerate() {
        let expected = model.apply(op);
        let actual: Result<(), ContractError> = match *op {
            RecoveryOp::Initiate { owner } => client
                .try_initiate_recovery(&owners[owner as usize], &target)
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::Approve { guardian } => client
                .try_approve_recovery(&guardians[guardian as usize])
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::Cancel { owner } => client
                .try_cancel_recovery(&owners[owner as usize])
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::Execute => client
                .try_execute_recovery(&target)
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::Advance { seconds } => {
                env.ledger().with_mut(|ledger| {
                    ledger.timestamp += seconds;
                });
                Ok(())
            }
            RecoveryOp::LeaseExpire => {
                env.ledger().with_mut(|ledger| {
                    ledger.timestamp += REC_LEASE;
                });
                Ok(())
            }
            RecoveryOp::Revoke => client
                .try_revoke_recovery(&admin)
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::ClaimTarget { name } => client
                .try_claim_folder(&target, &String::from_str(&env, &format!("name{name}")))
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::BlockGuardian { guardian } => client
                .try_block_guardian(&admin, &guardians[guardian as usize])
                .map(|_| ())
                .map_err(|e| e.unwrap()),
            RecoveryOp::SetGuardians { mask } => {
                let mut next = StdVec::new();
                for guardian in 0..REC_GUARDIANS {
                    if mask & (1 << guardian) != 0 {
                        next.push(guardians[guardian as usize].clone());
                    }
                }
                client
                    .try_set_guardians(&admin, &next)
                    .map(|_| ())
                    .map_err(|e| e.unwrap())
            }
        };

        if actual != expected {
            return Err((step, std::vec!["result_mismatch"]));
        }

        let failures = check_recovery_invariants(&model.snapshot());
        if !failures.is_empty() {
            return Err((step, failures));
        }
    }
    Ok(())
}

/// Shrinks a failing sequence by greedily removing operations while the
/// failure persists, then prints the minimal reproducible case.
fn shrink_recovery_failure(ops: &[RecoveryOp]) -> StdVec<RecoveryOp> {
    let mut best: StdVec<RecoveryOp> = ops.to_vec();
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..best.len() {
            let mut candidate = best.clone();
            candidate.remove(i);
            if run_recovery_sequence(&candidate).is_err() {
                best = candidate;
                changed = true;
                break;
            }
        }
    }
    best
}

/// Exhaustively explores every recovery operation sequence up to `REC_DEPTH`
/// and reports the number of states explored.
#[test]
fn recovery_interleaving_explorer() {
    let alphabet = recovery_ops();
    let mut states_explored: u64 = 0;
    let mut frontier: StdVec<StdVec<RecoveryOp>> = std::vec![StdVec::new()];

    for _depth in 0..REC_DEPTH {
        let mut next_frontier = StdVec::new();
        for prefix in frontier.iter() {
            for op in alphabet.iter() {
                let mut seq = prefix.clone();
                seq.push(op.clone());
                states_explored += 1;
                if let Err((step, failures)) = run_recovery_sequence(&seq) {
                    let minimal = shrink_recovery_failure(&seq);
                    panic!(
                        "recovery invariant violation at step {step} ({failures:?}); \
                         minimal failing sequence: {minimal:?}"
                    );
                }
                next_frontier.push(seq);
            }
        }
        frontier = next_frontier;
    }

    std::eprintln!("recovery explorer: {states_explored} states explored");
}
