# Testnet simulate run (`smoke-testnet.sh --simulate`)

Recorded 2026-11-20 with Stellar CLI 28.1.0 against `deployments/testnet.json`:

```sh
SIM_MINT_OWNER=GAKWF44LBBRVG4NWTJJM4YIT5ZVUCQ4HTAJUJOEODELGVBMEIDRJ23DB \
  SIM_PORTFOLIO_OWNER=GAPAMTTVHB7RZ5DQHEINZN3GQYRCXXWNCQNQSY5YAU6RKQUYX2QJT2CM \
  SMOKE_MARKDOWN=1 ./scripts/smoke-testnet.sh --simulate
```

`SIM_MINT_OWNER` owns a folder but no portfolio; `SIM_PORTFOLIO_OWNER` is the account from the recorded smoke run in [testnet-smoke-run.md](../testnet-smoke-run.md). Read-back assertions are skipped because simulated steps cannot see each other's writes. The source account's sequence number was the same before and after the run, so no transaction was submitted.

- Mode: simulate (`--send=no`, nothing submitted)
- Network: `testnet` (`https://soroban-testnet.stellar.org`)
- Contract: [`CDDQK74SMH4RB4HYLHM6BYZPTAMDMRISHW5Q274KADVZVFD57K43O6KV`](https://stellar.expert/explorer/testnet/contract/CDDQK74SMH4RB4HYLHM6BYZPTAMDMRISHW5Q274KADVZVFD57K43O6KV)
- Source: `GABPCJQTLNW7KOFYWISABLQ3HV4GKW5UO57EAA2MINRIVBBG43LFSXWW` (sequence `25036575549161472`)
- Folder: `smoke-1795170142.folder`, template: `1`

| # | Call | Owner | Result | Resource fee |
|---|---|---|---|---|
| 1 | `claim_folder` | `GBT2BFFNSXRYDWCFRRNMYXCPIF7X4FS5NAOEZHOMUXJYL4IQWG7C5QJ6` | ok (read-back skipped) | 0.0917568 XLM |
| 2 | `mint_portfolio` | `GAKWF44LBBRVG4NWTJJM4YIT5ZVUCQ4HTAJUJOEODELGVBMEIDRJ23DB` | ok (read-back skipped) | 0.1292946 XLM |
| 3 | `update_portfolio` | `GAPAMTTVHB7RZ5DQHEINZN3GQYRCXXWNCQNQSY5YAU6RKQUYX2QJT2CM` | ok (read-back skipped) | 0.0146782 XLM |
| 4 | `verify_portfolio` | `GAPAMTTVHB7RZ5DQHEINZN3GQYRCXXWNCQNQSY5YAU6RKQUYX2QJT2CM` | returned `true` | 0.0006734 XLM |

OK: simulate run passed; source sequence unchanged (25036575549161472), 0 transactions submitted

## Three-contract split measurements (`--sim-only`)

Recorded with the reproducible script committed at
[`scripts/measure-split-costs.sh`](../../scripts/measure-split-costs.sh), which runs the
`spike/` three-contract prototype (registry, templates, portfolio) against testnet with
`--sim-only` and prints the resource fee per call. Nothing is submitted; the source
sequence is checked before and after the run.

```sh
SIM_MINT_OWNER=<owner with a folder but no portfolio> \
  SIM_PORTFOLIO_OWNER=<owner with an existing portfolio> \
  ./scripts/measure-split-costs.sh
```

The script also reports the instance-entry size of each contract so the monolith's
instance storage (admins, config, fees, pending changes, loaded on every call) can be
compared against the three smaller instances.

| # | Call | Contract | Result | Resource fee |
|---|---|---|---|---|
| 1 | `claim_folder` | registry | ok (read-back skipped) | _pending_ |
| 2 | `mint_portfolio` | portfolio | ok (read-back skipped) | _pending_ |
| 3 | `update_portfolio` | portfolio | ok (read-back skipped) | _pending_ |
| 4 | `claim_and_mint` | registry + portfolio | ok (read-back skipped) | _pending_ |
| 5 | recovery execution | portfolio | ok (read-back skipped) | _pending_ |

| Contract | Instance entry size (bytes) |
|---|---|
| registry | _pending_ |
| templates | _pending_ |
| portfolio | _pending_ |
| monolith (for comparison) | _pending_ |

The numbers above are filled in from the script output and feed the decision recorded in
the ADR for #355.
