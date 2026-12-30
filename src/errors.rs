use soroban_sdk::contracterror;

// Every variant carries a doc comment: a description line, then a
// `User message:` line. `scripts/errors_json.py` turns them into errors.json.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    /// The contract has already been initialized.
    /// User message: This contract is already set up.
    AlreadyInitialized = 1,
    /// The contract has not been initialized yet.
    /// User message: This contract is not set up yet. Please try again later.
    NotInitialized = 2,
    /// The Folder name is already owned by another address.
    /// User message: That Folder name is already taken.
    FolderNameTaken = 3,
    /// No Folder exists for the given name or owner.
    /// User message: We could not find that Folder.
    FolderNotFound = 4,
    /// The owner has no minted portfolio.
    /// User message: No portfolio has been minted for this Folder yet.
    PortfolioNotFound = 5,
    /// The template ID is not registered.
    /// User message: That template does not exist.
    TemplateNotFound = 6,
    /// The caller is not allowed to perform this action.
    /// User message: You are not allowed to do that.
    Unauthorized = 7,
    /// The IPFS CID is malformed.
    /// User message: The portfolio content ID is not valid.
    InvalidCID = 8,
    /// The Folder name does not follow the naming rules.
    /// User message: Folder names must look like name.folder and use only a-z, 0-9 and hyphens.
    InvalidFolderName = 9,
    /// The address is already an admin.
    /// User message: That address is already an admin.
    AdminAlreadyExists = 10,
    /// The address is not an admin.
    /// User message: That address is not an admin.
    AdminNotFound = 11,
    /// Removing the admin would leave the contract without admins.
    /// User message: The last admin cannot be removed.
    CannotRemoveLastAdmin = 12,
    /// The owner has already minted a portfolio.
    /// User message: A portfolio has already been minted for this Folder.
    PortfolioAlreadyMinted = 13,
    /// The template metadata URI is malformed.
    /// User message: The template metadata link is not valid.
    InvalidMetadataURI = 14,
    /// The template ID is already registered.
    /// User message: A template with that ID already exists.
    TemplateAlreadyExists = 15,
    /// The owner already holds a Folder.
    /// User message: You already own a Folder.
    FolderAlreadyClaimed = 16,
    /// The template ID is out of range.
    /// User message: That template ID is not valid.
    InvalidTemplateID = 17,
    /// The maximum number of templates is registered.
    /// User message: No more templates can be registered.
    TemplateLimitReached = 18,
    /// The maximum number of admins is reached.
    /// User message: No more admins can be added.
    TooManyAdmins = 19,
    /// The token amount is negative, zero where not allowed, or above its cap.
    /// User message: The amount is not valid.
    InvalidAmount = 20,
    /// The contract treasury holds less than the requested amount.
    /// User message: The treasury does not hold enough funds for this withdrawal.
    InsufficientBalance = 21,
    /// The address is blocked from contract write paths.
    /// User message: This address is blocked.
    AddressBlocked = 22,
    /// An admin address cannot be blocked.
    /// User message: An administrator cannot be blocked.
    CannotBlockAdmin = 23,
    /// The portfolio flag is outside the supported range.
    /// User message: That portfolio flag is not valid.
    InvalidPortfolioFlag = 24,
    /// The template submission does not exist.
    /// User message: That template submission could not be found.
    SubmissionNotFound = 25,
    /// The pending template submission queue is full.
    /// User message: The template submission queue is full.
    SubmissionQueueFull = 26,
    /// The folder lease configuration is invalid.
    /// User message: The Folder lease configuration is not valid.
    InvalidLeaseConfig = 27,
    /// Folder renewal is not available.
    /// User message: Folder renewal is not available.
    InvalidRenewal = 28,
    /// Folder leases are disabled.
    /// User message: Folder leases are not enabled.
    LeasesDisabled = 29,
    /// Folder name pricing tiers are invalid.
    /// User message: The Folder pricing configuration is not valid.
    InvalidPriceTiers = 30,
    /// Folder claim fee configuration is invalid.
    /// User message: The Folder claim fee is not valid.
    InvalidFee = 31,
    /// Folder has expired and is past the grace period.
    /// User message: That Folder has expired.
    FolderExpired = 32,
    /// The admin timelock queue is full.
    /// User message: The admin change queue is full.
    AdminChangeQueueFull = 33,
    /// The requested admin change is not pending.
    /// User message: That admin change could not be found.
    AdminChangeNotFound = 34,
    /// The admin change timelock has not elapsed.
    /// User message: That admin change is not ready yet.
    AdminChangeNotReady = 35,
    /// The Folder has been revoked by an admin.
    /// User message: That Folder has been revoked.
    FolderRevoked = 29,
    /// The configured admin quorum is below the minimum allowed.
    /// User message: The admin quorum setting is too low.
    AdminQuorumTooLow = 33,
    /// The caller has already approved this request.
    /// User message: You have already approved this request.
    AlreadyApproved = 38,
    /// The IPFS CID does not start with the expected prefix.
    /// User message: The portfolio content ID does not start with the expected prefix.
    CidBadPrefix = 39,
    /// The revealed value does not match the stored commitment.
    /// User message: The revealed value does not match what was committed.
    CommitmentMismatch = 40,
    /// No commitment exists for the given key.
    /// User message: We could not find that commitment.
    CommitmentNotFound = 41,
    /// The Folder name contains characters that are not allowed.
    /// User message: Folder names may only use a-z, 0-9 and hyphens.
    FolderNameBadChars = 42,
    /// The Folder name contains a hyphen in a disallowed position.
    /// User message: Folder names cannot start or end with a hyphen.
    FolderNameBadHyphen = 43,
    /// The Folder name exceeds the maximum length.
    /// User message: That Folder name is too long.
    FolderNameTooLong = 44,
    /// The Folder name is shorter than the minimum length.
    /// User message: That Folder name is too short.
    FolderNameTooShort = 45,
    /// The requested batch size is outside the supported range.
    /// User message: That batch size is not valid.
    InvalidBatchSize = 46,
    /// The contract configuration is invalid.
    /// User message: The contract configuration is not valid.
    InvalidConfig = 47,
    /// The guardian set configuration is invalid.
    /// User message: The guardian configuration is not valid.
    InvalidGuardians = 48,
    /// The price is negative, zero where not allowed, or above its cap.
    /// User message: That price is not valid.
    InvalidPrice = 49,
    /// The reason code is not recognized.
    /// User message: That reason code is not valid.
    InvalidReasonCode = 50,
    /// The record key is malformed or not allowed.
    /// User message: That record key is not valid.
    InvalidRecordKey = 51,
    /// The record value is malformed or not allowed.
    /// User message: That record value is not valid.
    InvalidRecordValue = 52,
    /// The royalty shares do not sum to the required total.
    /// User message: The royalty shares are not valid.
    InvalidRoyaltyShare = 53,
    /// The caller is not a guardian.
    /// User message: You are not a guardian.
    NotGuardian = 54,
    /// The owner has reached the maximum number of portfolios.
    /// User message: You have reached the portfolio limit.
    PortfolioLimitReached = 55,
    /// The maximum number of records has been reached.
    /// User message: The record limit has been reached.
    RecordLimitReached = 56,
    /// No record exists for the given key.
    /// User message: We could not find that record.
    RecordNotFound = 57,
    /// A recovery is already in progress.
    /// User message: A recovery is already in progress.
    RecoveryInProgress = 58,
    /// No recovery exists for the given request.
    /// User message: We could not find that recovery.
    RecoveryNotFound = 59,
    /// The recovery is not ready to be executed yet.
    /// User message: That recovery is not ready yet.
    RecoveryNotReady = 60,
    /// The reveal was attempted before the reveal window opened.
    /// User message: It is too early to reveal that value.
    RevealTooEarly = 61,
    /// No token exists for the given ID.
    /// User message: We could not find that token.
    TokenNotFound = 62,
    /// The contract treasury address has not been set.
    /// User message: The treasury has not been set yet.
    TreasuryNotSet = 63,
    /// The reveal window has closed; the commitment can no longer be revealed.
    /// User message: The reveal window has closed.
    RevealWindowClosed = 64,
    /// The withdrawal destination is not allowlisted or the amount requires the admin timelock.
    /// User message: This withdrawal needs to go through the admin timelock or to an allowlisted address.
    TimelockRequired = 65,
    /// The rolling daily withdrawal limit would be exceeded.
    /// User message: This withdrawal would exceed the daily withdrawal limit.
    DailyWithdrawLimitExceeded = 66,
    /// The recovery has supermajority guardian approval and cannot be cancelled by the owner key.
    /// User message: This recovery has enough guardian approvals and cannot be cancelled.
    RecoveryNotCancellable = 67,
    /// The recovery escalation cooldown has not elapsed yet.
    /// User message: The recovery cooldown has not elapsed yet. Please try again later.
    RecoveryCooldownActive = 68,
    /// The requested TTL is zero, below the minimum, or above the network maximum.
    /// User message: That storage duration is not valid. Please choose a duration within the allowed range.
    InvalidTtl = 69,
    /// No SEP-40 price oracle is configured for the pricing unit.
    /// User message: Price oracle pricing is not enabled.
    OracleNotConfigured = 70,
    /// The oracle price is older than the configured maximum staleness.
    /// User message: The oracle price is too old to use. Please try again later.
    OraclePriceStale = 71,
    /// The oracle price deviates from the reference price by more than the configured bound.
    /// User message: The oracle price is too far from the expected price.
    OraclePriceDeviation = 72,
    /// The oracle returned a zero, negative or otherwise unusable price.
    /// User message: The oracle returned an invalid price.
    OraclePriceInvalid = 73,
    /// The payment token is not on the allowlist.
    /// User message: That payment token is not accepted.
    TokenNotAllowed = 74,
    /// The quoted amount exceeds the caller's maximum amount.
    /// User message: The quoted amount is higher than the maximum you allowed.
    SlippageExceeded = 75,
    /// Referral rebates are disabled.
    /// User message: Referral rewards are not enabled.
    ReferralDisabled = 76,
    /// The referrer resolves to the claimant themselves.
    /// User message: You cannot refer yourself.
    SelfReferral = 77,
    /// The referrer does not hold an active Folder.
    /// User message: That referrer does not have an active Folder.
    ReferrerInactive = 78,
    /// The referrer has reached the reward cap for the current period.
    /// User message: This referrer has reached the reward cap for this period.
    ReferralCapExceeded = 79,
    /// The referral configuration is invalid.
    /// User message: The referral configuration is not valid.
    InvalidReferralConfig = 80,
    /// The Merkle inclusion proof does not match the stored root.
    /// User message: That section proof is not valid.
    InvalidMerkleProof = 81,
    /// The Merkle inclusion proof has more nodes than allowed.
    /// User message: That section proof is too long.
    MerkleProofTooLong = 82,
    /// No portfolio Merkle root has been stored for this owner.
    /// User message: No portfolio root has been published for this Folder yet.
    PortfolioRootNotSet = 83,
    /// The portfolio visibility value is not recognized.
    /// User message: That portfolio visibility is not valid.
    InvalidVisibility = 84,
    /// No access grant exists for the given owner and viewer.
    /// User message: We could not find that access grant.
    GrantNotFound = 85,
    /// The owner has reached the maximum number of access grants.
    /// User message: You have reached the access grant limit.
    GrantLimitReached = 86,
    /// The access grant has expired.
    /// User message: That access grant has expired.
    GrantExpired = 87,
    /// The wrapped key exceeds the maximum allowed size.
    /// User message: That wrapped key is too large.
    WrappedKeyTooLong = 88,

    /// The linked domain is not in canonical form (lowercase, IDNA-normalised, no path).
    /// User message: That domain is not valid. Use a lowercase domain name with no path.
    InvalidDomain = 89,
    /// The moderation batch exceeds the maximum supported size.
    /// User message: That batch is too large. Please split it into smaller batches.
    BatchTooLarge = 90,
    /// A moderation batch item is invalid or refers to a missing target.
    /// User message: One of the items in that batch is not valid.
    BatchItemInvalid = 91,
    /// The owner has reached the maximum number of connections.
    /// User message: You have reached the connection limit.
    ConnectionLimitReached = 92,
    /// No pending connection request exists for the given pair.
    /// User message: We could not find that connection request.
    ConnectionRequestNotFound = 93,
    /// The pending connection request has expired.
    /// User message: That connection request has expired.
    ConnectionRequestExpired = 94,
    /// The two Folders are not connected.
    /// User message: Those Folders are not connected.
    NotConnected = 95,
    /// The requested feature is paused by an administrator.
    /// User message: That feature is temporarily paused. Please try again later.
    FeaturePaused = 96,

    /// The portfolio schema version is outside the template's supported range.
    /// User message: That template does not support this portfolio schema version.
    SchemaVersionMismatch = 97,
    /// The template metadata attributes are invalid (too many tags or an inverted schema range).
    /// User message: The template metadata is not valid.
    InvalidTemplateMeta = 98,
    /// The admin change does not yet have enough approvals to execute.
    /// User message: That admin change does not have enough approvals yet.
    AdminQuorumNotReached = 99,
    /// The contract is not in the importing phase.
    /// User message: Importing is not active on this contract.
    ImportNotActive = 100,
    /// The importing phase has already been finished.
    /// User message: Importing has already been finished.
    ImportAlreadyFinished = 101,
    /// The imported snapshot root does not match the recorded root.
    /// User message: The import snapshot root does not match.
    ImportRootMismatch = 102,

    /// The off-chain signature does not verify against the owner's public key.
    /// User message: The portfolio update signature is not valid.
    InvalidSignature = 103,
    /// The signed update's deadline ledger has already passed.
    /// User message: This signed portfolio update has expired.
    SignatureExpired = 104,
    /// The signed update's nonce has already been used by this owner.
    /// User message: This signed portfolio update has already been used.
    NonceAlreadyUsed = 105,
    /// The signed update batch is empty or exceeds the maximum batch size.
    /// User message: That batch of signed updates is not valid.
    InvalidSignedBatch = 106,
    /// The claim throughput limit for the current ledger window has been reached.
    /// User message: Too many claims have been made recently. Please try again later.
    ClaimLimitExceeded = 107,
}


#[allow(non_upper_case_globals)]
impl ContractError {
    pub const DailyLimitExceeded: ContractError = ContractError::DailyWithdrawLimitExceeded;
    pub const FeeExceedsMax: ContractError = ContractError::InvalidFee;
    pub const InvalidIpfsCid: ContractError = ContractError::InvalidCID;
    pub const InvalidPortfolioStatus: ContractError = ContractError::InvalidPortfolioFlag;
    pub const RecoveryUncancellable: ContractError = ContractError::RecoveryNotCancellable;
    pub const SponsorshipDeadlinePassed: ContractError = ContractError::InvalidAmount;
    pub const SponsorshipExpired: ContractError = ContractError::InvalidAmount;
    pub const TimelockNotElapsed: ContractError = ContractError::TimelockRequired;
    pub const UpdateTooFrequent: ContractError = ContractError::InvalidConfig;
    pub const UpdateTooSoon: ContractError = ContractError::InvalidConfig;
    pub const WithdrawDestinationNotAllowed: ContractError = ContractError::TimelockRequired;
    pub const WithdrawLimitExceeded: ContractError = ContractError::DailyWithdrawLimitExceeded;
    pub const WithdrawTimelockRequired: ContractError = ContractError::TimelockRequired;
}

#[cfg(test)]
mod tests {
    use super::ContractError;

    /// Checked-in table of every variant name and its ABI code.
    /// Codes are append-only: never renumber or reuse an existing code.
    const EXPECTED: &[(&str, u32)] = &[
        ("AlreadyInitialized", 1),
        ("NotInitialized", 2),
        ("FolderNameTaken", 3),
        ("FolderNotFound", 4),
        ("PortfolioNotFound", 5),
        ("TemplateNotFound", 6),
        ("Unauthorized", 7),
        ("InvalidCID", 8),
        ("InvalidFolderName", 9),
        ("AdminAlreadyExists", 10),
        ("AdminNotFound", 11),
        ("CannotRemoveLastAdmin", 12),
        ("PortfolioAlreadyMinted", 13),
        ("InvalidMetadataURI", 14),
        ("TemplateAlreadyExists", 15),
        ("FolderAlreadyClaimed", 16),
        ("InvalidTemplateID", 17),
        ("TemplateLimitReached", 18),
        ("TooManyAdmins", 19),
        ("InvalidAmount", 20),
        ("InsufficientBalance", 21),
        ("AddressBlocked", 22),
        ("CannotBlockAdmin", 23),
        ("InvalidPortfolioFlag", 24),
        ("SubmissionNotFound", 25),
        ("SubmissionQueueFull", 26),
        ("InvalidLeaseConfig", 27),
        ("InvalidRenewal", 28),
        ("LeasesDisabled", 29),
        ("InvalidPriceTiers", 30),
        ("InvalidFee", 31),
        ("FolderExpired", 32),
        ("AdminChangeQueueFull", 33),
        ("AdminChangeNotFound", 34),
        ("AdminChangeNotReady", 35),
        ("FolderRevoked", 29),
        ("AdminQuorumTooLow", 33),
        ("AlreadyApproved", 38),
        ("CidBadPrefix", 39),
        ("CommitmentMismatch", 40),
        ("CommitmentNotFound", 41),
        ("FolderNameBadChars", 42),
        ("FolderNameBadHyphen", 43),
        ("FolderNameTooLong", 44),
        ("FolderNameTooShort", 45),
        ("InvalidBatchSize", 46),
        ("InvalidConfig", 47),
        ("InvalidGuardians", 48),
        ("InvalidPrice", 49),
        ("InvalidReasonCode", 50),
        ("InvalidRecordKey", 51),
        ("InvalidRecordValue", 52),
        ("InvalidRoyaltyShare", 53),
        ("NotGuardian", 54),
        ("PortfolioLimitReached", 55),
        ("RecordLimitReached", 56),
        ("RecordNotFound", 57),
        ("RecoveryInProgress", 58),
        ("RecoveryNotFound", 59),
        ("RecoveryNotReady", 60),
        ("RevealTooEarly", 61),
        ("TokenNotFound", 62),
        ("TreasuryNotSet", 63),
        ("RevealWindowClosed", 64),
        ("TimelockRequired", 65),
        ("DailyWithdrawLimitExceeded", 66),
        ("RecoveryNotCancellable", 67),
        ("RecoveryCooldownActive", 68),
        ("InvalidTtl", 69),
        ("OracleNotConfigured", 70),
        ("OraclePriceStale", 71),
        ("OraclePriceDeviation", 72),
        ("OraclePriceInvalid", 73),
        ("TokenNotAllowed", 74),
        ("SlippageExceeded", 75),
        ("ReferralDisabled", 76),
        ("SelfReferral", 77),
        ("ReferrerInactive", 78),
        ("ReferralCapExceeded", 79),
        ("InvalidReferralConfig", 80),
        ("InvalidMerkleProof", 81),
        ("MerkleProofTooLong", 82),
        ("PortfolioRootNotSet", 83),
        ("InvalidVisibility", 84),
        ("GrantNotFound", 85),
        ("GrantLimitReached", 86),
        ("GrantExpired", 87),
        ("WrappedKeyTooLong", 88),

        ("InvalidDomain", 89),
        ("BatchTooLarge", 90),
        ("BatchItemInvalid", 91),
        ("ConnectionLimitReached", 92),
        ("ConnectionRequestNotFound", 93),
        ("ConnectionRequestExpired", 94),
        ("NotConnected", 95),
        ("FeaturePaused", 96),

        ("SchemaVersionMismatch", 97),
        ("InvalidTemplateMeta", 98),
        ("AdminQuorumNotReached", 99),
        ("ImportNotActive", 100),
        ("ImportAlreadyFinished", 101),
        ("ImportRootMismatch", 102),

        ("InvalidSignature", 103),
        ("SignatureExpired", 104),
        ("NonceAlreadyUsed", 105),
        ("InvalidSignedBatch", 106),
        ("ClaimLimitExceeded", 107),
    ];

    #[test]
    fn error_codes_match_checked_in_table() {
        for (name, code) in EXPECTED {
            let variant = match *name {
                "AlreadyInitialized" => ContractError::AlreadyInitialized,
                "NotInitialized" => ContractError::NotInitialized,
                "FolderNameTaken" => ContractError::FolderNameTaken,
                "FolderNotFound" => ContractError::FolderNotFound,
                "PortfolioNotFound" => ContractError::PortfolioNotFound,
                "TemplateNotFound" => ContractError::TemplateNotFound,
                "Unauthorized" => ContractError::Unauthorized,
                "InvalidCID" => ContractError::InvalidCID,
                "InvalidFolderName" => ContractError::InvalidFolderName,
                "AdminAlreadyExists" => ContractError::AdminAlreadyExists,
                "AdminNotFound" => ContractError::AdminNotFound,
                "CannotRemoveLastAdmin" => ContractError::CannotRemoveLastAdmin,
                "PortfolioAlreadyMinted" => ContractError::PortfolioAlreadyMinted,
                "InvalidMetadataURI" => ContractError::InvalidMetadataURI,
                "TemplateAlreadyExists" => ContractError::TemplateAlreadyExists,
                "FolderAlreadyClaimed" => ContractError::FolderAlreadyClaimed,
                "InvalidTemplateID" => ContractError::InvalidTemplateID,
                "TemplateLimitReached" => ContractError::TemplateLimitReached,
                "TooManyAdmins" => ContractError::TooManyAdmins,
                "InvalidAmount" => ContractError::InvalidAmount,
                "InsufficientBalance" => ContractError::InsufficientBalance,
                "AddressBlocked" => ContractError::AddressBlocked,
                "CannotBlockAdmin" => ContractError::CannotBlockAdmin,
                "InvalidPortfolioFlag" => ContractError::InvalidPortfolioFlag,
                "SubmissionNotFound" => ContractError::SubmissionNotFound,
                "SubmissionQueueFull" => ContractError::SubmissionQueueFull,
                "InvalidLeaseConfig" => ContractError::InvalidLeaseConfig,
                "InvalidRenewal" => ContractError::InvalidRenewal,
                "LeasesDisabled" => ContractError::LeasesDisabled,
                "InvalidPriceTiers" => ContractError::InvalidPriceTiers,
                "InvalidFee" => ContractError::InvalidFee,
                "FolderExpired" => ContractError::FolderExpired,
                "AdminChangeQueueFull" => ContractError::AdminChangeQueueFull,
                "AdminChangeNotFound" => ContractError::AdminChangeNotFound,
                "AdminChangeNotReady" => ContractError::AdminChangeNotReady,
                "FolderRevoked" => ContractError::FolderRevoked,
                "AdminQuorumTooLow" => ContractError::AdminQuorumTooLow,
                "AlreadyApproved" => ContractError::AlreadyApproved,
                "CidBadPrefix" => ContractError::CidBadPrefix,
                "CommitmentMismatch" => ContractError::CommitmentMismatch,
                "CommitmentNotFound" => ContractError::CommitmentNotFound,
                "FolderNameBadChars" => ContractError::FolderNameBadChars,
                "FolderNameBadHyphen" => ContractError::FolderNameBadHyphen,
                "FolderNameTooLong" => ContractError::FolderNameTooLong,
                "FolderNameTooShort" => ContractError::FolderNameTooShort,
                "InvalidBatchSize" => ContractError::InvalidBatchSize,
                "InvalidConfig" => ContractError::InvalidConfig,
                "InvalidGuardians" => ContractError::InvalidGuardians,
                "InvalidPrice" => ContractError::InvalidPrice,
                "InvalidReasonCode" => ContractError::InvalidReasonCode,
                "InvalidRecordKey" => ContractError::InvalidRecordKey,
                "InvalidRecordValue" => ContractError::InvalidRecordValue,
                "InvalidRoyaltyShare" => ContractError::InvalidRoyaltyShare,
                "NotGuardian" => ContractError::NotGuardian,
                "PortfolioLimitReached" => ContractError::PortfolioLimitReached,
                "RecordLimitReached" => ContractError::RecordLimitReached,
                "RecordNotFound" => ContractError::RecordNotFound,
                "RecoveryInProgress" => ContractError::RecoveryInProgress,
                "RecoveryNotFound" => ContractError::RecoveryNotFound,
                "RecoveryNotReady" => ContractError::RecoveryNotReady,
                "RevealTooEarly" => ContractError::RevealTooEarly,
                "TokenNotFound" => ContractError::TokenNotFound,
                "TreasuryNotSet" => ContractError::TreasuryNotSet,
                "RevealWindowClosed" => ContractError::RevealWindowClosed,
                "TimelockRequired" => ContractError::TimelockRequired,
                "DailyWithdrawLimitExceeded" => ContractError::DailyWithdrawLimitExceeded,
                "RecoveryNotCancellable" => ContractError::RecoveryNotCancellable,
                "RecoveryCooldownActive" => ContractError::RecoveryCooldownActive,
                "InvalidTtl" => ContractError::InvalidTtl,
                "OracleNotConfigured" => ContractError::OracleNotConfigured,
                "OraclePriceStale" => ContractError::OraclePriceStale,
                "OraclePriceDeviation" => ContractError::OraclePriceDeviation,
                "OraclePriceInvalid" => ContractError::OraclePriceInvalid,
                "TokenNotAllowed" => ContractError::TokenNotAllowed,
                "SlippageExceeded" => ContractError::SlippageExceeded,
                "ReferralDisabled" => ContractError::ReferralDisabled,
                "SelfReferral" => ContractError::SelfReferral,
                "ReferrerInactive" => ContractError::ReferrerInactive,
                "ReferralCapExceeded" => ContractError::ReferralCapExceeded,
                "InvalidReferralConfig" => ContractError::InvalidReferralConfig,
                "InvalidMerkleProof" => ContractError::InvalidMerkleProof,
                "MerkleProofTooLong" => ContractError::MerkleProofTooLong,
                "PortfolioRootNotSet" => ContractError::PortfolioRootNotSet,
                "InvalidVisibility" => ContractError::InvalidVisibility,
                "GrantNotFound" => ContractError::GrantNotFound,
                "GrantLimitReached" => ContractError::GrantLimitReached,
                "GrantExpired" => ContractError::GrantExpired,
                "WrappedKeyTooLong" => ContractError::WrappedKeyTooLong,

                "InvalidDomain" => ContractError::InvalidDomain,
                "BatchTooLarge" => ContractError::BatchTooLarge,
                "BatchItemInvalid" => ContractError::BatchItemInvalid,
                "ConnectionLimitReached" => ContractError::ConnectionLimitReached,
                "ConnectionRequestNotFound" => ContractError::ConnectionRequestNotFound,
                "ConnectionRequestExpired" => ContractError::ConnectionRequestExpired,
                "NotConnected" => ContractError::NotConnected,
                "FeaturePaused" => ContractError::FeaturePaused,

                "SchemaVersionMismatch" => ContractError::SchemaVersionMismatch,
                "InvalidTemplateMeta" => ContractError::InvalidTemplateMeta,
                "AdminQuorumNotReached" => ContractError::AdminQuorumNotReached,
                "ImportNotActive" => ContractError::ImportNotActive,
                "ImportAlreadyFinished" => ContractError::ImportAlreadyFinished,
                "ImportRootMismatch" => ContractError::ImportRootMismatch,

                "InvalidSignature" => ContractError::InvalidSignature,
                "SignatureExpired" => ContractError::SignatureExpired,
                "NonceAlreadyUsed" => ContractError::NonceAlreadyUsed,
                "InvalidSignedBatch" => ContractError::InvalidSignedBatch,
                "ClaimLimitExceeded" => ContractError::ClaimLimitExceeded,
                other => panic!("unknown variant in table: {other}"),
            };
            assert_eq!(variant as u32, *code, "code mismatch for {name}");
        }
    }
}
