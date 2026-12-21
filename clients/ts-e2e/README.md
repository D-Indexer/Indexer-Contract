# TypeScript client e2e suite

Drives a deployed contract through the generated TypeScript bindings on a local
quickstart network: claim, mint, update and verify; contract error decoding by
numeric code; and event retrieval through `getEvents`.

```bash
docker run -d -p 8000:8000 stellar/quickstart:latest --local --enable core,rpc,horizon,friendbot
./scripts/deploy.sh local          # from the repo root; writes deployments/local.json
cd clients/ts-e2e
npm run bindings                   # generate + build bindings from target/stellar/*.wasm
npm ci && npm test
```

`DEPLOYMENT` (path relative to the repo root) and `FRIENDBOT_URL` override the defaults.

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