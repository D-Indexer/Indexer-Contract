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
    /// Ledger sequence at which the change becomes executable. Kept for
    /// changes queued before the timestamp migration.
    pub eta_ledger: u32,
    /// Wall-clock timestamp (seconds) at which the change becomes executable.
    /// Zero for legacy entries, which are interpreted through `eta_ledger`.
    pub eta_ts: u64,
}

/// Moderation state of an owner's portfolio.
///
/// - `Visible`: the portfolio is active and passes verification.
/// - `Flagged`: the portfolio is active and passes verification, but is
///   marked for review; the flag is surfaced through `get_portfolio_status`.
/// - `Hidden`: the portfolio is withheld from public reads and fails
///   `verify_portfolio`.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortfolioStatus {
    Visible,
    Flagged,
    Hidden,
}

/// Owner-signed intent for a sponsored claim. The owner authorises the
/// folder name, the maximum fee the sponsor may charge and the ledger after
/// which the intent is no longer valid.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SponsoredClaimIntent {
    pub sponsor: Address,
    pub owner: Address,
    pub folder_name: String,
    pub max_fee: i128,
    pub deadline_ledger: u32,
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
    // portfolio moderation: owner -> PortfolioStatus
    PortfolioFlag(Address),
    // legacy portfolio moderation: owner -> raw u32 flag, read-only migration path
    PortfolioFlagLegacy(Address),
    // template submission queue
    TemplateSubmission(u32),
    PendingTemplateSubmissions,
    NextTemplateSubmissionId,
    TemplateDesigner(u32),
    // template usage
    TemplateUsage(u32),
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

/// Protocol limits exposed to clients via `get_limits`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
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
