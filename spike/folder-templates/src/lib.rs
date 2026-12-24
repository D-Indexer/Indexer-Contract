//! Spike (#249): the template registry as a standalone contract.
#![no_std]

use folder_validation::MAX_METADATA_URI_LEN;
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, Address, Env, String, Vec,
};

const MAX_TEMPLATES: u32 = 256;
const BUMP: u32 = 120 * 17_280;
const THRESHOLD: u32 = 90 * 17_280;

/// Codes match the monolith's `ContractError` values.
#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TemplatesError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    TemplateNotFound = 6,
    Unauthorized = 7,
    InvalidMetadataURI = 14,
    TemplateAlreadyExists = 15,
    InvalidTemplateID = 17,
    TemplateLimitReached = 18,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
    pub template_id: u32,
    pub metadata_uri: String,
    pub creator: Address,
}

/// Same topic and payload as the monolith's `tmpl_reg` event.
#[contractevent(topics = ["tmpl_reg"], data_format = "vec")]
pub struct TemplateRegistered {
    pub template_id: u32,
    pub metadata_uri: String,
    pub creator: Address,
    pub seq: u64,
}

#[contracttype]
enum Key {
    Admin,
    Template(u32),
    TemplateList,
}

fn valid_metadata_uri(metadata_uri: &String) -> bool {
    let len = metadata_uri.len() as usize;
    if len > MAX_METADATA_URI_LEN {
        return false;
    }
    let mut buf = [0u8; MAX_METADATA_URI_LEN];
    metadata_uri.copy_into_slice(&mut buf[..len]);
    folder_validation::is_valid_metadata_uri(&buf[..len])
}

#[contract]
pub struct FolderTemplates;

#[contractimpl]
impl FolderTemplates {
    pub fn initialize(env: Env, admin: Address) -> Result<(), TemplatesError> {
        admin.require_auth();
        if env.storage().instance().has(&Key::Admin) {
            return Err(TemplatesError::AlreadyInitialized);
        }
        env.storage().instance().set(&Key::Admin, &admin);
        Ok(())
    }

    pub fn register_template(
        env: Env,
        admin: Address,
        template_id: u32,
        metadata_uri: String,
    ) -> Result<(), TemplatesError> {
        let stored: Address = env
            .storage()
            .instance()
            .get(&Key::Admin)
            .ok_or(TemplatesError::NotInitialized)?;
        admin.require_auth();
        if admin != stored {
            return Err(TemplatesError::Unauthorized);
        }
        if template_id == 0 {
            return Err(TemplatesError::InvalidTemplateID);
        }
        if !valid_metadata_uri(&metadata_uri) {
            return Err(TemplatesError::InvalidMetadataURI);
        }
        let storage = env.storage().persistent();
        let key = Key::Template(template_id);
        if storage.has(&key) {
            return Err(TemplatesError::TemplateAlreadyExists);
        }
        let mut list: Vec<u32> = storage.get(&Key::TemplateList).unwrap_or(Vec::new(&env));
        if list.len() >= MAX_TEMPLATES {
            return Err(TemplatesError::TemplateLimitReached);
        }
        list.push_back(template_id);
        let template = Template {
            template_id,
            metadata_uri: metadata_uri.clone(),
            creator: admin.clone(),
        };
        storage.set(&key, &template);
        storage.set(&Key::TemplateList, &list);
        storage.extend_ttl(&key, THRESHOLD, BUMP);
        storage.extend_ttl(&Key::TemplateList, THRESHOLD, BUMP);
        TemplateRegistered {
            template_id,
            metadata_uri,
            creator: admin,
            seq: 0,
        }
        .publish(&env);
        Ok(())
    }

    pub fn get_template(env: Env, template_id: u32) -> Result<Template, TemplatesError> {
        if template_id == 0 {
            return Err(TemplatesError::InvalidTemplateID);
        }
        let key = Key::Template(template_id);
        let template = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(TemplatesError::TemplateNotFound)?;
        env.storage().persistent().extend_ttl(&key, THRESHOLD, BUMP);
        Ok(template)
    }

    pub fn list_templates(env: Env) -> Vec<u32> {
        env.storage()
            .persistent()
            .get(&Key::TemplateList)
            .unwrap_or(Vec::new(&env))
    }
}

#[cfg(test)]
mod test;
