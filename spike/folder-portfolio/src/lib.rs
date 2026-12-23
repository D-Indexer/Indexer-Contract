//! Spike (#249): portfolio records as a standalone contract that checks
//! Folder ownership with `folder-registry` and templates with
//! `folder-templates` through cross-contract calls.
#![no_std]

use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, contracttype, Address, Env, String,
};

const MIN_CID_LEN: u32 = 46;
const MAX_CID_LEN: u32 = 128;
const BUMP: u32 = 120 * 17_280;
const THRESHOLD: u32 = 90 * 17_280;
/// Default lease length used by the spike's claim path, matching the
/// monolith's lease semantics (30 days).
const LEASE_LEN: u64 = 30 * 86_400;
/// Default royalty in basis points applied when a portfolio is minted.
const DEFAULT_ROYALTY_BPS: u32 = 500;
const MAX_ROYALTY_BPS: u32 = 10_000;

/// Interface of `folder-registry` used by this contract.
#[contractclient(name = "RegistryClient")]
pub trait Registry {
    fn get_identity(env: Env, owner: Address) -> String;
    fn get_lease(env: Env, owner: Address) -> u64;
    fn claim(env: Env, owner: Address, lease_len: u64) -> u64;
}

/// Interface of `folder-templates` used by this contract. The template is
/// returned as an opaque value: only its existence matters here.
#[contractclient(name = "TemplatesClient")]
pub trait Templates {
    fn get_template(env: Env, template_id: u32) -> soroban_sdk::Val;
}

/// Codes match the monolith's `ContractError` values.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PortfolioError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    FolderNotFound = 4,
    PortfolioNotFound = 5,
    TemplateNotFound = 6,
    InvalidCID = 8,
    PortfolioAlreadyMinted = 13,
    LeaseExpired = 14,
    InvalidRoyalty = 15,
    RecoveryNotPending = 16,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortfolioNFT {
    pub owner: Address,
    pub template_id: u32,
    pub ipfs_cid: String,
    pub minted_at: u64,
    pub royalty_bps: u32,
    pub lease_expires_at: u64,
}

/// Pending recovery request, mirroring the monolith's recovery flow.
#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveryRequest {
    pub owner: Address,
    pub new_owner: Address,
    pub requested_at: u64,
    pub execute_after: u64,
}

#[contracttype]
enum Key {
    Registry,
    Templates,
    Portfolio(Address),
    Recovery(Address),
}

fn require_folder(env: &Env, owner: &Address) -> Result<(), PortfolioError> {
    let registry: Address = env
        .storage()
        .instance()
        .get(&Key::Registry)
        .ok_or(PortfolioError::NotInitialized)?;
    match RegistryClient::new(env, &registry).try_get_identity(owner) {
        Ok(Ok(_)) => Ok(()),
        _ => Err(PortfolioError::FolderNotFound),
    }
}

fn require_template(env: &Env, template_id: u32) -> Result<(), PortfolioError> {
    let templates: Address = env
        .storage()
        .instance()
        .get(&Key::Templates)
        .ok_or(PortfolioError::NotInitialized)?;
    match TemplatesClient::new(env, &templates).try_get_template(&template_id) {
        Ok(Ok(_)) => Ok(()),
        _ => Err(PortfolioError::TemplateNotFound),
    }
}

fn require_valid_cid(cid: &String) -> Result<(), PortfolioError> {
    if cid.len() < MIN_CID_LEN || cid.len() > MAX_CID_LEN {
        return Err(PortfolioError::InvalidCID);
    }
    Ok(())
}

fn require_valid_royalty(royalty_bps: u32) -> Result<(), PortfolioError> {
    if royalty_bps > MAX_ROYALTY_BPS {
        return Err(PortfolioError::InvalidRoyalty);
    }
    Ok(())
}

fn load(env: &Env, owner: &Address) -> Result<PortfolioNFT, PortfolioError> {
    let key = Key::Portfolio(owner.clone());
    let nft = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(PortfolioError::PortfolioNotFound)?;
    env.storage().persistent().extend_ttl(&key, THRESHOLD, BUMP);
    Ok(nft)
}

fn save(env: &Env, nft: &PortfolioNFT) {
    let key = Key::Portfolio(nft.owner.clone());
    env.storage().persistent().set(&key, nft);
    env.storage().persistent().extend_ttl(&key, THRESHOLD, BUMP);
}

fn load_recovery(env: &Env, owner: &Address) -> Result<RecoveryRequest, PortfolioError> {
    let key = Key::Recovery(owner.clone());
    let req = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(PortfolioError::RecoveryNotPending)?;
    env.storage().persistent().extend_ttl(&key, THRESHOLD, BUMP);
    Ok(req)
}

fn save_recovery(env: &Env, req: &RecoveryRequest) {
    let key = Key::Recovery(req.owner.clone());
    env.storage().persistent().set(&key, req);
    env.storage().persistent().extend_ttl(&key, THRESHOLD, BUMP);
}

fn clear_recovery(env: &Env, owner: &Address) {
    env.storage()
        .persistent()
        .remove(&Key::Recovery(owner.clone()));
}

#[contract]
pub struct FolderPortfolio;

#[contractimpl]
impl FolderPortfolio {
    pub fn initialize(
        env: Env,
        admin: Address,
        registry: Address,
        templates: Address,
    ) -> Result<(), PortfolioError> {
        admin.require_auth();
        if env.storage().instance().has(&Key::Registry) {
            return Err(PortfolioError::AlreadyInitialized);
        }
        env.storage().instance().set(&Key::Registry, &registry);
        env.storage().instance().set(&Key::Templates, &templates);
        Ok(())
    }

    /// Claim a folder lease in the registry. Mirrors the monolith's claim
    /// path so the cost comparison covers it.
    pub fn claim(env: Env, owner: Address, lease_len: u64) -> Result<u64, PortfolioError> {
        owner.require_auth();
        let registry: Address = env
            .storage()
            .instance()
            .get(&Key::Registry)
            .ok_or(PortfolioError::NotInitialized)?;
        let len = if lease_len == 0 { LEASE_LEN } else { lease_len };
        match RegistryClient::new(&env, &registry).try_claim(&owner, &len) {
            Ok(Ok(expires_at)) => Ok(expires_at),
            _ => Err(PortfolioError::FolderNotFound),
        }
    }

    pub fn mint_portfolio(
        env: Env,
        owner: Address,
        template_id: u32,
        ipfs_cid: String,
    ) -> Result<(), PortfolioError> {
        owner.require_auth();
        require_folder(&env, &owner)?;
        if env
            .storage()
            .persistent()
            .has(&Key::Portfolio(owner.clone()))
        {
            return Err(PortfolioError::PortfolioAlreadyMinted);
        }
        require_valid_cid(&ipfs_cid)?;
        require_template(&env, template_id)?;
        let registry: Address = env
            .storage()
            .instance()
            .get(&Key::Registry)
            .ok_or(PortfolioError::NotInitialized)?;
        let lease_expires_at = match RegistryClient::new(&env, &registry).try_get_lease(&owner) {
            Ok(Ok(expires_at)) => expires_at,
            _ => 0,
        };
        save(
            &env,
            &PortfolioNFT {
                owner,
                template_id,
                ipfs_cid,
                minted_at: env.ledger().timestamp(),
                royalty_bps: DEFAULT_ROYALTY_BPS,
                lease_expires_at,
            },
        );
        Ok(())
    }

    /// Claim a lease and mint in a single transaction, as the monolith does.
    pub fn claim_and_mint(
        env: Env,
        owner: Address,
        template_id: u32,
        ipfs_cid: String,
        lease_len: u64,
    ) -> Result<(), PortfolioError> {
        owner.require_auth();
        let registry: Address = env
            .storage()
            .instance()
            .get(&Key::Registry)
            .ok_or(PortfolioError::NotInitialized)?;
        let len = if lease_len == 0 { LEASE_LEN } else { lease_len };
        match RegistryClient::new(&env, &registry).try_claim(&owner, &len) {
            Ok(Ok(_)) => {}
            _ => return Err(PortfolioError::FolderNotFound),
        }
        if env
            .storage()
            .persistent()
            .has(&Key::Portfolio(owner.clone()))
        {
            return Err(PortfolioError::PortfolioAlreadyMinted);
        }
        require_valid_cid(&ipfs_cid)?;
        require_template(&env, template_id)?;
        let lease_expires_at = match RegistryClient::new(&env, &registry).try_get_lease(&owner) {
            Ok(Ok(expires_at)) => expires_at,
            _ => 0,
        };
        save(
            &env,
            &PortfolioNFT {
                owner,
                template_id,
                ipfs_cid,
                minted_at: env.ledger().timestamp(),
                royalty_bps: DEFAULT_ROYALTY_BPS,
                lease_expires_at,
            },
        );
        Ok(())
    }

    pub fn update_portfolio(
        env: Env,
        owner: Address,
        ipfs_cid: String,
    ) -> Result<(), PortfolioError> {
        owner.require_auth();
        require_valid_cid(&ipfs_cid)?;
        let mut nft = load(&env, &owner)?;
        nft.ipfs_cid = ipfs_cid;
        save(&env, &nft);
        Ok(())
    }

    pub fn set_royalty(
        env: Env,
        owner: Address,
        royalty_bps: u32,
    ) -> Result<(), PortfolioError> {
        owner.require_auth();
        require_valid_royalty(royalty_bps)?;
        let mut nft = load(&env, &owner)?;
        nft.royalty_bps = royalty_bps;
        save(&env, &nft);
        Ok(())
    }

    /// Request recovery of a portfolio to a new owner. The current owner
    /// must authorize; execution is delayed by `delay` seconds.
    pub fn request_recovery(
        env: Env,
        owner: Address,
        new_owner: Address,
        delay: u64,
    ) -> Result<(), PortfolioError> {
        owner.require_auth();
        let _ = load(&env, &owner)?;
        let now = env.ledger().timestamp();
        save_recovery(
            &env,
            &RecoveryRequest {
                owner,
                new_owner,
                requested_at: now,
                execute_after: now.saturating_add(delay),
            },
        );
        Ok(())
    }

    /// Execute a pending recovery once the delay has elapsed.
    pub fn execute_recovery(env: Env, owner: Address) -> Result<(), PortfolioError> {
        let req = load_recovery(&env, &owner)?;
        if env.ledger().timestamp() < req.execute_after {
            return Err(PortfolioError::RecoveryNotPending);
        }
        let mut nft = load(&env, &owner)?;
        env.storage()
            .persistent()
            .remove(&Key::Portfolio(owner.clone()));
        nft.owner = req.new_owner.clone();
        save(&env, &nft);
        clear_recovery(&env, &owner);
        Ok(())
    }

    pub fn set_user_template(
        env: Env,
        owner: Address,
        template_id: u32,
    ) -> Result<(), PortfolioError> {
        owner.require_auth();
        require_folder(&env, &owner)?;
        require_template(&env, template_id)?;
        let mut nft = load(&env, &owner)?;
        nft.template_id = template_id;
        save(&env, &nft);
        Ok(())
    }

    pub fn get_portfolio(env: Env, owner: Address) -> Result<PortfolioNFT, PortfolioError> {
        load(&env, &owner)
    }

    pub fn verify_portfolio(env: Env, owner: Address) -> bool {
        env.storage().persistent().has(&Key::Portfolio(owner))
    }

    pub fn get_recovery(env: Env, owner: Address) -> Result<RecoveryRequest, PortfolioError> {
        load_recovery(&env, &owner)
    }
}

#[cfg(test)]
mod test;
