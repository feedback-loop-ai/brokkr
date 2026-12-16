//! When a driver's watchdog kills it: for every attempt, a length whose
//! single target instant is resolved at the fork from one `CLOCK_MONOTONIC`
//! read (so fork, pipe and reader setup time comes out of the timeout), or
//! one absolute instant that no work before the watchdog arms can move,
//! which a cool-down probe takes so that its kill is never later than its
//! route's hold ends (fix rounds 0106b1r6, D1, and 0106b1r9, E1). The
//! watchdog runs on `CLOCK_MONOTONIC` for every harness, so on macOS it
//! counts through host sleep where `std::time::Instant`
//! (`CLOCK_UPTIME_RAW`) pauses.
//!
//! A probe's instant is checked once more at the fork itself: under the
//! registry's lock, after the read of the process table that admits the
//! driver and as the last step before the spawn, on the caller's own clock
//! and on the `CLOCK_MONOTONIC` clock its kill is carried on, read in that
//! order. One already past on either is not spawned ([`SpawnError::Late`]),
//! one that passes while the caller's clock is read included. Its watchdog
//! waits toward that instant in slices of at most [`SLICE`], reading
//! `CLOCK_MONOTONIC` again on every wake, so a thread descheduled anywhere
//! in its wait kills at most one slice past the target or past its pause's
//! end (fix rounds 0106b1r13, M1, and 0106b1r15, M2). A length's watchdog
//! checks and resolves its single target instant once at the fork and waits
//! to that exact instant on the same `CLOCK_MONOTONIC` clock end to end.

use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use rustix::process::Pid;

use super::tree::Host;
use super::{Attempt, DriverProcess, Limits, SpawnEnv, SpawnError};

impl DriverProcess {
    /// [`DriverProcess::spawn`] by the absolute deadline `by`: the fork
    /// reads `by.left` immediately before it spawns, refusing one already
    /// past, and the watchdog kills at `by.kill`, whatever passed between
    /// the caller's taking it and the watchdog's arming.
    pub fn spawn_by(
        command: &[String],
        workdir: &std::path::Path,
        by: By<'_>,
        env: &SpawnEnv,
    ) -> Result<Self, SpawnError> {
        let deadline = Some(Arm::By(by));
        Self::spawn_limited(command, workdir, deadline, env, Host::REAL, Limits::DEFAULT)
    }
}

/// An absolute deadline, as [`DriverProcess::spawn_by`] takes it.
#[derive(Clone, Copy)]
pub struct By<'a> {
    /// When the watchdog kills, on the host `CLOCK_MONOTONIC` clock: the
    /// caller's own deadline, which the spawn carries as it is and never
    /// derives again from a later reading of any clock.
    pub kill: MonoInstant,
    /// What remains to the deadline on the caller's own clock, read at the
    /// fork under the registry's lock: `None` once it has passed, and the
    /// length the kill's words name otherwise.
    pub left: &'a dyn Fn() -> Option<Duration>,
}

/// A spawn's deadline before the fork: a length, or an absolute one the
/// fork reads last.
#[derive(Clone, Copy)]
pub(super) enum Arm<'a> {
    After(Duration),
    By(By<'a>),
}

/// A reading of the host's `CLOCK_MONOTONIC` (elapsed time since its boot
/// epoch), shared directly between the runtime watchdog and drivers on the
/// same host (Linux and macOS) without converting through `std::time::Instant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MonoInstant(Duration);

impl MonoInstant {
    /// Read the host's `CLOCK_MONOTONIC` clock once.
    pub fn now() -> Self {
        let mut ts = std::mem::MaybeUninit::<libc::timespec>::zeroed();
        // SAFETY: `CLOCK_MONOTONIC` is supported on Linux and macOS, and `ts`
        // is zeroed writable memory sized for `timespec`, so it is initialized
        // whatever the call does.
        let ts = unsafe {
            libc::clock_gettime(libc::CLOCK_MONOTONIC, ts.as_mut_ptr());
            ts.assume_init()
        };
        Self(timespec_to_duration(ts.tv_sec, ts.tv_nsec))
    }

    /// Reconstruct a host `CLOCK_MONOTONIC` instant from a millisecond
    /// timestamp produced by [`DriverProcess::deadline_mono_ms`] without
    /// sampling any clock or clamping the horizon.
    pub fn from_millis(ms: u64) -> Self {
        Self(Duration::from_millis(ms))
    }

    #[cfg(test)]
    pub(super) fn from_duration(duration: Duration) -> Self {
        Self(duration)
    }

    /// Add `length` to this instant, returning `None` if the sum cannot be
    /// represented in millisecond wire form (`u64`) on `CLOCK_MONOTONIC`.
    pub fn checked_add(self, length: Duration) -> Option<Self> {
        let sum = Self(self.0.checked_add(length)?);
        sum.checked_millis()?;
        Some(sum)
    }

    /// Add `length` to this instant, saturating on overflow.
    pub fn saturating_add(self, length: Duration) -> Self {
        Self(self.0.saturating_add(length))
    }

    /// Subtract `length` from this instant, saturating at zero.
    pub fn saturating_sub(self, length: Duration) -> Self {
        Self(self.0.saturating_sub(length))
    }

    pub(super) fn checked_millis(self) -> Option<u64> {
        u64::try_from(self.0.as_millis()).ok()
    }

    pub(super) fn as_millis(self) -> u64 {
        self.0.as_millis().min(u128::from(u64::MAX)) as u64
    }

    /// Elapsed duration from `earlier` to `self`, or [`Duration::ZERO`] if
    /// `self` is not later than `earlier`.
    pub fn saturating_duration_since(&self, earlier: Self) -> Duration {
        self.0.saturating_sub(earlier.0)
    }

    pub(super) fn checked_duration_since(self, earlier: Self) -> Option<Duration> {
        self.0.checked_sub(earlier.0)
    }
}

/// Why resolving a spawn's deadline before the fork refused to launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForkDeadlineError {
    Late,
    Overflow { seconds: u64 },
}

impl Arm<'_> {
    /// Validate and resolve the spawn's single deadline target before the
    /// fork: `Err(Late)` for an absolute deadline already past (which spawns
    /// nothing), and `Err(Overflow)` for any target that cannot be represented
    /// in millisecond wire form (`u64`) on the host's `CLOCK_MONOTONIC`.
    ///
    /// For `Arm::After`, `CLOCK_MONOTONIC` is sampled once before the fork and
    /// added with [`MonoInstant::checked_add`]; that exact checked target is
    /// carried verbatim to the watchdog and [`DriverProcess::deadline_mono_ms`]
    /// with no second addition or silent saturation after spawn.
    ///
    /// For `Arm::By`, the caller's clock is read first, then `CLOCK_MONOTONIC`,
    /// so a deadline that passes while the caller's clock is read refuses the
    /// spawn (fix round 0106b1r13, M1) while `by.kill` is verified
    /// representable and carried verbatim without re-deriving from a second
    /// clock.
    pub(super) fn at_fork(self) -> Result<Deadline, ForkDeadlineError> {
        self.at_fork_on(MonoInstant::now)
    }

    /// [`Arm::at_fork`] with an injected monotonic clock so clock ordering,
    /// single-target resolution, and overflow are proved on no wall time (fix
    /// round 0106b1r14, M2).
    fn at_fork_on(self, mono_now: impl Fn() -> MonoInstant) -> Result<Deadline, ForkDeadlineError> {
        match self {
            Arm::After(length) => {
                let kill = mono_now()
                    .checked_add(length)
                    .ok_or(ForkDeadlineError::Overflow {
                        seconds: length.as_secs(),
                    })?;
                Ok(Deadline {
                    kill,
                    armed: length,
                })
            }
            Arm::By(by) => {
                let left = (by.left)();
                let ahead = mono_now() < by.kill;
                let armed = left.filter(|_| ahead).ok_or(ForkDeadlineError::Late)?;
                by.kill
                    .checked_millis()
                    .ok_or(ForkDeadlineError::Overflow {
                        seconds: by.kill.0.as_secs(),
                    })?;
                Ok(Deadline {
                    kill: by.kill,
                    armed,
                })
            }
        }
    }
}

/// A driver's armed deadline: one `CLOCK_MONOTONIC` instant shared by the
/// watchdog and [`DriverProcess::deadline_mono_ms`] for both attempt lengths
/// and cool-down probes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Deadline {
    pub(super) kill: MonoInstant,
    pub(super) armed: Duration,
}

impl Deadline {
    /// The encoded millisecond timestamp on `CLOCK_MONOTONIC` for this
    /// deadline, read directly from the single sample that armed the watchdog.
    pub(super) fn mono_ms(self) -> u64 {
        self.kill.as_millis()
    }

    /// The length the kill's words name.
    pub(super) fn armed(self) -> Duration {
        self.armed
    }

    /// How long remains until this deadline plus `drain`, or `None` once past.
    pub(super) fn remaining_with_drain(self, drain: Duration) -> Option<Duration> {
        self.kill
            .saturating_add(drain)
            .checked_duration_since(MonoInstant::now())
    }

    /// The watchdog of the attempt `key`, whose driver is `child`: at this
    /// deadline it marks `timed_out` and signals the driver's group at
    /// once, waiting on neither the registry's lock nor the table's read,
    /// which another attempt may hold (fix round 0106b1r9, E1). The kill
    /// that reads the table and records what it shows follows the signal.
    /// The leader is unreaped until `finish` joins this thread, so its id
    /// still names its group when it is signalled. Dropping the sender
    /// disarms it.
    pub(super) fn watch(
        self,
        timed_out: &Arc<AtomicBool>,
        (child, key, host): (&Child, u64, Host),
    ) -> (mpsc::Sender<()>, JoinHandle<()>) {
        let (tx, rx) = mpsc::channel::<()>();
        let timed_out = Arc::clone(timed_out);
        let group = Pid::from_child(child);
        let thread = std::thread::spawn(move || {
            let recv = |wait| rx.recv_timeout(wait);
            let expired = wait_until(self.kill, || {}, MonoInstant::now, recv);
            if expired {
                timed_out.store(true, Ordering::SeqCst);
                let _ = (host.kill_group)(group);
                // A refusal here is met again, and carried, by
                // `tree::end`, whose kill reads the table and signals the
                // same tree once more.
                drop(Attempt::kill(key, host));
            }
        });
        (tx, thread)
    }
}

/// Wait through `recv`, the disarm channel's timed receive, until `target`:
/// `true` once it is reached, `false` once the watchdog is disarmed. Stable
/// std has no receive bound to an absolute instant, so no single wait is
/// longer than one [`SLICE`], and every wake reads `now` again and kills once
/// `target` has passed. A thread descheduled after a wait's sample and before
/// that wait (where a test injects `pause`) waits out at most the one slice it
/// sampled once it resumes, so its kill lands at most one slice past the
/// target or past its pause's end (fix round 0106b1r15, M2, the bar the
/// operator ruled).
fn wait_until(
    target: MonoInstant,
    mut pause: impl FnMut(),
    now: impl Fn() -> MonoInstant,
    mut recv: impl FnMut(Duration) -> Result<(), RecvTimeoutError>,
) -> bool {
    loop {
        let wait = target.saturating_duration_since(now()).min(SLICE);
        pause();
        match recv(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return false,
        }
        if now() >= target {
            return true;
        }
    }
}

/// The longest any watchdog waits before it reads the clock again (fix
/// round 0106b1r15, M2).
const SLICE: Duration = Duration::from_millis(10);

fn timespec_to_duration(tv_sec: i64, tv_nsec: i64) -> Duration {
    let secs = tv_sec.max(0) as u64;
    let nanos = tv_nsec.clamp(0, 999_999_999) as u32;
    Duration::new(secs, nanos)
}

#[cfg(test)]
mod tests;
