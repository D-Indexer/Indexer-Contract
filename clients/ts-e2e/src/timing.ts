// Delays compiled into the e2e wasm via the `testing-short-delays` feature.
// Keep in sync with the `#[cfg(feature = "testing-short-delays")]` values in
// src/constants.rs and src/time.rs.
export const SHORT_DELAYS = {
  // constants::MIN_REVEAL_DELAY / time::MIN_REVEAL_DELAY
  minRevealDelayLedgers: 5,
  // time::RECOVERY_DELAY = 20 seconds (~4 ledgers at 5s close time)
  recoveryDelayLedgers: 6,
  // time::ADMIN_TIMELOCK = 20 seconds (~4 ledgers at 5s close time)
  adminTimelockLedgers: 6,
} as const;
