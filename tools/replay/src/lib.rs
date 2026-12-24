//! Reference event replayer library. Rebuilds contract state from decoded
//! events so indexers, tests, and tooling can share the same fold semantics.

pub mod decode;
pub mod live;
pub mod state;

pub use state::{diff, Diff, Event, State};

/// Folds `events` into a [`State`], panicking if the stream contains an
/// unsupported or malformed event. Use [`try_fold`] for a fallible variant.
pub fn fold(events: &[Event]) -> State {
    try_fold(events).expect("event stream must be replayable")
}

/// Folds `events` in ledger order into a [`State`].
pub fn try_fold(events: &[Event]) -> Result<State, String> {
    State::replay(events)
}
