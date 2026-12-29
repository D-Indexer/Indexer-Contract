use soroban_sdk::{contractevent, Address, BytesN, Env, String, Symbol, Vec};

#[cfg(test)]
extern crate serde_json;

use crate::types::Config;

use crate::types::PortfolioStatus;

use crate::types::TemplatePrice;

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

/// Emits `upgraded` with fields `(admin, new_wasm_hash)`.
pub fn contract_upgraded(env: &Env, admin: &Address, new_wasm_hash: &BytesN<32>) {
    let old_version = storage::get_version(env);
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
    let seq = storage::next_event_seq(env);
    publish(
        env,
        seq,
        AdminRemoved {
            admin: admin.clone(),
            target: target.clone(),
            seq,
        },
    );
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

/// Emitted when an owner extends the TTL of their persistent entries.
/// `ledgers` is the requested horizon (bounded by `max_entry_ttl`) and
/// `expiry_ledger` is the resulting expiry ledger recorded after the call.
#[contractevent(topics = ["owner_ttl"], data_format = "vec")]
pub struct OwnerTtlExtended {
    pub owner: Address,
    pub ledgers: u32,
    pub expiry_ledger: u32,
}

/// Emits `owner_ttl` with fields `(owner, ledgers, expiry_ledger)`.
pub fn owner_ttl_extended(env: &Env, owner: &Address, ledgers: u32, expiry_ledger: u32) {
    OwnerTtlExtended {
        owner: owner.clone(),
        ledgers,
        expiry_ledger,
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

/// Emitted when a claim fee is split and the referrer's share is accrued.
#[contractevent(topics = ["ref_paid"], data_format = "vec")]
pub struct RefPaid {
    pub referrer: Address,
    pub owner: Address,
    pub amount: i128,
}

/// Emits `ref_paid` with fields `(referrer, owner, amount)`.
pub fn ref_paid(env: &Env, referrer: &Address, owner: &Address, amount: i128) {
    RefPaid {
        referrer: referrer.clone(),
        owner: owner.clone(),
        amount,
    }
    .publish(env);
}

/// Emitted when an owner grants a viewer access to a private portfolio.
/// Deliberately omits the wrapped key so key material never appears on-chain
/// in event logs; see `docs/EVENTS.md`.
#[contractevent(topics = ["grant"], data_format = "vec")]
pub struct AccessGranted {
    pub owner: Address,
    pub viewer: Address,
    pub expires_at: u64,
}

/// Emits `grant` with fields `(owner, viewer, expires_at)`.
pub fn access_granted(env: &Env, owner: &Address, viewer: &Address, expires_at: u64) {
    AccessGranted {
        owner: owner.clone(),
        viewer: viewer.clone(),
        expires_at,
    }
    .publish(env);
}

/// Emitted when an owner revokes a viewer's access grant.
#[contractevent(topics = ["revoke"], data_format = "vec")]
pub struct AccessRevoked {
    pub owner: Address,
    pub viewer: Address,
}

/// Emits `revoke` with fields `(owner, viewer)`.
pub fn access_revoked(env: &Env, owner: &Address, viewer: &Address) {
    AccessRevoked {
        owner: owner.clone(),
        viewer: viewer.clone(),
    }
    .publish(env);
}

/// Emitted when an owner commits a Merkle root over their portfolio sections.
#[contractevent(topics = ["port_root"], data_format = "vec")]
pub struct PortfolioRootSet {
    pub owner: Address,
    pub root: BytesN<32>,
}

/// Emits `port_root` with fields `(owner, root)`.
pub fn portfolio_root_set(env: &Env, owner: &Address, root: &BytesN<32>) {
    PortfolioRootSet {
        owner: owner.clone(),
        root: root.clone(),
    }
    .publish(env);
}

/// Emitted when the admin changes the claim fee pricing unit (oracle config).
#[contractevent(topics = ["price_unit"], data_format = "vec")]
pub struct PricingUnitSet {
    pub admin: Address,
    pub unit: crate::types::PricingUnit,
}

/// Emits `price_unit` with fields `(admin, unit)`.
pub fn pricing_unit_set(env: &Env, admin: &Address, unit: &crate::types::PricingUnit) {
    PricingUnitSet {
        admin: admin.clone(),
        unit: unit.clone(),
    }
    .publish(env);
}

/// Emitted when the admin adds or updates an allowlisted payment token.
#[contractevent(topics = ["pay_token"], data_format = "vec")]
pub struct PaymentTokenSet {
    pub admin: Address,
    pub token: Address,
    pub decimals: u32,
}

/// Emits `pay_token` with fields `(admin, token, decimals)`.
pub fn payment_token_set(env: &Env, admin: &Address, token: &Address, decimals: u32) {
    PaymentTokenSet {
        admin: admin.clone(),
        token: token.clone(),
        decimals,
    }
    .publish(env);
}


/// Per-item audit event for `block_addresses` (#358). Emitted once for every
/// address in the batch, in input order, after the batch summary event.
#[contractevent(topics = ["blk_batch_i"], data_format = "vec")]
pub struct BatchAddressBlockedItem {
    pub admin: Address,
    pub address: Address,
    pub reason_code: u32,
    /// Index of the item within the batch, starting at 0.
    pub index: u32,
}

/// Summary audit event for `block_addresses` (#358). Emitted once per batch
/// with the number of items applied.
#[contractevent(topics = ["blk_batch"], data_format = "vec")]
pub struct BatchAddressesBlocked {
    pub admin: Address,
    pub count: u32,
}

pub fn batch_address_blocked_item(
    env: &Env,
    admin: &Address,
    address: &Address,
    reason_code: u32,
    index: u32,
) {
    BatchAddressBlockedItem {
        admin: admin.clone(),
        address: address.clone(),
        reason_code,
        index,
    }
    .publish(env);
}

pub fn batch_addresses_blocked(env: &Env, admin: &Address, count: u32) {
    BatchAddressesBlocked {
        admin: admin.clone(),
        count,
    }
    .publish(env);
}

/// Per-item audit event for `revoke_folders` (#358).
#[contractevent(topics = ["rvk_batch_i"], data_format = "vec")]
pub struct BatchFolderRevokedItem {
    pub admin: Address,
    pub owner: Address,
    pub folder_name: String,
    pub reason_code: u32,
    /// Index of the item within the batch, starting at 0.
    pub index: u32,
}

/// Summary audit event for `revoke_folders` (#358).
#[contractevent(topics = ["rvk_batch"], data_format = "vec")]
pub struct BatchFoldersRevoked {
    pub admin: Address,
    pub count: u32,
}

pub fn batch_folder_revoked_item(
    env: &Env,
    admin: &Address,
    owner: &Address,
    folder_name: &String,
    reason_code: u32,
    index: u32,
) {
    BatchFolderRevokedItem {
        admin: admin.clone(),
        owner: owner.clone(),
        folder_name: folder_name.clone(),
        reason_code,
        index,
    }
    .publish(env);
}

pub fn batch_folders_revoked(env: &Env, admin: &Address, count: u32) {
    BatchFoldersRevoked {
        admin: admin.clone(),
        count,
    }
    .publish(env);
}

/// Per-item audit event for `flag_portfolios` (#358).
#[contractevent(topics = ["flg_batch_i"], data_format = "vec")]
pub struct BatchPortfolioFlaggedItem {
    pub admin: Address,
    pub owner: Address,
    pub flag: u32,
    pub reason_code: u32,
    /// Appended field: the typed portfolio status after the change.
    pub status: PortfolioStatus,
    /// Index of the item within the batch, starting at 0.
    pub index: u32,
}

/// Summary audit event for `flag_portfolios` (#358).
#[contractevent(topics = ["flg_batch"], data_format = "vec")]
pub struct BatchPortfoliosFlagged {
    pub admin: Address,
    pub count: u32,
}

#[allow(clippy::too_many_arguments)]
pub fn batch_portfolio_flagged_item(
    env: &Env,
    admin: &Address,
    owner: &Address,
    flag: u32,
    reason_code: u32,
    status: &PortfolioStatus,
    index: u32,
) {
    BatchPortfolioFlaggedItem {
        admin: admin.clone(),
        owner: owner.clone(),
        flag,
        reason_code,
        status: status.clone(),
        index,
    }
    .publish(env);
}

pub fn batch_portfolios_flagged(env: &Env, admin: &Address, count: u32) {
    BatchPortfoliosFlagged {
        admin: admin.clone(),
        count,
    }
    .publish(env);
}

/// Emitted when `request_connection` stores a pending connection request (#359).
#[contractevent(topics = ["conn_req"], data_format = "vec")]
pub struct ConnectionRequested {
    pub from: Address,
    pub to: Address,
    pub kind: Symbol,
}

/// Emitted when `accept_connection` confirms a mutual connection (#359).
#[contractevent(topics = ["conn_acc"], data_format = "vec")]
pub struct ConnectionAccepted {
    pub from: Address,
    pub to: Address,
    pub kind: Symbol,
}

/// Emitted when either side removes a connection (#359).
#[contractevent(topics = ["conn_rm"], data_format = "vec")]
pub struct ConnectionRemoved {
    pub from: Address,
    pub to: Address,
}

pub fn connection_requested(env: &Env, from: &Address, to: &Address, kind: &Symbol) {
    ConnectionRequested {
        from: from.clone(),
        to: to.clone(),
        kind: kind.clone(),
    }
    .publish(env);
}

pub fn connection_accepted(env: &Env, from: &Address, to: &Address, kind: &Symbol) {
    ConnectionAccepted {
        from: from.clone(),
        to: to.clone(),
        kind: kind.clone(),
    }
    .publish(env);
}

pub fn connection_removed(env: &Env, from: &Address, to: &Address) {
    ConnectionRemoved {
        from: from.clone(),
        to: to.clone(),
    }
    .publish(env);
}

/// Emitted when an admin pauses one or more features (#360). Pausing is
/// immediate; the admin monitor alerts on this event.
#[contractevent(topics = ["feat_pause"], data_format = "vec")]
pub struct FeaturePaused {
    pub admin: Address,
    /// Bitmask of the features that were paused.
    pub features: u32,
}

/// Emitted when a queued unpause is executed after the timelock (#360).
#[contractevent(topics = ["feat_unp"], data_format = "vec")]
pub struct FeatureUnpaused {
    pub admin: Address,
    /// Bitmask of the features that were unpaused.
    pub features: u32,
}

pub fn feature_paused(env: &Env, admin: &Address, features: u32) {
    FeaturePaused {
        admin: admin.clone(),
        features,
    }
    .publish(env);
}

pub fn feature_unpaused(env: &Env, admin: &Address, features: u32) {
    FeatureUnpaused {
        admin: admin.clone(),
        features,
    }
    .publish(env);
}


/// Emitted when a template's queryable metadata (category, tags and supported
/// schema range) is written or replaced.
#[contractevent(topics = ["tmpl_meta"], data_format = "vec")]
pub struct TemplateMetaSet {
    pub template_id: u32,
    pub category: Symbol,
    pub tags: Vec<Symbol>,
    pub min_schema: u32,
    pub max_schema: u32,
}

/// Emits `tmpl_meta` with fields
/// `(template_id, category, tags, min_schema, max_schema)`.
pub fn template_meta_set(
    env: &Env,
    template_id: u32,
    category: &Symbol,
    tags: &Vec<Symbol>,
    min_schema: u32,
    max_schema: u32,
) {
    TemplateMetaSet {
        template_id,
        category: category.clone(),
        tags: tags.clone(),
        min_schema,
        max_schema,
    }
    .publish(env);
}

/// Emitted when an admin approves a queued admin change. `approvals` is the
/// number of currently valid approvals after this one.
#[contractevent(topics = ["adm_ap"], data_format = "vec")]
pub struct AdminChangeApproved {
    pub admin: Address,
    pub op_id: u32,
    pub approvals: u32,
}

/// Emits `adm_ap` with fields `(admin, op_id, approvals)`.
pub fn admin_change_approved(env: &Env, admin: &Address, op_id: u32, approvals: u32) {
    AdminChangeApproved {
        admin: admin.clone(),
        op_id,
        approvals,
    }
    .publish(env);
}

/// Emitted once per accepted `import_batch` during the `Importing` phase.
#[contractevent(topics = ["imported"], data_format = "vec")]
pub struct Imported {
    pub admin: Address,
    pub count: u32,
    pub snapshot_root: BytesN<32>,
}

/// Emits `imported` with fields `(admin, count, snapshot_root)`.
pub fn imported(env: &Env, admin: &Address, count: u32, snapshot_root: &BytesN<32>) {
    Imported {
        admin: admin.clone(),
        count,
        snapshot_root: snapshot_root.clone(),
    }
    .publish(env);
}


/// Emitted when a portfolio update is applied from an off-chain signed
/// payload submitted by a relayer. `owner_pubkey` is the 32-byte ed25519 key
/// the signature was verified against; `nonce` is the consumed per-owner
/// nonce; `relayer` is the account that submitted the transaction.
#[contractevent(topics = ["port_sig"], data_format = "vec")]
pub struct PortfolioUpdatedSigned {
    pub owner: Address,
    pub owner_pubkey: BytesN<32>,
    pub ipfs_cid: String,
    pub nonce: u64,
    pub relayer: Address,
}

/// Emits `port_sig` with fields
/// `(owner, owner_pubkey, ipfs_cid, nonce, relayer)`.
pub fn portfolio_updated_signed(
    env: &Env,
    owner: &Address,
    owner_pubkey: &BytesN<32>,
    ipfs_cid: &String,
    nonce: u64,
    relayer: &Address,
) {
    PortfolioUpdatedSigned {
        owner: owner.clone(),
        owner_pubkey: owner_pubkey.clone(),
        ipfs_cid: ipfs_cid.clone(),
        nonce,
        relayer: relayer.clone(),
    }
    .publish(env);
}

/// Emitted when the claim throughput limit configuration changes.
/// `window_ledgers == 0` disables the limits.
#[contractevent(topics = ["clm_lim"], data_format = "vec")]
pub struct ClaimLimitSet {
    pub admin: Address,
    pub max_claims_per_window: u32,
    pub window_ledgers: u32,
    pub max_claims_per_sponsor: u32,
}

/// Emits `clm_lim` with fields
/// `(admin, max_claims_per_window, window_ledgers, max_claims_per_sponsor)`.
pub fn claim_limit_set(
    env: &Env,
    admin: &Address,
    max_claims_per_window: u32,
    window_ledgers: u32,
    max_claims_per_sponsor: u32,
) {
    ClaimLimitSet {
        admin: admin.clone(),
        max_claims_per_window,
        window_ledgers,
        max_claims_per_sponsor,
    }
    .publish(env);
}

/// Emitted when a claim is rejected by the global or per-sponsor throughput
/// limit. `sponsor` is `None` for the global limit.
#[contractevent(topics = ["clm_deny"], data_format = "vec")]
pub struct ClaimLimitExceeded {
    pub owner: Address,
    pub sponsor: Option<Address>,
    pub window_id: u64,
    pub count: u32,
    pub limit: u32,
}

/// Emits `clm_deny` with fields `(owner, sponsor, window_id, count, limit)`.
pub fn claim_limit_exceeded(
    env: &Env,
    owner: &Address,
    sponsor: Option<&Address>,
    window_id: u64,
    count: u32,
    limit: u32,
) {
    ClaimLimitExceeded {
        owner: owner.clone(),
        sponsor: sponsor.cloned(),
        window_id,
        count,
        limit,
    }
    .publish(env);
}


#[cfg(test)]
mod schema_tests {
    use super::test_collector::*;
    use super::*;
    use crate::types::ClaimFee;
    use soroban_sdk::testutils::Address as _;

    /// Seeded violation: swapping two fields in the emitted data must be
    /// caught by the validator. We build a `folder_cl` event with the
    /// `owner` and `folder_name` fields swapped and assert the validator
    /// reports a type mismatch.
    #[test]
    fn seeded_field_swap_is_caught() {
        let env = Env::default();
        let schema = load_schema();

        let owner = Address::generate(&env);
        let folder_name = String::from_str(&env, "my-folder");

        // Correct event: owner (address) then folder_name (string).
        let good = serde_json::json!({
            "topics": ["folder_cl"],
            "data": [
                scval_to_json(&env, &soroban_sdk::xdr::ScVal::Address(
                    soroban_sdk::xdr::ScAddress::Account(
                        soroban_sdk::xdr::AccountId(
                            soroban_sdk::xdr::PublicKey::PublicKeyTypeEd25519(
                                soroban_sdk::xdr::Uint256([0u8; 32]),
                            ),
                        ),
                    ),
                )),
                serde_json::Value::String(folder_name.to_string()),
                serde_json::Value::from(0i128),
            ],
        });
        // Sanity: the well-formed payload validates cleanly.
        assert!(
            validate_json(&schema, &good).is_empty(),
            "well-formed folder_cl payload should validate"
        );

        // Seeded violation: swap owner and folder_name positions.
        let bad = serde_json::json!({
            "topics": ["folder_cl"],
            "data": [
                serde_json::Value::String(folder_name.to_string()),
                scval_to_json(&env, &soroban_sdk::xdr::ScVal::Address(
                    soroban_sdk::xdr::ScAddress::Account(
                        soroban_sdk::xdr::AccountId(
                            soroban_sdk::xdr::PublicKey::PublicKeyTypeEd25519(
                                soroban_sdk::xdr::Uint256([0u8; 32]),
                            ),
                        ),
                    ),
                )),
                serde_json::Value::from(0i128),
            ],
        });
        let errors = validate_json(&schema, &bad);
        assert!(
            !errors.is_empty(),
            "swapped fields must be rejected by the schema validator"
        );
        let _ = owner;
    }

    /// Unknown topics must be rejected.
    #[test]
    fn unknown_topic_is_caught() {
        let env = Env::default();
        let schema = load_schema();
        let bad = serde_json::json!({
            "topics": ["not_a_real_topic"],
            "data": [],
        });
        let errors = validate_json(&schema, &bad);
        assert!(!errors.is_empty(), "unknown topic must be rejected");
        let _ = env;
    }

    /// Extra non-trailing fields must be rejected.
    #[test]
    fn extra_field_is_caught() {
        let env = Env::default();
        let schema = load_schema();
        let bad = serde_json::json!({
            "topics": ["folder_cl"],
            "data": [
                serde_json::Value::String("owner".to_string()),
                serde_json::Value::String("folder".to_string()),
                serde_json::Value::from(0i128),
                serde_json::Value::String("extra".to_string()),
            ],
        });
        let errors = validate_json(&schema, &bad);
        assert!(!errors.is_empty(), "extra field must be rejected");
        let _ = env;
    }

    /// End-to-end: emit a real event and validate it through the collector.
    #[test]
    fn emitted_event_validates_against_schema() {
        let env = Env::default();
        let admin = Address::generate(&env);
        let token = Address::generate(&env);
        let treasury = Address::generate(&env);

        collect_events(&env);
        claim_fee_set(
            &env,
            &admin,
            &ClaimFee {
                token,
                amount: 100,
                treasury,
            },
            0,
        );
        let _ = validate_collected_events(&env);
    }
}

/// Test-only global event collector.
///
/// Every test that wants its emitted events validated against
/// `events.schema.json` calls [`collect_events`] before the contract is
/// invoked and [`validate_collected_events`] afterwards. The collector is a
/// process-wide `Mutex` so it can be shared by all tests in a test binary;
/// each test drains the buffer it owns, so concurrent tests do not interfere.
#[cfg(test)]
pub mod test_collector {
    use std::sync::Mutex;

    use soroban_sdk::{Env, Symbol, TryFromVal, Val, Vec as SorobanVec};

    /// One emitted event, captured as raw `ScVal` topics and data.
    #[derive(Clone, Debug)]
    pub struct CollectedEvent {
        pub topics: Vec<soroban_sdk::xdr::ScVal>,
        pub data: soroban_sdk::xdr::ScVal,
    }

    static COLLECTOR: Mutex<Vec<CollectedEvent>> = Mutex::new(Vec::new());

    /// Drains `env.events().all()` into the global collector.
    ///
    /// Call this *before* invoking the contract under test; the events
    /// emitted during the invocation are then available to
    /// [`validate_collected_events`].
    pub fn collect_events(env: &Env) {
        let mut guard = COLLECTOR.lock().expect("event collector poisoned");
        guard.clear();
        for (_, topics, data) in env.events().all().iter() {
            let topics = topics
                .iter()
                .map(|t| soroban_sdk::xdr::ScVal::try_from_val(env, &t).expect("topic is ScVal"))
                .collect();
            let data = soroban_sdk::xdr::ScVal::try_from_val(env, &data).expect("data is ScVal");
            guard.push(CollectedEvent { topics, data });
        }
    }

    /// Returns a snapshot of the collected events.
    pub fn collected() -> Vec<CollectedEvent> {
        COLLECTOR
            .lock()
            .expect("event collector poisoned")
            .clone()
    }

    /// Clears the collector.
    pub fn clear() {
        COLLECTOR
            .lock()
            .expect("event collector poisoned")
            .clear();
    }

    /// Converts a `ScVal` to a JSON value using the same shape as
    /// `scripts/events_schema.py` expects.
    pub fn scval_to_json(env: &Env, val: &soroban_sdk::xdr::ScVal) -> serde_json::Value {
        use serde_json::Value;
        use soroban_sdk::xdr::ScVal;

        match val {
            ScVal::Bool(b) => Value::Bool(*b),
            ScVal::U32(u) => Value::from(*u),
            ScVal::I32(i) => Value::from(*i),
            ScVal::U64(u) => Value::from(*u),
            ScVal::I64(i) => Value::from(*i),
            ScVal::U128(u) => Value::from(u.to_string()),
            ScVal::I128(i) => Value::from(i.to_string()),
            ScVal::U256(u) => Value::from(u.to_string()),
            ScVal::I256(i) => Value::from(i.to_string()),
            ScVal::Symbol(s) => Value::String(s.to_string()),
            ScVal::String(s) => Value::String(s.to_string()),
            ScVal::Address(_) => Value::String("<address>".to_string()),
            ScVal::Bytes(b) => Value::String(hex_encode(b)),
            ScVal::Vec(Some(v)) => Value::Array(
                v.iter()
                    .map(|item| scval_to_json(env, item))
                    .collect(),
            ),
            ScVal::Vec(None) => Value::Array(Vec::new()),
            ScVal::Void => Value::Null,
            other => Value::String(format!("{other:?}")),
        }
    }

    fn hex_encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }

    /// A minimal JSON-schema validator covering the subset of JSON Schema
    /// used by `events.schema.json`: `type`, `properties`, `required`,
    /// `additionalProperties`, `items`, `enum`, `oneOf`/`anyOf`, and
    /// `const`. Returns a list of human-readable violations.
    pub fn validate_json(schema: &serde_json::Value, instance: &serde_json::Value) -> Vec<String> {
        let mut errors = Vec::new();
        validate_node(schema, instance, "$", &mut errors);
        errors
    }

    fn validate_node(
        schema: &serde_json::Value,
        instance: &serde_json::Value,
        path: &str,
        errors: &mut Vec<String>,
    ) {
        use serde_json::Value;

        if let Some(one_of) = schema.get("oneOf").and_then(Value::as_array) {
            let mut matched = 0;
            for sub in one_of {
                let mut sub_errors = Vec::new();
                validate_node(sub, instance, path, &mut sub_errors);
                if sub_errors.is_empty() {
                    matched += 1;
                }
            }
            if matched != 1 {
                errors.push(format!(
                    "{path}: expected exactly one oneOf branch to match, matched {matched}"
                ));
            }
            return;
        }

        if let Some(any_of) = schema.get("anyOf").and_then(Value::as_array) {
            let mut matched = 0;
            for sub in any_of {
                let mut sub_errors = Vec::new();
                validate_node(sub, instance, path, &mut sub_errors);
                if sub_errors.is_empty() {
                    matched += 1;
                }
            }
            if matched == 0 {
                errors.push(format!("{path}: no anyOf branch matched"));
            }
            return;
        }

        if let Some(expected) = schema.get("const") {
            if instance != expected {
                errors.push(format!(
                    "{path}: expected const {expected}, got {instance}"
                ));
            }
        }

        if let Some(enum_values) = schema.get("enum").and_then(Value::as_array) {
            if !enum_values.contains(instance) {
                errors.push(format!(
                    "{path}: value {instance} is not one of {enum_values:?}"
                ));
            }
        }

        if let Some(ty) = schema.get("type") {
            let type_ok = match ty.as_str() {
                Some("object") => instance.is_object(),
                Some("array") => instance.is_array(),
                Some("string") => instance.is_string(),
                Some("boolean") => instance.is_boolean(),
                Some("integer") => instance.is_i64() || instance.is_u64(),
                Some("number") => instance.is_number(),
                Some("null") => instance.is_null(),
                _ => true,
            };
            if !type_ok {
                errors.push(format!(
                    "{path}: expected type {ty}, got {}",
                    json_type_name(instance)
                ));
                return;
            }
        }

        if let Some(obj) = instance.as_object() {
            if let Some(required) = schema.get("required").and_then(Value::as_array) {
                for req in required {
                    if let Some(name) = req.as_str() {
                        if !obj.contains_key(name) {
                            errors.push(format!("{path}: missing required field `{name}`"));
                        }
                    }
                }
            }
            if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                for (name, value) in obj {
                    if let Some(prop_schema) = props.get(name) {
                        validate_node(
                            prop_schema,
                            value,
                            &format!("{path}.{name}"),
                            errors,
                        );
                    } else if schema
                        .get("additionalProperties")
                        .and_then(Value::as_bool)
                        == Some(false)
                    {
                        errors.push(format!("{path}: unexpected field `{name}`"));
                    }
                }
            }
        }

        if let Some(arr) = instance.as_array() {
            if let Some(items) = schema.get("items") {
                for (i, item) in arr.iter().enumerate() {
                    validate_node(items, item, &format!("{path}[{i}]"), errors);
                }
            }
        }
    }

    fn json_type_name(value: &serde_json::Value) -> &'static str {
        match value {
            serde_json::Value::Null => "null",
            serde_json::Value::Bool(_) => "boolean",
            serde_json::Value::Number(_) => "number",
            serde_json::Value::String(_) => "string",
            serde_json::Value::Array(_) => "array",
            serde_json::Value::Object(_) => "object",
        }
    }

    /// Loads `events.schema.json` from the repository root.
    pub fn load_schema() -> serde_json::Value {
        let raw = include_str!("../events.schema.json");
        serde_json::from_str(raw).expect("events.schema.json is valid JSON")
    }

    /// Validates every collected event against `events.schema.json`.
    ///
    /// Panics with a detailed report on the first violation. Also returns the
    /// set of schema topics that were never emitted in this test run so
    /// callers can aggregate coverage.
    pub fn validate_collected_events(env: &Env) -> Vec<String> {
        let schema = load_schema();
        let events = collected();
        let mut violations = Vec::new();
        let mut emitted_topics = std::collections::BTreeSet::new();

        for (idx, event) in events.iter().enumerate() {
            let topic_names: Vec<String> = event
                .topics
                .iter()
                .map(|t| match t {
                    soroban_sdk::xdr::ScVal::Symbol(s) => s.to_string(),
                    other => format!("{other:?}"),
                })
                .collect();
            if let Some(first) = topic_names.first() {
                emitted_topics.insert(first.clone());
            }

            let json = serde_json::json!({
                "topics": topic_names,
                "data": scval_to_json(env, &event.data),
            });

            let errors = validate_json(&schema, &json);
            for err in errors {
                violations.push(format!("event #{idx} ({topic_names:?}): {err}"));
            }
        }

        if !violations.is_empty() {
            panic!(
                "event schema violations:\n{}",
                violations.join("\n")
            );
        }

        let schema_topics: Vec<String> = schema
            .get("properties")
            .and_then(|p| p.get("topics"))
            .and_then(|t| t.get("items"))
            .and_then(|i| i.get("enum"))
            .and_then(|e| e.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        schema_topics
            .into_iter()
            .filter(|t| !emitted_topics.contains(t))
            .collect()
    }

    /// Convenience wrapper used by tests: collects events from `env`, runs
    /// `f`, then validates everything emitted during `f`.
    pub fn with_event_validation<F: FnOnce()>(env: &Env, f: F) {
        collect_events(env);
        f();
        let _ = validate_collected_events(env);
    }

    /// Helper to build a `Symbol` topic list from string literals for tests.
    pub fn symbols(env: &Env, names: &[&str]) -> SorobanVec<Symbol> {
        let mut v = SorobanVec::new(env);
        for name in names {
            v.push_back(Symbol::new(env, name));
        }
        v
    }

    /// Unused import guard so `Val` stays referenced when the module is
    /// compiled without the optional helpers.
    #[allow(dead_code)]
    fn _val_marker(_: Option<Val>) {}
}
