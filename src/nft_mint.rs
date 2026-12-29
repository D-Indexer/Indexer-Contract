use soroban_sdk::{Address, Bytes, BytesN, Env, String, Vec};

use crate::access_control::{require_admin, require_owner};
use crate::constants::{
    MAX_SIGNED_UPDATE_BATCH, GRANT_TTL_SECS, MAX_CID_HISTORY, MAX_GRANTS_PER_OWNER, MAX_MERKLE_PROOF_LEN,
    MAX_UPDATE_INTERVAL_LEDGERS, MAX_WRAPPED_KEY_LEN,
};
use crate::errors::ContractError;
use crate::events;
use crate::identity_map;
use crate::royalties;
use crate::storage;
use crate::template_registry::{
    require_schema_supported, require_template_allowed, sync_user_template_usage,
};
use crate::time::Ledgers;
use crate::types::{CidEntry, PortfolioNFT, PortfolioStatus, PortfolioVisibility, SignedUpdate};
use crate::validation;

/// Domain separator for Merkle leaves: `sha256(0x00 || leaf)`.
const MERKLE_LEAF_PREFIX: u8 = 0x00;
/// Domain separator for Merkle internal nodes: `sha256(0x01 || left || right)`.
const MERKLE_NODE_PREFIX: u8 = 0x01;

/// Hashes a leaf with the `0x00` domain prefix. The prefix makes a leaf hash
/// distinguishable from an internal node hash, preventing second-preimage
/// attacks where a crafted leaf is presented as an internal node (or vice
/// versa).
fn hash_leaf(env: &Env, leaf: &Bytes) -> BytesN<32> {
    let mut buf = Bytes::new(env);
    buf.push_back(MERKLE_LEAF_PREFIX);
    buf.append(leaf);
    env.crypto().sha256(&buf).into()
}

/// Hashes two child nodes with the `0x01` domain prefix.
fn hash_node(env: &Env, left: &BytesN<32>, right: &BytesN<32>) -> BytesN<32> {
    let mut buf = Bytes::new(env);
    buf.push_back(MERKLE_NODE_PREFIX);
    buf.append(&Bytes::from_array(env, &left.to_array()));
    buf.append(&Bytes::from_array(env, &right.to_array()));
    env.crypto().sha256(&buf).into()
}

/// Validated, side-effect-free description of a portfolio mint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MintPortfolioPlan {
    pub nft: PortfolioNFT,
    /// Royalty quote computed during validation; charged in the apply phase.
    pub royalty: royalties::RoyaltyQuote,
}

/// Pure validation phase: checks auth and state, performs no writes and no
/// token transfers.
pub fn plan_mint_portfolio(
    env: &Env,
    owner: &Address,
    template_id: u32,
    ipfs_cid: &String,
) -> Result<MintPortfolioPlan, ContractError> {
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }

    // Must have claimed a Folder name before minting.
    identity_map::get_identity(env, owner)?;
    check_mint(env, owner, template_id, ipfs_cid)
}

/// Claims `folder_name` and mints the owner's portfolio in one invocation.
/// Every rule of both steps is checked before the first write, so a failure
/// leaves storage untouched. Emits `folder_cl` then `port_mint`.
pub fn claim_and_mint(
    env: &Env,
    owner: &Address,
    folder_name: &String,
    template_id: u32,
    ipfs_cid: &String,
) -> Result<(), ContractError> {
    // One signature covers the claim fee transfer and both writes.
    require_owner(env, owner)?;

    let claim = identity_map::check_claim(env, owner, folder_name)?;
    let plan = check_mint(env, owner, template_id, ipfs_cid)?;

    identity_map::apply_claim(env, owner, owner, folder_name, claim);
    apply_mint_portfolio(env, &plan);
    Ok(())
}

/// Commits a claim commitment for `owner` without revealing the commitment.
///
/// Privacy trade-off: the commitment itself is deliberately omitted from the
/// event so an observer cannot pre-image or link the committed folder name
/// before the claim is revealed. Only the owner address is emitted, which is
/// already public on-chain; indexers can still track that a commitment was
/// made and when.
pub fn commit_claim(
    env: &Env,
    owner: &Address,
    commitment: &BytesN<32>,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    identity_map::commit_claim(env, owner, commitment)?;
    events::claim_committed(env, owner);
    Ok(())
}

/// Validation phase of a mint, minus the Folder ownership check (which
/// `claim_and_mint` satisfies in the same call). Does not write and does not
/// transfer tokens; the royalty is only quoted here.
fn check_mint(
    env: &Env,
    owner: &Address,
    template_id: u32,
    ipfs_cid: &String,
) -> Result<MintPortfolioPlan, ContractError> {
    // Prevent double-mint (single read, also refreshes the entry's TTL)
    if storage::load_portfolio(env, owner).is_some() {
        return Err(ContractError::PortfolioAlreadyMinted);
    }

    validation::require_valid_template_id(template_id)?;
    validation::require_valid_ipfs_cid(ipfs_cid)?;
    storage::get_template(env, template_id).ok_or(ContractError::TemplateNotFound)?;
    require_template_allowed(env, template_id)?;
    require_schema_supported(env, template_id)?;
    let royalty = royalties::quote_on_switch(env, owner, template_id)?;

    Ok(MintPortfolioPlan {
        nft: PortfolioNFT {
            owner: owner.clone(),
            template_id,
            ipfs_cid: ipfs_cid.clone(),
            minted_at: env.ledger().timestamp(),
            visibility: PortfolioVisibility::Public,
        },
        royalty,
    })
}

/// Write phase: charges the royalty, applies a plan and emits its events.
pub fn apply_mint_portfolio(env: &Env, plan: &MintPortfolioPlan) {
    let owner = &plan.nft.owner;
    let template_id = plan.nft.template_id;
    // Side effects only happen here, after every validation has passed.
    royalties::charge_quote(env, owner, &plan.royalty);

    storage::save_portfolio(env, &plan.nft);
    storage::assign_token_id_for_owner(env, owner);
    storage::append_portfolio_history(env, owner, &plan.nft.ipfs_cid, MAX_CID_HISTORY);

    // Keep the user's template selection and usage counters consistent with
    // the minted portfolio. Usage is sharded per owner so parallel mints do
    // not contend on a shared `TemplateUsage` entry.
    sync_user_template_usage(env, owner, template_id);
    // Mint isn't rate-limited, but it starts the owner's update interval.
    storage::set_last_update(env, owner, env.ledger().timestamp());
    events::portfolio_minted(env, owner, template_id, &plan.nft.ipfs_cid);
}

pub fn mint_portfolio(
    env: &Env,
    owner: &Address,
    template_id: u32,
    ipfs_cid: &String,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    let plan = plan_mint_portfolio(env, owner, template_id, ipfs_cid)?;
    apply_mint_portfolio(env, &plan);
    Ok(())
}

/// Validated, side-effect-free description of a portfolio update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePortfolioPlan {
    pub nft: PortfolioNFT,
    pub previous_cid: String,
}

/// Pure validation phase: checks auth and state, performs no writes.
pub fn plan_update_portfolio(
    env: &Env,
    owner: &Address,
    ipfs_cid: &String,
) -> Result<UpdatePortfolioPlan, ContractError> {
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }

    validation::require_valid_ipfs_cid(ipfs_cid)?;
    let mut nft = storage::get_portfolio(env, owner)?;

    // Enforce the minimum interval between updates.
    let interval = storage::get_min_update_interval(env);
    if interval > 0 {
        let last = storage::get_last_update(env, owner).unwrap_or(0);
        let now = env.ledger().timestamp();
        if now.saturating_sub(last) < interval as u64 {
            return Err(ContractError::UpdateTooSoon);
        }
    }

    let previous_cid = nft.ipfs_cid.clone();
    nft.ipfs_cid = ipfs_cid.clone();
    Ok(UpdatePortfolioPlan { nft, previous_cid })
}

/// Write phase: applies a plan and emits its events.
pub fn apply_update_portfolio(env: &Env, plan: &UpdatePortfolioPlan) {
    storage::save_portfolio(env, &plan.nft);
    storage::append_portfolio_history(env, &plan.nft.owner, &plan.nft.ipfs_cid, MAX_CID_HISTORY);
    storage::set_last_update(env, &plan.nft.owner, storage::get_min_update_interval(env));
    events::portfolio_updated(env, &plan.nft.owner, &plan.nft.ipfs_cid, &plan.previous_cid);
}

pub fn update_portfolio(
    env: &Env,
    owner: &Address,
    ipfs_cid: &String,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    let plan = plan_update_portfolio(env, owner, ipfs_cid)?;
    apply_update_portfolio(env, &plan);
    Ok(())
}

/// Atomically updates the portfolio CID and commits a Merkle root over the
/// canonical portfolio sections. The root is stored under `PortfolioRoot(owner)`
/// and is used by `verify_section` for selective disclosure.
///
/// Validation, rate limiting and events are identical to `update_portfolio`;
/// the root is written in the same invocation so a verifier can never observe
/// a CID and a root from different revisions.
pub fn update_portfolio_v2(
    env: &Env,
    owner: &Address,
    ipfs_cid: &String,
    root: &BytesN<32>,
) -> Result<(), ContractError> {
    let plan = plan_update_portfolio(env, owner, ipfs_cid)?;
    apply_update_portfolio(env, &plan);
    storage::set_portfolio_root(env, owner, root);
    Ok(())
}

/// Committed Merkle root of the owner's portfolio sections, if any.
pub fn get_portfolio_root(env: &Env, owner: &Address) -> Option<BytesN<32>> {
    storage::get_portfolio_root(env, owner)
}

/// Verifies that `leaf` is included in the owner's committed Merkle root at
/// position `index`, using `proof` (sibling hashes from the leaf upwards).
///
/// Hashing is domain separated: leaves are `sha256(0x00 || leaf)` and internal
/// nodes are `sha256(0x01 || left || right)`. This prevents second-preimage
/// attacks where a leaf is presented as an internal node or vice versa.
///
/// Returns `false` (never panics) when the owner has no committed root, when
/// the proof is longer than `MAX_MERKLE_PROOF_LEN`, or when the recomputed
/// root does not match. `index` selects the left/right ordering at each level.
pub fn verify_section(
    env: &Env,
    owner: &Address,
    leaf: &Bytes,
    proof: &Vec<BytesN<32>>,
    index: u32,
) -> bool {
    if proof.len() > MAX_MERKLE_PROOF_LEN {
        return false;
    }
    let Some(root) = storage::get_portfolio_root(env, owner) else {
        return false;
    };

    let mut computed = hash_leaf(env, leaf);
    let mut idx = index;
    for sibling in proof.iter() {
        computed = if idx % 2 == 0 {
            hash_node(env, &computed, &sibling)
        } else {
            hash_node(env, &sibling, &computed)
        };
        idx /= 2;
    }
    computed == root
}

/// Grants `viewer` access to the owner's private portfolio by storing a
/// wrapped symmetric key. The contract never sees the plaintext key.
///
/// Bounds: `wrapped_key` must be non-empty and at most `MAX_WRAPPED_KEY_LEN`
/// bytes; each owner may hold at most `MAX_GRANTS_PER_OWNER` live grants. The
/// grant expires after `GRANT_TTL_SECS`. The emitted event deliberately omits
/// the wrapped key so it is not leaked to indexers.
pub fn grant_access(
    env: &Env,
    owner: &Address,
    viewer: &Address,
    wrapped_key: &Bytes,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }
    storage::get_portfolio(env, owner)?;

    let len = wrapped_key.len();
    if len == 0 || len > MAX_WRAPPED_KEY_LEN {
        return Err(ContractError::InvalidWrappedKey);
    }

    // Count live grants; expired entries are pruned lazily by the storage layer.
    let now = env.ledger().timestamp();
    let existing = storage::get_grant(env, owner, viewer);
    let is_new = existing.is_none() || existing.is_some_and(|g| g.expires_at <= now);
    if is_new && storage::count_grants(env, owner, now) >= MAX_GRANTS_PER_OWNER {
        return Err(ContractError::GrantLimitReached);
    }

    storage::set_grant(env, owner, viewer, wrapped_key, now.saturating_add(GRANT_TTL_SECS));
    events::access_granted(env, owner, viewer);
    Ok(())
}

/// Revokes `viewer`'s grant. Revocation does not un-share content already
/// downloaded; key rotation is the real revocation mechanism.
pub fn revoke_access(env: &Env, owner: &Address, viewer: &Address) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    storage::remove_grant(env, owner, viewer);
    events::access_revoked(env, owner, viewer);
    Ok(())
}

/// Returns the wrapped key for `viewer`, if a live grant exists.
pub fn get_grant(
    env: &Env,
    owner: &Address,
    viewer: &Address,
) -> Result<Bytes, ContractError> {
    let now = env.ledger().timestamp();
    match storage::get_grant(env, owner, viewer) {
        Some(grant) if grant.expires_at > now => Ok(grant.wrapped_key),
        _ => Err(ContractError::GrantNotFound),
    }
}

/// Sets the visibility of the owner's portfolio. Private portfolios require a
/// grant for `verify_portfolio` to return `true`.
pub fn set_portfolio_visibility(
    env: &Env,
    owner: &Address,
    visibility: PortfolioVisibility,
) -> Result<(), ContractError> {
    require_owner(env, owner)?;
    let mut nft = storage::get_portfolio(env, owner)?;
    nft.visibility = visibility;
    storage::save_portfolio(env, &nft);
    Ok(())
}


/// Domain-separated message signed by the owner for an off-chain update.
///
/// Layout: `"portfolio_update" || contract_id (32) || network_id (32) ||
/// owner_pubkey (32) || cid_len (4, big endian) || cid bytes || nonce (8, big
/// endian) || deadline (4, big endian)`. Binding the contract ID and the
/// network passphrase hash prevents cross-contract and cross-network replay.
fn signed_update_payload(
    env: &Env,
    owner_pubkey: &BytesN<32>,
    ipfs_cid: &String,
    nonce: u64,
    deadline: u32,
) -> Bytes {
    let mut payload = Bytes::new(env);
    payload.append_slice(b"portfolio_update");
    payload.extend_from_array(&env.current_contract_address().to_xdr(env));
    payload.extend_from_array(&env.ledger().network_id().to_array());
    payload.extend_from_array(&owner_pubkey.to_array());
    let cid_bytes = ipfs_cid.to_bytes();
    payload.extend_from_array(&(cid_bytes.len() as u32).to_be_bytes());
    payload.append(&cid_bytes);
    payload.extend_from_array(&nonce.to_be_bytes());
    payload.extend_from_array(&deadline.to_be_bytes());
    payload
}

/// Validates a signed update without writing: verifies the signature, the
/// deadline and the per-owner nonce, then reuses the regular update plan.
fn plan_update_portfolio_signed(
    env: &Env,
    owner_pubkey: &BytesN<32>,
    ipfs_cid: &String,
    nonce: u64,
    deadline: u32,
    sig: &BytesN<64>,
) -> Result<(Address, UpdatePortfolioPlan), ContractError> {
    if env.ledger().sequence() > deadline {
        return Err(ContractError::SignatureExpired);
    }

    let payload = signed_update_payload(env, owner_pubkey, ipfs_cid, nonce, deadline);
    env.crypto()
        .ed25519_verify(sig, &payload, owner_pubkey);

    let owner = Address::from_pubkey(owner_pubkey);
    let expected = storage::get_signed_update_nonce(env, &owner).saturating_add(1);
    if nonce != expected {
        return Err(ContractError::InvalidNonce);
    }

    let plan = plan_update_portfolio(env, &owner, ipfs_cid)?;
    Ok((owner, plan))
}

/// Applies a signed portfolio update submitted by any relayer.
///
/// The owner's `Address` is derived from `owner_pubkey`, so the relayer never
/// needs the owner's account. Replay protection is a per-owner monotonic
/// nonce; `deadline` is a ledger sequence number.
pub fn update_portfolio_signed(
    env: &Env,
    owner_pubkey: &BytesN<32>,
    ipfs_cid: &String,
    nonce: u64,
    deadline: u32,
    sig: &BytesN<64>,
) -> Result<(), ContractError> {
    let (owner, plan) =
        plan_update_portfolio_signed(env, owner_pubkey, ipfs_cid, nonce, deadline, sig)?;
    storage::set_signed_update_nonce(env, &owner, nonce);
    apply_update_portfolio(env, &plan);
    Ok(())
}

/// Applies up to `MAX_SIGNED_UPDATE_BATCH` signed updates in one invocation.
///
/// Each entry is validated and applied in order, so a later entry for the same
/// owner must use the next nonce. The whole call fails on the first invalid
/// entry.
pub fn batch_update_signed(
    env: &Env,
    updates: &Vec<SignedUpdate>,
) -> Result<(), ContractError> {
    if updates.len() > MAX_SIGNED_UPDATE_BATCH {
        return Err(ContractError::BatchTooLarge);
    }
    for update in updates.iter() {
        update_portfolio_signed(
            env,
            &update.owner_pubkey,
            &update.ipfs_cid,
            update.nonce,
            update.deadline,
            &update.sig,
        )?;
    }
    Ok(())
}

/// Token ID of the owner's portfolio.
pub fn token_of(env: &Env, owner: &Address) -> Result<u64, ContractError> {
    storage::get_owner_token(env, owner).ok_or(ContractError::TokenNotFound)
}

/// Owner of portfolio token `token_id`.
pub fn owner_of(env: &Env, token_id: u64) -> Result<Address, ContractError> {
    storage::get_token_owner(env, token_id).ok_or(ContractError::TokenNotFound)
}

/// Assigns a token ID to a portfolio minted before token IDs existed.
/// Admin only and idempotent: an owner that already has an ID gets the same
/// ID back and nothing is written.
pub fn backfill_token_id(
    env: &Env,
    admin: &Address,
    owner: &Address,
) -> Result<u64, ContractError> {
    require_admin(env, admin)?;
    storage::get_portfolio(env, owner)?;
    if let Some(token_id) = storage::get_owner_token(env, owner) {
        return Ok(token_id);
    }
    let token_id = storage::assign_token_id_for_owner(env, owner);
    events::token_id_backfilled(env, admin, owner, token_id);
    Ok(token_id)
}

/// The owner's last `MAX_CID_HISTORY` portfolio CIDs, oldest first.
pub fn get_portfolio_history(env: &Env, owner: &Address) -> Vec<CidEntry> {
    storage::get_portfolio_history(env, owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FolderContract;
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::Env;

    fn setup(env: &Env) -> (Address, Address) {
        env.mock_all_auths();
        let contract = env.register(FolderContract, ());
        let owner = Address::generate(env);
        (contract, owner)
    }

    fn cid(env: &Env) -> String {
        String::from_str(env, "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi")
    }

    #[test]
    fn mint_assigns_token_id_and_records_history() {
        let env = Env::default();
        let (_admin, owner) = setup(&env);
        let cid = String::from_str(
            &env,
            "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        );
        let plan = MintPortfolioPlan {
            nft: PortfolioNFT {
                owner: owner.clone(),
                template_id: 1,
                ipfs_cid: cid.clone(),
                minted_at: env.ledger().timestamp(),
                visibility: PortfolioVisibility::Public,
            },
            royalty: royalties::RoyaltyQuote::zero(),
        };
        apply_mint_portfolio(&env, &plan);

        let token_id = token_of(&env, &owner).unwrap();
        assert_eq!(owner_of(&env, token_id).unwrap(), owner);
        let history = get_portfolio_history(&env, &owner);
        assert_eq!(history.len(), 1);
        assert_eq!(history.get(0).unwrap().cid, cid);
    }

    #[test]
    fn history_is_capped_at_ten_entries() {
        let env = Env::default();
        let (contract, owner) = setup(&env);
        let last = String::from_str(&env, "cid-1");
        env.as_contract(&contract, || {
            for _ in 0..12u32 {
                storage::append_portfolio_history(&env, &owner, &last, MAX_CID_HISTORY);
            }
            let history = get_portfolio_history(&env, &owner);
            assert_eq!(history.len(), MAX_CID_HISTORY);
            assert_eq!(history.get(MAX_CID_HISTORY - 1).unwrap().cid, last);
        });
    }

    #[test]
    fn update_within_interval_returns_too_soon() {
        let env = Env::default();
        let (_admin, owner) = setup(&env);
        let cid = String::from_str(
            &env,
            "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        );
        let plan = MintPortfolioPlan {
            nft: PortfolioNFT {
                owner: owner.clone(),
                template_id: 1,
                ipfs_cid: cid.clone(),
                minted_at: env.ledger().timestamp(),
                visibility: PortfolioVisibility::Public,
            },
            royalty: royalties::RoyaltyQuote::zero(),
        };
        env.as_contract(&contract, || {
            storage::set_min_update_interval(&env, MAX_UPDATE_INTERVAL_LEDGERS);
            apply_mint_portfolio(&env, &plan);
        });

        let new_cid = String::from_str(
            &env,
            "bafybeihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
        );
        let err = plan_update_portfolio(&env, &owner, &new_cid).unwrap_err();
        assert_eq!(err, ContractError::UpdateTooSoon);

        env.ledger().with_mut(|l| {
            l.timestamp += (MAX_UPDATE_INTERVAL_LEDGERS as u64) + 1;
        });
        env.as_contract(&contract, || {
            let plan = plan_update_portfolio(&env, &owner, &new_cid).unwrap();
            apply_update_portfolio(&env, &plan);
            let history = get_portfolio_history(&env, &owner);
            assert_eq!(history.len(), 2);
            assert_eq!(history.get(1).unwrap().cid, new_cid);
        });
    }

    #[test]
    fn failed_validation_does_not_transfer_tokens() {
        let env = Env::default();
        let (contract, owner) = setup(&env);
        env.as_contract(&contract, || {
            let folder = String::from_str(&env, "owner.folder");
            storage::set_folder_owner(&env, &folder, &owner);
        });
        let bad_cid = String::from_str(&env, "not-a-cid");
        let err = plan_mint_portfolio(&env, &owner, 1, &bad_cid).unwrap_err();
        assert_eq!(err, ContractError::InvalidIpfsCid);
        assert_eq!(token.transfers(), 0);

        // Missing template fails before any royalty charge.
        let good_cid = String::from_str(
            &env,
            "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        );
        let err = plan_mint_portfolio(&env, &owner, 999, &good_cid).unwrap_err();
        assert_eq!(err, ContractError::TemplateNotFound);
    }
}

/// Admin moderation: sets the moderation status of `owner`'s portfolio.
pub fn set_portfolio_status(
    env: &Env,
    admin: &Address,
    owner: &Address,
    status: PortfolioStatus,
    reason_code: u32,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    storage::set_portfolio_status_checked(env, owner, status)?;
    storage::append_admin_log(
        env,
        admin,
        soroban_sdk::symbol_short!("port_flag"),
        AdminSubject::Address(owner.clone()),
    );
    events::portfolio_flag_set(
        env,
        admin,
        owner,
        status.as_u32(),
        reason_code,
        &status,
    );
    events::portfolio_status_changed(env, admin, owner, &status, reason_code);
    Ok(())
}

/// Sets the minimum number of ledgers between portfolio updates per owner.
pub fn set_min_update_interval(
    env: &Env,
    admin: &Address,
    ledgers: Ledgers,
) -> Result<(), ContractError> {
    require_admin(env, admin)?;
    if ledgers.raw() > MAX_UPDATE_INTERVAL_LEDGERS {
        return Err(ContractError::InvalidConfig);
    }
    storage::set_min_update_interval(env, ledgers.raw());
    events::min_update_interval_set(env, admin, ledgers.raw());
    Ok(())
}

pub fn get_portfolio(env: &Env, owner: &Address) -> Result<PortfolioNFT, ContractError> {
    storage::get_portfolio(env, owner)
}

/// Resolves a Folder name to its owner and returns that owner's portfolio.
/// Equivalent to `get_folder` followed by `get_portfolio`.
///
/// The owner is resolved through `identity_map::active_owner`, so expired,
/// in-grace, released and revoked names are rejected with the same errors as
/// every other name-based read.
pub fn get_portfolio_by_folder(
    env: &Env,
    folder_name: &String,
) -> Result<PortfolioNFT, ContractError> {
    validation::require_valid_folder_name(folder_name)?;
    let owner = identity_map::active_owner(env, folder_name)?;
    storage::get_portfolio(env, &owner)
}

/// Returns `true` when the Folder name is valid, claimed, and has a portfolio
/// that is not `Hidden`. A `Flagged` portfolio is still verifiable; see
/// `verify_portfolio` for the documented moderation semantics.
///
/// Lease and revocation state is applied via `identity_map::active_owner`, so
/// this agrees with `get_portfolio_by_folder` and `verify_folder_portfolio`:
/// an expired, released or revoked name is an error, and a live name without
/// a portfolio is `false`.
pub fn verify_folder(env: &Env, folder_name: &String) -> Result<bool, ContractError> {
    match get_portfolio_by_folder(env, folder_name) {
        Ok(_) => Ok(
            storage::get_portfolio_status(env, &owner_of_folder(env, folder_name)?)
                != PortfolioStatus::Hidden,
        ),
        Err(ContractError::PortfolioNotFound) => Ok(false),
        Err(err) => Err(err),
    }
}

/// Returns `true` when the owner has a portfolio that is not `Hidden`.
///
/// Moderation semantics: `Visible` and `Flagged` portfolios verify as `true`
/// (a flag is advisory and surfaced through `get_portfolio_status`), while a
/// `Hidden` portfolio verifies as `false` so verifiers that trust this call
/// do not treat hidden content as valid.
pub fn verify_portfolio(env: &Env, owner: &Address) -> Result<bool, ContractError> {
    match storage::get_portfolio(env, owner) {
        Ok(nft) => {
            if nft.visibility == PortfolioVisibility::Private {
                // Private portfolios are not publicly verifiable; a viewer must
                // present a live grant via `get_grant` / `verify_section`.
                return Ok(false);
            }
            Ok(storage::get_portfolio_status(env, owner) != PortfolioStatus::Hidden)
        }
        Err(ContractError::PortfolioNotFound) => Ok(false),
        Err(err) => Err(err),
    }
}

/// Current moderation status of the owner's portfolio. Fails with
/// `PortfolioNotFound` when the owner has no portfolio.
pub fn get_portfolio_status(env: &Env, owner: &Address) -> Result<PortfolioStatus, ContractError> {
    storage::get_portfolio(env, owner)?;
    Ok(storage::get_portfolio_status(env, owner))
}

/// Whether `ipfs_cid` is exactly (byte for byte) the owner's current on-chain
/// portfolio CID. A malformed CID is an error so clients can tell bad input
/// from a mismatch; a missing portfolio is simply `false`.
pub fn verify_portfolio_cid(
    env: &Env,
    owner: &Address,
    ipfs_cid: &String,
) -> Result<bool, ContractError> {
    validation::require_valid_ipfs_cid(ipfs_cid)?;
    Ok(storage::load_portfolio(env, owner).is_some_and(|nft| &nft.ipfs_cid == ipfs_cid))
}

/// `verify_portfolio_cid` for the current owner of `folder_name`.
///
/// Uses `identity_map::active_owner` so lease and revocation state is applied
/// identically to `get_portfolio_by_folder` and `verify_folder`. An unclaimed
/// or released name is `false`; an in-grace name is `FolderExpired` and a
/// revoked name is `FolderRevoked`. A `Hidden` portfolio is also `false`,
/// matching `verify_portfolio`.
pub fn verify_folder_portfolio(
    env: &Env,
    folder_name: &String,
    ipfs_cid: &String,
) -> Result<bool, ContractError> {
    validation::require_valid_ipfs_cid(ipfs_cid)?;
    validation::require_valid_folder_name(folder_name)?;
    match identity_map::active_owner(env, folder_name) {
        Ok(owner) => {
            if storage::get_portfolio_status(env, &owner) == PortfolioStatus::Hidden {
                return Ok(false);
            }
            verify_portfolio_cid(env, &owner, ipfs_cid)
        }
        Err(ContractError::FolderNotFound | ContractError::FolderExpired) => Ok(false),
        Err(err) => Err(err),
    }
}

fn owner_of_folder(env: &Env, folder_name: &String) -> Result<Address, ContractError> {
    storage::get_folder_owner(env, folder_name).ok_or(ContractError::FolderNotFound)
}
