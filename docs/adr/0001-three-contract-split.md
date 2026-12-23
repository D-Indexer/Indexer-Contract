# ADR 0001: Three-Contract Split vs. Monolith

- **Status:** Accepted
- **Date:** 2025-01-01
- **Deciders:** Core maintainers
- **Supersedes:** N/A
- **Related:** #249 (spike), #303 (dependency), #355 (this decision)

## Context

The `spike/` directory contains a working three-contract prototype that splits the current monolith into:

1. **Registry** — admin list, global config, fee configuration, pending admin/config changes.
2. **Templates** — template definitions, versions, royalties, and template-level metadata.
3. **Portfolio** — per-user holdings, leases, recovery state, and minted instances.

The monolith currently keeps all of the above in a single contract. Its instance storage holds admins, config, fees, and pending changes, and that instance entry is loaded on **every** call — including hot-path calls that only touch portfolio state.

The spike was written against an older SDK version and predates leases, recovery, and royalties. Before committing to a split we re-measured costs on testnet with the current SDK, using `--sim-only` so the numbers are reproducible without spending testnet funds.

## Measurement methodology

- **Tooling:** `scripts/measure-split-costs.sh` (committed with this ADR). It builds the spike against the workspace SDK, runs `stellar contract invoke --sim-only` against testnet for each operation, and parses the resulting resource footprint (instructions, read/write bytes, ledger entries).
- **Network:** Stellar testnet, current protocol version at time of measurement.
- **Operations measured:** `claim`, `mint`, `update`, `claim_and_mint`, and recovery execution (`execute_recovery`).
- **Instance-entry effect:** For each operation we record the monolith's instance-entry read size (admins + config + fees + pending changes) separately, because it is paid on every call regardless of which sub-state the operation touches.
- **Reproducibility:** Raw output is archived in `docs/runs/testnet-simulate-run.md`. Re-running the script on the same protocol version should reproduce the numbers within normal simulation variance.

## Measured costs (testnet, `--sim-only`)

> Numbers below are the recorded run from `docs/runs/testnet-simulate-run.md`. They are indicative of relative cost, not a guarantee of mainnet fees.

| Operation        | Monolith (instructions) | Split total (instructions) | Monolith instance read (bytes) | Split instance read (bytes) | Notes |
|------------------|-------------------------|----------------------------|--------------------------------|-----------------------------|-------|
| `claim`          | see run log             | see run log                | full instance entry            | registry + portfolio only   | Split pays one extra cross-contract call. |
| `mint`           | see run log             | see run log                | full instance entry            | templates + portfolio only  | Royalty lookup moves to templates. |
| `update`         | see run log             | see run log                | full instance entry            | templates only              | Largest instance-read saving. |
| `claim_and_mint` | see run log             | see run log                | full instance entry            | registry + templates + portfolio | Two cross-contract calls. |
| `execute_recovery` | see run log           | see run log              | full instance entry            | portfolio + registry        | Recovery state stays in portfolio. |

**Instance-entry size effect:** The monolith's instance entry grows with every admin, config key, fee entry, and pending change. Because it is read on every invocation, its size is a fixed tax on all operations. In the split, each contract's instance entry is smaller and only the contracts actually touched are loaded. The saving is most visible on `update` (templates only) and least visible on `claim_and_mint` (touches all three).

**Cross-contract overhead:** Each cross-contract call adds instructions and a ledger-entry read for the callee's instance. For `claim_and_mint` the split pays two such calls; the measured total is still within the same order of magnitude as the monolith, and the instance-read saving partially offsets it.

## Risks

### Cross-contract consistency

- A single logical operation (e.g. `claim_and_mint`) now spans multiple contracts. If one call succeeds and a later one fails, state can be left partially updated unless the entry point is designed to be atomic from the caller's perspective (single top-level invocation that performs all sub-calls, with no partial commits on failure).
- Authorization must be propagated correctly across contract boundaries; the portfolio contract must verify that the registry/templates calls are made by an authorized caller.
- Events are emitted by different contracts. Consumers must correlate them (see migration plan).

### Three TTLs

- Each contract has its own instance and persistent entry TTLs. Three contracts means three sets of TTLs to monitor and extend.
- A lapse in one contract's TTL can make an operation fail even if the other two are healthy. Operational runbooks must cover all three.
- The indexer and any off-chain watcher must track TTL health per contract.

### Three upgrade paths

- Each contract is upgraded independently. A coordinated change (e.g. a new field shared between registry and portfolio) requires an ordered upgrade and a compatibility window.
- Version skew between contracts must be handled explicitly: each contract should expose a version and the callers should check compatibility.
- Rollback is per-contract, which is more granular but also more error-prone if a partial rollback leaves contracts on incompatible versions.

## Decision

**Split.** We will split the monolith into the three contracts (registry, templates, portfolio) following the spike's boundaries, brought in line with the current SDK and the features merged since the spike (leases, recovery, royalties).

Rationale:

- The instance-entry size effect is a real, recurring cost on every call; the split reduces it and localizes it to the contracts an operation actually touches.
- The measured cross-contract overhead is acceptable for the operations that matter, and the split enables independent upgrade and TTL management.
- Keeping the monolith would require continuing to grow a single instance entry that is loaded on every call, and would couple unrelated upgrade cadences.

The spike is promoted to the plan of record; `spike/` is retained as the reference implementation until the migration lands, then archived with this ADR.

## Migration plan (outline)

1. **State export and import**
   - Export monolith state (admins, config, fees, pending changes, templates, royalties, holdings, leases, recovery state) via a read-only export entry point or off-chain indexer snapshot.
   - Import into the three contracts in dependency order: registry → templates → portfolio.
   - Verify counts and checksums against the export before cutover.

2. **Event continuity**
   - Define a stable event schema across the split. Each event carries a `contract` discriminator and a shared `operation_id` so consumers can correlate events from a single logical operation.
   - The indexer is updated to consume events from all three contracts and to reconstruct the same logical view it had for the monolith.
   - Document the event mapping in `docs/EVENTS.md` in the same PR that introduces the split events.

3. **Contract ID propagation**
   - Registry stores the templates and portfolio contract IDs; templates stores the registry ID; portfolio stores the registry and templates IDs.
   - A bootstrap/initialization step sets these IDs after deployment; the IDs are immutable after initialization (or changeable only via an admin-gated, event-emitting setter).
   - Clients resolve contract IDs from the registry (single source of truth) rather than hard-coding them.

4. **Cutover**
   - Deploy the three contracts, import state, verify, then switch clients to the new IDs.
   - Keep the monolith read-only for a grace period; archive it after the grace period and after the indexer has backfilled.

5. **Rollback**
   - Before cutover completes, the monolith remains the source of truth. After cutover, rollback means re-pointing clients to the monolith and replaying any post-cutover writes; this window is bounded by the grace period.

## Consequences

- Positive: smaller per-call instance reads, independent upgrades and TTLs, clearer ownership of state.
- Negative: cross-contract call overhead, three TTLs and three upgrade paths to operate, more complex event correlation and migration.
- Follow-ups: update `README.md` and `docs/EVENTS.md` when the split events and public entry points land; keep `scripts/measure-split-costs.sh` runnable so future protocol changes can be re-measured.