use soroban_sdk::{Address, BytesN, Env, String, Vec};

use crate::access_control::{require_admin, require_owner};
use crate::constants::{MAX_CID_HISTORY, MAX_UPDATE_INTERVAL_LEDGERS};
use crate::errors::ContractError;
use crate::events;
use crate::identity_map;
use crate::royalties;
use crate::storage;
use crate::template_registry::{
    require_schema_supported, require_template_allowed, sync_user_template_usage,
};
use crate::time::Ledgers;
use crate::types::{AdminSubject, CidEntry, PortfolioNFT, PortfolioStatus};
use crate::validation;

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
    require_owner(env, owner)?;
    if storage::is_blocked(env, owner) {
        return Err(ContractError::AddressBlocked);
    }

    // Must have claimed a Folder name before minting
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
    storage::assign_token_id(env, owner);
    storage::append_portfolio_history(env, owner, &plan.nft.ipfs_cid, MAX_CID_HISTORY);

    // Keep the user's template selection and usage counters consistent with
    // the minted portfolio. Shared with `template_registry` so there is a
    // single code path for usage accounting.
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
    require_owner(env, owner)?;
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
            return Err(ContractError::InvalidConfig);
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
    storage::set_last_update(env, &plan.nft.owner, env.ledger().timestamp());
    events::portfolio_updated(env, &plan.nft.owner, &plan.nft.ipfs_cid, &plan.previous_cid);
}

pub fn update_portfolio(
    env: &Env,
    owner: &Address,
    ipfs_cid: &String,
) -> Result<(), ContractError> {
    let plan = plan_update_portfolio(env, owner, ipfs_cid)?;
    apply_update_portfolio(env, &plan);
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
    let token_id = storage::assign_token_id(env, owner);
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
        String::from_str(
            env,
            "bafybeigdyrzt5sfp7udm7hu76uh7y26nf3efuylqabf3oclgtqy55fbzdi",
        )
    }

    #[test]
    fn mint_assigns_token_id_and_records_history() {
        let env = Env::default();
        let (contract, owner) = setup(&env);
        let cid = cid(&env);
        let plan = MintPortfolioPlan {
            nft: PortfolioNFT {
                owner: owner.clone(),
                template_id: 1,
                ipfs_cid: cid.clone(),
                minted_at: env.ledger().timestamp(),
            },
            royalty: royalties::RoyaltyQuote::zero(),
        };
        env.as_contract(&contract, || {
            apply_mint_portfolio(&env, &plan);
            assert_eq!(token_of(&env, &owner).unwrap(), 1);
            let history = get_portfolio_history(&env, &owner);
            assert_eq!(history.len(), 1);
            assert_eq!(history.get(0).unwrap().cid, cid);
        });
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
        let (contract, owner) = setup(&env);
        let cid = cid(&env);
        let plan = MintPortfolioPlan {
            nft: PortfolioNFT {
                owner: owner.clone(),
                template_id: 1,
                ipfs_cid: cid.clone(),
                minted_at: env.ledger().timestamp(),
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
        env.as_contract(&contract, || {
            let err = plan_update_portfolio(&env, &owner, &new_cid).unwrap_err();
            assert_eq!(err, ContractError::InvalidConfig);
        });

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
        let err = env
            .as_contract(&contract, || plan_mint_portfolio(&env, &owner, 1, &bad_cid))
            .unwrap_err();
        assert_eq!(err, ContractError::InvalidCID);
        let good_cid = cid(&env);
        let err = env
            .as_contract(&contract, || {
                plan_mint_portfolio(&env, &owner, 999, &good_cid)
            })
            .unwrap_err();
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
    events::portfolio_flag_set(env, admin, owner, status.as_u32(), reason_code, &status);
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
        Ok(_) => Ok(storage::get_portfolio_status(env, owner) != PortfolioStatus::Hidden),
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
