//! Shared, dependency-free validation rules for Folder names, IPFS CIDs and
//! template metadata URIs.
//!
//! This crate is the only implementation of these rules. The Soroban contract
//! (`src/validation.rs`), the backend and, through `folder-validation-js`, the
//! frontend all call it. It is `no_std`, never allocates, and operates on
//! `&[u8]` so it can run anywhere. The rules are documented in
//! `docs/VALIDATION.md`, pinned by `fixtures/validation-vectors.json` and
//! verified with Kani (`cargo kani -p folder-validation`).

#![no_std]

/// Required Folder name suffix.
pub const FOLDER_SUFFIX: &[u8] = b".folder";
/// Minimum length of the label before `.folder` (e.g. `bob` in `bob.folder`).
pub const MIN_FOLDER_LABEL_LEN: usize = 3;
/// Maximum accepted Folder name length, suffix included.
pub const MAX_FOLDER_NAME_LEN: usize = 64;
/// Exact length of a CIDv0 (`Qm...`, base58btc sha2-256).
pub const CIDV0_LEN: usize = 46;
/// Minimum accepted IPFS CID length.
pub const MIN_IPFS_CID_LEN: usize = 46;
/// Maximum accepted IPFS CID length.
pub const MAX_IPFS_CID_LEN: usize = 128;
/// Required template metadata URI scheme.
pub const METADATA_URI_SCHEME: &[u8] = b"ipfs://";
/// Maximum accepted template metadata URI length.
pub const MAX_METADATA_URI_LEN: usize = 256;

/// Why an input was rejected. When several rules are broken, the first one
/// checked is reported; the order is part of the conformance vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    /// The Folder name is longer than `MAX_FOLDER_NAME_LEN`.
    NameTooLong,
    /// The Folder name does not end with `.folder`.
    NameBadSuffix,
    /// The label is shorter than `MIN_FOLDER_LABEL_LEN`.
    NameTooShort,
    /// The label has a byte outside `[a-z0-9-]`.
    NameBadChars,
    /// The label starts or ends with a hyphen.
    NameEdgeHyphen,
    /// The label has hyphens as both its 3rd and 4th bytes (`xn--`, `ab--c`).
    NameReservedHyphens,
    /// The label is all digits.
    NameAllNumeric,
    /// The CID starts with neither `Qm` nor `ba`.
    CidBadPrefix,
    /// The CID length is wrong for its version.
    CidBadLength,
    /// The CID has a byte outside its base58btc or base32 alphabet.
    CidBadChars,
    /// The metadata URI is longer than `MAX_METADATA_URI_LEN`.
    UriTooLong,
    /// The metadata URI does not start with `ipfs://`.
    UriBadScheme,
    /// The CID inside the metadata URI is invalid.
    UriBadCid,
    /// The metadata URI path has a byte outside `[A-Za-z0-9._~/-]`.
    UriBadPath,
}

impl ValidationError {
    /// Stable identifier, used by the JS bindings and the conformance vectors.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NameTooLong => "NameTooLong",
            Self::NameBadSuffix => "NameBadSuffix",
            Self::NameTooShort => "NameTooShort",
            Self::NameBadChars => "NameBadChars",
            Self::NameEdgeHyphen => "NameEdgeHyphen",
            Self::NameReservedHyphens => "NameReservedHyphens",
            Self::NameAllNumeric => "NameAllNumeric",
            Self::CidBadPrefix => "CidBadPrefix",
            Self::CidBadLength => "CidBadLength",
            Self::CidBadChars => "CidBadChars",
            Self::UriTooLong => "UriTooLong",
            Self::UriBadScheme => "UriBadScheme",
            Self::UriBadCid => "UriBadCid",
            Self::UriBadPath => "UriBadPath",
        }
    }
}

fn is_label_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
}

/// base58btc alphabet used by CIDv0 (no `0`, `O`, `I`, `l`).
fn is_base58_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() && !matches!(byte, b'0' | b'O' | b'I' | b'l')
}

/// RFC 4648 lowercase base32 alphabet used by CIDv1 multibase prefix `b`.
fn is_base32_lower_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte)
}

fn is_path_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/')
}

/// Validates a Folder name: `<label>.folder`, at most `MAX_FOLDER_NAME_LEN`
/// bytes in total. The label is at least `MIN_FOLDER_LABEL_LEN` bytes of
/// `[a-z0-9-]`, does not start or end with a hyphen, does not have hyphens as
/// both its 3rd and 4th bytes, and is not all digits.
pub fn validate_folder_name(bytes: &[u8]) -> Result<(), ValidationError> {
    if bytes.len() > MAX_FOLDER_NAME_LEN {
        return Err(ValidationError::NameTooLong);
    }
    let Some(label) = bytes.strip_suffix(FOLDER_SUFFIX) else {
        return Err(ValidationError::NameBadSuffix);
    };
    if label.len() < MIN_FOLDER_LABEL_LEN {
        return Err(ValidationError::NameTooShort);
    }
    if !label.iter().all(|&b| is_label_byte(b)) {
        return Err(ValidationError::NameBadChars);
    }
    if label.starts_with(b"-") || label.ends_with(b"-") {
        return Err(ValidationError::NameEdgeHyphen);
    }
    if label.get(2..4) == Some(b"--") {
        return Err(ValidationError::NameReservedHyphens);
    }
    if label.iter().all(u8::is_ascii_digit) {
        return Err(ValidationError::NameAllNumeric);
    }
    Ok(())
}

/// Checks the textual shape of a CIDv0 (`Qm` + base58btc, 46 chars) or a
/// base32 CIDv1 (`ba` + lowercase base32, 46-128 chars). The multihash is not
/// decoded.
pub fn validate_cid(bytes: &[u8]) -> Result<(), ValidationError> {
    let len = bytes.len();
    let (len_ok, in_alphabet): (bool, fn(u8) -> bool) = if bytes.starts_with(b"Qm") {
        (len == CIDV0_LEN, is_base58_byte)
    } else if bytes.starts_with(b"ba") {
        (
            (MIN_IPFS_CID_LEN..=MAX_IPFS_CID_LEN).contains(&len),
            is_base32_lower_byte,
        )
    } else {
        return Err(ValidationError::CidBadPrefix);
    };
    if !len_ok {
        return Err(ValidationError::CidBadLength);
    }
    if !bytes.iter().all(|&b| in_alphabet(b)) {
        return Err(ValidationError::CidBadChars);
    }
    Ok(())
}

/// Validates a template metadata URI: `ipfs://<cid>` optionally followed by
/// `/<path>` made of URL-safe characters, at most `MAX_METADATA_URI_LEN` bytes.
pub fn validate_metadata_uri(bytes: &[u8]) -> Result<(), ValidationError> {
    if bytes.len() > MAX_METADATA_URI_LEN {
        return Err(ValidationError::UriTooLong);
    }
    let Some(rest) = bytes.strip_prefix(METADATA_URI_SCHEME) else {
        return Err(ValidationError::UriBadScheme);
    };
    let cid_len = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
    let (cid, path) = rest.split_at(cid_len);
    if validate_cid(cid).is_err() {
        return Err(ValidationError::UriBadCid);
    }
    if !path.iter().all(|&b| is_path_byte(b)) {
        return Err(ValidationError::UriBadPath);
    }
    Ok(())
}

#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;
