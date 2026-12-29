//! `wasm-bindgen` bindings exposing the shared validation rules to JS.
//!
//! `isValid*` returns a boolean. `check*` returns `undefined` for valid input,
//! or the `ValidationError` name (e.g. `"NameTooShort"`) that explains why it
//! was rejected.

use folder_validation::{
    validate_cid, validate_folder_name, validate_metadata_uri, ValidationError,
};
use wasm_bindgen::prelude::*;

fn reason(result: Result<(), ValidationError>) -> Option<String> {
    result.err().map(|error| error.as_str().into())
}

/// Returns `true` when `name` is a valid `<label>.folder` Folder name.
#[wasm_bindgen(js_name = isValidFolderName)]
pub fn is_valid_folder_name(name: &str) -> bool {
    validate_folder_name(name.as_bytes()).is_ok()
}

/// Returns `true` when `cid` is a valid CIDv0 or base32 CIDv1.
#[wasm_bindgen(js_name = isValidCid)]
pub fn is_valid_cid(cid: &str) -> bool {
    validate_cid(cid.as_bytes()).is_ok()
}

/// Returns `true` when `uri` is a valid `ipfs://<cid>[/<path>]` metadata URI.
#[wasm_bindgen(js_name = isValidMetadataUri)]
pub fn is_valid_metadata_uri(uri: &str) -> bool {
    validate_metadata_uri(uri.as_bytes()).is_ok()
}

/// Returns why `name` is not a valid Folder name, or `undefined`.
#[wasm_bindgen(js_name = checkFolderName)]
pub fn check_folder_name(name: &str) -> Option<String> {
    reason(validate_folder_name(name.as_bytes()))
}

/// Returns why `cid` is not a valid CID, or `undefined`.
#[wasm_bindgen(js_name = checkCid)]
pub fn check_cid(cid: &str) -> Option<String> {
    reason(validate_cid(cid.as_bytes()))
}

/// Returns why `uri` is not a valid metadata URI, or `undefined`.
#[wasm_bindgen(js_name = checkMetadataUri)]
pub fn check_metadata_uri(uri: &str) -> Option<String> {
    reason(validate_metadata_uri(uri.as_bytes()))
}
