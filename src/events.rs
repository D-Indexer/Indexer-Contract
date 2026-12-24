use soroban_sdk::{contractevent, Address, BytesN, Env, String, Symbol, Vec};

use crate::types::{PortfolioStatus, PriceTiers, TemplatePrice};

#[contractevent(topics = ["folder_cl"], data_format = "vec")]
pub struct FolderClaimed {
    pub owner: Address,
    pub folder_name: String,
    /// Appended field: the claim fee paid, 0 when the fee is disabled.
    pub fee_paid: i128,
    /// Appended field: the lease expiry, or `None` for a permanent claim.
    pub expiry: Option<u64>,
}

#[contractevent(topics = ["fee_set"], data_format = "vec")]
pub struct ClaimFeeSet {
    pub admin: Address,
    pub token: Address,
    pub amount: i128,
    pub treasury: Address,
    /// Appended field: the lease mode (0 = fee only, 1 = lease).
    pub mode: u32,
}

#[contractevent(topics = ["withdraw"], data_format = "vec")]
pub struct Withdrawn {
    pub admin: Address,
    pub token: Address,
    pub to: Address,
    pub amount: i128,
}

/// `folder_cl` with `owner` as `topics[1]`, so indexers can filter by owner.
#[contractevent(topics = ["folder_cl", "owner"], data_format = "vec")]
pub struct FolderClaimedByOwner {
    pub owner: Address,
    pub folder_name: String,
}

#[contractevent(topics = ["port_mint"], data_format = "vec")]
pub struct PortfolioMinted {
    pub owner: Address,
    pub template_id: u32,
    pub ipfs_cid: String,
    /// Appended field: the portfolio slot (0 for the legacy portfolio).
    pub slot: u32,
    pub seq: u64,
}

/// `port_mint` with `owner` as `topics[1]`, so indexers can filter by owner.
#[contractevent(topics = ["port_mint", "owner"], data_format = "vec")]
pub struct PortfolioMintedByOwner {
    pub owner: Address,
    pub template_id: u32,
    pub ipfs_cid: String,
}

#[contractevent(topics = ["port_upd"], data_format = "vec")]
pub struct PortfolioUpdated {
    pub owner: Address,
    pub ipfs_cid: String,
    /// Appended field: the CID that was replaced by this update.
    pub previous_cid: String,
}

/// `port_upd` with `owner` as `topics[1]`, so indexers can filter by owner.
#[contractevent(topics = ["port_upd", "owner"], data_format = "vec")]
pub struct PortfolioUpdatedByOwner {
    pub owner: Address,
    pub ipfs_cid: String,
}

#[contractevent(topics = ["tmpl_reg"], data_format = "vec")]
pub struct TemplateRegistered {
    pub template_id: u32,
    pub metadata_uri: String,
    /// Appended field: the admin that registered the template.
    pub creator: Address,
    pub seq: u64,
}

#[contractevent(topics = ["tmpl_hash"], data_format = "vec")]
pub struct TemplateHashRegistered {
    pub template_id: u32,
    pub content_sha256: BytesN<32>,
}

#[contractevent(topics = ["tmpl_set"], data_format = "vec")]
pub struct TemplateAssigned {
    pub owner: Address,
    pub template_id: u32,
    pub seq: u64,
}

/// `tmpl_set` with `owner` as `topics[1]`, so indexers can filter by owner.
#[contractevent(topics = ["tmpl_set", "owner"], data_format = "vec")]
pub struct TemplateAssignedByOwner {
    pub owner: Address,
    pub template_id: u32,
}

#[contractevent(topics = ["init"], data_format = "vec")]
pub struct ContractInitialized {
    pub admin: Address,
    pub seq: u64,
}

#[contractevent(topics = ["adm_add"], data_format = "vec")]
pub struct AdminAdded {
    pub admin: Address,
    pub new_admin: Address,
    pub seq: u64,
}

#[contractevent(topics = ["adm_rm"], data_format = "vec")]
pub struct AdminRemoved {
    pub admin: Address,
    pub target: Address,
    pub seq: u64,
}

/// Emitted when a queued upgrade is executed. `old_version` is the contract
/// version before the swap; `new_wasm_hash` is the committed wasm hash.
#[contractevent(topics = ["upgraded"], data_format = "vec")]
pub struct ContractUpgraded {
    pub old_version: u32,
    pub new_wasm_hash: BytesN<32>,
}

/// Emits `upgraded` with the previous version and the new wasm hash.
pub fn upgraded(env: &Env, _admin: &Address, old_version: u32, new_wasm_hash: &BytesN<32>) {
    ContractUpgraded {
        old_version,
        new_wasm_hash: new_wasm_hash.clone(),
    }
    .publish(env);
}

/// `adm_q` carries the wasm hash for queued upgrades so monitors and users can
/// fetch the proposed wasm and verify it before the ETA. For non-upgrade ops
/// `wasm_hash` is `None`.
#[contractevent(topics = ["adm_q"], data_format = "vec")]
pub struct AdminChangeQueued {
    pub admin: Address,
    pub op_id: u32,
    pub target: Address,
    pub eta_ledger: u32,
    pub wasm_hash: Option<BytesN<32>>,
}

#[contractevent(topics = ["adm_ex"], data_format = "vec")]
pub struct AdminChangeExecuted {
    pub admin: Address,
    pub op_id: u32,
    pub target: Address,
}

#[contractevent(topics = ["adm_cx"], data_format = "vec")]
pub struct AdminChangeCancelled {
    pub admin: Address,
    pub op_id: u32,
    pub target: Address,
}

pub fn admin_change_queued(
    env: &Env,
    admin: &Address,
    op_id: u32,
    target: &Address,
    eta_ledger: u32,
) {
    AdminChangeQueued {
        admin: admin.clone(),
        op_id,
        target: target.clone(),
        eta_ledger,
        wasm_hash: None,
    }
    .publish(env);
}

pub fn admin_change_queued_upgrade(
    env: &Env,
    admin: &Address,
    op_id: u32,
    wasm_hash: &BytesN<32>,
    eta_ledger: u32,
) {
    AdminChangeQueued {
        admin: admin.clone(),
        op_id,
        target: admin.clone(),
        eta_ledger,
        wasm_hash: Some(wasm_hash.clone()),
    }
    .publish(env);
}

pub fn admin_change_executed(env: &Env, admin: &Address, op_id: u32, target: &Address) {
    AdminChangeExecuted {
        admin: admin.clone(),
        op_id,
        target: target.clone(),
    }
    .publish(env);
}

pub fn admin_change_cancelled(env: &Env, admin: &Address, op_id: u32, target: &Address) {
    AdminChangeCancelled {
        admin: admin.clone(),
        op_id,
        target: target.clone(),
    }
    .publish(env);
}

pub fn contract_initialized(env: &Env, admin: &Address) {
    ContractInitialized {
        admin: admin.clone(),
        seq: 0,
    }
    .publish(env);
}

pub fn admin_added(env: &Env, admin: &Address, new_admin: &Address) {
    AdminAdded {
        admin: admin.clone(),
        new_admin: new_admin.clone(),
        seq: 0,
    }
    .publish(env);
}

pub fn admin_removed(env: &Env, admin: &Address, target: &Address) {
    AdminRemoved {
        admin: admin.clone(),
        target: target.clone(),
        seq: 0,
    }
    .publish(env);
}

pub fn claim_fee_set(env: &Env, admin: &Address, fee: &crate::types::ClaimFee, mode: u32) {
    ClaimFeeSet {
        admin: admin.clone(),
        token: fee.token.clone(),
        amount: fee.amount,
        treasury: fee.treasury.clone(),
        mode,
    }
    .publish(env);
}

/// Emitted when the lease configuration (period and grace window) changes.
#[contractevent(topics = ["lease_set"], data_format = "vec")]
pub struct LeaseConfigSet {
    pub admin: Address,
    pub period_secs: u64,
    pub grace_secs: u64,
}

/// Emitted when the template price tiers are replaced.
#[contractevent(topics = ["tiers_set"], data_format = "vec")]
pub struct PriceTiersSet {
    pub admin: Address,
    pub tiers: PriceTiers,
}

/// Emitted when the minimum update interval changes.
#[contractevent(topics = ["upd_int"], data_format = "vec")]
pub struct MinUpdateIntervalSet {
    pub admin: Address,
    pub ledgers: u32,
}

/// Emitted when an owner replaces their guardian set and threshold.
#[contractevent(topics = ["guard_set"], data_format = "vec")]
pub struct GuardiansSet {
    pub owner: Address,
    pub guardians: Vec<Address>,
    pub threshold: u32,
}

/// Emitted when a claim is committed. Deliberately omits the commitment
/// preimage so the secret is never revealed on-chain; see `docs/EVENTS.md`.
#[contractevent(topics = ["commit"], data_format = "vec")]
pub struct ClaimCommitted {
    pub owner: Address,
}

pub fn lease_config_set(env: &Env, admin: &Address, period_secs: u64, grace_secs: u64) {
    LeaseConfigSet {
        admin: admin.clone(),
        period_secs,
        grace_secs,
    }
    .publish(env);
}

pub fn emit_tiers_set(env: &Env, admin: &Address, tiers: &PriceTiers) {
    PriceTiersSet {
        admin: admin.clone(),
        tiers: tiers.clone(),
    }
    .publish(env);
}

pub fn min_update_interval_set(env: &Env, admin: &Address, ledgers: u32) {
    MinUpdateIntervalSet {
        admin: admin.clone(),
        ledgers,
    }
    .publish(env);
}

pub fn guardians_set(env: &Env, owner: &Address, guardians: &Vec<Address>, threshold: u32) {
    GuardiansSet {
        owner: owner.clone(),
        guardians: guardians.clone(),
        threshold,
    }
    .publish(env);
}

pub fn claim_committed(env: &Env, owner: &Address) {
    ClaimCommitted {
        owner: owner.clone(),
    }
    .publish(env);
}

pub fn withdrawn(env: &Env, admin: &Address, token: &Address, to: &Address, amount: i128) {
    Withdrawn {
        admin: admin.clone(),
        token: token.clone(),
        to: to.clone(),
        amount,
    }
    .publish(env);
}

/// Emits `folder_cl` with fields `(owner, folder_name, fee_paid, expiry)` and
/// the owner-filtered `folder_cl` variant with `owner` as `topics[1]`.
pub fn folder_claimed(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    fee_paid: i128,
    expiry: Option<u64>,
) {
    FolderClaimed {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        fee_paid,
        expiry,
    }
    .publish(env);
    FolderClaimedByOwner {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
    }
    .publish(env);
}

/// Emits `port_mint` with fields `(owner, template_id, ipfs_cid, slot, seq)`
/// and the owner-filtered `port_mint` variant.
pub fn portfolio_minted(env: &Env, owner: &Address, template_id: u32, ipfs_cid: &String) {
    PortfolioMinted {
        owner: owner.clone(),
        template_id,
        ipfs_cid: ipfs_cid.clone(),
        slot: 0,
        seq: 0,
    }
    .publish(env);
    PortfolioMintedByOwner {
        owner: owner.clone(),
        template_id,
        ipfs_cid: ipfs_cid.clone(),
    }
    .publish(env);
}

pub fn portfolio_updated(env: &Env, owner: &Address, ipfs_cid: &String, previous_cid: &String) {
    PortfolioUpdated {
        owner: owner.clone(),
        ipfs_cid: ipfs_cid.clone(),
        previous_cid: previous_cid.clone(),
    }
    .publish(env);
    PortfolioUpdatedByOwner {
        owner: owner.clone(),
        ipfs_cid: ipfs_cid.clone(),
    }
    .publish(env);
}

pub fn template_registered(env: &Env, template_id: u32, metadata_uri: &String, creator: &Address) {
    TemplateRegistered {
        template_id,
        metadata_uri: metadata_uri.clone(),
        creator: creator.clone(),
        seq: 0,
    }
    .publish(env);
}

pub fn template_hash_registered(env: &Env, template_id: u32, content_sha256: &BytesN<32>) {
    TemplateHashRegistered {
        template_id,
        content_sha256: content_sha256.clone(),
    }
    .publish(env);
}

/// Emits `tmpl_set` with fields `(owner, template_id, seq)` and the
/// owner-filtered `tmpl_set` variant.
pub fn template_assigned(env: &Env, owner: &Address, template_id: u32) {
    TemplateAssigned {
        owner: owner.clone(),
        template_id,
        seq: 0,
    }
    .publish(env);
    TemplateAssignedByOwner {
        owner: owner.clone(),
        template_id,
    }
    .publish(env);
}

/// Emitted by `sponsored_claim` in addition to the unchanged `folder_cl`
/// event, so existing `folder_cl` consumers keep decoding the same payload.
#[contractevent(topics = ["claim_spon"], data_format = "vec")]
pub struct ClaimSponsored {
    pub sponsor: Address,
    pub owner: Address,
    pub folder_name: String,
    pub fee_paid: i128,
}

#[contractevent(topics = ["folder_rn"], data_format = "vec")]
pub struct FolderRenewed {
    pub owner: Address,
    pub folder_name: String,
    pub expiry: u64,
    pub fee_paid: i128,
}

pub fn claim_sponsored(
    env: &Env,
    sponsor: &Address,
    owner: &Address,
    folder_name: &String,
    fee_paid: i128,
) {
    ClaimSponsored {
        sponsor: sponsor.clone(),
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        fee_paid,
    }
    .publish(env);
}

#[allow(dead_code)] // emitted by the unwired `renew_folder`
pub fn folder_renewed(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    expiry: u64,
    fee_paid: i128,
) {
    FolderRenewed {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        expiry,
        fee_paid,
    }
    .publish(env);
}

#[contractevent(topics = ["blk_add"], data_format = "vec")]
pub struct AddressBlocked {
    pub admin: Address,
    pub address: Address,
    pub reason_code: u32,
}

#[contractevent(topics = ["blk_rm"], data_format = "vec")]
pub struct AddressUnblocked {
    pub admin: Address,
    pub address: Address,
}

pub fn address_blocked(env: &Env, admin: &Address, address: &Address, reason_code: u32) {
    AddressBlocked {
        admin: admin.clone(),
        address: address.clone(),
        reason_code,
    }
    .publish(env);
}

pub fn address_unblocked(env: &Env, admin: &Address, address: &Address) {
    AddressUnblocked {
        admin: admin.clone(),
        address: address.clone(),
    }
    .publish(env);
}

#[contractevent(topics = ["port_flag"], data_format = "vec")]
pub struct PortfolioFlagSet {
    pub admin: Address,
    pub owner: Address,
    /// Legacy numeric flag, kept for backwards compatibility with existing
    /// indexers. Mirrors `status` as a `u32` (see `PortfolioStatus`).
    pub flag: u32,
    pub reason_code: u32,
    /// Appended field: the typed portfolio status after the change.
    pub status: PortfolioStatus,
}

pub fn portfolio_flag_set(
    env: &Env,
    admin: &Address,
    owner: &Address,
    flag: u32,
    reason_code: u32,
    status: &PortfolioStatus,
) {
    PortfolioFlagSet {
        admin: admin.clone(),
        owner: owner.clone(),
        flag,
        reason_code,
        status: status.clone(),
    }
    .publish(env);
}

/// Emitted alongside `port_flag` so the admin log records every portfolio
/// status transition (including clears on burn/revoke).
#[contractevent(topics = ["port_stat"], data_format = "vec")]
pub struct PortfolioStatusChanged {
    pub admin: Address,
    pub owner: Address,
    pub status: PortfolioStatus,
    pub reason_code: u32,
}

pub fn portfolio_status_changed(
    env: &Env,
    admin: &Address,
    owner: &Address,
    status: &PortfolioStatus,
    reason_code: u32,
) {
    PortfolioStatusChanged {
        admin: admin.clone(),
        owner: owner.clone(),
        status: status.clone(),
        reason_code,
    }
    .publish(env);
}

#[contractevent(topics = ["tmpl_sub"], data_format = "vec")]
pub struct TemplateSubmitted {
    pub submission_id: u32,
    pub designer: Address,
    pub metadata_uri: String,
}

#[contractevent(topics = ["tmpl_appr"], data_format = "vec")]
pub struct TemplateSubmissionApproved {
    pub admin: Address,
    pub submission_id: u32,
    pub template_id: u32,
}

#[contractevent(topics = ["tmpl_rej"], data_format = "vec")]
pub struct TemplateSubmissionRejected {
    pub admin: Address,
    pub submission_id: u32,
    pub reason_code: u32,
}

pub fn template_submitted(
    env: &Env,
    submission_id: u32,
    designer: &Address,
    metadata_uri: &String,
) {
    TemplateSubmitted {
        submission_id,
        designer: designer.clone(),
        metadata_uri: metadata_uri.clone(),
    }
    .publish(env);
}

pub fn template_submission_approved(
    env: &Env,
    admin: &Address,
    submission_id: u32,
    template_id: u32,
) {
    TemplateSubmissionApproved {
        admin: admin.clone(),
        submission_id,
        template_id,
    }
    .publish(env);
}

pub fn template_submission_rejected(
    env: &Env,
    admin: &Address,
    submission_id: u32,
    reason_code: u32,
) {
    TemplateSubmissionRejected {
        admin: admin.clone(),
        submission_id,
        reason_code,
    }
    .publish(env);
}

#[contractevent(topics = ["pay_set"], data_format = "vec")]
pub struct PaymentAddressSet {
    pub owner: Address,
    pub folder_name: String,
    pub payment: Address,
}

#[contractevent(topics = ["pay_clr"], data_format = "vec")]
pub struct PaymentAddressCleared {
    pub owner: Address,
    pub folder_name: String,
}

#[contractevent(topics = ["rec_set"], data_format = "vec")]
pub struct RecordSet {
    pub owner: Address,
    pub folder_name: String,
    pub key: Symbol,
    pub value: String,
}

#[contractevent(topics = ["rec_rm"], data_format = "vec")]
pub struct RecordRemoved {
    pub owner: Address,
    pub folder_name: String,
    pub key: Symbol,
}

pub fn payment_address_set(env: &Env, owner: &Address, folder_name: &String, payment: &Address) {
    PaymentAddressSet {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        payment: payment.clone(),
    }
    .publish(env);
}

pub fn payment_address_cleared(env: &Env, owner: &Address, folder_name: &String) {
    PaymentAddressCleared {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
    }
    .publish(env);
}

pub fn record_set(env: &Env, owner: &Address, folder_name: &String, key: &Symbol, value: &String) {
    RecordSet {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        key: key.clone(),
        value: value.clone(),
    }
    .publish(env);
}

pub fn record_removed(env: &Env, owner: &Address, folder_name: &String, key: &Symbol) {
    RecordRemoved {
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        key: key.clone(),
    }
    .publish(env);
}

/// Emitted by `claim_royalties` when a designer pulls their accrued royalties.
#[contractevent(topics = ["roy_claim"], data_format = "vec")]
pub struct RoyaltiesClaimed {
    pub designer: Address,
    pub token: Address,
    pub amount: i128,
}

pub fn royalties_claimed(env: &Env, designer: &Address, token: &Address, amount: i128) {
    RoyaltiesClaimed {
        designer: designer.clone(),
        token: token.clone(),
        amount,
    }
    .publish(env);
}

/// Audit event emitted once per `revoke_folder`, listing what was removed.
#[contractevent(topics = ["folder_rv"], data_format = "vec")]
pub struct FolderRevoked {
    pub admin: Address,
    pub folder_name: String,
    pub owner: Address,
    pub reason_code: u32,
    pub recovery_cancelled: bool,
    pub template_usage_decremented: bool,
    pub token_burned: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn folder_revoked(
    env: &Env,
    admin: &Address,
    folder_name: &String,
    owner: &Address,
    reason_code: u32,
    recovery_cancelled: bool,
    template_decremented: bool,
    token_burned: bool,
) {
    FolderRevoked {
        admin: admin.clone(),
        folder_name: folder_name.clone(),
        owner: owner.clone(),
        reason_code,
        recovery_cancelled,
        template_usage_decremented: template_decremented,
        token_burned,
    }
    .publish(env);
}

/// Emitted when the admin allowlist of withdrawal destinations changes.
#[contractevent(topics = ["wd_dest"], data_format = "vec")]
pub struct WithdrawDestinationSet {
    pub admin: Address,
    pub destination: Address,
    pub allowed: bool,
}

pub fn withdraw_destination_set(env: &Env, admin: &Address, destination: &Address, allowed: bool) {
    WithdrawDestinationSet {
        admin: admin.clone(),
        destination: destination.clone(),
        allowed,
    }
    .publish(env);
}

/// Emitted when a withdrawal above the immediate threshold is queued for the timelock.
#[contractevent(topics = ["wd_queue"], data_format = "vec")]
pub struct WithdrawQueued {
    pub admin: Address,
    pub token: Address,
    pub to: Address,
    pub amount: i128,
    pub eta_ledger: u32,
}

/// Emitted when a queued withdrawal is executed after the timelock elapses.
#[contractevent(topics = ["wd_exec"], data_format = "vec")]
pub struct WithdrawExecuted {
    pub admin: Address,
    pub token: Address,
    pub to: Address,
    pub amount: i128,
}

/// Emitted when a queued withdrawal is cancelled before execution.
#[contractevent(topics = ["wd_cancel"], data_format = "vec")]
pub struct WithdrawCancelled {
    pub admin: Address,
    pub token: Address,
    pub to: Address,
    pub amount: i128,
}

pub fn withdraw_queued(
    env: &Env,
    admin: &Address,
    token: &Address,
    to: &Address,
    amount: i128,
    eta_ledger: u32,
) {
    WithdrawQueued {
        admin: admin.clone(),
        token: token.clone(),
        to: to.clone(),
        amount,
        eta_ledger,
    }
    .publish(env);
}

pub fn withdraw_executed(env: &Env, admin: &Address, token: &Address, to: &Address, amount: i128) {
    WithdrawExecuted {
        admin: admin.clone(),
        token: token.clone(),
        to: to.clone(),
        amount,
    }
    .publish(env);
}

pub fn withdraw_cancelled(env: &Env, admin: &Address, token: &Address, to: &Address, amount: i128) {
    WithdrawCancelled {
        admin: admin.clone(),
        token: token.clone(),
        to: to.clone(),
        amount,
    }
    .publish(env);
}

/// Emitted when an owner configures their guardians.
#[contractevent(topics = ["guard_set"], data_format = "vec")]
pub struct GuardiansConfigured {
    pub owner: Address,
    pub guardians: Vec<Address>,
    pub threshold: u32,
}

pub fn guard_set(env: &Env, owner: &Address, guardians: &Vec<Address>, threshold: u32) {
    GuardiansConfigured {
        owner: owner.clone(),
        guardians: guardians.clone(),
        threshold,
    }
    .publish(env);
}

#[contractevent(topics = ["rec_init"], data_format = "vec")]
pub struct RecoveryStarted {
    pub guardian: Address,
    pub owner: Address,
    pub new_owner: Address,
}

pub fn recovery_initiated(env: &Env, guardian: &Address, owner: &Address, new_owner: &Address) {
    RecoveryStarted {
        guardian: guardian.clone(),
        owner: owner.clone(),
        new_owner: new_owner.clone(),
    }
    .publish(env);
}

#[contractevent(topics = ["rec_appr"], data_format = "vec")]
pub struct RecoveryApprovedEvent {
    pub guardian: Address,
    pub owner: Address,
    pub approvals: u32,
}

pub fn recovery_approved(env: &Env, guardian: &Address, owner: &Address, approvals: u32) {
    RecoveryApprovedEvent {
        guardian: guardian.clone(),
        owner: owner.clone(),
        approvals,
    }
    .publish(env);
}

#[contractevent(topics = ["rec_cxl"], data_format = "vec")]
pub struct RecoveryCancelledEvent {
    pub owner: Address,
    pub new_owner: Address,
}

pub fn recovery_cancelled(env: &Env, owner: &Address, new_owner: &Address) {
    RecoveryCancelledEvent {
        owner: owner.clone(),
        new_owner: new_owner.clone(),
    }
    .publish(env);
}

#[contractevent(topics = ["rec_init"], data_format = "vec")]
pub struct RecoveryInitialized {
    pub owner: Address,
    pub guardians: u32,
    pub threshold: u32,
}

#[contractevent(topics = ["rec_guard"], data_format = "vec")]
pub struct RecoveryGuardianAdded {
    pub owner: Address,
    pub guardian: Address,
}

#[contractevent(topics = ["rec_rm"], data_format = "vec")]
pub struct RecoveryGuardianRemoved {
    pub owner: Address,
    pub guardian: Address,
}

#[contractevent(topics = ["rec_exec"], data_format = "vec")]
pub struct RecoveryExecuted {
    pub owner: Address,
    pub new_owner: Address,
    pub folder_name: String,
}

/// Emits `rec_init` with fields `(owner, guardians, threshold)`.
pub fn recovery_initialized(env: &Env, owner: &Address, guardians: u32, threshold: u32) {
    RecoveryInitialized {
        owner: owner.clone(),
        guardians,
        threshold,
    }
    .publish(env);
}

/// Emits `rec_guard` with fields `(owner, guardian)`.
pub fn recovery_guardian_added(env: &Env, owner: &Address, guardian: &Address) {
    RecoveryGuardianAdded {
        owner: owner.clone(),
        guardian: guardian.clone(),
    }
    .publish(env);
}

/// Emits `rec_rm` with fields `(owner, guardian)`.
pub fn recovery_guardian_removed(env: &Env, owner: &Address, guardian: &Address) {
    RecoveryGuardianRemoved {
        owner: owner.clone(),
        guardian: guardian.clone(),
    }
    .publish(env);
}

/// Emits `rec_exec` with fields `(owner, new_owner)`.
pub fn recovery_executed(env: &Env, owner: &Address, new_owner: &Address, folder_name: &String) {
    RecoveryExecuted {
        owner: owner.clone(),
        new_owner: new_owner.clone(),
        folder_name: folder_name.clone(),
    }
    .publish(env);
}

/// Emitted when an owner's `cancel_recovery` is refused because the recovery
/// has reached the supermajority override threshold (see ADR 0001).
#[contractevent(topics = ["rec_ovr"], data_format = "vec")]
pub struct RecoveryOverride {
    pub owner: Address,
    pub new_owner: Address,
    pub approvals: u32,
    pub threshold: u32,
}

pub fn recovery_override(
    env: &Env,
    owner: &Address,
    new_owner: &Address,
    approvals: u32,
    threshold: u32,
) {
    RecoveryOverride {
        owner: owner.clone(),
        new_owner: new_owner.clone(),
        approvals,
        threshold,
    }
    .publish(env);
}

/// Emitted when a revoked owner's portfolio token ID is burned.
#[contractevent(topics = ["port_burn"], data_format = "vec")]
pub struct PortfolioBurned {
    pub owner: Address,
    pub token_id: u64,
}

pub fn portfolio_burned(env: &Env, owner: &Address, token_id: u64) {
    PortfolioBurned {
        owner: owner.clone(),
        token_id,
    }
    .publish(env);
}

pub fn port_burn(env: &Env, owner: &Address) {
    portfolio_burned(env, owner, 0);
}

#[contractevent(topics = ["migrated"], data_format = "vec")]
pub struct Migrated {
    pub from_version: u32,
    pub to_version: u32,
}

/// Emits `migrated` with fields `(from_version, to_version)`.
pub fn migrated(env: &Env, from_version: u32, to_version: u32) {
    Migrated {
        from_version,
        to_version,
    }
    .publish(env);
}

#[contractevent(topics = ["tok_back"], data_format = "vec")]
pub struct TokenIdBackfilled {
    pub owner: Address,
    pub token_id: u64,
}

/// Emits `tok_back` with fields `(owner, token_id)`.
pub fn token_id_backfilled(env: &Env, _admin: &Address, owner: &Address, token_id: u64) {
    TokenIdBackfilled {
        owner: owner.clone(),
        token_id,
    }
    .publish(env);
}

#[contractevent(topics = ["tmpl_price"], data_format = "vec")]
pub struct TemplatePriceSet {
    pub admin: Address,
    pub template_id: u32,
    pub price: i128,
    pub token: Address,
}

/// Emits `tmpl_price` with fields `(admin, template_id, price, token)`.
pub fn template_price_set(
    env: &Env,
    admin: &Address,
    template_id: u32,
    price: Option<TemplatePrice>,
) {
    match price {
        Some(p) => TemplatePriceSet {
            admin: admin.clone(),
            template_id,
            price: p.amount,
            token: p.token,
        }
        .publish(env),
        None => TemplatePriceRemoved {
            admin: admin.clone(),
            template_id,
        }
        .publish(env),
    }
}

#[contractevent(topics = ["tmpl_prm"], data_format = "vec")]
pub struct TemplatePriceRemoved {
    pub admin: Address,
    pub template_id: u32,
}

#[contractevent(topics = ["treasury"], data_format = "vec")]
pub struct TreasurySet {
    pub admin: Address,
    pub treasury: Address,
}

pub fn treasury_set(env: &Env, admin: &Address, treasury: &Address) {
    TreasurySet {
        admin: admin.clone(),
        treasury: treasury.clone(),
    }
    .publish(env);
}

pub fn roy_claim(env: &Env, designer: &Address, token: &Address, amount: i128) {
    royalties_claimed(env, designer, token, amount);
}
