//! Soroban adapters for the shared validators.
//!
//! The Folder name, CID and metadata URI rules live in
//! `crates/folder-validation`. This module only copies contract `String`s into
//! a stack buffer and maps each rejection reason to a `ContractError`.
//! Template IDs and folder records are contract-only and validated here.

use folder_validation::{
    validate_cid, validate_folder_name, validate_metadata_uri, ValidationError,
    MAX_FOLDER_NAME_LEN, MAX_IPFS_CID_LEN, MAX_METADATA_URI_LEN,
};
use soroban_sdk::{xdr::ToXdr, Bytes, Env, String, Symbol};

use crate::constants::{MAX_RECORD_KEY_LEN, MAX_RECORD_VALUE_LEN};
use crate::errors::ContractError;

impl From<ValidationError> for ContractError {
    fn from(reason: ValidationError) -> Self {
        match reason {
            ValidationError::NameTooLong => Self::FolderNameTooLong,
            ValidationError::NameTooShort => Self::FolderNameTooShort,
            ValidationError::NameBadChars => Self::FolderNameBadChars,
            ValidationError::NameEdgeHyphen => Self::FolderNameBadHyphen,
            ValidationError::NameBadSuffix
            | ValidationError::NameReservedHyphens
            | ValidationError::NameAllNumeric => Self::InvalidFolderName,
            ValidationError::CidBadPrefix => Self::CidBadPrefix,
            ValidationError::CidBadLength | ValidationError::CidBadChars => Self::InvalidCID,
            ValidationError::UriTooLong
            | ValidationError::UriBadScheme
            | ValidationError::UriBadCid
            | ValidationError::UriBadPath => Self::InvalidMetadataURI,
        }
    }
}

/// One byte more than the longest valid input of any shared validator.
const BUFFER_LEN: usize = MAX_METADATA_URI_LEN + 1;
const _: () = assert!(BUFFER_LEN > MAX_FOLDER_NAME_LEN && BUFFER_LEN > MAX_IPFS_CID_LEN);

/// Runs a shared validator on a contract `String` without allocating. Longer
/// inputs are cut to `BUFFER_LEN` bytes, which every validator still sees as
/// too long, with the same prefix.
fn validate(
    value: &String,
    validator: fn(&[u8]) -> Result<(), ValidationError>,
) -> Result<(), ContractError> {
    let mut buf = [0u8; BUFFER_LEN];
    let bytes = value.to_bytes();
    let len = bytes.len().min(BUFFER_LEN as u32);
    // `len` is at most `BUFFER_LEN`, so the slice always exists; `get_mut`
    // avoids a panic path.
    let slice = buf.get_mut(..len as usize).unwrap_or_default();
    bytes.slice(..len).copy_into_slice(slice);
    Ok(validator(slice)?)
}

/// Validates a Folder name (`<label>.folder`).
pub fn require_valid_folder_name(folder_name: &String) -> Result<(), ContractError> {
    validate(folder_name, validate_folder_name)
}

/// Validates an IPFS CID (CIDv0 or base32 CIDv1) before it is anchored on-chain.
pub fn require_valid_ipfs_cid(ipfs_cid: &String) -> Result<(), ContractError> {
    validate(ipfs_cid, validate_cid)
}

/// Validates a template metadata URI (`ipfs://<cid>[/<path>]`).
pub fn require_valid_metadata_uri(metadata_uri: &String) -> Result<(), ContractError> {
    validate(metadata_uri, validate_metadata_uri)
}

/// Validates template IDs exposed through the public API.
pub fn require_valid_template_id(template_id: u32) -> Result<(), ContractError> {
    if template_id == 0 {
        Err(ContractError::InvalidTemplateID)
    } else {
        Ok(())
    }
}

fn all_bytes(bytes: &Bytes, pred: fn(u8) -> bool) -> bool {
    bytes.iter().all(pred)
}

fn is_record_key_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
}

/// Validates a record key: `[a-z0-9_]{1,16}`. The documented allowlist keys
/// (see `docs/STORAGE.md`) all match this pattern.
pub fn require_valid_record_key(env: &Env, key: &Symbol) -> Result<(), ContractError> {
    // ScVal XDR of a symbol: 4-byte type tag, 4-byte big-endian length, then the characters.
    let xdr = key.clone().to_xdr(env);
    if xdr.len() < 8 {
        return Err(ContractError::InvalidRecordKey);
    }
    let mut len: u32 = 0;
    for byte in xdr.slice(4..8).iter() {
        len = (len << 8) | byte as u32;
    }
    let end = len.saturating_add(8);
    if len == 0 || len > MAX_RECORD_KEY_LEN || end > xdr.len() {
        return Err(ContractError::InvalidRecordKey);
    }
    if !all_bytes(&xdr.slice(8..end), is_record_key_byte) {
        return Err(ContractError::InvalidRecordKey);
    }
    Ok(())
}

/// Validates a record value: 1 to 256 bytes of printable ASCII.
pub fn require_valid_record_value(value: &String) -> Result<(), ContractError> {
    let bytes = value.to_bytes();
    let len = bytes.len();
    if len == 0 || len > MAX_RECORD_VALUE_LEN || !all_bytes(&bytes, |b| (0x20..=0x7e).contains(&b))
    {
        return Err(ContractError::InvalidRecordValue);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;

    /// Every conformance vector gives the expected `ContractError`, or `ok`.
    #[test]
    fn conformance_vectors() {
        let env = Env::default();
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/validation-vectors.json")).unwrap();
        let vectors = vectors.as_array().unwrap();
        assert!(!vectors.is_empty());
        for vector in vectors {
            let input = vector["input"].as_str().unwrap();
            let value = String::from_str(&env, input);
            let result = match vector["kind"].as_str().unwrap() {
                "folder" => require_valid_folder_name(&value),
                "cid" => require_valid_ipfs_cid(&value),
                "uri" => require_valid_metadata_uri(&value),
                "template_id" => require_valid_template_id(input.parse().unwrap()),
                other => panic!("unknown vector kind {other}"),
            };
            let actual = match result {
                Ok(()) => std::string::String::from("ok"),
                Err(error) => std::format!("{error:?}"),
            };
            assert_eq!(actual, vector["expected"].as_str().unwrap(), "{vector}");
        }
    }
}
