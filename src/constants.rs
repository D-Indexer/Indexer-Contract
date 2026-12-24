// Numeric time constants used by storage, validation and the public limits
// view. Typed (`Seconds`/`Ledgers`) equivalents live in `crate::time`.

/// Number of ledgers in a day at the assumed 5-second close time.
pub const DAY_IN_LEDGERS: u32 = 17_280;

/// Persistent entry lifetime threshold (90 days in ledgers).
pub const PERSISTENT_LIFETIME_THRESHOLD: u32 = 90 * DAY_IN_LEDGERS;

/// Persistent entry bump amount (120 days in ledgers).
pub const PERSISTENT_BUMP_AMOUNT: u32 = 120 * DAY_IN_LEDGERS;

/// Instance entry lifetime threshold.
pub const INSTANCE_LIFETIME_THRESHOLD: u32 = DAY_IN_LEDGERS;

/// Instance entry bump amount.
pub const INSTANCE_BUMP_AMOUNT: u32 = 2 * DAY_IN_LEDGERS;

/// Admin timelock in ledgers (legacy ledger-based ETA).
pub const ADMIN_TIMELOCK_LEDGERS: u32 = 3 * DAY_IN_LEDGERS;

/// Admin timelock in wall-clock seconds.
pub const ADMIN_TIMELOCK_SECS: u64 = 3 * SECONDS_PER_DAY;

/// Recovery delay in wall-clock seconds.
pub const RECOVERY_DELAY_SECS: u64 = 3 * SECONDS_PER_DAY;

/// Recovery delay in wall-clock seconds (legacy name).
pub const RECOVERY_DELAY_SECONDS: u64 = 3 * SECONDS_PER_DAY;

/// Recovery delay in ledgers (legacy ledger-based ETA).
pub const RECOVERY_DELAY_LEDGERS: u32 = 3 * DAY_IN_LEDGERS;

/// Claim commitment time-to-live in ledgers.
pub const CLAIM_COMMIT_TTL: u32 = DAY_IN_LEDGERS;

/// Extra guardian approvals above the threshold that trigger the override.
pub const RECOVERY_OVERRIDE_THRESHOLD: u32 = RECOVERY_OVERRIDE_EXTRA_APPROVALS;

/// Minimum number of admins that must remain after a resignation.
pub const MIN_ADMINS_AFTER_RESIGN: u32 = 1;

/// Number of ledgers in a withdrawal "day" window.
pub const LEDGER_DAY_SEQUENCE: u32 = DAY_IN_LEDGERS;

/// Ledger window for sponsor rate limiting.
pub const SPONSOR_CLAIM_WINDOW_LEDGERS: u32 = DAY_IN_LEDGERS;

/// Maximum sponsored claims per sponsor per window.
pub const SPONSOR_MAX_CLAIMS_PER_WINDOW: u32 = 10;

/// Maximum number of templates registered in a single batch call.
pub const MAX_BATCH_REGISTER: u32 = 20;

/// Hard ceiling for the tunable Folder name length.
pub const HARD_MAX_FOLDER_NAME_LEN: u32 = 128;

/// Hard ceiling for the tunable metadata URI length.
pub const HARD_MAX_METADATA_URI_LEN: u32 = 512;

/// Hard ceiling for the tunable template count.
pub const HARD_MAX_TEMPLATES: u32 = 1024;

/// Maximum record key length in bytes.
pub const MAX_RECORD_KEY_LEN: u32 = 16;

/// Maximum record value length in bytes.
pub const MAX_RECORD_VALUE_LEN: u32 = 256;

/// Required Folder name suffix.
pub const FOLDER_SUFFIX: &[u8] = b".folder";
/// Minimum length of the label before `.folder` (e.g. `bob` in `bob.folder`).
pub const MIN_FOLDER_LABEL_LEN: u32 = 3;
/// Maximum accepted Folder name length, suffix included.
pub const MAX_FOLDER_NAME_LEN: u32 = 64;
/// Exact length of a CIDv0 (`Qm...`, base58btc sha2-256).
pub const CIDV0_LEN: u32 = 46;
/// Decoded length of a CIDv0 multihash: 2-byte header + 32-byte digest.
pub const CIDV0_MULTIHASH_LEN: u32 = 34;
/// Multihash function code for sha2-256, as used by CIDv0.
pub const CIDV0_MULTIHASH_CODE: u8 = 0x12;
/// Multihash digest length for sha2-256, as used by CIDv0.
pub const CIDV0_DIGEST_LEN: u8 = 0x20;
/// Minimum accepted IPFS CID length.
pub const MIN_IPFS_CID_LEN: u32 = 46;
/// Maximum accepted IPFS CID length.
pub const MAX_IPFS_CID_LEN: u32 = 128;
/// CIDv1 multibase prefix for lowercase base32 (`b`).
pub const CIDV1_MULTIBASE_PREFIX: u8 = b'b';
/// CID version accepted for CIDv1 strings.
pub const CIDV1_VERSION: u64 = 1;
/// Allowlisted CIDv1 codecs: `raw` (0x55) and `dag-pb` (0x70).
pub const CIDV1_ALLOWED_CODECS: [u64; 2] = [0x55, 0x70];
/// Allowlisted multihash functions: `identity` (0x00) and `sha2-256` (0x12).
pub const CIDV1_ALLOWED_MULTIHASH_CODES: [u64; 2] = [0x00, 0x12];
/// Allowlisted multihash digest lengths: 32 bytes (sha2-256) and 0 bytes (identity).
pub const CIDV1_ALLOWED_DIGEST_LENS: [u64; 2] = [32, 0];
/// Maximum accepted CIDv1 string length, multibase prefix included.
pub const MAX_CIDV1_LEN: u32 = 128;
/// Minimum accepted CIDv1 string length, multibase prefix included.
pub const MIN_CIDV1_LEN: u32 = 46;
/// Required template metadata URI scheme.
pub const METADATA_URI_SCHEME: &[u8] = b"ipfs://";
/// Maximum accepted template metadata URI length.
pub const MAX_METADATA_URI_LEN: u32 = 256;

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
pub const UPGRADE_TIMELOCK_LEDGERS: u32 = 3 * DAY_IN_LEDGERS;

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
pub const MIN_REVEAL_DELAY: u32 = 10;

/// Number of ledgers after the commitment during which a reveal is accepted
/// (~1 day). Must be strictly greater than `MIN_REVEAL_DELAY` so there is a
/// non-empty valid reveal window. Unit: ledgers.
pub const REVEAL_WINDOW: u32 = DAY_IN_LEDGERS;

/// Maximum number of guardians that can be registered for a Folder. The
/// guardian set is loaded on recovery paths, so it is capped to keep those
/// invocations within the resource budget. Unit: count.
pub const MAX_GUARDIANS: u32 = 5;

/// Delay between a recovery request and its execution (~3 days). Gives the
/// owner time to cancel a malicious recovery before it takes effect. Must be
/// at least two days so the owner has a meaningful cancellation window.
/// Unit: ledgers.
pub const RECOVERY_DELAY: u32 = 3 * DAY_IN_LEDGERS;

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

// Compile-time invariants between the protocol constants. These encode the
// security relationships documented above so a future edit cannot silently
// weaken the protocol.
const _: () = assert!(REVEAL_WINDOW > MIN_REVEAL_DELAY);
const _: () = assert!(RECOVERY_DELAY >= 2 * DAY_IN_LEDGERS);
const _: () = assert!(MAX_BPS <= 10_000);
const _: () = assert!(MAX_GUARDIANS > 0);
const _: () = assert!(MAX_CID_HISTORY > 0);
const _: () = assert!(ADMIN_LOG_SIZE > 0);
const _: () = assert!(MAX_RECORDS > 0);
const _: () = assert!(MAX_REVOKE_REASON > 0);
const _: () = assert!(MAX_UPDATE_INTERVAL_LEDGERS > 0);
const _: () = assert!(SECONDS_PER_DAY == 86_400);
const _: () = assert!(DAY_IN_LEDGERS == (SECONDS_PER_DAY / 5) as u32);
// Persistent TTL must stay below the host's `max_entry_ttl` (~180 days,
// 3_110_400 ledgers) so the host never clamps the extension request.
const _: () = assert!(PERSISTENT_BUMP_AMOUNT < 3_110_400);
const _: () = assert!(PERSISTENT_LIFETIME_THRESHOLD < PERSISTENT_BUMP_AMOUNT);
const _: () = assert!(INSTANCE_LIFETIME_THRESHOLD < INSTANCE_BUMP_AMOUNT);
