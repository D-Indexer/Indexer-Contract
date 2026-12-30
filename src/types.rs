use soroban_sdk::{contracttype, Address, Bytes, BytesN, String, Symbol, Vec};

/// Visibility of an owner's portfolio.
///
/// - `Public`: the portfolio content is readable by anyone and passes
///   `verify_portfolio`.
/// - `Private`: the content is encrypted off-chain; readers need an access
///   grant (see `AccessGrant`) to decrypt it.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortfolioVisibility {
    Public,
    Private,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortfolioNFT {
    pub owner: Address,
    pub template_id: u32,
    pub ipfs_cid: String,
    pub minted_at: u64,
    pub visibility: PortfolioVisibility,
}

/// An encrypted symmetric key wrapped for a single viewer of a private
/// portfolio. The contract never sees the plaintext key.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessGrant {
    pub wrapped_key: Bytes,
    pub expires_at: u64,
}

/// One entry of an owner's portfolio CID history: the CID and the ledger
/// timestamp at which it became the portfolio's content.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CidEntry {
    pub cid: String,
    pub at: u64,
}

/// Head of an owner's ring-buffer CID history: the next slot to write and the
/// total number of entries written so far (capped at `MAX_CID_HISTORY` when
/// reading). Stored under `DataKey::HistoryHead(owner)`.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryHead {
    pub next_slot: u32,
    pub count: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub template_id: u32,
    pub metadata_uri: String,
    pub creator: Address,
}

/// Queryable on-chain attributes for a template, stored under a separate key
/// (`DataKey::TemplateMeta`) so that the `Template` layout is unchanged.
///
/// - `category`: single category symbol used by the per-category index.
/// - `tags`: up to 5 tag symbols.
/// - `min_schema` / `max_schema`: inclusive range of portfolio schema versions
///   the template supports. Minting and switching against a portfolio whose
///   declared schema version falls outside this range is rejected.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateMeta {
    pub category: Symbol,
    pub tags: Vec<Symbol>,
    pub min_schema: u32,
    pub max_schema: u32,
}

/// Fee charged on `claim_folder`, paid in a Stellar Asset Contract token.
/// Read-only quote returned by the claim preflight. State may change before
/// submission, so this result is advisory rather than a reservation.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimQuote {
    pub fee: i128,
    pub fee_token: Address,
    pub fee_treasury: Address,
    pub expiry: Option<u64>,
}

/// Read-only quote returned by the mint preflight.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MintQuote {
    pub royalty: i128,
}

/// Read-only quote returned by the update preflight.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateQuote {
    pub previous_cid: String,
}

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

/// Unit in which claim fees are priced.
///
/// - `Fixed`: fees are charged in the single configured fee token.
/// - `Usd`: fees are priced in USD and converted to the payment token through
///   a SEP-40 price oracle (e.g. Reflector). `max_staleness_secs` bounds the
///   age of the oracle price and `max_deviation_bps` bounds its deviation
///   from the reference price.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PricingUnit {
    Fixed,
    Usd {
        oracle: Address,
        max_staleness_secs: u64,
        max_deviation_bps: u32,
    },
}

/// An allowlisted payment token together with its decimal precision.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaymentToken {
    pub token: Address,
    pub decimals: u32,
}

/// A price read from a SEP-40 oracle (`lastprice`).
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OraclePrice {
    pub price: i128,
    pub timestamp: u64,
    pub decimals: u32,
}

/// Referral rebate configuration.
///
/// `bps` is the share of the claim fee paid to the referrer (0 = off),
/// `period_secs` is the length of the accrual period and `cap` is the maximum
/// amount a referrer can accrue per period.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferralConfig {
    pub bps: u32,
    pub period_secs: u64,
    pub cap: i128,
}

/// Rolling per-period referral accrual for a referrer.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferralAccrual {
    pub period_start: u64,
    pub accrued: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PriceTiers {
    pub by_len: Vec<(u32, i128)>,
}

/// Price for a paid template: the buyer pays `amount` of `token`, the
/// designer accrues `amount * designer_bps / 10_000`, and the treasury gets
/// the remainder.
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
    /// Admins that have approved this change. The proposer's queueing counts
    /// as the first approval. Approvals from admins who have since been
    /// removed are discounted when the quorum is evaluated.
    pub approvals: Vec<Address>,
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

/// A portfolio update authorised off-chain by the owner's ed25519 key and
/// submitted by any relayer.
///
/// The signed payload is domain-separated by the contract ID and the network
/// passphrase hash, and includes the owner's monotonic `nonce` and a
/// `deadline` ledger sequence after which the signature is no longer valid.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedUpdate {
    pub owner_pubkey: BytesN<32>,
    pub cid: String,
    pub nonce: u64,
    pub deadline: u32,
    pub sig: BytesN<64>,
}

/// Maximum number of [`SignedUpdate`] entries accepted by
/// `batch_update_signed` in a single call.
pub const MAX_SIGNED_UPDATE_BATCH: u32 = 10;

/// Domain-separation tag prefixed to the signed portfolio-update payload.
pub const SIGNED_UPDATE_DOMAIN: &[u8] = b"portfolio_update_signed_v1";

/// Domain-separation tag prefixed to the per-network passphrase hash input.
pub const SIGNED_UPDATE_NETWORK_DOMAIN: &[u8] = b"stellar_network_passphrase";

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

/// A confirmed, mutual connection between two Folder owners.
///
/// Stored under `DataKey::Connection(hash(min,max))`, so the edge is
/// symmetric: either side can read it and either side can remove it.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    /// Free-form relationship label agreed by both sides, e.g. "worked_with".
    pub kind: Symbol,
    /// Ledger timestamp at which the connection was accepted.
    pub since: u64,
}

/// A pending connection request awaiting the target's acceptance.
///
/// Stored under `DataKey::ConnectionRequest(hash(from), hash(to))` in
/// temporary storage and expires automatically if not accepted in time.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionRequest {
    pub from: Address,
    pub to: Address,
    pub kind: Symbol,
    /// Ledger timestamp after which the request can no longer be accepted.
    pub expires_at: u64,
}

/// Per-feature circuit breaker flags (issue #360).
///
/// Stored as a bitmask in instance storage under `DataKey::PausedFeatures`.
/// A set bit means the corresponding feature is paused. Exit paths (reads,
/// `cancel_recovery`, `claim_royalties`, `extend_*_ttl`) are never gated by
/// this mask.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// `claim_folder` and related claim entry points.
    Claims,
    /// `mint_portfolio` and portfolio minting.
    Mints,
    /// Template switching / template registry updates.
    Updates,
    /// Economics: fees, royalties, withdrawals.
    Economics,
}


/// Phase of the state-import lifecycle used when migrating to a new contract
/// ID. Import is only accepted during `Importing`; `finish_import` moves the
/// contract to `Finished`, after which import is permanently disabled.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportPhase {
    /// No import has been started; the contract behaves normally.
    None,
    /// Admin-only `import_batch` calls are accepted.
    Importing,
    /// Import has been finalised and is permanently disabled.
    Finished,
}

/// One record written by `import_batch` during the `Importing` phase.
///
/// `key` is the canonical ledger key (as produced by `tools/ledger-keys`) and
/// `value` is the serialised entry payload from the snapshot.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportRecord {
    pub key: String,
    pub value: String,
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
    // template_registry: template_id -> TemplateMeta (category, tags, schema range)
    TemplateMeta(u32),
    // template_registry: category -> bounded list of template IDs in that category
    CategoryIndex(Symbol),
    // Legacy template ID list, migrated lazily to TemplateCount/TemplatePage.
    TemplateList,
    // user template selection: owner -> template_id
    UserTemplate(Address),
    // nft_mint: owner -> PortfolioNFT
    Portfolio(Address),
    // nft_mint: owner -> last MAX_CID_HISTORY CidEntry values, oldest first
    PortfolioHistory(Address),
    // nft_mint: owner -> ring-buffer slot (index % MAX_CID_HISTORY) -> CidEntry
    HistorySlot(Address, u32),
    // nft_mint: owner -> ring-buffer head (next slot to write, total count)
    HistoryHead(Address),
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
    // admin quorum: minimum approvals required to execute a queued change
    AdminQuorum,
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
    // template usage: template_id -> shard index -> usage count
    TemplateUsageShard(u32, u32),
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
    // records: owner -> single bounded map of all text records
    Records(Address),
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
    // recovery: owner -> guardian configuration
    GuardianConfig(Address),
    // rate limiting: owner -> last action ledger
    RateLimit(Address),
    // per-folder records: folder_name -> record value
    FolderRecord(String),
    // per-folder payment address: folder_name -> payment address
    FolderPayment(String),
    // portfolio: owner -> Merkle root of canonical portfolio sections
    PortfolioRoot(Address),
    // portfolio: (owner, viewer) -> encrypted key grant
    AccessGrant(Address, Address),
    // growth: referral rebate configuration
    ReferralConfig,
    // growth: referrer -> rolling per-period accrual
    ReferralAccrual(Address),
    // economics: allowlisted payment token -> decimals
    PaymentToken(Address),
    // economics: pricing unit for claim fees
    PricingUnit,

    // social graph (#359): hash(min,max) -> Connection
    Connection(BytesN<32>),
    // social graph (#359): hash(from), hash(to) -> pending ConnectionRequest (temporary)
    ConnectionRequest(BytesN<32>, BytesN<32>),
    // social graph (#359): owner -> number of confirmed connections
    ConnectionCount(Address),
    // circuit breakers (#360): bitmask of paused Feature values (instance)
    PausedFeatures,

    // state import: current import phase
    ImportPhase,
    // state import: Merkle root of the imported snapshot
    ImportRoot,
    // state import: number of records imported so far
    ImportCount,

    // signed updates: owner -> last consumed nonce
    SignedUpdateNonce(Address),
}

/// Classification of a [`DataKey`] for the per-owner / per-name key registries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyScope {
    /// Keyed by an owner `Address`; must be rekeyed on recovery and removed on revoke.
    Owner,
    /// Keyed by a folder name `String`; must be removed on revoke.
    Name,
    /// Not keyed by an owner or folder name.
    Global,
}

/// Compile-time exhaustiveness guard: every `DataKey` variant must be classified
/// here. There is deliberately no wildcard arm, so adding a new variant (in
/// particular a new `Address`-keyed one) fails to compile until it is registered.
pub fn key_scope(key: &DataKey) -> KeyScope {
    match key {
        // owner-keyed variants
        DataKey::Admin(_)
        | DataKey::OwnerFolder(_)
        | DataKey::UserTemplate(_)
        | DataKey::Portfolio(_)
        | DataKey::PortfolioHistory(_)
        | DataKey::HistorySlot(_, _)
        | DataKey::HistoryHead(_)
        | DataKey::OwnerToken(_)
        | DataKey::BlockedAddress(_)
        | DataKey::PortfolioFlag(_)
        | DataKey::LastUpdate(_)
        | DataKey::GuardianConfig(_)
        | DataKey::Recovery(_)
        | DataKey::RateLimit(_)
        | DataKey::Revocation(_)
        | DataKey::Guardians(_)
        | DataKey::PaymentAddress(_)
        | DataKey::Record(_)
        | DataKey::RecordKeys(_)
        | DataKey::Records(_) | DataKey::SignedUpdateNonce(_) | DataKey::ConnectionCount(_) | DataKey::ExtraSlots(_)
        | DataKey::PortfolioRoot(_)
        | DataKey::ReferralAccrual(_) => KeyScope::Owner,

        // name-keyed variants
        DataKey::FolderOwner(_)
        | DataKey::FolderExpiry(_)
        | DataKey::FolderRecord(_)
        | DataKey::FolderPayment(_) => KeyScope::Name,

        // global / non-owner-keyed variants
        DataKey::AdminList
        | DataKey::AdminIndex(_)
        | DataKey::AdminCount
        | DataKey::Initialized
        | DataKey::Config
        | DataKey::FolderOwnerHash(_)
        | DataKey::Template(_)
        | DataKey::TemplateMeta(_)
        | DataKey::CategoryIndex(_)
        | DataKey::TemplateList
        | DataKey::NextTokenId
        | DataKey::TokenOwner(_)
        | DataKey::ClaimFee
        | DataKey::FeeConfig
        | DataKey::PriceTiers
        | DataKey::LeaseConfig
        | DataKey::FolderLease(_)
        | DataKey::PendingAdminChanges
        | DataKey::NextAdminChangeId
        | DataKey::AdminQuorum
        | DataKey::TemplateSubmission(_)
        | DataKey::PendingTemplateSubmissions
        | DataKey::NextTemplateSubmissionId
        | DataKey::TemplateDesigner(_)
        | DataKey::TemplateUsage(_)
        | DataKey::TemplateUsageShard(_, _)
        | DataKey::RoyaltyBalance(_, _)
        | DataKey::Liabilities(_)
        | DataKey::WithdrawDestination(_)
        | DataKey::WithdrawDailyTotal(_)
        | DataKey::PendingWithdrawAllowlistChange(_)
        | DataKey::NextWithdrawAllowlistChangeId
        | DataKey::PendingWithdrawal(_)
        | DataKey::NextPendingWithdrawalId
        | DataKey::ClaimCommit(_)
        | DataKey::Treasury
        | DataKey::TemplatePrice(_)
        | DataKey::TemplateHash(_)
        | DataKey::AdminLog(_)
        | DataKey::AdminLogHead
        | DataKey::Connection(_) | DataKey::ConnectionRequest(_, _) | DataKey::PausedFeatures | DataKey::ImportPhase | DataKey::ImportRoot | DataKey::ImportCount | DataKey::StorageVersion
        | DataKey::AccessGrant(_, _)
        | DataKey::ReferralConfig
        | DataKey::PaymentToken(_)
        | DataKey::PricingUnit => KeyScope::Global,
    }
}

/// Registry of every per-owner `DataKey` constructor. `rekey_identity`,
/// `remove_owner_records` and `extend_owner_ttl` are generated from this list.
pub const OWNER_KEYS: &[fn(&Address) -> DataKey] = &[
    |a| DataKey::Admin(a.clone()),
    |a| DataKey::OwnerFolder(a.clone()),
    |a| DataKey::UserTemplate(a.clone()),
    |a| DataKey::Portfolio(a.clone()),
    |a| DataKey::PortfolioHistory(a.clone()),
    |a| DataKey::HistorySlot(a.clone(), 0),
    |a| DataKey::HistoryHead(a.clone()),
    |a| DataKey::OwnerToken(a.clone()),
    |a| DataKey::BlockedAddress(a.clone()),
    |a| DataKey::PortfolioFlag(a.clone()),
    |a| DataKey::LastUpdate(a.clone()),
    |a| DataKey::GuardianConfig(a.clone()),
    |a| DataKey::Recovery(a.clone()),
    |a| DataKey::RateLimit(a.clone()),
    |a| DataKey::Revocation(a.clone()),
    |a| DataKey::Guardians(a.clone()),
    |a| DataKey::PaymentAddress(a.clone()),
    |a| DataKey::Record(a.clone()),
    |a| DataKey::RecordKeys(a.clone()),
    |a| DataKey::Records(a.clone()),
    |a| DataKey::ExtraSlots(a.clone()),
    |a| DataKey::PortfolioRoot(a.clone()),
    |a| DataKey::ReferralAccrual(a.clone()),

    |a| DataKey::Records(_) | DataKey::SignedUpdateNonce(_) | DataKey::ConnectionCount(a.clone()),

    |a| DataKey::Records(_) | DataKey::SignedUpdateNonce(a.clone()),
];

/// Registry of every per-name `DataKey` constructor, used when revoking a folder.
pub const NAME_KEYS: &[fn(&String) -> DataKey] = &[
    |n| DataKey::FolderOwner(n.clone()),
    |n| DataKey::FolderExpiry(n.clone()),
    |n| DataKey::FolderRecord(n.clone()),
    |n| DataKey::FolderPayment(n.clone()),
];