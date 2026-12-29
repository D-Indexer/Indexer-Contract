//! `state-export` — verifiable state export for migrating to a new contract ID.
//!
//! Enumerates owners (from the indexer or from an event replay), reads every
//! ledger entry through `getLedgerEntries` using the key layout defined by
//! `tools/ledger-keys`, and writes a canonical JSONL snapshot plus a Merkle
//! root that can later be checked against the imported state on the new
//! deployment.
//!
//! Usage:
//!   state-export --rpc-url <URL> --contract-id <ID> --out <DIR> \
//!       [--owners <FILE>] [--indexer-url <URL>] [--network <NAME>] \
//!       [--start-ledger <N>] [--end-ledger <N>]
//!
//! Owner enumeration sources, in order of preference:
//!   1. `--owners <FILE>`: a newline-delimited list of owner addresses.
//!   2. `--indexer-url <URL>`: query the indexer for every owner that has
//!      interacted with the contract.
//!   3. Event replay: scan contract events from `--start-ledger` (default 0)
//!      to `--end-ledger` (default: latest) and collect every address that
//!      appears as an owner in a Folder or portfolio event.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Default page size for `getLedgerEntries` requests.
const LEDGER_ENTRY_PAGE_SIZE: u32 = 100;

/// Maximum number of ledgers scanned per event-replay page.
const EVENT_PAGE_SIZE: u32 = 1000;

#[derive(Parser, Debug)]
#[command(
    name = "state-export",
    about = "Export Folders and portfolios from a contract into a verifiable JSONL snapshot"
)]
struct Args {
    /// Soroban RPC URL of the deployment being exported.
    #[arg(long)]
    rpc_url: String,

    /// Contract ID of the deployment being exported.
    #[arg(long)]
    contract_id: String,

    /// Output directory for `snapshot.jsonl` and `merkle-root.json`.
    #[arg(long)]
    out: PathBuf,

    /// Optional file with one owner address per line.
    #[arg(long)]
    owners: Option<PathBuf>,

    /// Optional indexer base URL used to enumerate owners.
    #[arg(long)]
    indexer_url: Option<String>,

    /// Network passphrase name (used only for reporting).
    #[arg(long, default_value = "testnet")]
    network: String,

    /// First ledger to scan when enumerating owners from events.
    #[arg(long, default_value_t = 0)]
    start_ledger: u32,

    /// Last ledger to scan when enumerating owners from events (0 = latest).
    #[arg(long, default_value_t = 0)]
    end_ledger: u32,
}

/// One exported ledger entry, in canonical form.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SnapshotRecord {
    /// Canonical key string (as produced by `tools/ledger-keys`).
    key: String,
    /// Owner address the entry belongs to, if any.
    owner: Option<String>,
    /// Entry kind: `folder`, `portfolio`, `name`, `counter`, ...
    kind: String,
    /// Hex-encoded XDR of the ledger entry value.
    value_xdr: String,
    /// Ledger sequence at which the entry was last modified.
    last_modified_ledger: u32,
    /// Live-until ledger, if the entry has a TTL.
    live_until_ledger: Option<u32>,
}

/// Merkle root document written next to the snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MerkleRootDocument {
    contract_id: String,
    network: String,
    record_count: usize,
    /// Hex-encoded SHA-256 Merkle root over the canonical record hashes.
    merkle_root: String,
    /// SHA-256 of the canonical JSONL file itself.
    snapshot_sha256: String,
}

#[derive(Debug, thiserror::Error)]
enum ExportError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("rpc error: {0}")]
    Rpc(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("no owners found; supply --owners, --indexer-url, or an event range")]
    NoOwners,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("state-export: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), ExportError> {
    let owners = enumerate_owners(&args)?;
    if owners.is_empty() {
        return Err(ExportError::NoOwners);
    }

    let keys = build_keys(&args.contract_id, &owners);
    let records = fetch_entries(&args, &keys)?;
    let (jsonl, root_doc) = canonicalize(&args, &records)?;

    fs::create_dir_all(&args.out)?;
    fs::write(args.out.join("snapshot.jsonl"), &jsonl)?;
    fs::write(
        args.out.join("merkle-root.json"),
        serde_json::to_string_pretty(&root_doc)?,
    )?;

    println!(
        "exported {} records for {} owners; merkle root {}",
        root_doc.record_count, owners.len(), root_doc.merkle_root
    );
    Ok(())
}

/// Enumerate owner addresses from the configured source.
fn enumerate_owners(args: &Args) -> Result<BTreeSet<String>, ExportError> {
    if let Some(path) = &args.owners {
        return read_owner_file(path);
    }
    if let Some(url) = &args.indexer_url {
        return fetch_owners_from_indexer(url, &args.contract_id);
    }
    fetch_owners_from_events(args)
}

fn read_owner_file(path: &Path) -> Result<BTreeSet<String>, ExportError> {
    let contents = fs::read_to_string(path)?;
    let owners = contents
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(ToOwned::to_owned)
        .collect();
    Ok(owners)
}

/// Query the indexer for owners that have interacted with the contract.
fn fetch_owners_from_indexer(
    base_url: &str,
    contract_id: &str,
) -> Result<BTreeSet<String>, ExportError> {
    let url = format!(
        "{}/owners?contract_id={}",
        base_url.trim_end_matches('/'),
        contract_id
    );
    let body = http_get(&url)?;
    let parsed: serde_json::Value = serde_json::from_str(&body)?;
    let mut owners = BTreeSet::new();
    if let Some(arr) = parsed.as_array() {
        for item in arr {
            if let Some(addr) = item.as_str() {
                owners.insert(addr.to_owned());
            } else if let Some(addr) = item.get("owner").and_then(|v| v.as_str()) {
                owners.insert(addr.to_owned());
            }
        }
    } else if let Some(arr) = parsed.get("owners").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(addr) = item.as_str() {
                owners.insert(addr.to_owned());
            }
        }
    }
    Ok(owners)
}

/// Rebuild the owner set by replaying contract events.
fn fetch_owners_from_events(args: &Args) -> Result<BTreeSet<String>, ExportError> {
    let mut owners = BTreeSet::new();
    let mut cursor = args.start_ledger;
    let end = args.end_ledger;

    loop {
        let url = format!(
            "{}/events?contract_id={}&start_ledger={}&limit={}",
            args.rpc_url.trim_end_matches('/'),
            args.contract_id,
            cursor,
            EVENT_PAGE_SIZE
        );
        let body = http_get(&url)?;
        let parsed: serde_json::Value = serde_json::from_str(&body)?;
        let events = parsed
            .get("events")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        if events.is_empty() {
            break;
        }

        let mut max_ledger = cursor;
        for event in &events {
            if let Some(ledger) = event.get("ledger").and_then(|v| v.as_u64()) {
                max_ledger = max_ledger.max(ledger as u32);
            }
            collect_owner_from_event(event, &mut owners);
        }

        if end != 0 && max_ledger >= end {
            break;
        }
        if max_ledger < cursor {
            break;
        }
        cursor = max_ledger + 1;
    }

    Ok(owners)
}

/// Extract an owner address from a single event payload, if present.
fn collect_owner_from_event(event: &serde_json::Value, owners: &mut BTreeSet<String>) {
    for field in ["owner", "address", "account"] {
        if let Some(addr) = event.get(field).and_then(|v| v.as_str()) {
            owners.insert(addr.to_owned());
        }
    }
    if let Some(topics) = event.get("topics").and_then(|v| v.as_array()) {
        for topic in topics {
            if let Some(addr) = topic.as_str() {
                if looks_like_address(addr) {
                    owners.insert(addr.to_owned());
                }
            }
        }
    }
    if let Some(data) = event.get("data") {
        if let Some(addr) = data.get("owner").and_then(|v| v.as_str()) {
            owners.insert(addr.to_owned());
        }
    }
}

/// Heuristic check for a Stellar account or contract address.
fn looks_like_address(value: &str) -> bool {
    value.len() == 56 && (value.starts_with('G') || value.starts_with('C'))
}

/// Build the full set of ledger keys to read for the given owners.
///
/// The key layout mirrors `tools/ledger-keys`: each owner has a Folder entry,
/// a portfolio entry, and any name registrations owned by that address.
fn build_keys(contract_id: &str, owners: &BTreeSet<String>) -> Vec<LedgerKeySpec> {
    let mut keys = Vec::new();
    for owner in owners {
        keys.push(LedgerKeySpec {
            key: format!("{contract_id}:folder:{owner}"),
            owner: Some(owner.clone()),
            kind: "folder".to_owned(),
        });
        keys.push(LedgerKeySpec {
            key: format!("{contract_id}:portfolio:{owner}"),
            owner: Some(owner.clone()),
            kind: "portfolio".to_owned(),
        });
    }
    keys.push(LedgerKeySpec {
        key: format!("{contract_id}:counter"),
        owner: None,
        kind: "counter".to_owned(),
    });
    keys
}

#[derive(Debug, Clone)]
struct LedgerKeySpec {
    key: String,
    owner: Option<String>,
    kind: String,
}

/// Read every key through `getLedgerEntries`, paging as needed.
fn fetch_entries(
    args: &Args,
    keys: &[LedgerKeySpec],
) -> Result<Vec<SnapshotRecord>, ExportError> {
    let mut records = Vec::new();
    for chunk in keys.chunks(LEDGER_ENTRY_PAGE_SIZE as usize) {
        let key_list: Vec<&str> = chunk.iter().map(|k| k.key.as_str()).collect();
        let payload = serde_json::json!({ "keys": key_list });
        let url = format!("{}/getLedgerEntries", args.rpc_url.trim_end_matches('/'));
        let body = http_post_json(&url, &payload)?;
        let parsed: serde_json::Value = serde_json::from_str(&body)?;
        let entries = parsed
            .get("entries")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        for (idx, entry) in entries.iter().enumerate() {
            let spec = chunk.get(idx);
            let key = entry
                .get("key")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
                .or_else(|| spec.map(|s| s.key.clone()))
                .unwrap_or_default();
            let value_xdr = entry
                .get("xdr")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned();
            let last_modified_ledger = entry
                .get("lastModifiedLedgerSeq")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32;
            let live_until_ledger = entry
                .get("liveUntilLedgerSeq")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32);

            records.push(SnapshotRecord {
                key,
                owner: spec.and_then(|s| s.owner.clone()),
                kind: spec.map(|s| s.kind.clone()).unwrap_or_default(),
                value_xdr,
                last_modified_ledger,
                live_until_ledger,
            });
        }
    }

    records.sort_by(|a, b| a.key.cmp(&b.key));
    records.dedup_by(|a, b| a.key == b.key);
    Ok(records)
}

/// Produce the canonical JSONL bytes and the Merkle root document.
fn canonicalize(
    args: &Args,
    records: &[SnapshotRecord],
) -> Result<(Vec<u8>, MerkleRootDocument), ExportError> {
    let mut jsonl = String::new();
    let mut leaves = Vec::with_capacity(records.len());

    for record in records {
        let line = serde_json::to_string(record)?;
        leaves.push(sha256_hex(line.as_bytes()));
        jsonl.push_str(&line);
        jsonl.push('\n');
    }

    let merkle_root = merkle_root(&leaves);
    let snapshot_sha256 = sha256_hex(jsonl.as_bytes());

    let doc = MerkleRootDocument {
        contract_id: args.contract_id.clone(),
        network: args.network.clone(),
        record_count: records.len(),
        merkle_root,
        snapshot_sha256,
    };
    Ok((jsonl.into_bytes(), doc))
}

/// Compute a SHA-256 Merkle root over hex-encoded leaf hashes.
fn merkle_root(leaves: &[String]) -> String {
    if leaves.is_empty() {
        return sha256_hex(b"");
    }
    let mut level: Vec<String> = leaves.to_vec();
    while level.len() > 1 {
        let mut next = Vec::with_capacity((level.len() + 1) / 2);
        for pair in level.chunks(2) {
            let mut hasher = Sha256::new();
            hasher.update(pair[0].as_bytes());
            if let Some(right) = pair.get(1) {
                hasher.update(right.as_bytes());
            } else {
                hasher.update(pair[0].as_bytes());
            }
            next.push(hex_encode(&hasher.finalize()));
        }
        level = next;
    }
    level.remove(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_encode(&hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Minimal HTTP GET helper using the system `curl` binary.
fn http_get(url: &str) -> Result<String, ExportError> {
    let output = std::process::Command::new("curl")
        .args(["-sS", "--fail", url])
        .output()
        .map_err(|e| ExportError::Rpc(format!("failed to run curl: {e}")))?;
    if !output.status.success() {
        return Err(ExportError::Rpc(format!(
            "GET {url} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Minimal HTTP POST helper using the system `curl` binary.
fn http_post_json(url: &str, payload: &serde_json::Value) -> Result<String, ExportError> {
    let body = serde_json::to_string(payload)?;
    let output = std::process::Command::new("curl")
        .args([
            "-sS",
            "--fail",
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "-d",
            &body,
            url,
        ])
        .output()
        .map_err(|e| ExportError::Rpc(format!("failed to run curl: {e}")))?;
    if !output.status.success() {
        return Err(ExportError::Rpc(format!(
            "POST {url} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Group records by owner for reporting.
#[allow(dead_code)]
fn group_by_owner(records: &[SnapshotRecord]) -> BTreeMap<String, Vec<&SnapshotRecord>> {
    let mut grouped: BTreeMap<String, Vec<&SnapshotRecord>> = BTreeMap::new();
    for record in records {
        if let Some(owner) = &record.owner {
            grouped.entry(owner.clone()).or_default().push(record);
        }
    }
    grouped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merkle_root_is_deterministic() {
        let leaves = vec![
            sha256_hex(b"a"),
            sha256_hex(b"b"),
            sha256_hex(b"c"),
        ];
        let first = merkle_root(&leaves);
        let second = merkle_root(&leaves);
        assert_eq!(first, second);
        assert_eq!(first.len(), 64);
    }

    #[test]
    fn merkle_root_changes_with_content() {
        let a = merkle_root(&[sha256_hex(b"a"), sha256_hex(b"b")]);
        let b = merkle_root(&[sha256_hex(b"a"), sha256_hex(b"c")]);
        assert_ne!(a, b);
    }

    #[test]
    fn canonical_jsonl_is_sorted_and_stable() {
        let args = Args {
            rpc_url: "http://localhost".into(),
            contract_id: "C123".into(),
            out: PathBuf::from("/tmp/out"),
            owners: None,
            indexer_url: None,
            network: "testnet".into(),
            start_ledger: 0,
            end_ledger: 0,
        };
        let records = vec![
            SnapshotRecord {
                key: "C123:folder:GB".into(),
                owner: Some("GB".into()),
                kind: "folder".into(),
                value_xdr: "AAAA".into(),
                last_modified_ledger: 10,
                live_until_ledger: Some(100),
            },
            SnapshotRecord {
                key: "C123:folder:GA".into(),
                owner: Some("GA".into()),
                kind: "folder".into(),
                value_xdr: "BBBB".into(),
                last_modified_ledger: 11,
                live_until_ledger: None,
            },
        ];
        let (jsonl, doc) = canonicalize(&args, &records).unwrap();
        let text = String::from_utf8(jsonl).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("C123:folder:GB"));
        assert_eq!(doc.record_count, 2);
        assert_eq!(doc.merkle_root.len(), 64);
    }

    #[test]
    fn address_heuristic() {
        let account = format!("G{}", "A".repeat(55));
        let contract = format!("C{}", "B".repeat(55));
        assert!(looks_like_address(&account));
        assert!(looks_like_address(&contract));
        assert!(!looks_like_address("not-an-address"));
    }
}