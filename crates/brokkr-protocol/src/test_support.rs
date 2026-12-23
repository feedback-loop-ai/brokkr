//! What the suites of the crates above read of this crate's internals, and
//! nothing else (decision 0132 slices 2B and 3B): each is one crate-private
//! reading, handed out whole. Compiled only with the `test-support` feature,
//! which the drivers' and the hands' development edges alone turn on, so no
//! shipped build has it.

use crate::native_controls::grammar::{self, Bound, Command, Unisolated};
pub use crate::native_controls::read::Unread;
use crate::native_controls::{mcp, read, SandboxIntent, State};

/// A command's capability state as the final check reads it, or the typed
/// [`Unread`] fault it cannot be read for.
pub fn read_state(command: &Command, bound: Bound<'_>) -> Result<State, Unread> {
    read::read_state(command, bound)
}

/// The sandbox class a command's one permission profile renders bound to
/// `bound`.
pub fn profile(command: &Command, bound: Bound<'_>) -> Result<Option<SandboxIntent>, Unisolated> {
    grammar::profile(command, bound)
}

/// The part of a Codex box's transport `hands` do not carry.
pub fn untransported(provider: &str, hands: &Command, bound: Bound<'_>) -> Option<&'static str> {
    mcp::untransported(provider, hands, bound)
}

/// `value` as the body of a TOML basic string.
pub fn toml_basic(value: &str) -> String {
    mcp::toml_basic(value)
}

/// The word a sandbox class is written as.
pub fn sandbox_word(class: SandboxIntent) -> &'static str {
    class.word()
}

/// Make `command`'s child lead a session of its own, as the subreaper the
/// engine makes every driver.
#[cfg(target_os = "linux")]
pub fn detached(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: `detach` is async-signal-safe, as every driver's pre-exec.
    unsafe { command.pre_exec(crate::process::detach) };
}

/// `pid`'s own children, each as its pid and whether it stands a zombie;
/// `None` when the listing cannot be read.
#[cfg(target_os = "linux")]
pub fn children_of(pid: i32) -> Option<Vec<(i32, bool)>> {
    crate::process::child_states(pid)
}

/// How many times this process has read the host's full process table.
#[cfg(target_os = "linux")]
pub fn full_table_reads() -> usize {
    crate::process::snapshots()
}

/// Serve the reaper's registry with no reaper started, so the spawn door
/// holds each child and no sweep releases it.
#[cfg(target_os = "linux")]
pub fn serve_unswept() {
    crate::process::reaper::serve_unswept();
}

/// The pid of each child the reaper's registry holds, in order.
#[cfg(target_os = "linux")]
pub fn held_pids() -> Vec<i32> {
    crate::process::reaper::held_pids()
}
