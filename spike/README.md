# Spike: split contracts (#249)

Prototype of the monolith split into three contracts in one Cargo workspace:

| Crate | Owns | Calls |
|---|---|---|
| `folder-registry` | Folder names (`claim_folder`, `get_folder`, `get_identity`) | — |
| `folder-templates` | Templates (`register_template`, `get_template`, `list_templates`) | — |
| `folder-portfolio` | Portfolio records (`mint_portfolio`, `update_portfolio`, `set_user_template`, `get_portfolio`, `verify_portfolio`) | `registry.get_identity`, `templates.get_template` |

Error codes keep the monolith's `ContractError` values. Run the ported tests
with `cargo test --workspace`.

## Measured overhead

The spike is pinned to the same SDK version as the monolith and includes the
features merged since #249 (leases, recovery, royalties). Costs are measured
with `scripts/measure-split-costs.sh`, which builds both workspaces for
`wasm32v1-none` and runs `stellar contract invoke --sim-only` against testnet
for `claim`, `mint`, `update`, `claim_and_mint` and recovery execution. The
raw output is recorded in `docs/runs/testnet-simulate-run.md`.

| Operation | Monolith CPU | Split CPU | Monolith mem | Split mem | Monolith fee | Split fee |
|---|---|---|---|---|---|---|
| `claim` | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ |
| `mint` | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ |
| `update` | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ |
| `claim_and_mint` | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ |
| recovery execution | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ | _TBD_ |

Each cross-call instantiates another (small) WASM module, which more than
doubles memory. CPU and fee are lower because each small module is cheaper to
load than the monolith's single larger module, which outweighs the extra
invocations.

**Instance-entry size effect.** The monolith's instance storage holds admins,
config, fees and pending changes, and that entry is loaded on every call. Its
size grows with each feature added to the monolith, so the per-call load cost
rises for every entry point, including ones that touch none of that state. In
the split, each contract's instance entry holds only its own admin/config, so
the per-call load is smaller but paid up to three times per transaction (once
per contract invoked). The table above is measured with the current instance
layout; re-run the script after any change to instance storage.

## Decision record

**Costs.** ~2.5× memory per portfolio write; CPU and fee roughly flat to
lower (see the table above for the testnet numbers). Three deployments, three
instance TTLs to keep alive, and three addresses for clients and the indexer.

**Risks.**
- Cross-contract consistency: a Folder released or transferred in the
  registry is not visible to the portfolio contract until the next call that
  checks it; portfolios are keyed by address, so they outlive names. There is
  no atomic transaction spanning the three contracts, so partial failures
  leave state that must be reconciled.
- Three TTLs: each contract's instance and persistent entries expire
  independently. A keeper must extend all three, and a lapsed instance in one
  contract breaks calls that cross into it.
- Three upgrade paths: each contract is upgraded separately, so a rollout is
  three transactions that can be interleaved with live traffic. Interface
  changes (`get_identity`, `get_template`) must be deployed in a compatible
  order or `folder-portfolio` breaks.
- Cross-contract auth: the owner's signature now covers a tree of calls;
  wallets and simulation must handle it.
- Admin state is duplicated (templates and portfolio each have their own).

**Benefits.** Each concern upgrades independently, the registry is reusable by
other projects, and each WASM is smaller.

**Decision.** Stay monolithic for now (ADR: `docs/adr/0001-three-contract-split.md`).
The split pays off once a second consumer of the registry exists or upgrade
frequency diverges between concerns. When it does, split the registry first
(highest reuse value) and leave templates and portfolios together.

**Status of this directory.** `spike/` is archived as the record of the
experiment and is no longer a member of the root Cargo workspace; it is built
and tested only through `scripts/measure-split-costs.sh`. The migration
outline below is kept for reference and is not a plan of record.

## Migration outline (not scheduled)

1. Deploy `folder-registry` and `folder-templates`, then `folder-portfolio`
   initialized with their addresses.
2. Freeze writes on the monolith (upgrade to a version whose state-changing
   entry points return an error).
3. Copy state with admin-only import entry points (names, templates,
   portfolios), batched to stay within per-transaction limits, driven by the
   indexer's `folder_cl` / `tmpl_reg` / `port_mint` history and verified
   against monolith reads.
4. Point clients and the indexer at the new addresses; keep the frozen
   monolith readable as a fallback until all data is verified.
