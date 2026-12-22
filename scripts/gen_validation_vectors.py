#!/usr/bin/env python3
"""Deterministically generate fixtures/validation-vectors.json.

Independent model of the rules in docs/VALIDATION.md, used to check the only
implementation (crates/folder-validation) through the crate itself, the
contract adapters and the JS build. Run `python3
scripts/gen_validation_vectors.py`, or pass `--check` to fail on drift. Output
is stable: no randomness, no timestamps, sorted by (kind, input).

Each vector: {"kind": "folder"|"cid"|"uri"|"template_id", "input": str,
"reason": "ok" | "<ValidationError name>", "expected": "ok" |
"<ContractError name>"}. Template IDs are contract-only, so their reason is the
ContractError name.
"""

import argparse
import json
import sys
from pathlib import Path

OUTPUT = Path(__file__).resolve().parent.parent / "fixtures" / "validation-vectors.json"

FOLDER_SUFFIX = ".folder"
MIN_FOLDER_LABEL_LEN = 3
MAX_FOLDER_NAME_LEN = 64
CIDV0_LEN = 46
MIN_IPFS_CID_LEN = 46
MAX_IPFS_CID_LEN = 128
METADATA_URI_SCHEME = "ipfs://"
MAX_METADATA_URI_LEN = 256

BASE58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"
BASE32_LOWER = "abcdefghijklmnopqrstuvwxyz234567"
PATH_BYTES = set(
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789._~/-"
)

# Well-formed bases: CIDv1 (base32, 59 chars) and CIDv0 (46 chars).
CIDV1 = "bafkreibm6jg3ux5qumhcn2b3flc3tyu6dmlb4xa7u5bf44yegnrjhc4yeq"
CIDV0 = "QmYwAPJzv5CZsnA625s3Xf2nemtYgPpHdWEz79ojWnPbdG"


def is_label_byte(ch):
    return ("a" <= ch <= "z") or ("0" <= ch <= "9") or ch == "-"


def check_folder(s):
    if len(s.encode()) > MAX_FOLDER_NAME_LEN:
        return "NameTooLong"
    if not s.endswith(FOLDER_SUFFIX):
        return "NameBadSuffix"
    label = s[: -len(FOLDER_SUFFIX)]
    if len(label.encode()) < MIN_FOLDER_LABEL_LEN:
        return "NameTooShort"
    if not all(is_label_byte(c) for c in label):
        return "NameBadChars"
    if label.startswith("-") or label.endswith("-"):
        return "NameEdgeHyphen"
    if label[2:4] == "--":
        return "NameReservedHyphens"
    if all("0" <= c <= "9" for c in label):
        return "NameAllNumeric"
    return "ok"


def check_cid(s):
    size = len(s.encode())
    if s.startswith("Qm"):
        size_ok, alphabet = size == CIDV0_LEN, BASE58
    elif s.startswith("ba"):
        size_ok, alphabet = MIN_IPFS_CID_LEN <= size <= MAX_IPFS_CID_LEN, BASE32_LOWER
    else:
        return "CidBadPrefix"
    if not size_ok:
        return "CidBadLength"
    return "ok" if all(c in alphabet for c in s) else "CidBadChars"


def check_uri(s):
    if len(s.encode()) > MAX_METADATA_URI_LEN:
        return "UriTooLong"
    if not s.startswith(METADATA_URI_SCHEME):
        return "UriBadScheme"
    cid, slash, path = s[len(METADATA_URI_SCHEME) :].partition("/")
    if check_cid(cid) != "ok":
        return "UriBadCid"
    return "ok" if all(c in PATH_BYTES for c in slash + path) else "UriBadPath"


def check_template_id(s):
    return "ok" if int(s) != 0 else "InvalidTemplateID"


CHECKS = {
    "folder": check_folder,
    "cid": check_cid,
    "uri": check_uri,
    "template_id": check_template_id,
}

# ValidationError -> ContractError, as in src/validation.rs.
CONTRACT_ERRORS = {
    "ok": "ok",
    "NameTooLong": "FolderNameTooLong",
    "NameBadSuffix": "InvalidFolderName",
    "NameTooShort": "FolderNameTooShort",
    "NameBadChars": "FolderNameBadChars",
    "NameEdgeHyphen": "FolderNameBadHyphen",
    "NameReservedHyphens": "InvalidFolderName",
    "NameAllNumeric": "InvalidFolderName",
    "CidBadPrefix": "CidBadPrefix",
    "CidBadLength": "InvalidCID",
    "CidBadChars": "InvalidCID",
    "UriTooLong": "InvalidMetadataURI",
    "UriBadScheme": "InvalidMetadataURI",
    "UriBadCid": "InvalidMetadataURI",
    "UriBadPath": "InvalidMetadataURI",
    "InvalidTemplateID": "InvalidTemplateID",
}


def every_ascii(template):
    """One input per ASCII byte, to pin the exact alphabets."""
    return [template.replace("?", chr(c)) for c in range(128)]


URI = METADATA_URI_SCHEME + CIDV1

INPUTS = {
    "folder": [
        "",
        ".folder",
        "a.folder",
        "ab.folder",
        "abc.folder",
        "alice",
        "alice.fold",
        "alice.Folder",
        "alice.folder ",
        "alice.folder.folder",
        "a.b.folder",
        "Bad_Name.folder",
        "-abc.folder",
        "abc-.folder",
        "---.folder",
        "a-b.folder",
        "a-b-c.folder",
        "ab--c.folder",
        "ab-.folder",
        "ab--.folder",
        "a--b.folder",
        "abc--d.folder",
        "xn--abc.folder",
        "007.folder",
        "0-7.folder",
        "agent007.folder",
        "jane-doe-2.folder",
        "\u00e9t\u00e9.folder",
        "\u00e9a.folder",
        # Total length boundary: 64 bytes accepted, 65 rejected.
        "a" * 57 + FOLDER_SUFFIX,
        "a" * 58 + FOLDER_SUFFIX,
        "a" * 65,
        "a" * 300,
        *every_ascii("a?c.folder"),
    ],
    "cid": [
        "",
        "Q",
        "Qm",
        "b",
        "ba",
        "bafy",
        "short",
        "not-a-cid",
        "bafy_not_a_cid",
        CIDV0,
        CIDV0[:-1],
        CIDV0 + "a",
        CIDV0.lower(),
        CIDV1,
        CIDV1.upper(),
        "f" + CIDV1[1:],
        " " + CIDV1,
        CIDV1 + " ",
        # CIDv1 length boundaries: 46-128 bytes.
        "ba" + "a" * 43,
        "ba" + "a" * 44,
        "ba" + "a" * 126,
        "ba" + "a" * 127,
        "ba" + "a" * 300,
        "Qm" + "a" * 300,
        "x" * 300,
        CIDV1[:-2] + "\u00e9",
        *every_ascii(CIDV0[:-1] + "?"),
        *every_ascii(CIDV1[:-1] + "?"),
    ],
    "uri": [
        "",
        METADATA_URI_SCHEME,
        METADATA_URI_SCHEME + "/",
        METADATA_URI_SCHEME + "bafy_not_a_cid",
        METADATA_URI_SCHEME + "/" + CIDV1,
        METADATA_URI_SCHEME + CIDV0,
        METADATA_URI_SCHEME + CIDV0 + "/1.json",
        URI,
        URI + "/",
        URI + "//",
        URI + "/templates/1.json",
        URI + "/../x",
        URI + "/a b",
        URI + "/%20",
        URI + "/\u00e9",
        URI + "?q=1",
        URI + "#top",
        CIDV1,
        "ipfs:/" + CIDV1,
        "IPFS://" + CIDV1,
        "https://" + CIDV1,
        # Total length boundary: 256 bytes accepted, 257 rejected.
        (URI + "/").ljust(MAX_METADATA_URI_LEN, "a"),
        (URI + "/").ljust(MAX_METADATA_URI_LEN + 1, "a"),
        "a" * 600,
        *every_ascii(URI + "/?"),
    ],
    "template_id": ["0", "1", "17", "4294967295"],
}


def build_vectors():
    vectors = []
    for kind in sorted(INPUTS):
        for value in sorted(set(INPUTS[kind])):
            reason = CHECKS[kind](value)
            vectors.append(
                {
                    "kind": kind,
                    "input": value,
                    "reason": reason,
                    "expected": CONTRACT_ERRORS[reason],
                }
            )
    return vectors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the file is stale")
    args = parser.parse_args()
    rendered = json.dumps(build_vectors(), indent=2) + "\n"
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != rendered:
            print(f"error: {OUTPUT} is stale; run {Path(__file__).name}", file=sys.stderr)
            return 1
        return 0
    OUTPUT.parent.mkdir(exist_ok=True)
    OUTPUT.write_text(rendered, encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
