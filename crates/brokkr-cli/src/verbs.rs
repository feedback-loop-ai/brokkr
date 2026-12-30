//! One handler per CLI verb (decision 0071 ruling 10: a verb is a `Cmd`
//! variant plus a handler). `run_with` matches the parsed command
//! exhaustively and hands each variant's arguments to its handler here;
//! nothing in this module decides which verb runs.
//!
//! The handlers are grouped by what they do to a run:
//! - [`delivery`] starts, continues or ends one, and [`acknowledge`]
//!   answers one that is quarantined;
//! - [`queue`] keeps the runs waiting to start (decision 0068), and
//!   [`dispatch`] starts them, each handed to a driver of its own
//!   (decision 0110);
//! - [`orders`] reads work orders and journals their proposals, edits and rulings;
//! - [`readouts`] reads journals and the world, and writes nothing, as
//!   [`analytics`] does across every hearth;
//! - [`evidence`] lists the host's historical evidence roots and retires
//!   one (decision 0105);
//! - [`exchange`] moves a run's evidence across a machine's edge: anchors,
//!   exports, imports and the Looper bridge;
//! - [`setup`] prepares the workspace, its libraries and its drivers;
//! - [`probe`] measures an agent CLI outside every run.

mod acknowledge;
pub(super) mod analytics;
pub(super) mod approval;
pub(super) mod backup;
pub(super) mod delivery;
pub(super) mod dispatch;
pub(super) mod evidence;
pub(super) mod exchange;
pub(super) mod graph;
pub(super) mod orders;
pub(super) mod probe;
pub(super) mod queue;
pub(super) mod readouts;
pub(super) mod reap_sessions;
pub(super) mod receipt;
pub(super) mod serve;
pub(super) mod setup;
pub(super) mod split;
pub(super) mod sweep;

#[cfg(test)]
mod tests;
