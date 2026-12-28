//! A process run to its exit or a deadline outside the driver protocol:
//! the harness probe's launch (#484). It is one of the engine's live
//! attempts, so the tracker neither reaps it nor takes it for a stray, and
//! its tree ends as a driver's does.

use std::process::{Command, ExitStatus};
use std::time::Instant;

use super::attempts::Attempt;
use super::spawned::Spawned;
use super::{tree, Bounds, Host, Unsettled};

/// A process run to its exit or a deadline outside the driver protocol:
/// the harness probe's launch (#484). It is one of the engine's live
/// attempts, so the tracker neither reaps it nor takes it for a stray
/// (`attempts`), and its tree ends as a driver's does (`tree::end`).
pub struct Launched {
    pub child: Spawned,
    attempt: Attempt,
}

impl Launched {
    /// Spawn `builder`, leading a session of its own (`attempts`).
    pub fn spawn(builder: &mut Command) -> std::io::Result<Self> {
        let (child, attempt) = Attempt::spawn(builder, Host::REAL)?;
        Ok(Launched { child, attempt })
    }

    /// [`Launched::spawn`] for one Git question. A dispatch asks many, one
    /// after another, so where the host lets the engine adopt what a child
    /// leaves, neither the spawn nor the end of a question that left
    /// nothing reads the full process table (#1088).
    pub fn question(builder: &mut Command) -> std::io::Result<Self> {
        let (child, attempt) = Attempt::ask(builder, Host::REAL)?;
        Ok(Launched { child, attempt })
    }

    /// Has the leader exited? Observed without reaping it, so the group
    /// id stays the launch's.
    pub fn exited(&self) -> bool {
        tree::exited(rustix::process::Pid::from_child(&self.child))
    }

    /// End the tree now: the group and every descendant recorded under
    /// it killed, the leader reaped, and the table read settled. The
    /// leader's status preserves signal termination as well as a code.
    pub fn end(mut self) -> Result<ExitStatus, Unsettled> {
        tree::end(
            &mut self.child,
            &self.attempt,
            Instant::now(),
            &Bounds::DEFAULT,
            Host::REAL,
        )
    }
}
