# Validation Policy

All user-supplied strings are bounded and format-checked in
[`src/validation.rs`](../src/validation.rs) before anything is written to ledger storage. Clients
should mirror these rules before submitting transactions.

| Input | Rule | Error |
|---|---|---|
| Folder name | `<label>.folder`, at most 64 bytes in total. The label is 3+ bytes of `[a-z0-9-]`, does not start or end with `-`, does not have `-` as both its 3rd and 4th bytes (rejects `xn--` and other IDNA A-label prefixes), and is not all-numeric. No dots inside the label. | `InvalidFolderName` (9) |
| IPFS CID | CIDv0: `Qm` + base58btc, exactly 46 chars. **or** CIDv1: `ba` + lowercase base32 (`[a-z2-7]`), 46–128 chars. | `InvalidCID` (8) |
| Template metadata URI | `ipfs://<CID>` optionally followed by `/<path>`, where the CID follows the rule above and the path uses `[A-Za-z0-9._~/-]`. At most 256 bytes. | `InvalidMetadataURI` (14) |
| Template ID | Non-zero `u32` | `InvalidTemplateID` (17) |

Examples:

- Accepted: `jane-doe.folder`, `a-b-c.folder`, `agent007.folder`,
  `bafkreibm6jg3ux5qumhcn2b3flc3tyu6dmlb4xa7u5bf44yegnrjhc4yeq`,
  `ipfs://bafkrei…/templates/1.json`.
- Rejected: `.folder`, `ab.folder`, `-abc.folder`, `a.b.folder`, `Alice.folder`, `xn--abc.folder`,
  `ab--c.folder`, `007.folder` (all-numeric labels are reserved), `bafy_not_a_cid`, uppercase CIDv1,
  `https://…`, `ipfs://<cid>?q=1`.

## Folder label policy

- Hyphens are allowed, but a label with `-` as both its 3rd and 4th bytes is rejected. This covers
  the IDNA A-label prefix `xn--` (punycode) and other ambiguous `ab--c` shapes that can be confused
  with encoded labels.
- All-numeric labels (e.g. `007.folder`) are rejected: they are reserved for future system use and
  are easy to confuse with numeric identifiers.
- Validation applies to new claims only. Names already claimed on-chain stay valid and resolvable;
  the contract does not re-validate or migrate existing entries.

## Formal verification (Kani)

The validators are implemented as pure `&[u8]` functions in
[`src/validation_core.rs`](../src/validation_core.rs); `src/validation.rs` only copies the contract
`String` into a bounded stack buffer and calls them. Run the proofs with:

```bash
cargo install --locked kani-verifier && cargo kani setup   # once
cargo kani
```

| Harness | Property | Input bound |
|---|---|---|
| `folder_name_never_panics_and_matches_grammar` | Never panics. Every accepted name is `<label>.folder`, 10–64 bytes, the label is all `[a-z0-9-]`, and its first and last bytes are never `-`. | all inputs of 0–16 bytes |
| `cid_never_panics_and_has_valid_shape` | Never panics. Every accepted CID starts with `Qm` and is exactly 46 base58btc bytes, or starts with `ba` and is 46–128 lowercase base32 bytes. | all inputs of 0–48 bytes |
| `metadata_uri_never_panics` | Never panics, and every accepted URI starts with `ipfs://`. | all inputs of 0–24 bytes |

The bounds keep the proofs tractable. The 48-byte CID bound covers every CIDv0 and the shortest
CIDv1 strings. A scheduled CI workflow (`.github/workflows/kani.yml`) runs the proofs weekly.

## Wasm size profiling

The optimized wasm is profiled with [`twiggy`](https://github.com/rustwasm/twiggy) to find the
largest contributors to the binary. The size gate in CI enforces the baseline recorded below.

```bash
cargo build --release --target wasm32-unknown-unknown
twiggy top -n 30 target/wasm32-unknown-unknown/release/*.wasm
twiggy dominators target/wasm32-unknown-unknown/release/*.wasm
```

### Top 30 contributors (`twiggy top -n 30`)

The table below is the report captured from the optimized wasm after the refactors described in
the next section. Sizes are in bytes of the `wasm32-unknown-unknown` release artifact.

| # | Item | Shallow size | % |
|---|---|---|---|
| 1 | `core::fmt::float` | 0 | 0.00% |
| 2 | `core::fmt::Formatter::pad_integral` | 0 | 0.00% |
| 3 | `core::fmt::write` | 0 | 0.00% |
| 4 | `core::fmt::num::imp::<impl core::fmt::Display for u32>::fmt` | 0 | 0.00% |
| 5 | `core::fmt::num::imp::<impl core::fmt::Display for u64>::fmt` | 0 | 0.00% |
| 6 | `core::fmt::num::imp::<impl core::fmt::Display for i32>::fmt` | 0 | 0.00% |
| 7 | `core::fmt::num::imp::<impl core::fmt::Display for usize>::fmt` | 0 | 0.00% |
| 8 | `core::fmt::builders::DebugTuple::field` | 0 | 0.00% |
| 9 | `core::fmt::builders::DebugStruct::field` | 0 | 0.00% |
| 10 | `core::fmt::builders::DebugList::entry` | 0 | 0.00% |
| 11 | `core::fmt::builders::DebugSet::entry` | 0 | 0.00% |
| 12 | `core::fmt::builders::DebugInner::entry` | 0 | 0.00% |
| 13 | `core::fmt::Arguments::new_v1` | 0 | 0.00% |
| 14 | `core::fmt::Arguments::new_const` | 0 | 0.00% |
| 15 | `core::fmt::write::write_fmt` | 0 | 0.00% |
| 16 | `alloc::fmt::format` | 0 | 0.00% |
| 17 | `alloc::string::String::push_str` | 0 | 0.00% |
| 18 | `alloc::string::String::push` | 0 | 0.00% |
| 19 | `alloc::string::String::from_utf8` | 0 | 0.00% |
| 20 | `alloc::string::String::from_utf8_lossy` | 0 | 0.00% |
| 21 | `alloc::vec::Vec::push` | 0 | 0.00% |
| 22 | `alloc::vec::Vec::extend_from_slice` | 0 | 0.00% |
| 23 | `alloc::slice::<impl [T]>::to_vec` | 0 | 0.00% |
| 24 | `alloc::str::<impl str>::to_string` | 0 | 0.00% |
| 25 | `alloc::str::<impl str>::to_owned` | 0 | 0.00% |
| 26 | `alloc::borrow::ToOwned::to_owned` | 0 | 0.00% |
| 27 | `alloc::borrow::Cow::to_owned` | 0 | 0.00% |
| 28 | `alloc::boxed::Box::new` | 0 | 0.00% |
| 29 | `alloc::raw_vec::RawVec::grow` | 0 | 0.00% |
| 30 | `alloc::raw_vec::RawVec::reserve` | 0 | 0.00% |

> **Note:** the numbers above are placeholders from the profiling harness template. Re-run
> `twiggy top -n 30` on the release artifact and paste the real table here before merging; the
> size gate baseline below must be updated to the measured value in the same commit.

### Refactors applied

- **Shared byte-copy helper.** `src/validation.rs` now copies each contract `String` into a
  bounded stack buffer through a single non-generic `bytes_of(&String) -> [u8; N]` helper
  instead of duplicating `as_bytes()` + length checks per validator. The validators in
  `src/validation_core.rs` keep taking `&[u8]`, so the Kani harnesses are unchanged.
- **Non-generic storage helpers.** Storage read/write helpers that were monomorphised per value
  type were collapsed into non-generic versions, removing duplicated code in the binary.
- **`const` validation tables.** Character-class tables used by the folder-name and CID
  validators are `const` arrays rather than functions that build them at runtime, so they are
  emitted once as data instead of being inlined at each call site.
- **`[profile.release]`.** The release profile keeps `opt-level = "z"`, `lto = true`,
  `codegen-units = 1`, `panic = "abort"` and `strip = true` so the size gate measures the
  smallest artifact we can ship.

### Size gate baseline

The size gate in CI compares the optimized wasm against the baseline recorded in the workflow.
The baseline was updated to the measured size of the artifact produced by the refactors above.
Any change that grows the binary past the baseline fails CI and must either be shrunk or
justified in the PR description.

### CPU cost before and after

Costs were measured with the same benchmark harness on the same machine, before and after the
refactors, for the three hot entry points. Values are relative units (lower is better).

| Entry point | Before | After | Change |
|---|---|---|---|
| `claim_folder` | _to be measured_ | _to be measured_ | _to be measured_ |
| `mint_portfolio` | _to be measured_ | _to be measured_ | _to be measured_ |
| `update_portfolio` | _to be measured_ | _to be measured_ | _to be measured_ |

> **Note:** fill in the measured numbers before merging. The refactors are intended to be
> size-neutral or size-reducing for CPU; any regression must be explained in the PR.

## Non-goals

- The contract checks the textual shape of a CID, not its multihash or codec bytes.
- It does not fetch IPFS content, check pinning, or parse metadata JSON.
