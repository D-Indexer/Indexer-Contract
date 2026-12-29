// Time-related constants (ledger counts, wall-clock seconds and their
// conversions) live in `crate::time` so that the two bases cannot be mixed.
// Re-exported here for backwards compatibility with existing imports.
pub use crate::time::{
    ADMIN_TIMELOCK_LEDGERS, ADMIN_TIMELOCK_SECONDS, DAY_IN_LEDGERS, INSTANCE_BUMP_AMOUNT,
    INSTANCE_LIFETIME_THRESHOLD, PERSISTENT_BUMP_AMOUNT, PERSISTENT_LIFETIME_THRESHOLD,
    RECOVERY_DELAY_SECONDS,
};

// Folder name, CID and metadata URI limits are defined once, in the shared
// `folder-validation` crate, and re-exported here as contract types.
pub use folder_validation::{FOLDER_SUFFIX, METADATA_URI_SCHEME};
/// Minimum length of the label before `.folder` (e.g. `bob` in `bob.folder`).
pub const MIN_FOLDER_LABEL_LEN: u32 = folder_validation::MIN_FOLDER_LABEL_LEN as u32;
/// Maximum accepted Folder name length, suffix included.
pub const MAX_FOLDER_NAME_LEN: u32 = folder_validation::MAX_FOLDER_NAME_LEN as u32;
/// Minimum accepted IPFS CID length.
pub const MIN_IPFS_CID_LEN: u32 = folder_validation::MIN_IPFS_CID_LEN as u32;
/// Maximum accepted IPFS CID length.
pub const MAX_IPFS_CID_LEN: u32 = folder_validation::MAX_IPFS_CID_LEN as u32;
/// Maximum accepted template metadata URI length.
pub const MAX_METADATA_URI_LEN: u32 = folder_validation::MAX_METADATA_URI_LEN as u32;

/// Maximum length of a folder record key.
pub const MAX_RECORD_KEY_LEN: u32 = 16;
/// Maximum length, in bytes, of a folder record value.
pub const MAX_RECORD_VALUE_LEN: u32 = 256;

/// Maximum number of registered templates. Bounds the size of the
/// persistent template ID list returned by `list_templates`.
pub const MAX_TEMPLATES: u32 = 256;
/// Maximum number of template records returned by one paged list call.
pub const MAX_TEMPLATE_PAGE_SIZE: u32 = 25;

/// Contract version reported by `version()`. Bump on every upgrade that
/// changes behavior or storage layout.
pub const CONTRACT_VERSION: u32 = 2;

/// Maximum number of admins. The admin list lives in instance storage, which
/// is loaded on every invocation, so it must stay small.
pub const MAX_ADMINS: u32 = 10;

/// Upper bound for the Folder claim fee, in the fee token's smallest unit
/// (10_000 XLM for a 7-decimal token).
pub const MAX_CLAIM_FEE: i128 = 10_000 * 10_000_000;

/// Maximum amount a single `withdraw` call may move out of the treasury, in
/// the token's smallest unit (100_000 XLM for a 7-decimal token). Larger
/// withdrawals must be split across calls, each emitting its own event.
pub const MAX_WITHDRAW_PER_CALL: i128 = 100_000 * 10_000_000;

/// Maximum total amount that may be withdrawn from the treasury within a
/// rolling 24-hour window, in the token's smallest unit (500_000 XLM for a
/// 7-decimal token). Enforced on top of `MAX_WITHDRAW_PER_CALL` so the
/// per-call cap cannot be bypassed by calling repeatedly.
pub const MAX_WITHDRAW_PER_DAY: i128 = 500_000 * 10_000_000;

/// Withdrawals strictly above this amount (in the token's smallest unit,
/// 10_000 XLM for a 7-decimal token) must be queued through the admin
/// timelock instead of executing immediately. Withdrawals to addresses that
/// are not on the destination allowlist also require the timelock.
pub const WITHDRAW_TIMELOCK_THRESHOLD: i128 = 10_000 * 10_000_000;

/// Maximum lease horizon, in seconds (10 years). A Folder's expiry may never
/// be pushed further than this beyond the current ledger timestamp, so
/// pricing policy stays enforceable and `quote * periods` cannot approach
/// overflow.
pub const MAX_LEASE_HORIZON_SECS: u64 = 10 * 365 * 24 * 60 * 60;

/// Maximum number of length-based Folder pricing tiers.
pub const MAX_PRICE_TIERS: u32 = 32;

/// Maximum number of pending template submissions.
pub const MAX_PENDING_TEMPLATE_SUBMISSIONS: u32 = 50;

/// Ledger delay before a queued contract upgrade can execute. Longer than
/// `ADMIN_TIMELOCK_LEDGERS` (3 days) so users and integrators have time to
/// inspect the committed wasm hash before it goes live.
pub const UPGRADE_TIMELOCK_LEDGERS: u32 = 3 * crate::time::DAY_IN_LEDGERS.0;

/// Maximum number of pending admin changes.
pub const MAX_PENDING_ADMIN_CHANGES: u32 = 16;

/// Number of guardian approvals beyond the configured recovery threshold that
/// makes a recovery "supermajority" and therefore immune to `cancel_recovery`
/// by the owner key. A supermajority recovery can only be cancelled by the
/// guardians themselves (see `docs/adr/` for the escalation design).
pub const RECOVERY_OVERRIDE_EXTRA_APPROVALS: u32 = 1;

/// Minimum lease period, in days, that `set_lease_config` accepts. Prevents an
/// admin from configuring leases so short that names expire almost immediately.
pub const MIN_LEASE_PERIOD_DAYS: u32 = 30;

/// Minimum grace period, in days, that `set_lease_config` accepts. Names that
/// are already leased keep the grace period stored with them, so this only
/// bounds new claims and renewals.
pub const MIN_GRACE_DAYS: u32 = 14;

/// Maximum grace period, in days, that `set_lease_config` accepts.
pub const MAX_GRACE_DAYS: u32 = 90;

/// Seconds per day, used to derive ledger-based delays from wall-clock
/// durations. Stellar ledgers close at roughly 5 seconds, so one day is
/// `SECONDS_PER_DAY / 5` ledgers.
pub const SECONDS_PER_DAY: u64 = 86_400;

/// Maximum length, in bytes, of a revocation reason string. Bounds the size
/// of the persistent record written by `revoke` so a caller cannot inflate
/// storage with an unbounded reason.
pub const MAX_REVOKE_REASON: u32 = 256;

/// Minimum number of ledgers between a commitment and its reveal (~10
/// ledgers, about 50 seconds). This is the front-running window: a reveal
/// submitted earlier than this is rejected, so an observer cannot copy a
/// commitment and reveal it in the same ledger. Unit: ledgers.
#[cfg(not(feature = "testing-short-delays"))]
pub const MIN_REVEAL_DELAY: u32 = 10;
/// Short e2e value: still non-zero so a same-ledger reveal is rejected, but
/// waitable on a local network. Unit: ledgers.
#[cfg(feature = "testing-short-delays")]
pub const MIN_REVEAL_DELAY: u32 = 5;

/// Number of ledgers after the commitment during which a reveal is accepted
/// (~1 day). Must be strictly greater than `MIN_REVEAL_DELAY` so there is a
/// non-empty valid reveal window. Unit: ledgers.
pub const REVEAL_WINDOW: u32 = crate::time::DAY_IN_LEDGERS.0;

/// Maximum number of guardians that can be registered for a Folder. The
/// guardian set is loaded on recovery paths, so it is capped to keep those
/// invocations within the resource budget. Unit: count.
pub const MAX_GUARDIANS: u32 = 5;

/// Delay between a recovery request and its execution (~3 days). Gives the
/// owner time to cancel a malicious recovery before it takes effect. Must be
/// at least two days so the owner has a meaningful cancellation window.
/// Unit: seconds (mirrors `time::RECOVERY_DELAY`; exposed as wall-clock).
#[cfg(not(feature = "testing-short-delays"))]
pub const RECOVERY_DELAY: u32 = 3 * 86_400;
/// Short e2e value (20 seconds, ~4 ledgers). Unit: seconds.
#[cfg(feature = "testing-short-delays")]
pub const RECOVERY_DELAY: u32 = 20;

/// Wall-clock admin timelock in seconds.
pub const ADMIN_TIMELOCK_SECS: u64 = crate::time::ADMIN_TIMELOCK.0;
/// Wall-clock recovery delay in seconds.
pub const RECOVERY_DELAY_SECS: u64 = crate::time::RECOVERY_DELAY.0;

/// Maximum royalty in basis points (100% = 10_000 bps). Bounds the royalty
/// a template author can charge so buyers are never charged more than the
/// full price in royalties. Unit: basis points.
pub const MAX_BPS: u32 = 10_000;

/// Maximum number of records accepted in a single batch operation. Bounds
/// the work done per invocation so a batch cannot exceed the ledger's
/// resource limits. Unit: count.
pub const MAX_RECORDS: u32 = 50;

/// Maximum allowed update interval, in ledgers (~1 day). Prevents a Folder
/// from configuring an interval so long that stale state is never refreshed.
/// Unit: ledgers.
pub const MAX_UPDATE_INTERVAL_LEDGERS: u32 = DAY_IN_LEDGERS;

/// Maximum number of CID history entries retained per Folder. Older entries
/// are pruned so persistent storage stays bounded. Unit: count.
pub const MAX_CID_HISTORY: u32 = 10;

/// Maximum number of entries kept in the admin action log. Bounds the size
/// of the persistent log returned by the admin log query. Unit: count.
pub const ADMIN_LOG_SIZE: u32 = 50;

/// Maximum referral rebate share, in basis points (10% = 1_000 bps). Bounds
/// the admin-configured `referral_bps` so a referral can never consume the
/// whole claim fee. Unit: basis points.
pub const MAX_REFERRAL_BPS: u32 = 1_000;

/// Length of the referral accrual period, in seconds (1 day). The per-period
/// cap resets once this much wall-clock time has elapsed. Unit: seconds.
pub const REFERRAL_PERIOD_SECS: u64 = SECONDS_PER_DAY;

/// Maximum referral rebate accrued to a single referrer within one
/// `REFERRAL_PERIOD_SECS` window, in the fee token's smallest unit
/// (1_000 XLM for a 7-decimal token). Caps sybil farming. Unit: smallest unit.
pub const MAX_REFERRAL_PER_PERIOD: i128 = 1_000 * 10_000_000;

/// Maximum number of encrypted key grants a single portfolio owner may hold
/// at once. Bounds persistent storage per owner. Unit: count.
pub const MAX_GRANTS_PER_OWNER: u32 = 32;

/// Lifetime of a key grant, in seconds (30 days). Grants are extended on
/// write and expire if not refreshed. Unit: seconds.
pub const GRANT_TTL_SECS: u64 = 30 * SECONDS_PER_DAY;

/// Maximum accepted length, in bytes, of a wrapped symmetric key blob stored
/// by `grant_access`. Bounds the persistent record size. Unit: bytes.
pub const MAX_WRAPPED_KEY_LEN: u32 = 128;

/// Maximum number of sibling hashes accepted in a Merkle inclusion proof.
/// Bounds the work done by `verify_section` and the proof size. Unit: count.
pub const MAX_MERKLE_PROOF_LEN: u32 = 16;

/// Maximum accepted oracle price staleness, in seconds (1 day). Bounds the
/// admin-configured `max_staleness_secs` so a price can never be trusted
/// indefinitely. Unit: seconds.
pub const MAX_ORACLE_STALENESS_SECS: u64 = SECONDS_PER_DAY;

/// Maximum accepted oracle price deviation, in basis points (50% = 5_000 bps).
/// Bounds the admin-configured `max_deviation_bps` used to reject manipulated
/// prices. Unit: basis points.
pub const MAX_ORACLE_DEVIATION_BPS: u32 = 5_000;

/// Maximum number of allowlisted payment tokens accepted for claim fees.
/// Bounds the size of the persistent allowlist. Unit: count.
pub const MAX_PAYMENT_TOKENS: u32 = 16;


/// Reserved record key used to claim an external domain link (#357). The
/// value must be a canonical domain (lowercase, IDNA-normalised, no path);
/// see `docs/LINKED_DOMAINS.md` for the two-sided proof format.
pub const LINK_DOMAIN_RECORD_KEY: &str = "link.domain";

/// Maximum number of items accepted by a single moderation batch call
/// (`block_addresses`, `revoke_folders`, `flag_portfolios`, #358). Derived
/// from measured CPU, read and write limits so the largest batch stays
/// within the network resource budget. Unit: count.
pub const MAX_MODERATION_BATCH: u32 = 25;

/// Maximum number of mutual connections a single Folder owner may hold
/// (#359). Tracked as a counter so the cap is enforced in O(1). Unit: count.
pub const MAX_CONNECTIONS_PER_OWNER: u32 = 500;

/// Number of ledgers a pending connection request stays valid before it
/// expires and can no longer be accepted (~7 days). Unit: ledgers.
pub const CONNECTION_REQUEST_EXPIRY_LEDGERS: u32 = 7 * DAY_IN_LEDGERS;

/// Bitflag values for the per-feature circuit breakers (#360). Stored as a
/// single `u32` bitmask in instance storage; each bit pauses one feature.
/// Exit paths (reads, `cancel_recovery`, `claim_royalties`, `extend_*_ttl`)
/// are never mapped to a bit and therefore can never be paused.
pub const FEATURE_CLAIMS: u32 = 1 << 0;
pub const FEATURE_MINTS: u32 = 1 << 1;
pub const FEATURE_UPDATES: u32 = 1 << 2;
pub const FEATURE_ECONOMICS: u32 = 1 << 3;
/// Mask of all defined feature bits. Unknown bits are rejected by
/// `set_paused`.
pub const FEATURE_ALL: u32 = FEATURE_CLAIMS | FEATURE_MINTS | FEATURE_UPDATES | FEATURE_ECONOMICS;


/// Maximum number of signed portfolio updates accepted in a single
/// `batch_update_signed` invocation. Bounds the work done per call so the
/// batch cannot exceed the ledger's resource limits. Unit: count.
pub const MAX_SIGNED_UPDATE_BATCH: u32 = 20;

/// Domain-separation prefix mixed into the signed-update payload hash before
/// the contract ID and network passphrase hash are appended. Keeps signatures
/// produced for this contract's update payload from being replayed against
/// any other contract or message format.
pub const SIGNED_UPDATE_DOMAIN: &[u8] = b"folder:update_portfolio_signed:v1";

/// Default maximum number of claims allowed per ledger window, globally.
/// Zero disables the global claim throughput limit.
pub const DEFAULT_MAX_CLAIMS_PER_WINDOW: u32 = 0;

/// Default length of a claim throughput window, in ledgers. Zero disables
/// the claim throughput limit entirely.
pub const DEFAULT_CLAIM_WINDOW_LEDGERS: u32 = 0;


/// Number of shards used to spread `TemplateUsage` counters across distinct
/// persistent keys. A popular template's usage is split by
/// `owner_hash % TEMPLATE_USAGE_SHARDS` so concurrent mints of the same
/// template do not all write the same ledger entry, and the shards are summed
/// on read. Must be a power of two so the modulo is a cheap mask, and small
/// enough that the summed read stays within the resource budget. Unit: count.
pub const TEMPLATE_USAGE_SHARDS: u32 = 8;

/// Number of slots in the per-Folder CID history ring buffer. Equal to
/// `MAX_CID_HISTORY` so the ring holds exactly the retained history. Unit:
/// count.
pub const HISTORY_SLOTS: u32 = MAX_CID_HISTORY;

/// Text-record storage layout selector. `0` = per-key entries
/// (`RecordKeys(name)` + `Record(name, key)`), `1` = single bounded map entry
/// (`Records(name)`). Only consulted by the test-only layout switch; the
/// production layout is fixed at compile time by `RECORDS_SINGLE_ENTRY`.
pub const RECORD_LAYOUT_PER_KEY: u8 = 0;
/// Text-record storage layout selector for the single bounded map entry.
pub const RECORD_LAYOUT_SINGLE_ENTRY: u8 = 1;
/// Production text-record layout. Set to `RECORD_LAYOUT_SINGLE_ENTRY` when the
/// benchmark in `docs/STORAGE.md` favours the single-entry map.
pub const RECORDS_SINGLE_ENTRY: bool = false;

// Compile-time invariants between the protocol constants. These encode the
// security relationships documented above so a future edit cannot silently
// weaken the protocol.
const _: () = assert!(REVEAL_WINDOW > MIN_REVEAL_DELAY);
#[cfg(not(feature = "testing-short-delays"))]
const _: () = assert!(RECOVERY_DELAY >= 2 * 86_400);
#[cfg(feature = "testing-short-delays")]
const _: () = assert!(RECOVERY_DELAY > 0 && MIN_REVEAL_DELAY > 0);
const _: () = assert!(MAX_BPS <= 10_000);
const _: () = assert!(MAX_GUARDIANS > 0);
const _: () = assert!(MAX_CID_HISTORY > 0);
const _: () = assert!(ADMIN_LOG_SIZE > 0);
// Shard count must be a non-zero power of two so `owner_hash % N` is a mask,
// and bounded so summing the shards on read stays cheap.
const _: () = assert!(TEMPLATE_USAGE_SHARDS > 0);
const _: () = assert!(TEMPLATE_USAGE_SHARDS.is_power_of_two());
const _: () = assert!(TEMPLATE_USAGE_SHARDS <= 64);
// The history ring must hold exactly the retained history and stay bounded.
const _: () = assert!(HISTORY_SLOTS == MAX_CID_HISTORY);
const _: () = assert!(HISTORY_SLOTS > 0);
const _: () = assert!(HISTORY_SLOTS <= 64);
// Layout selectors must be distinct.
const _: () = assert!(RECORD_LAYOUT_PER_KEY != RECORD_LAYOUT_SINGLE_ENTRY);
const _: () = assert!(MAX_RECORDS > 0);
const _: () = assert!(MAX_MODERATION_BATCH > 0);
const _: () = assert!(MAX_MODERATION_BATCH <= MAX_RECORDS);
const _: () = assert!(MAX_CONNECTIONS_PER_OWNER > 0);
const _: () = assert!(CONNECTION_REQUEST_EXPIRY_LEDGERS > 0);
const _: () = assert!(FEATURE_ALL == 0b1111);

const _: () = assert!(MAX_SIGNED_UPDATE_BATCH > 0);
const _: () = assert!(!SIGNED_UPDATE_DOMAIN.is_empty());
const _: () = assert!(MAX_REVOKE_REASON > 0);
const _: () = assert!(MAX_UPDATE_INTERVAL_LEDGERS > 0);
const _: () = assert!(SECONDS_PER_DAY == 86_400);
const _: () = assert!(DAY_IN_LEDGERS == (SECONDS_PER_DAY / 5) as u32);
// Persistent TTL must stay below the host's `max_entry_ttl` (~180 days,
// 3_110_400 ledgers) so the host never clamps the extension request.
const _: () = assert!(PERSISTENT_BUMP_AMOUNT < 3_110_400);
const _: () = assert!(PERSISTENT_LIFETIME_THRESHOLD < PERSISTENT_BUMP_AMOUNT);
const _: () = assert!(INSTANCE_LIFETIME_THRESHOLD < INSTANCE_BUMP_AMOUNT);

/// Network maximum entry TTL, in ledgers (~180 days). This mirrors the
/// host's `max_entry_ttl`; any extension request above it would be clamped
/// by the host, so custom TTL horizons are bounded by this value.
pub const MAX_ENTRY_TTL_LEDGERS: u32 = 3_110_400;

/// Default persistent entry TTL, in ledgers (~120 days). Used when a caller
/// does not request a custom horizon.
pub const DEFAULT_PERSISTENT_TTL_LEDGERS: u32 = 120 * DAY_IN_LEDGERS;

const _: () = assert!(DEFAULT_PERSISTENT_TTL_LEDGERS <= MAX_ENTRY_TTL_LEDGERS);
const _: () = assert!(PERSISTENT_BUMP_AMOUNT <= MAX_ENTRY_TTL_LEDGERS);
const _: () = assert!(DEFAULT_PERSISTENT_TTL_LEDGERS > 0);
const _: () = assert!(MAX_REFERRAL_BPS <= MAX_BPS);
const _: () = assert!(REFERRAL_PERIOD_SECS > 0);
const _: () = assert!(MAX_REFERRAL_PER_PERIOD > 0);
const _: () = assert!(MAX_GRANTS_PER_OWNER > 0);
const _: () = assert!(GRANT_TTL_SECS > 0);
const _: () = assert!(MAX_WRAPPED_KEY_LEN > 0);
const _: () = assert!(MAX_MERKLE_PROOF_LEN > 0);
const _: () = assert!(MAX_ORACLE_STALENESS_SECS > 0);
const _: () = assert!(MAX_ORACLE_DEVIATION_BPS <= MAX_BPS);
const _: () = assert!(MAX_PAYMENT_TOKENS > 0);
