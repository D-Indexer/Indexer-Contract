//! Stateful model-based tests for the economic surface of the contract.
//!
//! A random sequence of economic operations is resolved against an in-memory
//! model, then applied to both the model and a live Soroban `Env`. After every
//! step the model result, emitted fee events, token balances, liabilities and
//! public storage views are compared.
//!
//! Invariants checked after every step:
//! * conservation of every token across all actors and the contract;
//! * `contract_balance >= liabilities` for every token;
//! * liabilities equal the sum of outstanding claimable royalty balances;
//! * every accrued royalty unit is claimed at most once and every claimed unit
//!   was accrued (`accrued_total == claimed_total + outstanding`);
//! * the `fee_paid` field in `folder_cl` equals the fee actually charged.
//!
//! The model mirrors the current implementation of `royalties::charge_on_switch`
//! (the designer share is accrued as a claimable balance and the treasury share
//! is transferred directly to the configured treasury). The referral feature
//! described in the issue is not present in the contract surface, so it is not
//! part of the operation set.

#![cfg(test)]
extern crate std;

use std::collections::{BTreeMap, BTreeSet};
use std::string::String as StdString;
use std::vec::Vec as StdVec;

use proptest::prelude::*;
use proptest::test_runner::{
    Config as ProptestConfig, RngSeed, TestCaseError, TestCaseResult, TestRunner,
};
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _};
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::{Address, Env, String};

use crate::constants::{MAX_LEASE_HORIZON_SECS, MAX_WITHDRAW_PER_CALL};
use crate::errors::ContractError;
use crate::types::{ClaimFee, LeaseConfig, PortfolioNFT, PriceTiers, TemplatePrice};
use crate::{pricing, storage, FolderContract, FolderContractClient};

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
const SPONSORS: u32 = 8;
const TEMPLATES: u32 = 4;
const FOLDERS: u32 = 8;
const CIDS: u32 = 2;

const INITIAL_TIMESTAMP: u64 = 1_700_000_000;
const INITIAL_LEDGER: u32 = 100_000;
const LEASE_PERIOD_SECS: u64 = 30 * 86_400;
const LEASE_GRACE_SECS: u64 = 14 * 86_400;
const INITIAL_CLAIM_FEE: i128 = 1_000;
const INITIAL_FUNDS: i128 = 1_000_000_000_000;
const SPONSOR_DEADLINE_LEDGERS: u32 = 1_000;

const DEFAULT_SEED: u64 = 0x5eed_0377;
const SHORT_STEPS: usize = 64;
const SHORT_CASES: u32 = 8;
const DEFAULT_MAX_SHRINK_ITERS: u32 = 4_096;

/// (designer index, designer share in bps, price in royalty-token units)
const TEMPLATE_CONFIG: [(usize, u32, i128); TEMPLATES as usize] = [
    (0, 2_500, 1_000),
    (1, 3_333, 1_333),
    (2, 7_500, 2_001),
    (0, 10_000, 2_500),
];

const CLAIM_FEE_OPTIONS: [i128; 5] = [0, 500, 1_000, 1_500, 3_333];

const TIER_TABLES: [&[(u32, i128)]; 4] = [
    &[],
    &[(4, 250), (8, 900)],
    &[(3, 0), (6, 400), (10, 1_500)],
    &[(5, 777), (7, 2_001), (9, 2_500)],
];

const TIME_JUMPS: [u64; 6] = [0, 60, 3_600, 86_400, 30 * 86_400, 45 * 86_400];
const TIME_LEDGER_DELTAS: [u32; 6] = [0, 12, 720, 17_280, 518_400, 777_600];

const FOLDER_LABELS: [&str; FOLDERS as usize] = [
    "abc",
    "abcd",
    "abcde",
    "abcdef",
    "abcdefg",
    "abcdefgh",
    "abcdefghi",
    "zz9",
];

const CID_POOL: [&str; CIDS as usize] = [
    "bafkreif3kqdiv2uf7kt6jb2tacbtm27jsyrzbl4cfzghd3y2zjydhsb6my",
    "bafkreic43yhrfghud56rzc4qpi3jskt2kezclitblplogb57dkiutmdlia",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Actor {
    User(u32),
    Designer(u32),
    Sponsor(u32),
    Treasury,
    WithdrawDest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RoyaltyActor {
    Designer(u32),
    Treasury,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LeaseStatus {
    Active,
    Grace,
    Released,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TemplatePriceModel {
    designer: u32,
    token: usize,
    amount: i128,
    designer_bps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PortfolioModel {
    template_id: u32,
    cid: usize,
    minted_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Outcome {
    fee_paid: Option<i128>,
    renewed_expiry: Option<u64>,
    royalties_claimed: Option<i128>,
}

impl Default for Outcome {
    fn default() -> Self {
        Outcome {
            fee_paid: None,
            renewed_expiry: None,
            royalties_claimed: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WithdrawKind {
    All,
    Half,
    Over,
    Fixed(i128),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Claim {
        user: u32,
        folder: u32,
    },
    SponsoredClaim {
        sponsor: u32,
        user: u32,
        folder: u32,
    },
    Mint {
        user: u32,
        template: u32,
        cid: u32,
    },
    ClaimRoyalties {
        actor: RoyaltyActor,
        token: usize,
    },
    Renew {
        user: u32,
        periods: u32,
    },
    Withdraw {
        admin: u32,
        token: usize,
        kind: WithdrawKind,
    },
    SetClaimFee {
        admin: u32,
        variant: usize,
    },
    SetTiers {
        admin: u32,
        variant: usize,
    },
    ToggleBlock {
        admin: u32,
        designer: u32,
        blocked: bool,
    },
    AdvanceTime {
        jump: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConcreteOp {
    Claim {
        user: u32,
        folder: u32,
    },
    SponsoredClaim {
        sponsor: u32,
        owner: u32,
        folder: u32,
        max_fee: i128,
        deadline_ledger: u32,
    },
    Mint {
        user: u32,
        template: u32,
        cid: u32,
    },
    ClaimRoyalties {
        actor: RoyaltyActor,
        token: usize,
    },
    Renew {
        user: u32,
        periods: u32,
    },
    Withdraw {
        admin: u32,
        token: usize,
        amount: i128,
    },
    SetClaimFee {
        admin: u32,
        amount: i128,
    },
    SetTiers {
        admin: u32,
        variant: usize,
    },
    ToggleBlock {
        admin: u32,
        designer: u32,
        blocked: bool,
    },
    AdvanceTime {
        seconds: u64,
        ledgers: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum StepError {
    Contract(ContractError),
    Host(StdString),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Violation {
    Conservation {
        token: usize,
        expected: i128,
        actual: i128,
    },
    LiabilitiesCovered {
        token: usize,
        contract_balance: i128,
        liabilities: i128,
    },
    LiabilityAccounting {
        token: usize,
        liabilities: i128,
        outstanding: i128,
    },
    ClaimOnce {
        token: usize,
        accrued_total: i128,
        claimed_total: i128,
        outstanding: i128,
    },
    FeeEventMismatch {
        expected: i128,
        actual: i128,
    },
    StateMismatch(StdString),
}

#[derive(Clone, Debug)]
struct Model {
    total_minted: [i128; TOKENS],
    balances: BTreeMap<(Actor, usize), i128>,
    contract_balance: [i128; TOKENS],
    liabilities: [i128; TOKENS],
    accrued_total: [i128; TOKENS],
    claimed_total: [i128; TOKENS],
    designer_accrued: BTreeMap<(u32, usize), i128>,
    template_prices: StdVec<TemplatePriceModel>,
    claim_fee_amount: i128,
    tiers: StdVec<(u32, i128)>,
    blocked_designers: BTreeSet<u32>,
    owner_folder: BTreeMap<u32, u32>,
    folder_owner: BTreeMap<u32, u32>,
    folder_expiry: BTreeMap<u32, u64>,
    folder_grace: BTreeMap<u32, u64>,
    portfolios: BTreeMap<u32, PortfolioModel>,
    user_template: BTreeMap<u32, u32>,
    template_usage: BTreeMap<u32, u32>,
    now_secs: u64,
    now_ledger: u32,
}

impl Model {
    fn bootstrap() -> Self {
        let mut balances = BTreeMap::new();
        for user in 0..USERS {
            balances.insert((Actor::User(user), FEE_TOKEN), INITIAL_FUNDS);
            balances.insert((Actor::User(user), ROYALTY_TOKEN), INITIAL_FUNDS);
        }
        for sponsor in 0..SPONSORS {
            balances.insert((Actor::Sponsor(sponsor), FEE_TOKEN), INITIAL_FUNDS);
        }
        let mut total_minted = [0i128; TOKENS];
        total_minted[FEE_TOKEN] = (USERS as i128 + SPONSORS as i128) * INITIAL_FUNDS;
        total_minted[ROYALTY_TOKEN] = USERS as i128 * INITIAL_FUNDS;
        let template_prices = TEMPLATE_CONFIG
            .iter()
            .map(|&(designer, designer_bps, amount)| TemplatePriceModel {
                designer,
                token: ROYALTY_TOKEN,
                amount,
                designer_bps,
            })
            .collect();

        Model {
            total_minted,
            balances,
            contract_balance: [0i128; TOKENS],
            liabilities: [0i128; TOKENS],
            accrued_total: [0i128; TOKENS],
            claimed_total: [0i128; TOKENS],
            designer_accrued: BTreeMap::new(),
            template_prices,
            claim_fee_amount: INITIAL_CLAIM_FEE,
            tiers: StdVec::new(),
            blocked_designers: BTreeSet::new(),
            owner_folder: BTreeMap::new(),
            folder_owner: BTreeMap::new(),
            folder_expiry: BTreeMap::new(),
            folder_grace: BTreeMap::new(),
            portfolios: BTreeMap::new(),
            user_template: BTreeMap::new(),
            template_usage: BTreeMap::new(),
            now_secs: INITIAL_TIMESTAMP,
            now_ledger: INITIAL_LEDGER,
        }
    }

    fn balance(&self, actor: Actor, token: usize) -> i128 {
        *self.balances.get(&(actor, token)).unwrap_or(&0)
    }

    fn add_balance(&mut self, actor: Actor, token: usize, delta: i128) {
        let entry = self.balances.entry((actor, token)).or_insert(0);
        *entry += delta;
    }

    fn move_to_contract(&mut self, from: Actor, token: usize, amount: i128) {
        if amount <= 0 {
            return;
        }
        self.add_balance(from, token, -amount);
        self.contract_balance[token] += amount;
    }

    fn move_from_contract(&mut self, to: Actor, token: usize, amount: i128) {
        if amount <= 0 {
            return;
        }
        self.contract_balance[token] -= amount;
        self.add_balance(to, token, amount);
    }

    fn quote_for_folder(&self, folder: u32) -> i128 {
        if self.claim_fee_amount <= 0 {
            return 0;
        }
        let label_len = FOLDER_LABELS[folder as usize].len() as u32;
        for &(max_len, amount) in &self.tiers {
            if label_len <= max_len {
                return amount;
            }
        }
        self.claim_fee_amount
    }

    fn lease_status(&self, folder: u32) -> LeaseStatus {
        match self.folder_expiry.get(&folder) {
            Some(&expiry) if self.now_secs < expiry => LeaseStatus::Active,
            Some(&expiry) => {
                let grace = *self.folder_grace.get(&folder).unwrap_or(&0);
                if self.now_secs < expiry.saturating_add(grace) {
                    LeaseStatus::Grace
                } else {
                    LeaseStatus::Released
                }
            }
            None => LeaseStatus::Active,
        }
    }

    fn remove_folder(&mut self, folder: u32) {
        self.folder_owner.remove(&folder);
        self.folder_expiry.remove(&folder);
        self.folder_grace.remove(&folder);
        let owners: StdVec<u32> = self
            .owner_folder
            .iter()
            .filter_map(|(owner, &mapped)| if mapped == folder { Some(*owner) } else { None })
            .collect();
        for owner in owners {
            self.owner_folder.remove(&owner);
        }
    }

    fn designer_outstanding(&self, designer: u32, token: usize) -> i128 {
        *self.designer_accrued.get(&(designer, token)).unwrap_or(&0)
    }

    fn total_outstanding(&self, token: usize) -> i128 {
        self.designer_accrued
            .iter()
            .filter_map(|(&(_, token_index), &amount)| {
                if token_index == token {
                    Some(amount)
                } else {
                    None
                }
            })
            .sum()
    }

    fn accrue_designer(&mut self, designer: u32, token: usize, amount: i128) {
        if amount <= 0 {
            return;
        }
        let entry = self.designer_accrued.entry((designer, token)).or_insert(0);
        *entry += amount;
        self.liabilities[token] += amount;
        self.accrued_total[token] += amount;
    }

    fn withdrawable(&self, token: usize) -> i128 {
        let balance = self.contract_balance[token];
        let liabilities = self.liabilities[token];
        if balance > liabilities {
            balance - liabilities
        } else {
            0
        }
    }

    fn usage(&self, template_id: u32) -> u32 {
        *self.template_usage.get(&template_id).unwrap_or(&0)
    }

    fn resolve(&self, op: &Op) -> ConcreteOp {
        match *op {
            Op::Claim { user, folder } => ConcreteOp::Claim { user, folder },
            Op::SponsoredClaim {
                sponsor,
                user,
                folder,
            } => ConcreteOp::SponsoredClaim {
                sponsor,
                owner: user,
                folder,
                max_fee: self.quote_for_folder(folder),
                deadline_ledger: self.now_ledger.saturating_add(SPONSOR_DEADLINE_LEDGERS),
            },
            Op::Mint {
                user,
                template,
                cid,
            } => ConcreteOp::Mint {
                user,
                template,
                cid,
            },
            Op::ClaimRoyalties { actor, token } => ConcreteOp::ClaimRoyalties { actor, token },
            Op::Renew { user, periods } => ConcreteOp::Renew { user, periods },
            Op::Withdraw { admin, token, kind } => {
                let withdrawable = self.withdrawable(token);
                let amount = match kind {
                    WithdrawKind::All => withdrawable,
                    WithdrawKind::Half => withdrawable / 2,
                    WithdrawKind::Over => withdrawable.saturating_add(1),
                    WithdrawKind::Fixed(value) => value,
                };
                ConcreteOp::Withdraw {
                    admin,
                    token,
                    amount,
                }
            }
            Op::SetClaimFee { admin, variant } => ConcreteOp::SetClaimFee {
                admin,
                amount: CLAIM_FEE_OPTIONS[variant],
            },
            Op::SetTiers { admin, variant } => ConcreteOp::SetTiers { admin, variant },
            Op::ToggleBlock {
                admin,
                designer,
                blocked,
            } => ConcreteOp::ToggleBlock {
                admin,
                designer,
                blocked,
            },
            Op::AdvanceTime { jump } => ConcreteOp::AdvanceTime {
                seconds: TIME_JUMPS[jump],
                ledgers: TIME_LEDGER_DELTAS[jump],
            },
        }
    }

    fn apply(&mut self, op: &ConcreteOp) -> Result<Outcome, ContractError> {
        match *op {
            ConcreteOp::Claim { user, folder } => {
                self.apply_claim_internal(Actor::User(user), user, folder)
            }
            ConcreteOp::SponsoredClaim {
                sponsor,
                owner,
                folder,
                ..
            } => self.apply_claim_internal(Actor::Sponsor(sponsor), owner, folder),
            ConcreteOp::Mint {
                user,
                template,
                cid,
            } => self.apply_mint(user, template, cid),
            ConcreteOp::ClaimRoyalties { actor, token } => self.apply_claim_royalties(actor, token),
            ConcreteOp::Renew { user, periods } => self.apply_renew(user, periods),
            ConcreteOp::Withdraw {
                admin: _,
                token,
                amount,
            } => self.apply_withdraw(token, amount),
            ConcreteOp::SetClaimFee { admin: _, amount } => {
                self.claim_fee_amount = amount;
                Ok(Outcome::default())
            }
            ConcreteOp::SetTiers { admin: _, variant } => {
                self.tiers = TIER_TABLES[variant].iter().copied().collect();
                Ok(Outcome::default())
            }
            ConcreteOp::ToggleBlock {
                admin: _,
                designer,
                blocked,
            } => {
                if blocked {
                    self.blocked_designers.insert(designer);
                } else {
                    self.blocked_designers.remove(&designer);
                }
                Ok(Outcome::default())
            }
            ConcreteOp::AdvanceTime { seconds, ledgers } => {
                self.now_secs = self.now_secs.saturating_add(seconds);
                self.now_ledger = self.now_ledger.saturating_add(ledgers);
                Ok(Outcome::default())
            }
        }
    }

    fn apply_claim_internal(
        &mut self,
        payer: Actor,
        owner: u32,
        folder: u32,
    ) -> Result<Outcome, ContractError> {
        if let Some(&current) = self.owner_folder.get(&owner) {
            if self.lease_status(current) != LeaseStatus::Released {
                return Err(ContractError::FolderAlreadyClaimed);
            }
        }
        if self.folder_owner.contains_key(&folder)
            && self.lease_status(folder) != LeaseStatus::Released
        {
            return Err(ContractError::FolderNameTaken);
        }

        let fee = self.quote_for_folder(folder);

        if let Some(&current) = self.owner_folder.get(&owner) {
            if self.lease_status(current) == LeaseStatus::Released {
                self.remove_folder(current);
            }
        }
        if self.folder_owner.contains_key(&folder)
            && self.lease_status(folder) == LeaseStatus::Released
        {
            self.remove_folder(folder);
        }

        self.move_to_contract(payer, FEE_TOKEN, fee);
        self.folder_owner.insert(folder, owner);
        self.owner_folder.insert(owner, folder);
        self.folder_expiry
            .insert(folder, self.now_secs.saturating_add(LEASE_PERIOD_SECS));
        self.folder_grace.insert(folder, LEASE_GRACE_SECS);

        Ok(Outcome {
            fee_paid: Some(fee),
            ..Default::default()
        })
    }

    fn apply_mint(&mut self, user: u32, template: u32, cid: u32) -> Result<Outcome, ContractError> {
        let folder = match self.owner_folder.get(&user) {
            Some(&folder) => folder,
            None => return Err(ContractError::FolderNotFound),
        };
        if !self.folder_owner.contains_key(&folder) {
            return Err(ContractError::FolderNotFound);
        }
        match self.lease_status(folder) {
            LeaseStatus::Active => {}
            LeaseStatus::Grace => return Err(ContractError::FolderExpired),
            LeaseStatus::Released => return Err(ContractError::FolderNotFound),
        }
        if self.portfolios.contains_key(&user) {
            return Err(ContractError::PortfolioAlreadyMinted);
        }

        let template_id = template + 1;
        let price = self.template_prices[template as usize];
        let previous_template = self.user_template.get(&user).copied();
        if previous_template != Some(template_id) && price.amount > 0 {
            self.move_to_contract(Actor::User(user), price.token, price.amount);
            let designer_share = price.amount * price.designer_bps as i128 / 10_000;
            let treasury_share = price.amount - designer_share;
            if designer_share > 0 && !self.blocked_designers.contains(&price.designer) {
                self.accrue_designer(price.designer, price.token, designer_share);
            }
            if treasury_share > 0 {
                self.move_from_contract(Actor::Treasury, price.token, treasury_share);
            }
        }
        if previous_template != Some(template_id) {
            if let Some(old_id) = previous_template {
                let old_usage = self.usage(old_id);
                self.template_usage
                    .insert(old_id, old_usage.saturating_sub(1));
            }
            let new_usage = self.usage(template_id);
            self.template_usage
                .insert(template_id, new_usage.saturating_add(1));
            self.user_template.insert(user, template_id);
        }

        self.portfolios.insert(
            user,
            PortfolioModel {
                template_id,
                cid,
                minted_at: self.now_secs,
            },
        );
        Ok(Outcome::default())
    }

    fn apply_claim_royalties(
        &mut self,
        actor: RoyaltyActor,
        token: usize,
    ) -> Result<Outcome, ContractError> {
        let amount = match actor {
            RoyaltyActor::Designer(designer) => self.designer_outstanding(designer, token),
            RoyaltyActor::Treasury => 0,
        };
        if amount <= 0 {
            return Ok(Outcome {
                royalties_claimed: Some(0),
                ..Default::default()
            });
        }
        let (to_actor, designer_key) = match actor {
            RoyaltyActor::Designer(designer) => (Actor::Designer(designer), Some(designer)),
            RoyaltyActor::Treasury => (Actor::Treasury, None),
        };
        if let Some(designer) = designer_key {
            self.designer_accrued.remove(&(designer, token));
        }
        self.liabilities[token] -= amount;
        self.move_from_contract(to_actor, token, amount);
        self.claimed_total[token] += amount;
        Ok(Outcome {
            royalties_claimed: Some(amount),
            ..Default::default()
        })
    }

    fn apply_renew(&mut self, user: u32, periods: u32) -> Result<Outcome, ContractError> {
        if periods == 0 {
            return Err(ContractError::InvalidRenewal);
        }
        let folder = match self.owner_folder.get(&user) {
            Some(&folder) => folder,
            None => return Err(ContractError::FolderNotFound),
        };
        let expiry = match self.folder_expiry.get(&folder) {
            Some(&expiry) => *expiry,
            None => return Err(ContractError::InvalidRenewal),
        };
        if self.lease_status(folder) == LeaseStatus::Released {
            return Err(ContractError::FolderNotFound);
        }
        let extra = LEASE_PERIOD_SECS
            .checked_mul(periods as u64)
            .ok_or(ContractError::InvalidRenewal)?;
        let new_expiry = expiry
            .checked_add(extra)
            .ok_or(ContractError::InvalidRenewal)?;
        if new_expiry.saturating_sub(self.now_secs) > MAX_LEASE_HORIZON_SECS {
            return Err(ContractError::InvalidRenewal);
        }
        let fee = self
            .quote_for_folder(folder)
            .checked_mul(periods as i128)
            .ok_or(ContractError::InvalidRenewal)?;
        self.move_to_contract(Actor::User(user), FEE_TOKEN, fee);
        self.folder_expiry.insert(folder, new_expiry);
        self.folder_grace.insert(folder, LEASE_GRACE_SECS);
        Ok(Outcome {
            renewed_expiry: Some(new_expiry),
            ..Default::default()
        })
    }

    fn apply_withdraw(&mut self, token: usize, amount: i128) -> Result<Outcome, ContractError> {
        if amount <= 0 || amount > MAX_WITHDRAW_PER_CALL {
            return Err(ContractError::InvalidAmount);
        }
        if amount > self.withdrawable(token) {
            return Err(ContractError::InsufficientBalance);
        }
        self.move_from_contract(Actor::WithdrawDest, token, amount);
        Ok(Outcome::default())
    }

    fn check_internal(&self) -> Result<(), Violation> {
        for ((actor, token), &balance) in &self.balances {
            if balance < 0 {
                return Err(Violation::StateMismatch(std::format!(
                    "negative model balance for {actor:?} token {token}: {balance}"
                )));
            }
        }
        for token in 0..TOKENS {
            if self.contract_balance[token] < 0 {
                return Err(Violation::StateMismatch(std::format!(
                    "negative model contract balance for token {token}: {}",
                    self.contract_balance[token]
                )));
            }
            let mut total = self.contract_balance[token];
            for (&(_, token_index), &balance) in &self.balances {
                if token_index == token {
                    total += balance;
                }
            }
            if total != self.total_minted[token] {
                return Err(Violation::Conservation {
                    token,
                    expected: self.total_minted[token],
                    actual: total,
                });
            }
            if self.contract_balance[token] < self.liabilities[token] {
                return Err(Violation::LiabilitiesCovered {
                    token,
                    contract_balance: self.contract_balance[token],
                    liabilities: self.liabilities[token],
                });
            }
            let outstanding = self.total_outstanding(token);
            if self.liabilities[token] != outstanding {
                return Err(Violation::LiabilityAccounting {
                    token,
                    liabilities: self.liabilities[token],
                    outstanding,
                });
            }
            if self.accrued_total[token] != self.claimed_total[token].saturating_add(outstanding) {
                return Err(Violation::ClaimOnce {
                    token,
                    accrued_total: self.accrued_total[token],
                    claimed_total: self.claimed_total[token],
                    outstanding,
                });
            }
        }
        Ok(())
    }
}

struct Harness {
    env: Env,
    contract_id: Address,
    admins: StdVec<Address>,
    users: StdVec<Address>,
    designers: StdVec<Address>,
    sponsors: StdVec<Address>,
    treasury: Address,
    withdraw_dest: Address,
    tokens: [Address; TOKENS],
}

impl Harness {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();
        env.ledger().with_mut(|ledger| {
            ledger.timestamp = INITIAL_TIMESTAMP;
            ledger.sequence_number = INITIAL_LEDGER;
        });

        let contract_id = env.register(FolderContract, ());
        let admins: StdVec<Address> = (0..ADMINS).map(|_| Address::generate(&env)).collect();
        let users: StdVec<Address> = (0..USERS).map(|_| Address::generate(&env)).collect();
        let designers: StdVec<Address> = (0..DESIGNERS).map(|_| Address::generate(&env)).collect();
        let sponsors: StdVec<Address> = (0..SPONSORS).map(|_| Address::generate(&env)).collect();
        let treasury = Address::generate(&env);
        let withdraw_dest = Address::generate(&env);

        let fee_token = env
            .register_stellar_asset_contract_v2(Address::generate(&env))
            .address();
        let royalty_token = env
            .register_stellar_asset_contract_v2(Address::generate(&env))
            .address();
        let tokens = [fee_token, royalty_token];

        for user in &users {
            StellarAssetClient::new(&env, &tokens[FEE_TOKEN]).mint(user, &INITIAL_FUNDS);
            StellarAssetClient::new(&env, &tokens[ROYALTY_TOKEN]).mint(user, &INITIAL_FUNDS);
        }
        for sponsor in &sponsors {
            StellarAssetClient::new(&env, &tokens[FEE_TOKEN]).mint(sponsor, &INITIAL_FUNDS);
        }

        {
            let client = FolderContractClient::new(&env, &contract_id);
            client.initialize(&admins[0]);
            client.add_admin(&admins[0], &admins[1]);
            for template in 0..TEMPLATES {
                let template_id = template + 1;
                let metadata_uri = String::from_str(
                    &env,
                    &std::format!(
                        "ipfs://{}/template.json",
                        CID_POOL[template as usize % CIDS as usize]
                    ),
                );
                client.register_template(&admins[0], &template_id, &metadata_uri);
            }
            client.set_claim_fee(
                &admins[0],
                &tokens[FEE_TOKEN],
                &INITIAL_CLAIM_FEE,
                &contract_id,
            );
            let empty_tiers = PriceTiers {
                by_len: soroban_sdk::Vec::new(&env),
            };
            client.set_price_tiers(&admins[0], &empty_tiers);
            client.set_treasury(&admins[0], &treasury);
        }

        let lease_config = LeaseConfig {
            period_secs: LEASE_PERIOD_SECS,
            grace_secs: LEASE_GRACE_SECS,
        };
        env.as_contract(&contract_id, || {
            storage::set_lease_config(&env, &lease_config);
            for (template, &(designer, designer_bps, amount)) in TEMPLATE_CONFIG.iter().enumerate()
            {
                storage::set_template_price(
                    &env,
                    template as u32 + 1,
                    &TemplatePrice {
                        designer: designers[designer].clone(),
                        token: tokens[ROYALTY_TOKEN].clone(),
                        amount,
                        designer_bps,
                    },
                );
            }
            storage::allow_withdraw_destination(&env, &withdraw_dest);
        });

        Harness {
            env,
            contract_id,
            admins,
            users,
            designers,
            sponsors,
            treasury,
            withdraw_dest,
            tokens,
        }
    }

    fn client(&self) -> FolderContractClient<'_> {
        FolderContractClient::new(&self.env, &self.contract_id)
    }

    fn last_folder_cl_fee(&self) -> Option<i128> {
        let events = self
            .env
            .events()
            .all()
            .filter_by_contract(&self.contract_id);
        for event in events.events().iter().rev() {
            let soroban_sdk::xdr::ContractEventBody::V0(v0) = &event.body else {
                continue;
            };
            let is_folder_cl = v0.topics.iter().any(|topic| {
                matches!(
                    topic,
                    soroban_sdk::xdr::ScVal::Symbol(symbol)
                        if symbol.0.as_slice() == b"folder_cl"
                )
            });
            if !is_folder_cl {
                continue;
            }
            let soroban_sdk::xdr::ScVal::Vec(Some(values)) = &v0.data else {
                continue;
            };
            if values.len() < 3 {
                continue;
            }
            if let Some(soroban_sdk::xdr::ScVal::I128(parts)) = values.get(2) {
                return Some(((parts.hi as i128) << 64) | (parts.lo as i128));
            }
        }
        None
    }

    fn apply(&self, op: &ConcreteOp) -> Result<Outcome, StepError> {
        match *op {
            ConcreteOp::Claim { user, folder } => {
                let folder_name = folder_string(&self.env, folder);
                let _ = normalize(
                    self.client()
                        .try_claim_folder(&self.users[user as usize], &folder_name),
                )?;
                let fee_paid = self.last_folder_cl_fee().ok_or_else(|| {
                    StepError::Host(StdString::from("missing folder_cl fee_paid event"))
                })?;
                Ok(Outcome {
                    fee_paid: Some(fee_paid),
                    ..Default::default()
                })
            }
            ConcreteOp::SponsoredClaim {
                sponsor,
                owner,
                folder,
                max_fee,
                deadline_ledger,
            } => {
                let folder_name = folder_string(&self.env, folder);
                let _ = normalize(self.client().try_sponsored_claim(
                    &self.sponsors[sponsor as usize],
                    &self.users[owner as usize],
                    &folder_name,
                    &max_fee,
                    &deadline_ledger,
                ))?;
                let fee_paid = self.last_folder_cl_fee().ok_or_else(|| {
                    StepError::Host(StdString::from("missing folder_cl fee_paid event"))
                })?;
                Ok(Outcome {
                    fee_paid: Some(fee_paid),
                    ..Default::default()
                })
            }
            ConcreteOp::Mint {
                user,
                template,
                cid,
            } => {
                let cid_value = cid_string(&self.env, cid);
                let template_id = template + 1;
                let _ = normalize(self.client().try_mint_portfolio(
                    &self.users[user as usize],
                    &template_id,
                    &cid_value,
                ))?;
                Ok(Outcome::default())
            }
            ConcreteOp::ClaimRoyalties { actor, token } => {
                let address = match actor {
                    RoyaltyActor::Designer(designer) => self.designers[designer as usize].clone(),
                    RoyaltyActor::Treasury => self.treasury.clone(),
                };
                let amount = normalize(
                    self.client()
                        .try_claim_royalties(&address, &self.tokens[token]),
                )?;
                Ok(Outcome {
                    royalties_claimed: Some(amount),
                    ..Default::default()
                })
            }
            ConcreteOp::Renew { user, periods } => {
                let expiry = normalize(
                    self.client()
                        .try_renew_folder(&self.users[user as usize], &periods),
                )?;
                Ok(Outcome {
                    renewed_expiry: Some(expiry),
                    ..Default::default()
                })
            }
            ConcreteOp::Withdraw {
                admin,
                token,
                amount,
            } => {
                let _ = normalize(self.client().try_withdraw(
                    &self.admins[admin as usize],
                    &self.tokens[token],
                    &self.withdraw_dest,
                    &amount,
                ))?;
                Ok(Outcome::default())
            }
            ConcreteOp::SetClaimFee { admin, amount } => {
                let _ = normalize(self.client().try_set_claim_fee(
                    &self.admins[admin as usize],
                    &self.tokens[FEE_TOKEN],
                    &amount,
                    &self.contract_id,
                ))?;
                Ok(Outcome::default())
            }
            ConcreteOp::SetTiers { admin, variant } => {
                let mut by_len = soroban_sdk::Vec::new(&self.env);
                for &(max_len, amount) in TIER_TABLES[variant] {
                    by_len.push_back((max_len, amount));
                }
                let tiers = PriceTiers { by_len };
                let _ = normalize(
                    self.client()
                        .try_set_price_tiers(&self.admins[admin as usize], &tiers),
                )?;
                Ok(Outcome::default())
            }
            ConcreteOp::ToggleBlock {
                admin,
                designer,
                blocked,
            } => {
                let admin_address = &self.admins[admin as usize];
                let designer_address = &self.designers[designer as usize];
                if blocked {
                    let _ = normalize(self.client().try_block_address(
                        admin_address,
                        designer_address,
                        &1u32,
                    ))?;
                } else {
                    let _ = normalize(
                        self.client()
                            .try_unblock_address(admin_address, designer_address),
                    )?;
                }
                Ok(Outcome::default())
            }
            ConcreteOp::AdvanceTime { seconds, ledgers } => {
                self.env.ledger().with_mut(|ledger| {
                    ledger.timestamp = ledger.timestamp.saturating_add(seconds);
                    ledger.sequence_number = ledger.sequence_number.saturating_add(ledgers);
                });
                Ok(Outcome::default())
            }
        }
    }

    fn check_state(&self, model: &Model) -> Result<(), Violation> {
        let client = self.client();

        for token in 0..TOKENS {
            let token_address = &self.tokens[token];
            let token_client = TokenClient::new(&self.env, token_address);
            let contract_actual = token_client.balance(&self.contract_id);
            let mut actual_total = contract_actual;

            for user in 0..USERS {
                let address = &self.users[user as usize];
                let actual = token_client.balance(address);
                actual_total += actual;
                let expected = model.balance(Actor::User(user), token);
                if actual != expected {
                    return Err(Violation::StateMismatch(std::format!(
                        "user {user} token {token} balance: expected {expected}, got {actual}"
                    )));
                }
            }
            for designer in 0..DESIGNERS {
                let address = &self.designers[designer as usize];
                let actual = token_client.balance(address);
                actual_total += actual;
                let expected = model.balance(Actor::Designer(designer), token);
                if actual != expected {
                    return Err(Violation::StateMismatch(std::format!(
                        "designer {designer} token {token} balance: expected {expected}, got {actual}"
                    )));
                }
            }
            for sponsor in 0..SPONSORS {
                let address = &self.sponsors[sponsor as usize];
                let actual = token_client.balance(address);
                actual_total += actual;
                let expected = model.balance(Actor::Sponsor(sponsor), token);
                if actual != expected {
                    return Err(Violation::StateMismatch(std::format!(
                        "sponsor {sponsor} token {token} balance: expected {expected}, got {actual}"
                    )));
                }
            }
            for (actor, address) in [
                (Actor::Treasury, &self.treasury),
                (Actor::WithdrawDest, &self.withdraw_dest),
            ] {
                let actual = token_client.balance(address);
                actual_total += actual;
                let expected = model.balance(actor, token);
                if actual != expected {
                    return Err(Violation::StateMismatch(std::format!(
                        "{actor:?} token {token} balance: expected {expected}, got {actual}"
                    )));
                }
            }

            if actual_total != model.total_minted[token] {
                return Err(Violation::Conservation {
                    token,
                    expected: model.total_minted[token],
                    actual: actual_total,
                });
            }
            if contract_actual != model.contract_balance[token] {
                return Err(Violation::StateMismatch(std::format!(
                    "contract token {token} balance: expected {}, got {contract_actual}",
                    model.contract_balance[token]
                )));
            }
            if contract_actual < model.liabilities[token] {
                return Err(Violation::LiabilitiesCovered {
                    token,
                    contract_balance: contract_actual,
                    liabilities: model.liabilities[token],
                });
            }
            let withdrawable_actual = client.withdrawable_balance(token_address);
            let withdrawable_expected = model.withdrawable(token);
            if withdrawable_actual != withdrawable_expected {
                return Err(Violation::StateMismatch(std::format!(
                    "withdrawable token {token}: expected {withdrawable_expected}, got {withdrawable_actual}"
                )));
            }
            let treasury_balance = client.treasury_balance(token_address);
            if treasury_balance != contract_actual {
                return Err(Violation::StateMismatch(std::format!(
                    "treasury_balance token {token}: expected {contract_actual}, got {treasury_balance}"
                )));
            }
            for designer in 0..DESIGNERS {
                let actual =
                    client.get_royalty_balance(&self.designers[designer as usize], token_address);
                let expected = model.designer_outstanding(designer, token);
                if actual != expected {
                    return Err(Violation::StateMismatch(std::format!(
                        "royalty balance designer {designer} token {token}: expected {expected}, got {actual}"
                    )));
                }
            }
            let treasury_royalty = client.get_royalty_balance(&self.treasury, token_address);
            if treasury_royalty != 0 {
                return Err(Violation::StateMismatch(std::format!(
                    "royalty balance treasury token {token}: expected 0, got {treasury_royalty}"
                )));
            }
        }

        let expected_fee = ClaimFee {
            token: self.tokens[FEE_TOKEN].clone(),
            amount: model.claim_fee_amount,
            treasury: self.contract_id.clone(),
        };
        if client.get_claim_fee() != Some(expected_fee) {
            return Err(Violation::StateMismatch(StdString::from(
                "claim fee configuration mismatch",
            )));
        }

        let actual_tiers = client.get_price_tiers();
        let actual_tiers_list: StdVec<(u32, i128)> = actual_tiers.by_len.iter().collect();
        if actual_tiers_list != model.tiers {
            return Err(Violation::StateMismatch(std::format!(
                "price tiers mismatch: expected {:?}, got {:?}",
                model.tiers,
                actual_tiers_list
            )));
        }

        let expected_lease = LeaseConfig {
            period_secs: LEASE_PERIOD_SECS,
            grace_secs: LEASE_GRACE_SECS,
        };
        if client.get_lease_config() != Some(expected_lease) {
            return Err(Violation::StateMismatch(StdString::from(
                "lease configuration mismatch",
            )));
        }

        if !client.is_withdraw_destination_allowed(&self.withdraw_dest) {
            return Err(Violation::StateMismatch(StdString::from(
                "withdraw destination is no longer allowlisted",
            )));
        }

        for template in 0..TEMPLATES {
            let template_id = template + 1;
            let (designer, designer_bps, amount) = TEMPLATE_CONFIG[template as usize];
            let expected_price = TemplatePrice {
                designer: self.designers[designer].clone(),
                token: self.tokens[ROYALTY_TOKEN].clone(),
                amount,
                designer_bps,
            };
            if client.get_template_price(&template_id) != Some(expected_price) {
                return Err(Violation::StateMismatch(std::format!(
                    "template price mismatch for template {template_id}"
                )));
            }
            let actual_usage = client.get_template_usage(&template_id);
            let expected_usage = model.usage(template_id);
            if actual_usage != expected_usage {
                return Err(Violation::StateMismatch(std::format!(
                    "template {template_id} usage: expected {expected_usage}, got {actual_usage}"
                )));
            }
        }

        for user in 0..USERS {
            let user_address = &self.users[user as usize];
            let expected_user_template = model.user_template.get(&user).copied();
            let actual_user_template = client.get_user_template(user_address);
            if actual_user_template != expected_user_template {
                return Err(Violation::StateMismatch(std::format!(
                    "user {user} template: expected {expected_user_template:?}, got {actual_user_template:?}"
                )));
            }

            let expected_portfolio = match model.portfolios.get(&user) {
                Some(portfolio) => Ok(PortfolioNFT {
                    owner: user_address.clone(),
                    template_id: portfolio.template_id,
                    ipfs_cid: cid_string(&self.env, portfolio.cid),
                    minted_at: portfolio.minted_at,
                }),
                None => Err(ContractError::PortfolioNotFound),
            };
            let actual_portfolio = normalize(client.try_get_portfolio(user_address));
            check_value(
                actual_portfolio,
                expected_portfolio,
                &std::format!("portfolio for user {user}"),
            )?;

            let expected_identity = match model.owner_folder.get(&user) {
                None => Err(ContractError::FolderNotFound),
                Some(&folder) => {
                    if !model.folder_owner.contains_key(&folder) {
                        Err(ContractError::FolderNotFound)
                    } else {
                        match model.lease_status(folder) {
                            LeaseStatus::Active => Ok(folder_string(&self.env, folder)),
                            LeaseStatus::Grace => Err(ContractError::FolderExpired),
                            LeaseStatus::Released => Err(ContractError::FolderNotFound),
                        }
                    }
                }
            };
            let actual_identity = normalize(client.try_get_identity(user_address));
            check_value(
                actual_identity,
                expected_identity,
                &std::format!("identity for user {user}"),
            )?;
        }

        for folder in 0..FOLDERS {
            let folder_name = folder_string(&self.env, folder);
            let expected_expiry = model.folder_expiry.get(&folder).copied();
            let actual_expiry = client.get_folder_expiry(&folder_name);
            if actual_expiry != expected_expiry {
                return Err(Violation::StateMismatch(std::format!(
                    "folder {folder} expiry: expected {expected_expiry:?}, got {actual_expiry:?}"
                )));
            }

            let expected_owner = match model.folder_owner.get(&folder).copied() {
                None => Err(ContractError::FolderNotFound),
                Some(owner) => match model.lease_status(folder) {
                    LeaseStatus::Active => Ok(self.users[owner as usize].clone()),
                    LeaseStatus::Grace => Err(ContractError::FolderExpired),
                    LeaseStatus::Released => Err(ContractError::FolderNotFound),
                },
            };
            let actual_owner = normalize(client.try_get_folder(&folder_name));
            check_value(
                actual_owner,
                expected_owner,
                &std::format!("folder {folder} owner"),
            )?;

            let expected_quote = model.quote_for_folder(folder);
            let actual_quote = self.env.as_contract(&self.contract_id, || {
                pricing::quote_claim(&self.env, &folder_name)
            });
            let actual_quote_amount = match actual_quote {
                Ok(quote) => quote.amount,
                Err(error) => {
                    return Err(Violation::StateMismatch(std::format!(
                        "quote_claim folder {folder} failed: {error:?}"
                    )))
                }
            };
            if actual_quote_amount != expected_quote || actual_quote_amount < 0 {
                return Err(Violation::StateMismatch(std::format!(
                    "folder {folder} quote: expected {expected_quote}, got {actual_quote_amount}"
                )));
            }
        }

        Ok(())
    }
}

fn normalize<T>(
    result: Result<T, Result<ContractError, soroban_sdk::InvokeError>>,
) -> Result<T, StepError> {
    result.map_err(|error| match error {
        Ok(contract_error) => StepError::Contract(contract_error),
        Err(host_error) => StepError::Host(std::format!("{host_error:?}")),
    })
}

fn check_value<T: PartialEq + core::fmt::Debug>(
    actual: Result<T, StepError>,
    expected: Result<T, ContractError>,
    label: &str,
) -> Result<(), Violation> {
    match (actual, expected) {
        (Ok(actual), Ok(expected)) if actual == expected => Ok(()),
        (Err(StepError::Contract(actual)), Err(expected)) if actual == expected => Ok(()),
        (actual, expected) => Err(Violation::StateMismatch(std::format!(
            "{label}: expected {expected:?}, got {actual:?}"
        ))),
    }
}

fn check_fee_event(expected: i128, actual: i128) -> Result<(), Violation> {
    if expected == actual {
        Ok(())
    } else {
        Err(Violation::FeeEventMismatch { expected, actual })
    }
}

fn compare_result(
    expected: Result<Outcome, ContractError>,
    actual: Result<Outcome, StepError>,
) -> Result<(), Violation> {
    match (expected, actual) {
        (Ok(expected), Ok(actual)) => {
            match (expected.fee_paid, actual.fee_paid) {
                (Some(expected_fee), Some(actual_fee)) => {
                    check_fee_event(expected_fee, actual_fee)?;
                }
                (None, None) => {}
                (expected_fee, actual_fee) => {
                    return Err(Violation::StateMismatch(std::format!(
                        "fee_paid presence mismatch: expected {expected_fee:?}, got {actual_fee:?}"
                    )));
                }
            }
            if expected.renewed_expiry != actual.renewed_expiry {
                return Err(Violation::StateMismatch(std::format!(
                    "renewed expiry mismatch: expected {:?}, got {:?}",
                    expected.renewed_expiry,
                    actual.renewed_expiry
                )));
            }
            if expected.royalties_claimed != actual.royalties_claimed {
                return Err(Violation::StateMismatch(std::format!(
                    "royalties claimed mismatch: expected {:?}, got {:?}",
                    expected.royalties_claimed,
                    actual.royalties_claimed
                )));
            }
            Ok(())
        }
        (Err(expected), Err(StepError::Contract(actual))) if expected == actual => Ok(()),
        (Err(expected), Err(StepError::Contract(actual))) => Err(Violation::StateMismatch(
            std::format!("expected contract error {expected:?}, got {actual:?}"),
        )),
        (Err(expected), Err(StepError::Host(message))) => Err(Violation::StateMismatch(
            std::format!("expected contract error {expected:?}, got host error: {message}"),
        )),
        (Err(expected), Ok(actual)) => Err(Violation::StateMismatch(std::format!(
            "expected contract error {expected:?}, but call succeeded with {actual:?}"
        ))),
        (Ok(expected), Err(error)) => Err(Violation::StateMismatch(std::format!(
            "expected success {expected:?}, got error {error:?}"
        ))),
    }
}

fn apply_step(harness: &Harness, model: &mut Model, op: &Op) -> Result<(), Violation> {
    let concrete = model.resolve(op);
    let expected = model.apply(&concrete);
    let actual = harness.apply(&concrete);
    compare_result(expected, actual)?;
    model.check_internal()?;
    harness.check_state(model)?;
    Ok(())
}

fn apply_op(harness: &Harness, model: &mut Model, op: Op) {
    let outcome = apply_step(harness, model, &op);
    assert!(outcome.is_ok(), "op {op:?} failed: {outcome:?}");
}

fn folder_string(env: &Env, folder: u32) -> String {
    let label = FOLDER_LABELS[folder as usize];
    String::from_str(env, &std::format!("{label}.folder"))
}

fn cid_string(env: &Env, cid: u32) -> String {
    String::from_str(env, CID_POOL[cid as usize % CIDS as usize])
}

fn withdraw_kind_strategy() -> impl Strategy<Value = WithdrawKind> {
    proptest::prop_oneof![
        Just(WithdrawKind::All),
        Just(WithdrawKind::Half),
        Just(WithdrawKind::Over),
        (0u32..=5_000u32).prop_map(|value| WithdrawKind::Fixed(value as i128)),
    ]
}

fn op_strategy() -> impl Strategy<Value = Op> {
    proptest::prop_oneof![
        (0u32..USERS, 0u32..FOLDERS).prop_map(|(user, folder)| Op::Claim { user, folder }),
        (0u32..SPONSORS, 0u32..USERS, 0u32..FOLDERS).prop_map(|(sponsor, user, folder)| {
            Op::SponsoredClaim {
                sponsor,
                user,
                folder,
            }
        }),
        (0u32..USERS, 0u32..TEMPLATES, 0u32..CIDS).prop_map(|(user, template, cid)| Op::Mint {
            user,
            template,
            cid,
        }),
        (0u32..DESIGNERS).prop_map(|designer| Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(designer),
            token: ROYALTY_TOKEN,
        }),
        (0u32..DESIGNERS).prop_map(|designer| Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(designer),
            token: FEE_TOKEN,
        }),
        Just(Op::ClaimRoyalties {
            actor: RoyaltyActor::Treasury,
            token: ROYALTY_TOKEN,
        }),
        (0u32..USERS, 0u32..=2u32).prop_map(|(user, periods)| Op::Renew { user, periods }),
        (0u32..ADMINS, 0usize..TOKENS, withdraw_kind_strategy())
            .prop_map(|(admin, token, kind)| Op::Withdraw { admin, token, kind }),
        (0u32..ADMINS, 0usize..CLAIM_FEE_OPTIONS.len())
            .prop_map(|(admin, variant)| { Op::SetClaimFee { admin, variant } }),
        (0u32..ADMINS, 0usize..TIER_TABLES.len())
            .prop_map(|(admin, variant)| Op::SetTiers { admin, variant }),
        (0u32..ADMINS, 0u32..DESIGNERS, any::<bool>()).prop_map(|(admin, designer, blocked)| {
            Op::ToggleBlock {
                admin,
                designer,
                blocked,
            }
        }),
        (0usize..TIME_JUMPS.len()).prop_map(|jump| Op::AdvanceTime { jump }),
    ]
}

fn run_stateful(steps: usize, cases: u32, seed: u64, max_shrink_iters: u32) {
    let strategy = proptest::collection::vec(op_strategy(), steps..=steps);
    let config = ProptestConfig {
        cases,
        max_shrink_iters,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(seed),
        ..ProptestConfig::default()
    };
    let mut runner = TestRunner::new(config);
    let result = runner.run(&strategy, move |ops| -> TestCaseResult {
        let harness = Harness::new();
        let mut model = Model::bootstrap();
        if let Err(violation) = model.check_internal() {
            return Err(TestCaseError::fail(std::format!(
                "seed={seed} initial model violation: {violation:?}"
            )));
        }
        if let Err(violation) = harness.check_state(&model) {
            return Err(TestCaseError::fail(std::format!(
                "seed={seed} initial harness violation: {violation:?}"
            )));
        }
        for (step_index, op) in ops.iter().enumerate() {
            if let Err(violation) = apply_step(&harness, &mut model, op) {
                return Err(TestCaseError::fail(std::format!(
                    "seed={seed} steps={steps} step={step_index} op={op:?} violation={violation:?}. \
                     Re-run with INVARIANTS_SEED={seed} INVARIANTS_STEPS={steps}"
                )));
            }
        }
        Ok(())
    });

    if let Err(error) = result {
        panic!(
            "stateful economic invariants failed (seed={seed}, steps={steps}, cases={cases}):\n{error:?}"
        );
    }
    std::eprintln!("stateful economic invariants passed: seed={seed} steps={steps} cases={cases}");
}

fn env_steps() -> usize {
    std::env::var("INVARIANTS_STEPS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000)
}

fn env_cases() -> u32 {
    std::env::var("INVARIANTS_CASES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1)
}

fn env_seed() -> u64 {
    std::env::var("INVARIANTS_SEED")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_SEED ^ 0x9e37_79b9_7f4a_7c15)
}

fn env_shrink_iters() -> u32 {
    std::env::var("INVARIANTS_MAX_SHRINK_ITERS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_MAX_SHRINK_ITERS)
}

#[test]
fn stateful_invariants_short_fixed_seed() {
    run_stateful(
        SHORT_STEPS,
        SHORT_CASES,
        DEFAULT_SEED,
        DEFAULT_MAX_SHRINK_ITERS,
    );
}

#[test]
#[ignore = "long fixed-seed run (N >= 10k steps); run in the nightly workflow"]
fn stateful_invariants_configurable() {
    run_stateful(env_steps(), env_cases(), env_seed(), env_shrink_iters());
}

#[test]
fn seeded_bug_conservation_is_caught() {
    let mut model = Model::bootstrap();
    let expected = model.total_minted[FEE_TOKEN];
    model.contract_balance[FEE_TOKEN] += 1;
    assert_eq!(
        model.check_internal(),
        Err(Violation::Conservation {
            token: FEE_TOKEN,
            expected,
            actual: expected + 1,
        })
    );
}

#[test]
fn seeded_bug_liabilities_above_balance_is_caught() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(&harness, &mut model, Op::Claim { user: 0, folder: 0 });
    apply_op(
        &harness,
        &mut model,
        Op::Mint {
            user: 0,
            template: 0,
            cid: 0,
        },
    );
    let contract_balance = model.contract_balance[ROYALTY_TOKEN];
    model.liabilities[ROYALTY_TOKEN] = contract_balance + 1;
    assert_eq!(
        model.check_internal(),
        Err(Violation::LiabilitiesCovered {
            token: ROYALTY_TOKEN,
            contract_balance,
            liabilities: contract_balance + 1,
        })
    );
}

#[test]
fn seeded_bug_double_claim_is_caught() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(&harness, &mut model, Op::Claim { user: 0, folder: 0 });
    apply_op(
        &harness,
        &mut model,
        Op::Mint {
            user: 0,
            template: 0,
            cid: 0,
        },
    );
    apply_op(
        &harness,
        &mut model,
        Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(0),
            token: ROYALTY_TOKEN,
        },
    );
    model.claimed_total[ROYALTY_TOKEN] += 1;
    let outstanding = 0;
    assert_eq!(
        model.check_internal(),
        Err(Violation::ClaimOnce {
            token: ROYALTY_TOKEN,
            accrued_total: model.accrued_total[ROYALTY_TOKEN],
            claimed_total: model.claimed_total[ROYALTY_TOKEN],
            outstanding,
        })
    );
}

#[test]
fn seeded_bug_liability_accounting_is_caught() {
    let mut model = Model::bootstrap();
    model.move_to_contract(Actor::User(0), ROYALTY_TOKEN, 250);
    model.accrue_designer(0, ROYALTY_TOKEN, 250);
    model.designer_accrued.insert((0, ROYALTY_TOKEN), 249);
    assert_eq!(
        model.check_internal(),
        Err(Violation::LiabilityAccounting {
            token: ROYALTY_TOKEN,
            liabilities: 250,
            outstanding: 249,
        })
    );
}

#[test]
fn seeded_bug_wrong_fee_event_is_caught() {
    assert_eq!(check_fee_event(500, 500), Ok(()));
    assert_eq!(
        check_fee_event(500, 501),
        Err(Violation::FeeEventMismatch {
            expected: 500,
            actual: 501,
        })
    );
}

#[test]
fn royalty_split_and_claim_once() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(&harness, &mut model, Op::Claim { user: 0, folder: 0 });
    apply_op(
        &harness,
        &mut model,
        Op::Mint {
            user: 0,
            template: 0,
            cid: 0,
        },
    );

    assert_eq!(model.designer_outstanding(0, ROYALTY_TOKEN), 250);
    assert_eq!(model.balance(Actor::Treasury, ROYALTY_TOKEN), 750);
    assert_eq!(model.contract_balance[ROYALTY_TOKEN], 250);
    assert_eq!(model.liabilities[ROYALTY_TOKEN], 250);
    assert_eq!(model.withdrawable(ROYALTY_TOKEN), 0);

    apply_op(
        &harness,
        &mut model,
        Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(0),
            token: ROYALTY_TOKEN,
        },
    );
    apply_op(
        &harness,
        &mut model,
        Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(0),
            token: ROYALTY_TOKEN,
        },
    );

    assert_eq!(model.balance(Actor::Designer(0), ROYALTY_TOKEN), 250);
    assert_eq!(model.balance(Actor::Treasury, ROYALTY_TOKEN), 750);
    assert_eq!(model.claimed_total[ROYALTY_TOKEN], 250);
    assert_eq!(model.contract_balance[ROYALTY_TOKEN], 0);
    assert_eq!(model.liabilities[ROYALTY_TOKEN], 0);
}

#[test]
fn blocked_designer_share_stays_withdrawable() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(&harness, &mut model, Op::Claim { user: 0, folder: 0 });
    apply_op(
        &harness,
        &mut model,
        Op::ToggleBlock {
            admin: 0,
            designer: 0,
            blocked: true,
        },
    );
    apply_op(
        &harness,
        &mut model,
        Op::Mint {
            user: 0,
            template: 0,
            cid: 0,
        },
    );

    assert_eq!(model.designer_outstanding(0, ROYALTY_TOKEN), 0);
    assert_eq!(model.balance(Actor::Treasury, ROYALTY_TOKEN), 750);
    assert_eq!(model.contract_balance[ROYALTY_TOKEN], 250);
    assert_eq!(model.liabilities[ROYALTY_TOKEN], 0);
    assert_eq!(model.withdrawable(ROYALTY_TOKEN), 250);

    apply_op(
        &harness,
        &mut model,
        Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(0),
            token: ROYALTY_TOKEN,
        },
    );
    apply_op(
        &harness,
        &mut model,
        Op::Withdraw {
            admin: 0,
            token: ROYALTY_TOKEN,
            kind: WithdrawKind::All,
        },
    );

    assert_eq!(model.contract_balance[ROYALTY_TOKEN], 0);
    assert_eq!(model.balance(Actor::WithdrawDest, ROYALTY_TOKEN), 250);
}

#[test]
fn withdrawal_cannot_drain_royalty_liabilities() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(&harness, &mut model, Op::Claim { user: 0, folder: 0 });
    apply_op(
        &harness,
        &mut model,
        Op::Mint {
            user: 0,
            template: 0,
            cid: 0,
        },
    );

    apply_op(
        &harness,
        &mut model,
        Op::Withdraw {
            admin: 0,
            token: ROYALTY_TOKEN,
            kind: WithdrawKind::Fixed(1),
        },
    );
    assert_eq!(model.contract_balance[ROYALTY_TOKEN], 250);
    assert_eq!(model.balance(Actor::WithdrawDest, ROYALTY_TOKEN), 0);

    apply_op(
        &harness,
        &mut model,
        Op::Withdraw {
            admin: 0,
            token: FEE_TOKEN,
            kind: WithdrawKind::Fixed(400),
        },
    );
    assert_eq!(model.contract_balance[FEE_TOKEN], 600);
    assert_eq!(model.balance(Actor::WithdrawDest, FEE_TOKEN), 400);

    apply_op(
        &harness,
        &mut model,
        Op::ClaimRoyalties {
            actor: RoyaltyActor::Designer(0),
            token: ROYALTY_TOKEN,
        },
    );
    assert_eq!(model.contract_balance[ROYALTY_TOKEN], 0);
    assert_eq!(model.balance(Actor::Designer(0), ROYALTY_TOKEN), 250);
}

#[test]
fn renewal_charges_per_period_and_caps_horizon() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(&harness, &mut model, Op::Claim { user: 0, folder: 0 });
    let initial_expiry = model.folder_expiry[&0];
    assert_eq!(model.contract_balance[FEE_TOKEN], 1_000);

    apply_op(
        &harness,
        &mut model,
        Op::Renew {
            user: 0,
            periods: 2,
        },
    );
    assert_eq!(
        model.folder_expiry[&0],
        initial_expiry + 2 * LEASE_PERIOD_SECS
    );
    assert_eq!(model.contract_balance[FEE_TOKEN], 3_000);

    let expiry_before = model.folder_expiry[&0];
    apply_op(
        &harness,
        &mut model,
        Op::Renew {
            user: 0,
            periods: 200,
        },
    );
    assert_eq!(model.folder_expiry[&0], expiry_before);
    assert_eq!(model.contract_balance[FEE_TOKEN], 3_000);
}

#[test]
fn tiered_and_sponsored_fee_event_matches_charge() {
    let harness = Harness::new();
    let mut model = Model::bootstrap();
    apply_op(
        &harness,
        &mut model,
        Op::SetTiers {
            admin: 0,
            variant: 1,
        },
    );
    apply_op(
        &harness,
        &mut model,
        Op::SponsoredClaim {
            sponsor: 0,
            user: 0,
            folder: 1,
        },
    );

    assert_eq!(model.quote_for_folder(1), 250);
    assert_eq!(model.contract_balance[FEE_TOKEN], 250);
    assert_eq!(
        model.balance(Actor::Sponsor(0), FEE_TOKEN),
        INITIAL_FUNDS - 250
    );
    assert_eq!(model.folder_owner[&1], 0);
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
