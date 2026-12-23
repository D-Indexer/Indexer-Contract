//! Pure byte-slice validators. They have no Soroban dependencies so they can
//! be verified with Kani (`cargo kani`); `validation.rs` holds thin adapters
//! that copy contract `String`s into a buffer and call these functions.

use crate::constants::{
    CIDV0_LEN, FOLDER_SUFFIX, MAX_FOLDER_NAME_LEN, MAX_IPFS_CID_LEN, MAX_METADATA_URI_LEN,
    METADATA_URI_SCHEME, MIN_FOLDER_LABEL_LEN, MIN_IPFS_CID_LEN,
};

/// Byte-class lookup tables. Each table is a single 256-byte `const` array so
/// the predicates below compile to one indexed load instead of a chain of
/// range comparisons, and so no per-call-site monomorphisation is generated.
const fn build_table(classes: &[(u8, u8)]) -> [bool; 256] {
    let mut table = [false; 256];
    let mut i = 0;
    while i < classes.len() {
        let (lo, hi) = classes[i];
        let mut b = lo as usize;
        while b <= hi as usize {
            table[b] = true;
            b += 1;
        }
        i += 1;
    }
    table
}

/// `[a-z0-9-]`.
const LABEL_TABLE: [bool; 256] = build_table(&[(b'-', b'-'), (b'0', b'9'), (b'a', b'z')]);

/// base58btc alphabet used by CIDv0 (no `0`, `O`, `I`, `l`).
const BASE58_TABLE: [bool; 256] = build_table(&[
    (b'1', b'9'),
    (b'A', b'H'),
    (b'J', b'N'),
    (b'P', b'Z'),
    (b'a', b'k'),
    (b'm', b'z'),
]);

/// RFC 4648 lowercase base32 alphabet used by CIDv1 multibase prefix `b`.
const BASE32_LOWER_TABLE: [bool; 256] = build_table(&[(b'2', b'7'), (b'a', b'z')]);

/// URL-safe path characters: `[A-Za-z0-9-_.~/]`.
const PATH_TABLE: [bool; 256] = build_table(&[
    (b'-', b'.'),
    (b'0', b'9'),
    (b'A', b'Z'),
    (b'_', b'_'),
    (b'a', b'z'),
    (b'~', b'~'),
    (b'/', b'/'),
]);

pub fn is_label_byte(byte: u8) -> bool {
    LABEL_TABLE[byte as usize]
}

/// base58btc alphabet used by CIDv0 (no `0`, `O`, `I`, `l`).
pub fn is_base58_byte(byte: u8) -> bool {
    BASE58_TABLE[byte as usize]
}

/// RFC 4648 lowercase base32 alphabet used by CIDv1 multibase prefix `b`.
pub fn is_base32_lower_byte(byte: u8) -> bool {
    BASE32_LOWER_TABLE[byte as usize]
}

fn is_path_byte(byte: u8) -> bool {
    PATH_TABLE[byte as usize]
}

/// Checks the textual shape of a CIDv0 (`Qm` + base58btc, 46 chars) or a
/// base32 CIDv1 (`ba` + lowercase base32, 46–128 chars).
pub fn is_valid_cid(bytes: &[u8]) -> bool {
    let len = bytes.len();
    if bytes.starts_with(b"Qm") {
        return len == CIDV0_LEN as usize && all_bytes_in(bytes, &BASE58_TABLE);
    }
    if bytes.starts_with(b"ba") {
        return len >= MIN_IPFS_CID_LEN as usize
            && len <= MAX_IPFS_CID_LEN as usize
            && all_bytes_in(bytes, &BASE32_LOWER_TABLE);
    }
    false
}

/// Non-generic helper shared by every validator: checks that each byte of
/// `bytes` is set in `table`. Keeping it non-generic avoids duplicating the
/// loop body for each predicate.
fn all_bytes_in(bytes: &[u8], table: &[bool; 256]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        if !table[bytes[i] as usize] {
            return false;
        }
        i += 1;
    }
    true
}

/// `<label>.folder`, where the label is at least `MIN_FOLDER_LABEL_LEN` bytes
/// of `[a-z0-9-]` and does not start or end with a hyphen. The whole name is
/// at most `MAX_FOLDER_NAME_LEN` bytes.
pub fn is_valid_folder_name(bytes: &[u8]) -> bool {
    let len = bytes.len();
    let suffix_len = FOLDER_SUFFIX.len();
    if len > MAX_FOLDER_NAME_LEN as usize
        || len < MIN_FOLDER_LABEL_LEN as usize + suffix_len
        || !bytes.ends_with(FOLDER_SUFFIX)
    {
        return false;
    }
    let label = &bytes[..len - suffix_len];
    all_bytes_in(label, &LABEL_TABLE)
        && label.first() != Some(&b'-')
        && label.last() != Some(&b'-')
}

/// `ipfs://<cid>` optionally followed by `/<path>` made of URL-safe
/// characters, at most `MAX_METADATA_URI_LEN` bytes.
pub fn is_valid_metadata_uri(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_METADATA_URI_LEN as usize || !bytes.starts_with(METADATA_URI_SCHEME) {
        return false;
    }
    let rest = &bytes[METADATA_URI_SCHEME.len()..];
    let (cid, path) = match rest.iter().position(|&b| b == b'/') {
        Some(end) => rest.split_at(end),
        None => (rest, &[][..]),
    };
    is_valid_cid(cid) && all_bytes_in(path, &PATH_TABLE)
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// Folder-name inputs are bounded to 16 bytes (label up to 9 bytes).
    const NAME_BOUND: usize = 16;
    /// CID inputs are bounded to 48 bytes, which covers the full CIDv0 length
    /// (46) and the shortest CIDv1 lengths.
    const CID_BOUND: usize = 48;
    /// Metadata URI inputs are bounded to 24 bytes (panic-freedom only).
    const URI_BOUND: usize = 24;

    fn any_slice(buf: &[u8]) -> &[u8] {
        let len: usize = kani::any();
        kani::assume(len <= buf.len());
        &buf[..len]
    }

    #[kani::proof]
    #[kani::unwind(18)]
    fn folder_name_never_panics_and_matches_grammar() {
        let buf: [u8; NAME_BOUND] = kani::any();
        let name = any_slice(&buf[..]);
        if is_valid_folder_name(name) {
            let n = name.len();
            assert!(n >= MIN_FOLDER_LABEL_LEN as usize + FOLDER_SUFFIX.len());
            assert!(n <= MAX_FOLDER_NAME_LEN as usize);
            assert!(&name[n - FOLDER_SUFFIX.len()..] == FOLDER_SUFFIX);
            let label = &name[..n - FOLDER_SUFFIX.len()];
            let mut i = 0;
            while i < label.len() {
                let b = label[i];
                assert!(b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                i += 1;
            }
            // Label edges are never hyphens.
            assert!(label[0] != b'-');
            assert!(label[label.len() - 1] != b'-');
        }
    }

    #[kani::proof]
    #[kani::unwind(50)]
    fn cid_never_panics_and_has_valid_shape() {
        let buf: [u8; CID_BOUND] = kani::any();
        let cid = any_slice(&buf[..]);
        if is_valid_cid(cid) {
            let n = cid.len();
            if cid[0] == b'Q' {
                assert!(cid[1] == b'm');
                assert!(n == CIDV0_LEN as usize);
                let mut i = 0;
                while i < n {
                    assert!(is_base58_byte(cid[i]));
                    i += 1;
                }
            } else {
                assert!(cid[0] == b'b' && cid[1] == b'a');
                assert!(n >= MIN_IPFS_CID_LEN as usize && n <= MAX_IPFS_CID_LEN as usize);
                let mut i = 0;
                while i < n {
                    assert!(is_base32_lower_byte(cid[i]));
                    i += 1;
                }
            }
        }
    }

    #[kani::proof]
    #[kani::unwind(26)]
    fn metadata_uri_never_panics() {
        let buf: [u8; URI_BOUND] = kani::any();
        let uri = any_slice(&buf[..]);
        if is_valid_metadata_uri(uri) {
            assert!(uri.starts_with(METADATA_URI_SCHEME));
        }
    }
}
