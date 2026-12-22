//! Kani proof harnesses. Run with `cargo kani -p folder-validation`.

use super::*;

/// Folder-name inputs are bounded to 16 bytes (label up to 9 bytes).
const NAME_BOUND: usize = 16;
/// CID inputs are bounded to 48 bytes, which covers the full CIDv0 length (46)
/// and the shortest CIDv1 lengths.
const CID_BOUND: usize = 48;
/// Metadata URI inputs are bounded to 24 bytes (panic-freedom only).
const URI_BOUND: usize = 24;

fn any_slice<const N: usize>(buf: &[u8; N]) -> &[u8] {
    let len: usize = kani::any();
    kani::assume(len <= N);
    &buf[..len]
}

#[kani::proof]
#[kani::unwind(18)]
fn folder_name_never_panics_and_matches_grammar() {
    let buf: [u8; NAME_BOUND] = kani::any();
    let name = any_slice(&buf);
    if validate_folder_name(name).is_ok() {
        let n = name.len();
        assert!(n >= MIN_FOLDER_LABEL_LEN + FOLDER_SUFFIX.len());
        assert!(n <= MAX_FOLDER_NAME_LEN);
        assert!(&name[n - FOLDER_SUFFIX.len()..] == FOLDER_SUFFIX);
        let label = &name[..n - FOLDER_SUFFIX.len()];
        let mut all_digits = true;
        let mut i = 0;
        while i < label.len() {
            let b = label[i];
            assert!(b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            all_digits &= b.is_ascii_digit();
            i += 1;
        }
        assert!(!all_digits);
        // Label edges are never hyphens.
        assert!(label[0] != b'-');
        assert!(label[label.len() - 1] != b'-');
        // No IDNA A-label shape.
        assert!(label.len() < 4 || label[2] != b'-' || label[3] != b'-');
    }
}

#[kani::proof]
#[kani::unwind(50)]
fn cid_never_panics_and_has_valid_shape() {
    let buf: [u8; CID_BOUND] = kani::any();
    let cid = any_slice(&buf);
    if validate_cid(cid).is_ok() {
        let n = cid.len();
        if cid[0] == b'Q' {
            assert!(cid[1] == b'm');
            assert!(n == CIDV0_LEN);
            let mut i = 0;
            while i < n {
                assert!(is_base58_byte(cid[i]));
                i += 1;
            }
        } else {
            assert!(cid[0] == b'b' && cid[1] == b'a');
            assert!(n >= MIN_IPFS_CID_LEN && n <= MAX_IPFS_CID_LEN);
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
    let uri = any_slice(&buf);
    if validate_metadata_uri(uri).is_ok() {
        assert!(uri.starts_with(METADATA_URI_SCHEME));
    }
}
