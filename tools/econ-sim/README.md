# econ-sim

Agent-based simulator behind [docs/ECONOMICS.md](../../docs/ECONOMICS.md). It runs genuine users,
bulk squatters, speculators and template designers against the contract's pricing, lease, grace,
sponsorship and royalty rules, day by day for three years. Python 3.10+, standard library only.

```sh
make econ-check                                   # tests, plus a check that the docs are current
make econ-sim                                     # full reproduction: a few minutes on two cores
python3 tools/econ-sim/run_sweep.py --quick       # one run of the recommended parameters
python3 tools/econ-sim/run_sweep.py --only grid   # one stage: sweeps, grid or sensitivity
python3 tools/econ-sim/run_sweep.py --render      # rebuild tables and charts from stored results
```

| File | Role |
|---|---|
| `econ_sim/contract.py` | Rules mirrored from `src/`, with limits read from `src/constants.rs`; Soroban rent formula |
| `econ_sim/params.py` | `Protocol` (what we choose), `Network` (measured), `Assumptions` (what we guess, each with a basis) |
| `econ_sim/world.py` | Draws the populations from a seed |
| `econ_sim/engine.py` | The daily loop and the metrics |
| `econ_sim/sweep.py` | Sweep ranges, the joint grid, sensitivity cases and the selection rule |
| `econ_sim/report.py`, `charts.py` | Tables and SVG charts |

## Changing something

- **An assumption** (for example, once testnet or launch data exists): edit its default in
  `params.py`, run `make econ-sim`, and check that `RECOMMENDED` still matches what the grid selects.
  `make econ-check` fails if it does not.
- **A contract rule**: update `contract.py` and its test, then re-run.
- The prose in `docs/ECONOMICS.md` outside the generated block is written by hand. Re-read it when
  the numbers move.

Every point of a sweep faces the same people (same seeds, and no protocol parameter touches the
random draws), so small differences between points are policy effects, not noise.
