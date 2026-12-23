# Linked Domains

Verifiable links from a Folder to an external domain through `stellar.toml` / DNS proof records.

## Overview

Text records let a Folder owner *claim* a domain (for example `website=alice.dev`), but a claim alone proves nothing about control of that domain. A **linked domain** is a two-sided proof:

1. **On-chain side** — the Folder stores a reserved record key `link.domain` whose value is the canonical form of the domain.
2. **Off-chain side** — the domain publishes a proof record (either a DNS `TXT` record or an entry in `/.well-known/stellar.toml`) that points back to the Folder name and owner address.

The contract cannot fetch HTTP or perform DNS lookups. Verification therefore happens off-chain, but the on-chain side is structured so that any verifier — the reference verifiers in this repository, a wallet, an explorer, or a third-party backend — reaches the same conclusion for the same inputs.

## Reserved record key: `link.domain`

`link.domain` is a reserved record key. It is validated by `src/validation.rs` and must satisfy the canonical domain rules below. A Folder may hold at most one `link.domain` record.

### Canonical value format

The value of a `link.domain` record is a bare domain name in canonical form:

- **Lowercase only.** ASCII letters must be `a-z`. Uppercase input is rejected, not silently folded.
- **IDNA-normalised.** Internationalised domain names must be supplied in their ASCII-compatible (punycode, `xn--`) form, produced by IDNA 2008 / UTS #46 with `UseSTD3ASCIIRules` and `CheckHyphens` enabled. Unicode labels are rejected by the validator; callers normalise before writing.
- **No scheme.** `https://`, `http://`, and any other scheme prefix are rejected.
- **No path, query, fragment, port, or userinfo.** `alice.dev`, `alice.dev/`, `alice.dev:443`, `alice.dev?x=1`, and `user@alice.dev` are all rejected. The value is the host only.
- **No trailing dot.** `alice.dev.` is rejected; the canonical form is `alice.dev`.
- **No leading or trailing whitespace**, and no internal whitespace.
- **At least two labels**, each 1–63 octets, total length at most 253 octets. Labels are separated by `.` and match `[a-z0-9]([a-z0-9-]*[a-z0-9])?` (no leading or trailing hyphen).
- **The final label must not be all-numeric** (it must not look like an IPv4 address).
- **No IP literals.** IPv4 and IPv6 literals are rejected.

Examples:

| Input | Canonical? | Reason |
| --- | --- | --- |
| `alice.dev` | yes | canonical |
| `ALICE.DEV` | no | uppercase |
| `https://alice.dev` | no | scheme |
| `alice.dev/` | no | path |
| `alice.dev:443` | no | port |
| `alice.dev.` | no | trailing dot |
| `bücher.example` | no | Unicode label; normalise to `xn--bcher-kva.example` |
| `xn--bcher-kva.example` | yes | IDNA-normalised form |
| `192.0.2.1` | no | IP literal |

The canonical form is what appears on-chain and what the off-chain proof must match, byte for byte.

## Off-chain proof formats

A domain proves the link by publishing **one** of the following. Both carry the same two fields:

- `FOLDER_NAME` — the Folder name, e.g. `alice.folder`.
- `FOLDER_OWNER` — the Stellar account address (`G...`) that owns the Folder.

### DNS TXT record

Publish a `TXT` record at the reserved subdomain:

```
_stellar-folder.<domain>
```

The record value is a single string with the two fields, separated by a single space, in either order:

```
FOLDER_NAME="alice.folder" FOLDER_OWNER="G..."
```

Rules:

- The record name is `_stellar-folder.` followed by the canonical domain, with no trailing dot in the logical name (the DNS wire format adds it).
- Exactly one `TXT` record at that name must carry the proof. If multiple `TXT` records exist, the verifier selects those that parse as a proof (both fields present) and requires exactly one distinct proof; conflicting proofs are a verification failure.
- Field names are case-sensitive and uppercase. Values are double-quoted. Quotes inside values are not permitted.
- Whitespace between fields is a single ASCII space. Leading and trailing whitespace in the record value is ignored.
- `FOLDER_NAME` must match the Folder name exactly (case-sensitive).
- `FOLDER_OWNER` must match the Folder owner address exactly (case-sensitive, `G...` StrKey form).

### `/.well-known/stellar.toml`

Publish the proof in the domain's `stellar.toml` at `https://<domain>/.well-known/stellar.toml`:

```toml
FOLDER_NAME="alice.folder"
FOLDER_OWNER="G..."
```

Rules:

- The file must be served over HTTPS from the canonical domain, with a valid certificate for that domain. Redirects are followed only within the same origin (same scheme, host, and port); cross-origin redirects are a verification failure.
- The response must be `200 OK` with a `text/plain` or `application/toml` content type.
- `FOLDER_NAME` and `FOLDER_OWNER` are top-level keys. They must appear at most once each; duplicate keys are a verification failure.
- Values are TOML basic strings and must match the Folder name and owner address exactly.
- Other keys in `stellar.toml` (for example `ACCOUNTS`, `CURRENCIES`, `ORG_NAME`) are ignored by the verifier.
- If both a DNS `TXT` proof and a `stellar.toml` proof are present, both must agree. A disagreement is a verification failure.

## Verification algorithm

Given a Folder with a `link.domain` record and a candidate domain `D`:

1. **Read the on-chain record.** Fetch the Folder's `link.domain` record. If absent, the Folder has no linked domain. If present, validate it against the canonical rules; a non-canonical value is a verification failure (it should never have been accepted by the contract).
2. **Normalise the candidate.** Normalise `D` to canonical form using the same rules. If `D` is not canonical, verification fails. If the canonical `D` differs from the on-chain value, verification fails.
3. **Fetch the off-chain proof.** Attempt the DNS `TXT` lookup at `_stellar-folder.<D>` and the HTTPS fetch of `https://<D>/.well-known/stellar.toml`. At least one must succeed.
4. **Parse the proof.** Extract `FOLDER_NAME` and `FOLDER_OWNER`. A malformed proof is a verification failure.
5. **Compare.** `FOLDER_NAME` must equal the Folder name and `FOLDER_OWNER` must equal the Folder owner address. Any mismatch is a verification failure.
6. **Check staleness.** Apply the staleness rules below.
7. **Result.** If all checks pass, the link is verified. Otherwise it is not, and the verifier reports the first failing step.

The verifier must not treat a missing proof as a negative claim about the domain; it only means the link is unverified.

## Staleness rules

A proof is **stale** when it no longer reflects the current on-chain state. The verifier treats a stale proof as a verification failure and reports it distinctly from a mismatch.

A proof is stale if any of the following holds:

- The Folder's `link.domain` record has been removed or changed to a different domain since the proof was published.
- The Folder's owner address has changed (for example after a transfer) and `FOLDER_OWNER` still names the previous owner.
- The proof carries an optional `FOLDER_UPDATED_AT` field (a Unix timestamp in seconds, as a decimal string) that is older than the Folder's last `link.domain` update timestamp recorded on-chain.
- The DNS `TXT` record's TTL has expired and the record can no longer be resolved. Cached proofs must be re-validated after their TTL.

Verifiers should cache proofs no longer than the DNS TTL (or, for `stellar.toml`, no longer than the `Cache-Control: max-age` response header, defaulting to one hour when absent) and must re-run the full algorithm on cache expiry.

## Reference verifiers and fixtures

Reference implementations live alongside the contract:

- **TypeScript** — `verifiers/ts/` with fixture tests under `verifiers/ts/fixtures/`.
- **Python** — `verifiers/python/` with fixture tests under `verifiers/python/fixtures/`. The existing `scripts/stellar_toml.py` is extended to parse the `FOLDER_NAME` / `FOLDER_OWNER` proof fields.

Both verifiers implement the algorithm above and are tested against the same fixture set. Fixtures cover at least:

- a **valid proof** (both DNS `TXT` and `stellar.toml` variants),
- a **mismatched owner** (`FOLDER_OWNER` names a different `G...` address),
- a **stale proof** (the on-chain `link.domain` or owner changed after the proof was published),
- an **IDNA edge case** (a Unicode domain normalised to its `xn--` form, and the non-canonical Unicode form rejected).

Fixtures are plain JSON documents describing the on-chain record, the off-chain proof, and the expected verification result, so that new verifiers can be checked against them without network access.

## Optional backend verification job

A backend may run a periodic verification job to keep link status fresh. The job is optional; the contract and the reference verifiers do not depend on it.

Suggested behaviour:

- **Input.** All Folders holding a `link.domain` record, discovered by scanning contract events for `link.domain` writes and removals.
- **Schedule.** Run at least once per DNS TTL window (default: hourly). Re-verify a Folder immediately when its `link.domain` record or owner changes.
- **Work.** For each Folder, run the verification algorithm against the domain in its `link.domain` record. Respect DNS TTLs and HTTP cache headers; do not exceed one request per domain per TTL window.
- **Output.** Persist `{folder, domain, status, checked_at, reason}` where `status` is one of `verified`, `unverified`, `mismatch`, `stale`, or `error`, and `reason` names the failing step. Expose the latest status through the backend's read API.
- **Failure handling.** Network errors are `error`, not `unverified`, and are retried with exponential backoff. A domain that fails verification is re-checked on the next scheduled run.
- **Rate limiting.** Honour `robots.txt` for `stellar.toml` fetches where applicable, send a descriptive `User-Agent`, and cap concurrent fetches per domain.

## Security considerations

- Verification is only as strong as control of the domain's DNS or HTTPS hosting. A domain owner can revoke a link at any time by removing the proof record; verifiers must not cache beyond the staleness window.
- The on-chain record is authoritative for *which* domain is linked; the off-chain proof is authoritative for *whether* the link is currently valid. Neither alone is sufficient.
- Verifiers must compare `FOLDER_OWNER` against the Folder's current owner, not a cached owner, to detect transfers.
- Do not follow cross-origin redirects when fetching `stellar.toml`, and do not accept plain HTTP.
- Treat all off-chain input as untrusted: bound the size of `stellar.toml` responses (for example 64 KiB) and the number of `TXT` records inspected.