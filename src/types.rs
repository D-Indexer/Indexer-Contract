use soroban_sdk::{contracttype, Address, BytesN, String, Vec};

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
///
/// - `Disabled`: no fee is charged for any name (e.g. `amount == 0`).
/// - `Flat`: every name is charged `ClaimFee::amount`.
/// - `Tiered`: the price is looked up in `PriceTiers` by name length,
///   falling back to `ClaimFee::amount` when no tier matches.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeeMode {
    Disabled,
    Flat,
    Tiered,
}

/// Lease snapshot stored per name at claim or renewal time.
///
/// `grace_secs` is captured from the `LeaseConfig` in force at that moment so
/// that later config changes are never retroactive for existing names.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderLease {
    pub expiry: u64,
    pub grace_secs: u64,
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
    /// Queue a contract wasm upgrade. The hash must already be uploaded to
    /// the network before the change is queued; the upgrade is applied by
    /// `execute_admin_change` once the timelock ETA has passed.
    Upgrade(BytesN<32>),
}

/// Lease state of a folder name as reported by `resolve_with_status`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveStatus {
    Active,
    Grace,
    Released,
    Revoked,
    Unknown,
}

/// Result of `resolve_with_status`: the current owner (only set when the
/// lease is `Active`) together with the lease status and expiry ledger
/// timestamp, if the name is known.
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

/// Rolling per-day withdrawal total for a token: the ledger day the total
/// belongs to and the amount withdrawn so far in that day.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithdrawDailyTotal {
    pub day: u64,
    pub amount: i128,
}

/// Protocol limits exposed through `get_limits`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_withdraw_per_call: i128,
    pub max_withdraw_per_day: i128,
    pub withdraw_timelock_threshold: i128,
    pub max_lease_horizon_secs: u64,
    pub max_revoke_reason: u32,
    pub min_reveal_delay: u32,
    pub reveal_window: u32,
    pub max_guardians: u32,
    pub recovery_delay: u32,
    pub max_bps: u32,
    pub max_records: u32,
    pub max_update_interval_ledgers: u32,
    pub max_cid_history: u32,
    pub admin_log_size: u32,
}

#[contracttype]
pub enum DataKey {
    AdminList,
    // admin membership: admin -> its slot index in `AdminAt`
    Admin(Address),
    AdminIndex(u32),
    // admin membership: number of admins, kept in sync with `Admin(Address)`
    AdminCount,
    Initialized,
    // config: admin-tunable protocol limits
    Config,
    // identity_map: sha256(folder_name) -> owner (current layout)
    FolderOwnerHash(BytesN<32>),
    // identity_map: folder_name -> owner (legacy layout, read-only migration path)
    FolderOwner(String),
    // identity_map: owner -> folder_name
    OwnerFolder(Address),
    // template_registry: template_id -> Template
    Template(u32),
    // Legacy template ID list, migrated lazily to TemplateCount/TemplatePage.
    TemplateList,
    // user template selection: owner -> template_id
    UserTemplate(Address),
    // nft_mint: owner -> PortfolioNFT
    Portfolio(Address),
    // nft_mint: owner -> last MAX_CID_HISTORY CidEntry values, oldest first
    PortfolioHistory(Address),
    // token IDs: next ID to assign, starts at 1 (instance)
    NextTokenId,
    // token IDs: token_id -> owner
    TokenOwner(u64),
    // token IDs: owner -> token_id
    OwnerToken(Address),
    // economics: Folder claim fee configuration (instance storage)
    ClaimFee,
    FeeConfig,
    PriceTiers,
    LeaseConfig,
    FolderExpiry(String),
    // identity_map: folder_name -> FolderLease (expiry + grace snapshot)
    FolderLease(String),
    // admin timelock
    PendingAdminChanges,
    NextAdminChangeId,
    // address blocklist
    BlockedAddress(Address),
    // portfolio moderation
    PortfolioFlag(Address),
    // template submission queue
    TemplateSubmission(u32),
    PendingTemplateSubmissions,
    NextTemplateSubmissionId,
    TemplateDesigner(u32),
    // template usage
    TemplateUsage(u32),
    // royalties: accrued claimable balance per (designer, token)
    RoyaltyBalance(Address, Address),
    // economics: total claimable liabilities per token (royalties + escrow)
    Liabilities(Address),
    // economics: allowlisted withdrawal destinations
    WithdrawDestination(Address),
    // economics: rolling daily withdrawal total per token
    WithdrawDailyTotal(Address),
    // economics: pending timelocked allowlist changes
    PendingWithdrawAllowlistChange(u32),
    NextWithdrawAllowlistChangeId,
    // economics: pending timelocked large withdrawals
    PendingWithdrawal(u32),
    NextPendingWithdrawalId,
    // revocation: owner -> revocation record
    Revocation(Address),
    // claim commit: folder hash -> pending claim commitment
    ClaimCommit(BytesN<32>),
    // guardians: owner -> guardian list
    Guardians(Address),
    // recovery: owner -> pending recovery state
    Recovery(Address),
    // payment address: owner -> payment address
    PaymentAddress(Address),
    // records: owner -> record data
    Record(Address),
    // records: owner -> record key list
    RecordKeys(Address),
    // last update: owner -> last update ledger
    LastUpdate(Address),
    // treasury address
    Treasury,
    // template price: template_id -> price
    TemplatePrice(u32),
    // template hash: template_id -> metadata hash
    TemplateHash(u32),
    // admin log: entry index -> log entry
    AdminLog(u32),
    // admin log: head index
    AdminLogHead,
    // storage schema version
    StorageVersion,
    // extra slots: owner -> extra slot data
    ExtraSlots(Address),
}
