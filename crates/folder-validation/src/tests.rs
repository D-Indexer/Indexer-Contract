extern crate std;

use super::*;
use std::string::String;

/// Every conformance vector gives the expected reason, or `ok`.
#[test]
fn conformance_vectors() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/validation-vectors.json")).unwrap();
    let mut checked = 0;
    for vector in vectors.as_array().unwrap() {
        let input = vector["input"].as_str().unwrap();
        let result = match vector["kind"].as_str().unwrap() {
            "folder" => validate_folder_name(input.as_bytes()),
            "cid" => validate_cid(input.as_bytes()),
            "uri" => validate_metadata_uri(input.as_bytes()),
            // Template IDs are integers, checked by the contract only.
            "template_id" => continue,
            other => panic!("unknown vector kind {other}"),
        };
        let actual = result.map_or_else(ValidationError::as_str, |()| "ok");
        assert_eq!(actual, vector["reason"].as_str().unwrap(), "{vector}");
        checked += 1;
    }
    assert!(checked > 0, "no vectors were checked");
}

/// Inputs that are not UTF-8 cannot be written as JSON vectors.
#[test]
fn non_utf8_bytes_are_rejected() {
    assert_eq!(
        validate_folder_name(b"ab\xff.folder"),
        Err(ValidationError::NameBadChars)
    );
    let mut cid = [b'a'; 59];
    cid[0] = b'b';
    assert_eq!(validate_cid(&cid), Ok(()));
    cid[58] = 0xff;
    assert_eq!(validate_cid(&cid), Err(ValidationError::CidBadChars));
}

/// The vectors reach every rejection reason, so a new one needs a vector.
#[test]
fn vectors_cover_every_reason() {
    let json: String = include_str!("../../../fixtures/validation-vectors.json").into();
    for reason in [
        ValidationError::NameTooLong,
        ValidationError::NameBadSuffix,
        ValidationError::NameTooShort,
        ValidationError::NameBadChars,
        ValidationError::NameEdgeHyphen,
        ValidationError::NameReservedHyphens,
        ValidationError::NameAllNumeric,
        ValidationError::CidBadPrefix,
        ValidationError::CidBadLength,
        ValidationError::CidBadChars,
        ValidationError::UriTooLong,
        ValidationError::UriBadScheme,
        ValidationError::UriBadCid,
        ValidationError::UriBadPath,
    ] {
        let needle = std::format!("\"reason\": \"{}\"", reason.as_str());
        assert!(json.contains(&needle), "no vector for {reason:?}");
    }
}
