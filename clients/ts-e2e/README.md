# TypeScript client e2e suite

Drives a deployed contract through the generated TypeScript bindings on a local
quickstart network: claim, mint, update and verify; recovery, commit-reveal,
lease and royalty flows; contract error decoding by numeric code; and event
retrieval through `getEvents`.

```bash
docker run -d -p 8000:8000 stellar/quickstart:latest --local --enable core,rpc,horizon,friendbot
WASM_BUILD_TARGET=build-e2e ./scripts/deploy.sh local --fresh   # writes deployments/local.json
cd clients/ts-e2e
npm run bindings                   # generate + build bindings from target/stellar/*.wasm
npm ci && npm test
```

`DEPLOYMENT` (path relative to the repo root) and `FRIENDBOT_URL` override the
defaults. Admin-gated specs (lease config, paid template royalties) also need
`E2E_ADMIN_SECRET` (the deployment admin secret) and `E2E_TOKEN_ID` (a Stellar
Asset Contract the admin can mint). The royalty spec also adds a trustline for
the backing asset, defaulting to `E2E:<deployment.admin>` and overridable with
`E2E_TOKEN_CODE` and `E2E_TOKEN_ISSUER`. Without the secrets those specs fail
with a clear message; the other specs still run.

### Short-delay e2e build

`testing-short-delays` shrinks the commit-reveal, recovery and admin timelock
delays so the time-dependent specs finish in seconds on a local network:

- `MIN_REVEAL_DELAY = 5` ledgers
- `RECOVERY_DELAY = 20` seconds (~4 ledgers)
- `ADMIN_TIMELOCK_LEDGERS = 4`, `ADMIN_TIMELOCK = 20` seconds

It is for e2e builds only. `src/constants.rs` raises a `compile_error!` when the
feature is enabled without `debug_assertions`, and `release.yml` rejects a
`Cargo.toml` that enables it by default. Build and deploy with
`WASM_BUILD_TARGET=build-e2e ./scripts/deploy.sh local --fresh`.

### Spec layout

- `test/flow.test.ts` — onboarding, update rate limit, verification, event
  retrieval, sponsored claim deadline.
- `test/commit-reveal.test.ts` — commit, minimum-delay and wrong-preimage
  rejection, reveal; asserts the TS-computed SHA-256 commitment
  (`sha256(folder_name || salt || owner_xdr)`) equals `claim_commitment`.
- `test/recovery.test.ts` — guardian set, initiate, approve, early execution
  rejected with `RecoveryNotReady`, execute after the delay; non-guardian
  rejected with `NotGuardian`.
- `test/lease.test.ts` — admin lease configuration, `get_folder_expiry`,
  `renew_folder`, invalid renewal, non-admin rejection, and
  `PriceTiers.by_len` (`Vec<(u32, i128)>`) encoding.
- `test/royalty.test.ts` — admin treasury and paid-template price, buyer mint
  with a test SAC token, designer accrual, one-time claim returning zero.
- `test/errors.test.ts` — exact parity between `errors.ts`, `ERROR_NAMES` and
  the committed `errors.json`.

CI runs the suite in the `e2e-local-network` job of
`.github/workflows/bindings.yml` against a quickstart container built with
`testing-short-delays`.

[`src/errors.ts`](src/errors.ts) has no dependencies: frontend and backend can copy it to map
failed calls to `ContractError` codes (`contractErrorCode(client.some_call(...))`).

## Sponsored claims

`sponsored_claim(sponsor, owner, folder_name, max_fee, deadline_ledger)` requires both the
sponsor and the owner to authorise the call. Because the sponsor controls submission, the
owner's authorisation must be tightly scoped: a signature that is valid for any arguments
lets a sponsor bind an unexpected name to the owner, and since one address can only ever
hold one name, the owner is then locked out of the name they wanted.

Client requirements:

- **Commit to the deadline.** The owner's auth entry must be built with
  `signatureExpirationLedger` set to the same `deadline_ledger` passed to the call (or
  earlier). The contract rejects any claim submitted after `deadline_ledger`, so a stale
  signature cannot be replayed later.
- **Short expirations.** Use a short `signatureExpirationLedger` relative to the current
  ledger. Recommended: `current_ledger + 60` (about 5 minutes at 5s ledgers) for interactive
  wallets, and never more than `current_ledger + 720` (about 1 hour) for pre-signed or
  batched onboarding flows. Re-sign rather than extend.
- **Show the name.** Wallets must display the `folder_name` and the sponsor address before
  the owner signs, so the owner can confirm the name being bound to them.
- **One name per address.** Warn the owner that claiming a name is irreversible for that
  address; a second claim for the same owner will fail.

The e2e suite builds auth entries with a custom `signature_expiration_ledger` and asserts
that a claim submitted after the deadline is rejected. See
[`docs/integrations/sponsorship.md`](../../docs/integrations/sponsorship.md) for the full
integration guide.