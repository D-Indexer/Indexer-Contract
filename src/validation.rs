use soroban_sdk::{xdr::ToXdr, Env, String, Symbol};

use crate::constants::{
    FOLDER_SUFFIX, MAX_FOLDER_NAME_LEN, MAX_RECORD_KEY_LEN, MAX_RECORD_VALUE_LEN,
    MIN_FOLDER_LABEL_LEN,
};
use crate::errors::ContractError;
use crate::validation_core;

fn all_bytes(bytes: &soroban_sdk::Bytes, pred: fn(u8) -> bool) -> bool {
    for byte in bytes.iter() {
        if !pred(byte) {
            return false;
        }
    }
    true
}

fn is_label_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
}

/// Validates a Folder name: `<label>.folder`, where the label is at least
/// `MIN_FOLDER_LABEL_LEN` bytes of `[a-z0-9-]` and does not start or end with
/// a hyphen. The whole name is at most `MAX_FOLDER_NAME_LEN` bytes.
pub fn require_valid_folder_name(folder_name: &String) -> Result<(), ContractError> {
    let bytes = folder_name.to_bytes();
    let len = bytes.len();
    let suffix_len = FOLDER_SUFFIX.len() as u32;
    if len > MAX_FOLDER_NAME_LEN || len < MIN_FOLDER_LABEL_LEN + suffix_len {
        return Err(ContractError::InvalidFolderName);
    }
    let mut suffix_matches = true;
    let mut i = 0u32;
    while i < suffix_len {
        let j = len.saturating_sub(suffix_len).saturating_add(i);
        if bytes.get(j) != Some(FOLDER_SUFFIX[i as usize]) {
            suffix_matches = false;
            break;
        }
        i += 1;
    }
    if !suffix_matches {
        return Err(ContractError::InvalidFolderName);
    }
    let label = bytes.slice(0..len - suffix_len);
    if !all_bytes(&label, is_label_byte) {
        return Err(ContractError::FolderNameBadChars);
    }
    if label.get(0) == Some(b'-') || label.get(label.len() - 1) == Some(b'-') {
        return Err(ContractError::FolderNameBadHyphen);
    }
    Ok(())
}

/// Validates an IPFS CID (CIDv0 or base32 CIDv1) before it is anchored on-chain.
pub fn require_valid_ipfs_cid(ipfs_cid: &String) -> Result<(), ContractError> {
    if is_valid_cid_string(ipfs_cid) {
        Ok(())
    } else {
        Err(ContractError::InvalidCID)
    }
}

fn is_valid_cid_string(ipfs_cid: &String) -> bool {
    let bytes = ipfs_cid.to_bytes();
    let mut buf = [0u8; 160];
    let len = bytes.len() as usize;
    if len > buf.len() {
        return false;
    }
    let mut n = 0usize;
    for b in bytes.iter() {
        if n < buf.len() {
            buf[n] = b;
            n += 1;
        }
    }
    validation_core::is_valid_cid(&buf[..n])
}

/// Validates a template metadata URI: `ipfs://<cid>` optionally followed by
/// `/<path>` made of URL-safe characters, at most `MAX_METADATA_URI_LEN` bytes.
pub fn require_valid_metadata_uri(metadata_uri: &String) -> Result<(), ContractError> {
    let bytes = metadata_uri.to_bytes();
    let mut buf = [0u8; 512];
    let len = bytes.len() as usize;
    if len > buf.len() {
        return Err(ContractError::InvalidMetadataURI);
    }
    let mut n = 0usize;
    for b in bytes.iter() {
        if n < buf.len() {
            buf[n] = b;
            n += 1;
        }
    }
    if validation_core::is_valid_metadata_uri(&buf[..n]) {
        Ok(())
    } else {
        Err(ContractError::InvalidMetadataURI)
    }
}

/// Validates template IDs exposed through the public API.
pub fn require_valid_template_id(template_id: u32) -> Result<(), ContractError> {
    if template_id == 0 {
        Err(ContractError::InvalidTemplateID)
    } else {
        Ok(())
    }
}

fn is_record_key_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
}

/// Validates a record key: `[a-z0-9_]{1,16}`.
pub fn require_valid_record_key(env: &Env, key: &Symbol) -> Result<(), ContractError> {
    let xdr = key.clone().to_xdr(env);
    if xdr.len() < 8 {
        return Err(ContractError::InvalidRecordKey);
    }
    let mut len: u32 = 0;
    for byte in xdr.slice(4..8).iter() {
        len = (len << 8) | byte as u32;
    }
    if len == 0 || len > MAX_RECORD_KEY_LEN || 8 + len > xdr.len() {
        return Err(ContractError::InvalidRecordKey);
    }
    if !all_bytes(&xdr.slice(8..8 + len), is_record_key_byte) {
        return Err(ContractError::InvalidRecordKey);
    }
    Ok(())
}

/// Validates a record key supplied as a Soroban `String`.
pub fn require_valid_record_key_string(key: &String) -> Result<(), ContractError> {
    let bytes = key.to_bytes();
    let len = bytes.len();
    if len == 0 || len > MAX_RECORD_KEY_LEN || !all_bytes(&bytes, is_record_key_byte) {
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
