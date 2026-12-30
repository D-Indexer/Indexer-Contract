//! Typed time bases for the registry.
//!
//! The registry mixes two notions of time:
//!
//! * **Wall-clock time** (`Seconds`), derived from `env.ledger().timestamp()`.
//!   Used for user-facing promises: lease expiry, grace periods, recovery
//!   delays and the admin timelock.
//! * **Ledger count** (`Ledgers`), derived from `env.ledger().sequence()`.
//!   Used for anti-front-running delays where ordering matters more than the
//!   exact elapsed duration: commit-reveal delays and the update rate limit.
//!
//! Wrapping the two bases in distinct newtypes makes it impossible to mix them
//! accidentally. Conversions between the two require an explicit ledger
//! close-time assumption (see [`Ledgers::to_seconds`] and
//! [`Seconds::to_ledgers`]).
//!
//! See `docs/adr/0001-time-bases.md` for the rationale.

use soroban_sdk::{contracttype, Env};

/// Default ledger close time assumed by the network, in seconds.
///
/// This is only used when converting between the two time bases. It is *not*
/// a promise about the actual close time; see the ADR.
pub const ASSUMED_LEDGER_CLOSE_SECONDS: u64 = 5;

/// A duration or point in time measured in wall-clock seconds.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Seconds(pub u64);

/// A duration or point in time measured in ledger counts.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Ledgers(pub u32);

impl Seconds {
    /// Zero seconds.
    pub const ZERO: Seconds = Seconds(0);

    /// Construct a `Seconds` value.
    pub const fn new(value: u64) -> Self {
        Seconds(value)
    }

    /// The underlying raw value.
    pub const fn value(self) -> u64 {
        self.0
    }

    /// Alias for [`Seconds::value`].
    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Alias for [`Seconds::value`].
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Read the current ledger timestamp as `Seconds`.
    pub fn now(env: &Env) -> Seconds {
        Seconds(env.ledger().timestamp())
    }

    /// Whole days as `Seconds`.
    pub const fn days(days: u64) -> Seconds {
        Seconds(days.saturating_mul(86_400))
    }

    /// Convert a ledger count to seconds using the default assumed close time.
    pub fn from_ledgers(_env: &Env, ledgers: Ledgers) -> Seconds {
        ledgers.to_seconds(ASSUMED_LEDGER_CLOSE_SECONDS)
    }

    /// Saturating addition, usable through method syntax as `a.add(b)`.
    pub const fn add(self, other: Seconds) -> Seconds {
        self.saturating_add(other)
    }

    /// Saturating addition.
    pub const fn saturating_add(self, other: Seconds) -> Seconds {
        Seconds(self.0.saturating_add(other.0))
    }

    /// Checked addition; returns `None` on overflow.
    pub const fn checked_add(self, other: Seconds) -> Option<Seconds> {
        match self.0.checked_add(other.0) {
            Some(v) => Some(Seconds(v)),
            None => None,
        }
    }

    /// Checked multiplication by a scalar; returns `None` on overflow.
    pub const fn checked_mul(self, rhs: u64) -> Option<Seconds> {
        match self.0.checked_mul(rhs) {
            Some(v) => Some(Seconds(v)),
            None => None,
        }
    }

    /// Saturating subtraction.
    pub const fn saturating_sub(self, other: Seconds) -> Seconds {
        Seconds(self.0.saturating_sub(other.0))
    }

    /// Returns `true` if `self` is strictly before `other`.
    pub const fn is_before(self, other: Seconds) -> bool {
        self.0 < other.0
    }

    /// Returns `true` if `self` is at or after `other`.
    pub const fn is_at_or_after(self, other: Seconds) -> bool {
        self.0 >= other.0
    }

    /// Returns `true` if `self` is strictly after `other`.
    pub const fn is_after(self, other: Seconds) -> bool {
        self.0 > other.0
    }

    /// Returns the later of the two values.
    pub const fn max(self, other: Seconds) -> Seconds {
        if self.0 >= other.0 {
            self
        } else {
            other
        }
    }

    /// Returns the earlier of the two values.
    pub const fn min(self, other: Seconds) -> Seconds {
        if self.0 <= other.0 {
            self
        } else {
            other
        }
    }

    /// Convert to a ledger count using the given ledger close time (seconds
    /// per ledger). Rounds up so that the resulting ledger count never
    /// under-shoots the requested wall-clock duration.
    ///
    /// A `ledger_close_seconds` of zero is treated as
    /// [`ASSUMED_LEDGER_CLOSE_SECONDS`].
    pub const fn to_ledgers(self, ledger_close_seconds: u64) -> Ledgers {
        let close = if ledger_close_seconds == 0 {
            ASSUMED_LEDGER_CLOSE_SECONDS
        } else {
            ledger_close_seconds
        };
        let ledgers = self.0.div_ceil(close);
        if ledgers > u32::MAX as u64 {
            Ledgers(u32::MAX)
        } else {
            Ledgers(ledgers as u32)
        }
    }

    /// Convert to a ledger count using the default assumed close time.
    pub const fn to_ledgers_default(self) -> Ledgers {
        self.to_ledgers(ASSUMED_LEDGER_CLOSE_SECONDS)
    }
}

impl Ledgers {
    /// Zero ledgers.
    pub const ZERO: Ledgers = Ledgers(0);

    /// Construct a `Ledgers` value.
    pub const fn new(value: u32) -> Self {
        Ledgers(value)
    }

    /// The underlying raw value.
    pub const fn value(self) -> u32 {
        self.0
    }

    /// Alias for [`Ledgers::value`].
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Alias for [`Ledgers::value`].
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Read the current ledger sequence as `Ledgers`.
    pub fn now(env: &Env) -> Ledgers {
        Ledgers(env.ledger().sequence())
    }

    /// Saturating addition, usable through method syntax as `a.add(b)`.
    pub const fn add(self, other: Ledgers) -> Ledgers {
        self.saturating_add(other)
    }

    /// Saturating addition.
    pub const fn saturating_add(self, other: Ledgers) -> Ledgers {
        Ledgers(self.0.saturating_add(other.0))
    }

    /// Saturating subtraction.
    pub const fn saturating_sub(self, other: Ledgers) -> Ledgers {
        Ledgers(self.0.saturating_sub(other.0))
    }

    /// Returns `true` if `self` is strictly before `other`.
    pub const fn is_before(self, other: Ledgers) -> bool {
        self.0 < other.0
    }

    /// Returns `true` if `self` is at or after `other`.
    pub const fn is_at_or_after(self, other: Ledgers) -> bool {
        self.0 >= other.0
    }

    /// Returns `true` if `self` is strictly after `other`.
    pub const fn is_after(self, other: Ledgers) -> bool {
        self.0 > other.0
    }

    /// Returns the later of the two values.
    pub const fn max(self, other: Ledgers) -> Ledgers {
        if self.0 >= other.0 {
            self
        } else {
            other
        }
    }

    /// Returns the earlier of the two values.
    pub const fn min(self, other: Ledgers) -> Ledgers {
        if self.0 <= other.0 {
            self
        } else {
            other
        }
    }

    /// Convert to wall-clock seconds using the given ledger close time
    /// (seconds per ledger). Saturates at `u64::MAX`.
    ///
    /// A `ledger_close_seconds` of zero is treated as
    /// [`ASSUMED_LEDGER_CLOSE_SECONDS`].
    pub const fn to_seconds(self, ledger_close_seconds: u64) -> Seconds {
        let close = if ledger_close_seconds == 0 {
            ASSUMED_LEDGER_CLOSE_SECONDS
        } else {
            ledger_close_seconds
        };
        Seconds((self.0 as u64).saturating_mul(close))
    }

    /// Convert to wall-clock seconds using the default assumed close time.
    pub const fn to_seconds_default(self) -> Seconds {
        self.to_seconds(ASSUMED_LEDGER_CLOSE_SECONDS)
    }
}

/// Read the current ledger timestamp as `Seconds`.
pub fn now_seconds(env: &Env) -> Seconds {
    Seconds(env.ledger().timestamp())
}

/// Read the current ledger sequence as `Ledgers`.
pub fn now_ledgers(env: &Env) -> Ledgers {
    Ledgers(env.ledger().sequence())
}

// ---------------------------------------------------------------------------
// Time constants
// ---------------------------------------------------------------------------

/// Number of ledgers in a day, assuming a 5-second ledger close time.
///
/// Kept for backwards compatibility with stored data and for conversions.
pub const DAY_IN_LEDGERS: Ledgers = Ledgers(17_280);

/// Number of seconds in a day.
pub const DAY_IN_SECONDS: Seconds = Seconds(86_400);

/// Admin timelock: wall-clock delay before a queued admin change can be
/// applied.
#[cfg(not(feature = "testing-short-delays"))]
pub const ADMIN_TIMELOCK: Seconds = Seconds(3 * 86_400);
/// Short e2e admin timelock (20 seconds, ~4 ledgers).
#[cfg(feature = "testing-short-delays")]
pub const ADMIN_TIMELOCK: Seconds = Seconds(20);
/// Alias matching the unit-suffixed name used by callers/tests.
pub const ADMIN_TIMELOCK_SECONDS: Seconds = ADMIN_TIMELOCK;

/// Admin timelock expressed in ledgers at the assumed close time.
///
/// Retained for compatibility with pending admin changes created before the
/// migration to wall-clock time.
#[cfg(not(feature = "testing-short-delays"))]
pub const ADMIN_TIMELOCK_LEDGERS: Ledgers = Ledgers(3 * 17_280);
#[cfg(feature = "testing-short-delays")]
pub const ADMIN_TIMELOCK_LEDGERS: Ledgers = Ledgers(4);

/// Upgrade timelock expressed in ledgers.
pub const UPGRADE_TIMELOCK_LEDGERS: Ledgers = Ledgers(3 * 17_280);

/// Recovery delay: wall-clock delay between initiating a recovery and being
/// able to execute it.
#[cfg(not(feature = "testing-short-delays"))]
pub const RECOVERY_DELAY: Seconds = Seconds(3 * 86_400);
/// Short e2e recovery delay (20 seconds, ~4 ledgers).
#[cfg(feature = "testing-short-delays")]
pub const RECOVERY_DELAY: Seconds = Seconds(20);
/// Alias matching the unit-suffixed name used by callers/tests.
pub const RECOVERY_DELAY_SECONDS: Seconds = RECOVERY_DELAY;

/// Recovery delay expressed in ledgers at the assumed close time.
///
/// Retained for compatibility with pending recoveries created before the
/// migration to wall-clock time.
#[cfg(not(feature = "testing-short-delays"))]
pub const RECOVERY_DELAY_LEDGERS: Ledgers = Ledgers(3 * 17_280);
#[cfg(feature = "testing-short-delays")]
pub const RECOVERY_DELAY_LEDGERS: Ledgers = Ledgers(4);

/// Minimum delay between a commit and its reveal, in ledgers.
///
/// This is an anti-front-running delay: it cares about ordering, not about
/// elapsed wall-clock time.
#[cfg(not(feature = "testing-short-delays"))]
pub const MIN_REVEAL_DELAY: Ledgers = Ledgers(1);
/// Short e2e value matching `constants::MIN_REVEAL_DELAY`.
#[cfg(feature = "testing-short-delays")]
pub const MIN_REVEAL_DELAY: Ledgers = Ledgers(5);

/// Window during which a commit may be revealed, in ledgers.
pub const REVEAL_WINDOW: Ledgers = Ledgers(DAY_IN_LEDGERS.0);

/// Minimum interval between two updates of the same record, in ledgers.
pub const MIN_UPDATE_INTERVAL_LEDGERS: Ledgers = Ledgers(DAY_IN_LEDGERS.0);

/// Maximum interval between two updates of the same record, in ledgers.
pub const MAX_UPDATE_INTERVAL_LEDGERS: Ledgers = Ledgers(30 * DAY_IN_LEDGERS.0);

/// Time-to-live of a claim commit, in ledgers.
pub const CLAIM_COMMIT_TTL: Ledgers = Ledgers(DAY_IN_LEDGERS.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_arithmetic_saturates() {
        assert_eq!(Seconds(5).saturating_add(Seconds(7)), Seconds(12));
        assert_eq!(Seconds(5).saturating_sub(Seconds(7)), Seconds(0));
        assert_eq!(
            Seconds(u64::MAX).saturating_add(Seconds(1)),
            Seconds(u64::MAX)
        );
    }

    #[test]
    fn ledgers_arithmetic_saturates() {
        assert_eq!(Ledgers(5).saturating_add(Ledgers(7)), Ledgers(12));
        assert_eq!(Ledgers(5).saturating_sub(Ledgers(7)), Ledgers(0));
        assert_eq!(
            Ledgers(u32::MAX).saturating_add(Ledgers(1)),
            Ledgers(u32::MAX)
        );
    }

    #[test]
    fn comparisons() {
        assert!(Seconds(1).is_before(Seconds(2)));
        assert!(Seconds(2).is_at_or_after(Seconds(2)));
        assert!(Seconds(3).is_after(Seconds(2)));
        assert_eq!(Seconds(1).max(Seconds(2)), Seconds(2));
        assert_eq!(Seconds(1).min(Seconds(2)), Seconds(1));

        assert!(Ledgers(1).is_before(Ledgers(2)));
        assert!(Ledgers(2).is_at_or_after(Ledgers(2)));
        assert!(Ledgers(3).is_after(Ledgers(2)));
        assert_eq!(Ledgers(1).max(Ledgers(2)), Ledgers(2));
        assert_eq!(Ledgers(1).min(Ledgers(2)), Ledgers(1));
    }

    #[test]
    fn conversion_rounds_up() {
        // 6 seconds at 5s/ledger rounds up to 2 ledgers.
        assert_eq!(Seconds(6).to_ledgers(5), Ledgers(2));
        assert_eq!(Seconds(5).to_ledgers(5), Ledgers(1));
        assert_eq!(Seconds(0).to_ledgers(5), Ledgers(0));
    }

    #[test]
    fn conversion_uses_default_close_time() {
        assert_eq!(DAY_IN_SECONDS.to_ledgers_default(), DAY_IN_LEDGERS);
        assert_eq!(DAY_IN_LEDGERS.to_seconds_default(), DAY_IN_SECONDS);
    }

    #[test]
    fn conversion_with_zero_close_time_falls_back_to_default() {
        assert_eq!(Seconds(10).to_ledgers(0), Seconds(10).to_ledgers_default());
        assert_eq!(Ledgers(10).to_seconds(0), Ledgers(10).to_seconds_default());
    }

    #[test]
    fn conversion_saturates() {
        assert_eq!(Seconds(u64::MAX).to_ledgers(1), Ledgers(u32::MAX));
        assert_eq!(Ledgers(u32::MAX).to_seconds(2), Seconds(8_589_934_590));
    }

    #[test]
    fn constants_are_consistent() {
        assert_eq!(ADMIN_TIMELOCK.to_ledgers_default(), ADMIN_TIMELOCK_LEDGERS);
        assert_eq!(RECOVERY_DELAY.to_ledgers_default(), RECOVERY_DELAY_LEDGERS);
        assert_eq!(DAY_IN_SECONDS.to_ledgers_default(), DAY_IN_LEDGERS);
    }
}
