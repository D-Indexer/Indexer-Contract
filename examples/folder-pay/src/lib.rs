#![no_std]

use soroban_sdk::{contract, contractclient, contracterror, contractimpl, symbol_short, token, Address, Env, String, Vec};

/// Minimal cross-contract interface exposed by the Indexer Folder contract.
#[contractclient(name = "FolderResolverClient")]
pub trait FolderResolver {
    fn resolve(env: Env, folder_name: String) -> Option<Address>;
    fn reverse(env: Env, owner: Address) -> Option<String>;
}

#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FolderPayError {
    NameNotFound = 1,
    OwnerChanged = 2,
    InvalidSplit = 3,
}

#[contract]
pub struct FolderPay;

#[contractimpl]
impl FolderPay {
    /// Pays `amount` of the SAC `token` to the owner of `folder_name`.
    ///
    /// The payer must authorize the transfer; the recipient is resolved through
    /// the Folder contract's `resolve` entry point.
    pub fn pay(
        env: Env,
        resolver: Address,
        token: Address,
        payer: Address,
        folder_name: String,
        amount: i128,
    ) -> Result<Address, FolderPayError> {
        let recipient = FolderResolverClient::new(&env, &resolver)
            .resolve(&folder_name)
            .ok_or(FolderPayError::NameNotFound)?;
        token::Client::new(&env, &token).transfer(&payer, &recipient, &amount);
        Ok(recipient)
    }

    /// Pays a name only when its current owner matches the quoted owner.
    pub fn tip(env: Env, resolver: Address, token: Address, payer: Address, folder_name: String,
              amount: i128, expected_owner: Option<Address>) -> Result<Address, FolderPayError> {
        let recipient = FolderResolverClient::new(&env, &resolver).resolve(&folder_name)
            .ok_or(FolderPayError::NameNotFound)?;
        if let Some(expected) = expected_owner { if expected != recipient { return Err(FolderPayError::OwnerChanged); } }
        token::Client::new(&env, &token).transfer(&payer, &recipient, &amount);
        env.events().publish((symbol_short!("receipt"), recipient.clone()), amount);
        Ok(recipient)
    }

    /// Splits one payment across names. Basis points must total exactly 10,000.
    pub fn split(env: Env, resolver: Address, token: Address, payer: Address,
                 payments: Vec<(String, u32)>, amount: i128) -> Result<(), FolderPayError> {
        let mut total = 0u32;
        for (_, bps) in payments.iter() { total += bps; }
        if total != 10_000 { return Err(FolderPayError::InvalidSplit); }
        for (name, bps) in payments.iter() {
            let owner = FolderResolverClient::new(&env, &resolver).resolve(&name)
                .ok_or(FolderPayError::NameNotFound)?;
            let share = amount * bps as i128 / 10_000;
            token::Client::new(&env, &token).transfer(&payer, &owner, &share);
            env.events().publish((symbol_short!("receipt"), owner), share);
        }
        Ok(())
    }

    /// Resolves a Folder name to its owner without moving funds.
    pub fn resolve(env: Env, resolver: Address, folder_name: String) -> Option<Address> {
        FolderResolverClient::new(&env, &resolver).resolve(&folder_name)
    }

    /// Reverse lookup through the Folder contract.
    pub fn reverse(env: Env, resolver: Address, owner: Address) -> Option<String> {
        FolderResolverClient::new(&env, &resolver).reverse(&owner)
    }
}

#[cfg(test)]
mod test;
