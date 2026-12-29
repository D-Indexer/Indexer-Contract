# ADR 0002: Signed Portfolio Updates

- **Status:** Accepted
- **Date:** 2025-01-01
- **Deciders:** Portfolio contract maintainers
- **Related:** #214 (native auth-entry relaying), #308 (prerequisite), #349 (this issue)

## Context

Updating a portfolio requires the owner to authorize the call. Today the only supported path is Soroban's native authorization: the owner signs an auth entry and the transaction is submitted by whoever holds the fee-paying account. That works, but it has two practical limitations:

1. **Contract-account owners.** A contract account cannot produce an ed25519 signature over an auth entry in the way a classic account can; its authorization is expressed through its own `__check_auth` implementation. Relaying updates on behalf of a contract account therefore requires the contract account to be invoked, which is not always possible or desirable for a publisher service.
2. **Batching across users.** A single transaction that updates many users' portfolios would need one auth entry per user. Auth entries are per-invocation and per-address, so a batch of `N` users means `N` auth entries and `N` signature verifications inside the auth framework, with the associated footprint and CPU cost. There is no compact way to express "these `N` owners each approved this exact update".

A publisher service that relays updates would like to accept a compact, self-contained, user-signed payload and submit many of them in one transaction. The payload must be verifiable on-chain without trusting the relayer with the owner's account, and it must not become a second, weaker authentication path.

## Options considered

### Option A — Native auth-entry relaying only

Keep the existing `update_portfolio` entry point and rely on Soroban auth. A relayer builds the invocation, the owner signs the auth entry, and the relayer submits.

**Security.** Strong. The auth framework binds the signature to the contract ID, the function name, the arguments, and the current ledger, and it enforces nonce/expiration semantics through the account's `__check_auth`. There is no custom verification code to get wrong.

**Wallet support.** Good for classic accounts: every wallet that supports Soroban already signs auth entries. Poor for contract accounts, which must implement `__check_auth` and be invoked to authorize.

**Batching.** Weak. Each owner needs a separate auth entry, so a batch of `N` updates carries `N` auth entries and `N` signature checks. The transaction size and the auth footprint grow linearly with `N`, and the relayer must collect `N` independently signed auth entries before submitting.

**Verdict.** Necessary and sufficient for classic-account relaying. It does not solve contract-account owners or compact batching.

### Option B — Custom ed25519 signed payload

Add `update_portfolio_signed(owner_pubkey, cid, nonce, deadline, sig)` and `batch_update_signed(Vec<SignedUpdate>)`. The owner signs a canonical message binding the contract, the network, the owner, the payload, a per-owner nonce, and a ledger deadline. The contract verifies the signature with `ed25519_verify` against `owner_pubkey`, derives the owner `Address` from the pubkey, checks the nonce and deadline, and applies the update.

**Security.** The verification code is ours, so the burden is on us to get domain separation, replay protection, and deadline handling right. The risks are:

- **Cross-contract replay.** A signature valid for one portfolio contract must not be valid for another. Mitigated by including the contract ID in the signed message.
- **Cross-network replay.** A signature valid on testnet must not be valid on mainnet. Mitigated by including the network passphrase hash in the signed message.
- **Replay within a contract.** The same signed payload must not be applicable twice. Mitigated by a per-owner monotonic nonce stored in contract storage and incremented on every accepted update.
- **Expired signatures.** A signature captured long ago must not be usable indefinitely. Mitigated by a ledger deadline checked against the current ledger sequence.
- **Signature malleability and encoding.** Mitigated by using the host's `ed25519_verify` and a fixed, canonical message encoding.
- **Owner derivation.** The owner `Address` is derived from `owner_pubkey`; the contract must not accept an `Address` argument alongside the pubkey, or a caller could pair a pubkey with a different address.

**Wallet support.** Requires wallets to sign a custom message rather than an auth entry. This is a new integration for wallets, but it is a simple one: a fixed-length byte string signed with the account's ed25519 key. Contract accounts can sign the same message through their own logic without being invoked as an auth entry.

**Batching.** Strong. A batch of `N` updates is `N` fixed-size `SignedUpdate` records, each verified independently. The relayer collects `N` signatures and submits one transaction. The batch size is bounded by a constant so the worst-case resource cost is known and testable.

**Verdict.** Solves contract-account owners and compact batching, at the cost of custom verification code that must be carefully specified and tested.

### Option C — Both, with the signed path as an additive entry point

Keep native auth-entry relaying as the default and add the signed-payload path as an additional entry point. The signed path does not replace or weaken the native path: `update_portfolio` continues to require native auth, and `update_portfolio_signed` requires a valid signed payload. Neither path can be used to bypass the other.

**Verdict.** This is the recommended option. It preserves the strong default, adds the capability the publisher service needs, and keeps the two paths independent.

## Decision

**Adopt Option C.** Implement the custom ed25519 signed-payload path as an additive entry point alongside native auth-entry relaying.

The signed path is specified as follows.

### Signed message

The message signed by the owner is the concatenation, in this exact order, of:

| Field | Size | Encoding |
| --- | --- | --- |
| Domain tag | 32 bytes | `sha256("portfolio_signed_update_v1")` |
| Contract ID | 32 bytes | the portfolio contract's `Address` payload |
| Network passphrase hash | 32 bytes | `sha256(network_passphrase)` |
| Owner public key | 32 bytes | the owner's ed25519 public key |
| CID | 32 bytes | the content identifier being set |
| Nonce | 8 bytes | big-endian `u64` |
| Deadline | 4 bytes | big-endian `u32` ledger sequence |

The domain tag provides domain separation from any other signed message the owner might produce. The contract ID and network passphrase hash bind the signature to this contract on this network. The owner public key binds the signature to the owner. The CID, nonce, and deadline bind the signature to this specific update.

The message is a fixed 172 bytes. There is no variable-length encoding and no ambiguity in field boundaries.

### Owner derivation

The owner `Address` is derived from `owner_pubkey` using the standard account address derivation for the network. The contract does not accept a separate `Address` argument on the signed path; the address is always derived from the public key that verified the signature. This prevents pairing a valid signature with a different owner address.

### Nonces

Each owner has a monotonic `u64` nonce stored in contract storage, keyed by the derived owner `Address`. The initial value is `0`. A signed update is accepted only if its `nonce` equals the stored nonce; on acceptance the stored nonce is incremented by `1`. A nonce that is too low (replay) or too high (out of order) is rejected. Nonces are per owner and per contract, so two owners do not interfere and two contracts do not share nonce state.

### Deadlines

The `deadline` is a ledger sequence number. A signed update is accepted only if the current ledger sequence is less than or equal to the deadline. An expired signature is rejected. The deadline is part of the signed message, so a relayer cannot extend it.

### Batch design

`batch_update_signed(Vec<SignedUpdate>)` accepts a vector of signed updates and applies them in order. The batch size is bounded by a constant, `MAX_SIGNED_BATCH`, chosen so that the worst-case resource cost of a full batch fits comfortably within the transaction resource limits. The bound is enforced before any verification or storage work is done, so an oversized batch fails fast.

Each element of the batch is verified independently: signature, domain separation, nonce, and deadline. A batch is atomic: if any element fails verification, the entire batch is rejected and no nonces are incremented. This keeps the relayer's view of nonce state consistent with the contract's.

The batch bound is measured against resource limits by a test that submits a full batch and asserts the CPU and memory footprint are within budget. The test is part of the acceptance criteria for this ADR.

### Interaction with native auth

The signed path does not change `update_portfolio` or any other native-auth entry point. A caller cannot use a signed payload to satisfy native auth, and a native auth entry cannot be used to satisfy the signed path. The two paths share the same portfolio storage and the same nonce-independent update logic, so an update applied through either path is visible to the other.

## Consequences

**Positive.**

- Contract-account owners can authorize portfolio updates without being invoked as an auth entry.
- A publisher service can batch many users' updates into one transaction.
- The signed message is fixed-size and canonically encoded, which makes it straightforward to implement in the TS SDK and to share test vectors.
- Native auth-entry relaying remains the default and is not weakened.

**Negative.**

- The contract now contains custom signature verification code. This code must be audited and covered by replay, cross-network, and expiry tests.
- Wallets must add support for signing the custom message. Until they do, the signed path is only usable by owners who can sign the message directly.
- Per-owner nonce storage adds a storage entry per owner who uses the signed path.

**Neutral.**

- The batch bound is a constant that may need to be revisited if transaction resource limits change. The bound is defined in one place and the resource budget test will fail if it is exceeded.

## Testing

The implementation must include:

- **Vector tests.** Shared test vectors with the TS SDK, covering the exact signed message bytes and the resulting signature verification.
- **Replay tests.** A signed update applied twice is rejected the second time because the nonce has advanced.
- **Cross-network tests.** A signature produced for one network passphrase is rejected on another.
- **Cross-contract tests.** A signature produced for one contract ID is rejected by another.
- **Expired-signature tests.** A signature whose deadline is in the past is rejected.
- **Resource budget test.** A full `MAX_SIGNED_BATCH` batch is submitted and its CPU and memory footprint is asserted to be within budget.

## References

- Soroban authorization documentation.
- #214: native auth-entry relaying tests.
- #308: prerequisite for this work.
- #349: this issue.