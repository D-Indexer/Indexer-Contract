// Time-related constants (ledger counts, wall-clock seconds and their
// conversions) live in `crate::time` so that the two bases cannot be mixed.
// Re-exported here for backwards compatibility with existing imports.
pub use crate::time::{
    ADMIN_TIMELOCK_LEDGERS, DAY_IN_LEDGERS, INSTANCE_BUMP_AMOUNT,
    INSTANCE_LIFETIME_THRESHOLD, PERSISTENT_BUMP_AMOUNT,
    PERSISTENT_LIFETIME_THRESHOLD,
};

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

/// Maximum number of length-based Folder pricing tiers.
pub const MAX_PRICE_TIERS: u32 = 32;

/// Maximum number of pending template submissions.
pub const MAX_PENDING_TEMPLATE_SUBMISSIONS: u32 = 50;

/// Maximum number of pending admin changes.
pub const MAX_PENDING_ADMIN_CHANGES: u32 = 16;
