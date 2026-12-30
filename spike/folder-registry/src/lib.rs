//! Spike (#249): the Folder name registry as a standalone contract.
#![no_std]

use folder_validation::{FOLDER_SUFFIX, MAX_FOLDER_NAME_LEN, MIN_FOLDER_LABEL_LEN};
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, Address, Env, String,
};

const BUMP: u32 = 120 * 17_280;
const THRESHOLD: u32 = 90 * 17_280;

/// Codes match the monolith's `ContractError` values.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    FolderNameTaken = 3,
    FolderNotFound = 4,
    InvalidFolderName = 9,
    FolderAlreadyClaimed = 16,
    FolderNameBadChars = 42,
    FolderNameBadHyphen = 43,
}

/// Same topic and payload as the monolith's `folder_cl` event.
#[contractevent(topics = ["folder_cl"], data_format = "vec")]
pub struct FolderClaimed {
    pub owner: Address,
    pub folder_name: String,
    pub fee_paid: i128,
}

/// Owner-filtered variant emitted alongside `folder_cl`.
#[contractevent(topics = ["folder_cl", "owner"], data_format = "vec")]
pub struct FolderClaimedByOwner {
    pub owner: Address,
    pub folder_name: String,
}

#[contracttype]
enum Key {
    FolderOwner(String),
    OwnerFolder(Address),
}

fn is_label_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
}

fn validate_name(name: &String) -> Result<(), RegistryError> {
    let len = name.len() as usize;
    if len > MAX_FOLDER_NAME_LEN || len < MIN_FOLDER_LABEL_LEN + FOLDER_SUFFIX.len() {
        return Err(RegistryError::InvalidFolderName);
    }
    let mut buf = [0u8; MAX_FOLDER_NAME_LEN];
    name.copy_into_slice(&mut buf[..len]);
    let bytes = &buf[..len];
    let label_len = len - FOLDER_SUFFIX.len();
    if &bytes[label_len..] != FOLDER_SUFFIX {
        return Err(RegistryError::InvalidFolderName);
    }
    let label = &bytes[..label_len];
    if !label.iter().all(|byte| is_label_byte(*byte)) {
        return Err(RegistryError::FolderNameBadChars);
    }
    if label.first() == Some(&b'-') || label.last() == Some(&b'-') {
        return Err(RegistryError::FolderNameBadHyphen);
    }
    Ok(())
}

fn get<V: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>(env: &Env, key: &Key) -> Option<V> {
    let value = env.storage().persistent().get(key);
    if value.is_some() {
        env.storage().persistent().extend_ttl(key, THRESHOLD, BUMP);
    }
    value
}

#[contract]
pub struct FolderRegistry;

#[contractimpl]
impl FolderRegistry {
    pub fn claim_folder(
        env: Env,
        owner: Address,
        folder_name: String,
    ) -> Result<(), RegistryError> {
        owner.require_auth();
        validate_name(&folder_name)?;
        let owner_key = Key::OwnerFolder(owner.clone());
        let folder_key = Key::FolderOwner(folder_name.clone());
        if get::<String>(&env, &owner_key).is_some() {
            return Err(RegistryError::FolderAlreadyClaimed);
        }
        if get::<Address>(&env, &folder_key).is_some() {
            return Err(RegistryError::FolderNameTaken);
        }
        let storage = env.storage().persistent();
        storage.set(&folder_key, &owner);
        storage.set(&owner_key, &folder_name);
        storage.extend_ttl(&folder_key, THRESHOLD, BUMP);
        storage.extend_ttl(&owner_key, THRESHOLD, BUMP);
        FolderClaimed {
            owner: owner.clone(),
            folder_name: folder_name.clone(),
            fee_paid: 0,
        }
        .publish(&env);
        FolderClaimedByOwner { owner, folder_name }.publish(&env);
        Ok(())
    }

    pub fn get_folder(env: Env, folder_name: String) -> Result<Address, RegistryError> {
        get(&env, &Key::FolderOwner(folder_name)).ok_or(RegistryError::FolderNotFound)
    }

    pub fn get_identity(env: Env, owner: Address) -> Result<String, RegistryError> {
        get(&env, &Key::OwnerFolder(owner)).ok_or(RegistryError::FolderNotFound)
    }
}

#[cfg(test)]
mod test;
