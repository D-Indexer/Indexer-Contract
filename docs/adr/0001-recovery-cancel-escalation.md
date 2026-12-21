# ADR 0001: Recovery Cancel Escalation

- **Status:** Accepted
- **Date:** 2025-01-01
- **Issue:** #328 — `security(recovery): a key thief can block guardian recovery forever by calling cancel_recovery`
- **Related:** #315 (recovery module foundations)

## Context

Guardian recovery exists so that an identity can be recovered when the owner key is
**lost**. The dominant real-world failure mode, however, is a **stolen** key: an
attacker who holds the owner key can call `cancel_recovery` on every recovery the
guardians start, because `cancel_recovery` only requires `owner.require_auth()`.

The README presents `cancel_recovery` as the defence against *malicious guardians*.
That is correct — an honest owner must be able to stop a hostile recovery — but the
same power lets an attacker defeat *honest guardians*. The design must handle both
threat models simultaneously:

| Adversary | Capability | Goal |
|---|---|---|
| **Malicious guardians** | Control a minority (or a bare threshold) of guardian keys | Force a recovery to an attacker-controlled key |
| **Stolen owner key** | Hold the owner key, cannot reach the guardians | Permanently block honest guardian recovery |

Any escalation mechanism must not weaken the owner's ability to veto a recovery that
a malicious guardian coalition is attempting.

## Options considered

### Option 1 — Supermajority override

If at least `override_threshold` guardians approve a recovery (e.g. all of them, or
`threshold + 1`), the owner key can no longer cancel it.

- **Against stolen owner key:** Strong. The thief can cancel ordinary recoveries, but
  once the guardians escalate to a supermajority approval the cancel path is closed.
  The thief's only remaining lever is to never let the guardians reach the
  supermajority — which they control.
- **Against malicious guardians:** Safe *provided* `override_threshold` is strictly
  greater than the recovery `threshold` and greater than any plausible minority. A
  minority cannot reach the override threshold, so the honest owner retains the veto
  against them. The residual risk is a coalition large enough to reach
  `override_threshold`; that coalition could already pass a normal recovery, so the
  override adds no new power beyond removing the owner's veto — which is exactly the
  intended trade-off, and is bounded by choosing a high threshold (e.g. all guardians).
- **Complexity:** Low. One new constant, one new error, one branch in
  `cancel_recovery`, and an approval-count check.

### Option 2 — Cancel cooldown with uncancellable recovery

Each cancel resets the recovery delay. After `K` cancels within a window, guardians may
start an "uncancellable" recovery with a longer delay (e.g. 14 days).

- **Against stolen owner key:** Works, but only after the thief has burned `K`
  cancels and the guardians have waited out the long delay. The thief can also time
  cancels to keep the window from ever filling, depending on the window semantics.
- **Against malicious guardians:** **Dangerous.** An uncancellable recovery is by
  definition one the honest owner cannot stop. A malicious guardian coalition that can
  trigger `K` cancels (or simply wait out the window) gains an unstoppable takeover
  path. This directly regresses the threat the owner veto was designed to stop.
- **Complexity:** Medium. Requires per-identity cancel counters, window bookkeeping,
  a second delay constant, and careful ledger-time handling.

### Option 3 — Owner-side second factor

Cancelling requires a second factor: a separately configured `recovery_veto_key` or a
guardian co-signature.

- **Against stolen owner key:** A `recovery_veto_key` only helps if it is stored
  separately from the owner key; in practice a thief who compromised the device often
  has both. A guardian co-signature for cancel is contradictory: it hands the cancel
  power to the very guardians the veto is meant to check, and a malicious coalition
  would simply refuse to co-sign an honest owner's cancel.
- **Against malicious guardians:** A guardian co-signature requirement *weakens* the
  owner veto, since the owner can no longer cancel unilaterally. A separate veto key
  preserves it but adds key-management burden and a new compromise surface.
- **Complexity:** Medium–high. New key configuration, new auth paths, migration of
  existing identities.

## Threat table

| Threat | Option 1: Supermajority override | Option 2: Cancel cooldown | Option 3: Second factor |
|---|---|---|---|
| Thief cancels every recovery | **Mitigated** once guardians reach `override_threshold` | Mitigated after `K` cancels + long delay | Partially mitigated (depends on key separation) |
| Thief times cancels to avoid escalation | Not applicable — escalation is guardian-driven | **Weak** — window can be gamed | Not applicable |
| Minority of malicious guardians forces takeover | **Safe** — minority cannot reach `override_threshold` | **Regressed** — uncancellable recovery removes owner veto | Safe only with separate veto key |
| Honest owner vetoes hostile recovery | Preserved below `override_threshold` | **Lost** during uncancellable window | Preserved (veto key) or weakened (co-sign) |
| Added key-management surface | None | None | **Yes** — new key to protect |
| Implementation complexity | Low | Medium | Medium–high |

## Decision

Adopt **Option 1 — Supermajority override**.

It is the only option that mitigates the stolen-key threat *without* creating an
unstoppable takeover path for a malicious guardian minority. The owner retains a
unilateral veto against any recovery that has not reached the supermajority, and the
veto is lifted only when a coalition large enough to already pass a normal recovery
has explicitly escalated. Choosing `override_threshold` above the recovery threshold
(and, in the strictest configuration, equal to the full guardian set) bounds the
residual risk to a coalition that could already recover the identity.

Options 2 and 3 are rejected: Option 2 regresses the malicious-guardian threat by
introducing an uncancellable recovery, and Option 3 either weakens the owner veto or
adds a new key that a thief who compromised the owner device is likely to hold as
well.

## Implementation

- **New constant:** `OVERRIDE_THRESHOLD` — the number of guardian approvals required
  for a recovery to become uncancellable. Must be strictly greater than the recovery
  `threshold` and no greater than the guardian set size.
- **New error:** `RecoveryOverrideActive` (or equivalent) — returned when
  `cancel_recovery` is attempted on a recovery that has reached
  `OVERRIDE_THRESHOLD` approvals.
- **Behaviour:** `cancel_recovery` continues to require `owner.require_auth()`, but
  first checks the recovery's approval count. If approvals `>= OVERRIDE_THRESHOLD`,
  the cancel is rejected with the new error. Below that threshold, the owner cancel
  succeeds as before.
- **Events:** Emit an event when a recovery crosses `OVERRIDE_THRESHOLD` so off-chain
  monitors can observe escalation. Update `docs/EVENTS.md` and `README.md`
  accordingly.

## Consequences

- A stolen owner key can no longer permanently block recovery once honest guardians
  reach the supermajority.
- An honest owner can still veto any recovery backed by fewer than
  `OVERRIDE_THRESHOLD` guardians.
- The security model now explicitly documents both adversaries; `docs/SECURITY.md`
  Known risks is updated to describe the escalation path and its residual risk (a
  coalition at or above `OVERRIDE_THRESHOLD`).
- Tests cover both adversarial scenarios with ledger advancement: a thief cancelling
  repeatedly cannot stop a supermajority recovery, and a malicious minority cannot
  take over while the owner is honest.