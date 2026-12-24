use soroban_sdk::{contracttype, Address, BytesN, String, Symbol, Vec};

use crate::time::Seconds;

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortfolioNFT {
    pub owner: Address,
    pub template_id: u32,
    pub ipfs_cid: String,
    pub minted_at: u64,
}

/// One entry of an owner's portfolio CID history: the CID and the ledger
/// timestamp at which it became the portfolio's content.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CidEntry {
    pub cid: String,
    pub at: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub template_id: u32,
    pub metadata_uri: String,
    pub creator: Address,
}

/// Fee charged on `claim_folder`, paid in a Stellar Asset Contract token.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimFee {
    pub token: Address,
    pub amount: i128,
    pub treasury: Address,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeeConfig {
    pub token: Address,
    pub treasury: Address,
    pub base_fee: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriceTiers {
    pub by_len: Vec<(u32, i128)>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseConfig {
    pub period_secs: u64,
    pub grace_secs: u64,
}

/// Effective pricing mode for `claim_folder`, exposed to UIs via
/// `get_fee_mode()` and included in the `fee_set` event.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeeMode {
    Disabled,
    Flat,
    Tiered,
}

impl FeeMode {
    pub fn as_u32(self) -> u32 {
        match self {
            FeeMode::Disabled => 0,
            FeeMode::Flat => 1,
            FeeMode::Tiered => 2,
        }
    }
}

/// Lease snapshot stored per name at claim or renewal time.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderLease {
    pub expiry: u64,
    pub grace_secs: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplatePrice {
    pub designer: Address,
    pub token: Address,
    pub amount: i128,
    pub designer_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateSubmission {
    pub designer: Address,
    pub metadata_uri: String,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminOp {
    Add,
    Remove,
    Upgrade(BytesN<32>),
}

/// Lease state of a folder name as reported by `resolve_with_status`.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolveStatus {
    Active,
    Grace,
    Released,
    Revoked,
    Unknown,
}

/// Result of `resolve_with_status`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolveResult {
    pub owner: Option<Address>,
    pub status: ResolveStatus,
    pub expiry: Option<u64>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminChange {
    pub op: AdminOp,
    pub target: Address,
    pub eta_ledger: u32,
    pub eta_timestamp: u64,
}

/// Moderation state of an owner's portfolio.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortfolioStatus {
    Visible,
    Flagged,
    Hidden,
}

impl PortfolioStatus {
    /// Legacy numeric flags: 0 Visible, 1 Hidden, 2 Flagged.
    pub fn from_legacy(value: u32) -> PortfolioStatus {
        match value {
            1 => PortfolioStatus::Hidden,
            2 => PortfolioStatus::Flagged,
            _ => PortfolioStatus::Visible,
        }
    }

    pub fn as_u32(self) -> u32 {
        match self {
            PortfolioStatus::Visible => 0,
            PortfolioStatus::Flagged => 1,
            PortfolioStatus::Hidden => 2,
        }
    }
}

/// Owner-signed intent for a sponsored claim.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SponsoredClaimIntent {
    pub sponsor: Address,
    pub owner: Address,
    pub folder_name: String,
    pub max_fee: i128,
    pub deadline_ledger: u32,
}

/// A timelocked change to the withdrawal destination allowlist.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithdrawAllowlistChange {
    pub destination: Address,
    pub allowed: bool,
    pub eta_ledger: u32,
}

/// A timelocked large withdrawal, executed once `eta_ledger` is reached.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingWithdrawal {
    pub token: Address,
    pub destination: Address,
    pub amount: i128,
    pub eta_ledger: u32,
}

/// Rolling per-day withdrawal total for a token.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithdrawDailyTotal {
    pub day: u64,
    pub amount: i128,
}

/// Tunable protocol limits stored in `Config`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub max_folder_name_len: u32,
    pub max_metadata_uri_len: u32,
    pub max_templates: u32,
}

/// Guardian configuration for owner recovery.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuardianConfig {
    pub guardians: Vec<Address>,
    pub threshold: u32,
}

pub type Guardians = GuardianConfig;

/// Pending guardian recovery state keyed by the original owner.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovery {
    pub new_owner: Address,
    pub approvals: Vec<Address>,
    pub initiated_ledger: u32,
    pub initiated_at: Option<u64>,
}

/// Public view of a recovery request returned by `get_recovery_request`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryRequest {
    pub owner: Address,
    pub new_owner: Address,
    pub approvals: Vec<Address>,
    pub threshold: u32,
    pub initiated_ledger: u32,
    pub initiated_at: Option<u64>,
}

/// Stored claim commitment.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimCommitment {
    pub commitment: BytesN<32>,
    pub ledger: u32,
}

/// Record of an admin revocation of a folder name.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revocation {
    pub admin: Address,
    pub reason_code: u32,
    pub ledger: u32,
}

/// Sponsor rate-limit window state stored under `RateLimit(sponsor)`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SponsorRateLimit {
    pub window_start_ledger: u32,
    pub count: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdminSubject {
    Address(Address),
    Template(u32),
    Folder(String),
    None,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminLogEntry {
    pub seq: u32,
    pub actor: Address,
    pub action: Symbol,
    pub subject: AdminSubject,
    pub ledger: u32,
}

/// Protocol limits exposed through `get_limits`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub min_folder_label_len: u32,
    pub max_folder_name_len: u32,
    pub folder_suffix: String,
    pub min_ipfs_cid_len: u32,
    pub max_ipfs_cid_len: u32,
    pub metadata_uri_scheme: String,
    pub max_metadata_uri_len: u32,
    pub max_templates: u32,
    pub max_admins: u32,
    pub day_in_ledgers: u32,
    pub seconds_per_day: u64,
    pub min_reveal_delay_ledgers: u32,
    pub reveal_window_ledgers: u32,
    pub admin_timelock_ledgers: u32,
    pub admin_timelock_secs: u64,
    pub recovery_delay_secs: u64,
    pub max_update_interval_ledgers: u32,
    pub persistent_bump_amount: u32,
    pub persistent_lifetime_threshold: u32,
    pub instance_bump_amount: u32,
    pub instance_lifetime_threshold: u32,
    pub max_lease_horizon_secs: u64,
    pub min_reveal_delay: u32,
    pub reveal_window: u32,
    pub recovery_delay: u32,
    pub max_guardians: u32,
    pub max_cid_history: u32,
}

pub type PaymentAddress = Address;
pub type Treasury = Address;
pub type TemplateHash = BytesN<32>;
pub type TextRecord = String;

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DataKey {
    AdminList,
    Admin(Address),
    AdminIndex(u32),
    AdminCount,
    Initialized,
    Config,
    Limits,
    MinUpdateInterval,
    Treasury,
    StorageVersion,
    FolderOwnerHash(BytesN<32>),
    FolderOwner(String),
    OwnerFolder(Address),
    Template(u32),
    TemplateList,
    TemplateCount,
    TemplatePage(u32),
    UserTemplate(Address),
    Portfolio(Address),
    PortfolioHistory(Address),
    CidEntry(String),
    NextTokenId,
    TokenOwner(u64),
    OwnerToken(Address),
    ClaimFee,
    FeeConfig,
    PriceTiers,
    LeaseConfig,
    FolderExpiry(String),
    FolderLease(String),
    PendingAdminChanges,
    LegacyPendingAdminChanges,
    NextAdminChangeId,
    BlockedAddress(Address),
    PortfolioFlag(Address),
    PortfolioFlagLegacy(Address),
    TemplateSubmission(u32),
    PendingTemplateSubmissions,
    NextTemplateSubmissionId,
    TemplateDesigner(u32),
    TemplateUsage(u32),
    RoyaltyBalance(Address, Address),
    Liabilities(Address),
    WithdrawDestination(Address),
    DailyWithdraw(Address, u64),
    WithdrawDailyTotal(Address),
    PendingWithdrawAllowlistChange(u32),
    NextWithdrawAllowlistChangeId,
    PendingWithdrawal(u32),
    NextPendingWithdrawalId,
    Revocation(String),
    ClaimCommit(Address),
    Guardians(Address),
    GuardianConfig(Address),
    Recovery(Address),
    RecoveryRequest(u32),
    RecoveryRequestByOwner(Address),
    RecoveryOwnerByRequest(u32),
    NextRecoveryId,
    LegacyPendingRecoveries,
    PaymentAddress(String),
    FolderPayment(String),
    Record(String, Symbol),
    FolderRecord(String, Symbol),
    RecordKeys(String),
    FolderRecordKeys(String),
    LastUpdate(Address),
    TemplatePrice(u32),
    TemplateHash(u32),
    AdminLog(u32),
    AdminLogHead,
    ExtraSlots(Address),
    ExtraSlot(u32),
    RateLimit(Address),
    LeaseHorizon,
    TrackedHeld(Address),
}

/// Classification of a [`DataKey`] for the per-owner / per-name key registries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyScope {
    Owner,
    Name,
    Global,
}

pub fn key_scope(key: &DataKey) -> KeyScope {
    match key {
        DataKey::OwnerFolder(_)
        | DataKey::UserTemplate(_)
        | DataKey::Portfolio(_)
        | DataKey::PortfolioHistory(_)
        | DataKey::OwnerToken(_)
        | DataKey::PortfolioFlag(_)
        | DataKey::PortfolioFlagLegacy(_)
        | DataKey::GuardianConfig(_)
        | DataKey::Guardians(_)
        | DataKey::Recovery(_)
        | DataKey::ClaimCommit(_)
        | DataKey::LastUpdate(_)
        | DataKey::ExtraSlots(_)
        | DataKey::RateLimit(_) => KeyScope::Owner,

        DataKey::FolderOwner(_)
        | DataKey::FolderOwnerHash(_)
        | DataKey::FolderExpiry(_)
        | DataKey::FolderLease(_)
        | DataKey::Revocation(_)
        | DataKey::PaymentAddress(_)
        | DataKey::FolderPayment(_)
        | DataKey::Record(_, _)
        | DataKey::FolderRecord(_, _)
        | DataKey::RecordKeys(_)
        | DataKey::FolderRecordKeys(_)
        | DataKey::CidEntry(_) => KeyScope::Name,

        _ => KeyScope::Global,
    }
}

pub const OWNER_KEYS: &[fn(&Address) -> DataKey] = &[
    |a| DataKey::OwnerFolder(a.clone()),
    |a| DataKey::UserTemplate(a.clone()),
    |a| DataKey::Portfolio(a.clone()),
    |a| DataKey::PortfolioHistory(a.clone()),
    |a| DataKey::OwnerToken(a.clone()),
    |a| DataKey::PortfolioFlag(a.clone()),
    |a| DataKey::PortfolioFlagLegacy(a.clone()),
    |a| DataKey::GuardianConfig(a.clone()),
    |a| DataKey::Guardians(a.clone()),
    |a| DataKey::Recovery(a.clone()),
    |a| DataKey::ClaimCommit(a.clone()),
    |a| DataKey::LastUpdate(a.clone()),
    |a| DataKey::ExtraSlots(a.clone()),
    |a| DataKey::RateLimit(a.clone()),
];

pub const NAME_KEYS: &[fn(&String) -> DataKey] = &[
    |n| DataKey::FolderOwner(n.clone()),
    |n| DataKey::FolderExpiry(n.clone()),
    |n| DataKey::FolderLease(n.clone()),
    |n| DataKey::Revocation(n.clone()),
    |n| DataKey::PaymentAddress(n.clone()),
    |n| DataKey::FolderPayment(n.clone()),
];
