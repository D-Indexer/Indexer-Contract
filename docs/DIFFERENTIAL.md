# Monolith vs split differential testing (#366)

`spike/differential` runs the same operation sequence against two isolated
`Env`s — the monolith in `src/` and the three-contract split spike in `spike/` —
and compares every result, contract error code and emitted event. The harness
covers folder claiming, identity reads, template registration and listing,
template selection, portfolio minting, updating, reading and verification.

Run it with:

```bash
cargo test --locked -p folder-differential -p folder-registry -p folder-templates -p folder-portfolio
```

The fuzz target `fuzz_differential` turns arbitrary bytes into bounded operation
sequences and calls the same comparison. CI runs the deterministic tests and a
60-second fuzz smoke on every pull request; the nightly job runs fuzzing for 30
minutes. On mismatch the harness prints the failing step, both results and both
event streams, and the fuzz job uploads the crashing input as an artifact.

## Comparison rules

- Error codes are compared by numeric code, so the split contracts must keep
  the monolith's append-only numbering.
- Events are compared as decoded XDR event type, topics and data. Contract IDs
  are not part of the compared payload, so the three split contract addresses
  do not cause false mismatches. The split contracts emit the same topics and
  payloads as the monolith.
- The monolith initializes with one call; the split initializes the templates
  and portfolio contracts separately and the registry has no initializer. The
  one-time setup calls and their events are therefore outside the compared
  operation stream; both sides start from the same empty initialized state.

## Mismatches found and resolved

- The split portfolio contract accepted CID strings using a length-only check.
  It now delegates to `folder-validation` (`is_valid_cid`) and returns the
  monolith's `InvalidCID` (8) for malformed inputs.
- Template ID zero and unknown templates returned a generic error or succeeded
  depending on the split entry point. All split entry points now reject zero
  with `InvalidTemplateID` (17) and unknown IDs with `TemplateNotFound` (6),
  matching the monolith.
- The split contracts did not emit portfolio/template events. They now publish
  the monolith-compatible `port_mint`, `port_upd` and `tmpl_set` event families
  (including owner-filtered variants) so indexers see the same stream.
- `set_user_template` on the split portfolio contract previously required an
  already-minted portfolio and returned an error when called before minting.
  It now records the per-owner selection in the portfolio contract, matching
  the monolith's behavior, and is a no-op when the selected template is
  unchanged.
- `mint_portfolio` on the split contract did not update the owner's selected
  template. It now stores the minted template for the owner as the monolith
  does.

The remaining intentional differences are limited to deployment topology
(three contract IDs and separate initialization) and are documented above.
