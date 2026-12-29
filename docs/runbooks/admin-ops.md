# Timelocked multisig admin operations

This runbook covers the `queue_admin_change` / `execute_admin_change` lifecycle
for the Folder contract. The contract enforces the timelock; the multisig
account enforces the signing threshold. `scripts/admin-op.sh` is a thin
command builder and does not hold keys or bypass either control.

## Two-person rule

1. The operator preparing the change records the contract ID, network,
   operation, target, reason, and expected ETA in the change ticket.
2. A second operator independently verifies the contract ID, target address,
   network passphrase, and (for upgrades) the wasm SHA-256 against the release
   attestation file.
3. The first operator runs `admin-op.sh queue ...` and shares the unsigned XDR
   through the approved offline channel. Never paste a secret key into the
   command line or ticket.
4. Two distinct multisig signers inspect the summary and sign the same XDR.
   Record signer identities and the resulting envelope checksum.
5. After submission, both operators check `admin-op.sh status` and the explorer
   transaction. Do not execute until the reported ETA has passed.
6. The operator who did not queue the change executes it, then both operators
   verify the resulting admin set, contract version, or other state.

## Commands

```sh
export CONTRACT_ID=C... ADMIN_IDENTITY=folder-admin
scripts/admin-op.sh queue add G...
scripts/admin-op.sh queue remove G...
scripts/admin-op.sh queue upgrade <64-hex-wasm-hash> release-attestations.json
scripts/admin-op.sh status
scripts/admin-op.sh approve unsigned.xdr signer-a signed-a.xdr
scripts/admin-op.sh approve signed-a.xdr signer-b signed-final.xdr
scripts/admin-op.sh execute 12
scripts/admin-op.sh cancel 12
```

`queue upgrade` refuses a hash absent from the supplied release attestations.
The `status` view is read-only and returns operation IDs plus the contract's
ledger and timestamp ETAs. `cancel` is the recovery path for a queued change
that has not executed; it still requires the admin threshold.

## Recovery and verification

If a signer rejects the summary, discard the unsigned envelope and cancel the
queued operation if it was already submitted. If the ETA has passed, compare
the operation ID and target in `status` before executing. For upgrades, verify
the deployed wasm hash and contract version after execution. A failed or
ambiguous transaction is never retried with a newly built envelope until the
original transaction status has been checked.
