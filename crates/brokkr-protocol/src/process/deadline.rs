//! When a driver's watchdog kills it: a length counted from the moment the
//! watchdog arms, which every attempt takes, or one absolute instant that
//! no work before the watchdog arms can move, which a cool-down probe
//! takes so that its kill is never later than its route's hold ends (fix
//! rounds 0106b1r6, D1, and 0106b1r9, E1).
//!
//! A probe's instant is checked once more at the fork itself: under the
//! registry's lock, after the read of the process table that admits the
//! driver and as the last step before the spawn, on the caller's own clock
//! and on the monotonic one its kill is carried on, read in that order. One
//! already past on either is not spawned ([`SpawnError::Late`]), one that
//! passes while the caller's clock is read included. Its watchdog waits
//! toward that instant in slices of at most [`SLICE`], reading the
//! monotonic clock again on every wake, so a thread descheduled anywhere
//! in its wait kills at most one slice past the target or past its pause's
//! end (fix rounds 0106b1r13, M1, and 0106b1r15, M2). A length's watchdog
//! waits to the instant its arming plus that length names, the same way.

use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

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
    /// When the watchdog kills, on the monotonic clock: the caller's own
    /// deadline, which the spawn carries as it is and never derives again
    /// from a later reading of any clock.
    pub kill: Instant,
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

/// A monotonic reading of the host's `CLOCK_MONOTONIC` (elapsed time since
/// its boot epoch), shared across processes on the same host (Linux and macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct MonoInstant(Duration);

impl MonoInstant {
    pub(super) fn now() -> Self {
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

    #[cfg(test)]
    pub(super) fn from_duration(duration: Duration) -> Self {
        Self(duration)
    }

    pub(super) fn checked_add(self, length: Duration) -> Option<Self> {
        let sum = self.0.checked_add(length)?;
        u64::try_from(sum.as_millis()).ok()?;
        Some(Self(sum))
    }

    pub(super) fn saturating_add(self, length: Duration) -> Self {
        Self(self.0.saturating_add(length))
    }

    pub(super) fn as_millis(self) -> u64 {
        self.0.as_millis().min(u128::from(u64::MAX)) as u64
    }

    pub(super) fn saturating_duration_since(&self, earlier: Self) -> Duration {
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

/// A spawn's deadline once the fork check passed: an attempt's length whose
/// clock arms after spawn and pipe setup, or a probe's absolute instant
/// carried verbatim from [`By::kill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForkedDeadline {
    After(Duration),
    At { kill: Instant, armed: Duration },
}

impl ForkedDeadline {
    /// Arm the deadline after spawn and pipe setup finish. For `After`,
    /// `CLOCK_MONOTONIC` is sampled once so the watchdog and
    /// [`DriverProcess::deadline_mono_ms`] read that exact instant; for `At`,
    /// [`By::kill`] is carried verbatim and never re-derived.
    pub(super) fn arm(self) -> Deadline {
        self.arm_on(MonoInstant::now)
    }

    fn arm_on(self, mono_now: impl Fn() -> MonoInstant) -> Deadline {
        match self {
            Self::After(length) => Deadline::Mono {
                kill: mono_now().saturating_add(length),
                armed: length,
            },
            Self::At { kill, armed } => Deadline::At { kill, armed },
        }
    }
}

impl Arm<'_> {
    /// Validate the spawn's deadline before the fork: `Err(Late)` for an
    /// absolute deadline already past (which spawns nothing), and
    /// `Err(Overflow)` for an attempt timeout length that cannot be
    /// represented on the host's `CLOCK_MONOTONIC` (checked before any fork,
    /// without arming the attempt's clock early).
    ///
    /// For `Arm::By`, the caller's clock is read first, then `Instant::now()`,
    /// so a deadline that passes while the caller's clock is read refuses the
    /// spawn (fix round 0106b1r13, M1) while `by.kill` is carried verbatim and
    /// never re-derived from a second clock.
    pub(super) fn at_fork(self) -> Result<ForkedDeadline, ForkDeadlineError> {
        self.at_fork_on(Instant::now, MonoInstant::now)
    }

    /// [`Arm::at_fork`] with injected clocks so clock ordering and overflow
    /// are proved on no wall time (fix round 0106b1r14, M2).
    fn at_fork_on(
        self,
        inst_now: impl Fn() -> Instant,
        mono_now: impl Fn() -> MonoInstant,
    ) -> Result<ForkedDeadline, ForkDeadlineError> {
        match self {
            Arm::After(length) => {
                mono_now()
                    .checked_add(length)
                    .ok_or(ForkDeadlineError::Overflow {
                        seconds: length.as_secs(),
                    })?;
                Ok(ForkedDeadline::After(length))
            }
            Arm::By(by) => {
                let left = (by.left)();
                let ahead = inst_now() < by.kill;
                left.filter(|_| ahead)
                    .map(|armed| ForkedDeadline::At {
                        kill: by.kill,
                        armed,
                    })
                    .ok_or(ForkDeadlineError::Late)
            }
        }
    }
}

/// A driver's armed deadline: one `CLOCK_MONOTONIC` instant shared by the
/// watchdog and [`DriverProcess::deadline_mono_ms`] (`Mono`, for every attempt
/// length), or a cool-down probe's exact [`By::kill`] instant (`At`), carried
/// verbatim without ever re-deriving from a second clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Deadline {
    Mono { kill: MonoInstant, armed: Duration },
    At { kill: Instant, armed: Duration },
}

impl Deadline {
    /// The encoded millisecond timestamp on `CLOCK_MONOTONIC` for this
    /// deadline. For `Mono`, read directly from the watchdog's single sample;
    /// for `At`, translated from `kill` with `CLOCK_MONOTONIC` sampled before
    /// `Instant::now()` so a pause never shifts the child's deadline past the
    /// watchdog's `kill` instant.
    pub(super) fn mono_ms(self) -> u64 {
        match self {
            Self::Mono { kill, .. } => kill.as_millis(),
            Self::At { kill, .. } => instant_to_mono_ms(kill),
        }
    }

    /// The length the kill's words name.
    pub(super) fn armed(self) -> Duration {
        match self {
            Self::Mono { armed, .. } | Self::At { armed, .. } => armed,
        }
    }

    /// How long remains until this deadline plus `drain`, or `None` once past.
    pub(super) fn remaining_with_drain(self, drain: Duration) -> Option<Duration> {
        match self {
            Self::Mono { kill, .. } => kill
                .saturating_add(drain)
                .checked_duration_since(MonoInstant::now()),
            Self::At { kill, .. } => (kill + drain).checked_duration_since(Instant::now()),
        }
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
            let expired = match self {
                Self::Mono { kill, .. } => wait_until(
                    kill,
                    MonoInstant::saturating_duration_since,
                    || {},
                    MonoInstant::now,
                    recv,
                ),
                Self::At { kill, .. } => wait_until(
                    kill,
                    Instant::saturating_duration_since,
                    || {},
                    Instant::now,
                    recv,
                ),
            };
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
/// target or past the pause's end (fix round 0106b1r15, M2, the bar the
/// operator ruled).
fn wait_until<T: Copy + Ord>(
    target: T,
    remaining: impl Fn(&T, T) -> Duration,
    mut pause: impl FnMut(),
    now: impl Fn() -> T,
    mut recv: impl FnMut(Duration) -> Result<(), RecvTimeoutError>,
) -> bool {
    loop {
        let wait = remaining(&target, now()).min(SLICE);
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

fn instant_to_mono_ms(kill: Instant) -> u64 {
    instant_to_mono_ms_at(kill, MonoInstant::now(), Instant::now())
}

fn instant_to_mono_ms_at(kill: Instant, mono_now: MonoInstant, inst_now: Instant) -> u64 {
    let remaining = kill.saturating_duration_since(inst_now);
    mono_now.saturating_add(remaining).as_millis()
}

/// The longest any watchdog waits before it reads the clock again (fix
/// round 0106b1r15, M2).
const SLICE: Duration = Duration::from_millis(10);

/// Maximum horizon ahead of `now` accepted when decoding a monotonic deadline
/// so `Instant + Duration` never overflows on Linux or macOS.
const MAX_DEADLINE_HORIZON_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// Recover a local monotonic `Instant` from a host `CLOCK_MONOTONIC` deadline
/// in milliseconds produced by [`DriverProcess::deadline_mono_ms`]. A deadline
/// already at or before now maps to `now`, and a deadline further ahead than
/// `MAX_DEADLINE_HORIZON_MS` is clamped.
///
/// `Instant::now()` is sampled before `CLOCK_MONOTONIC`, so any deschedule
/// between the two samples only moves the decoded instant earlier (never past
/// the watchdog's kill instant).
pub fn instant_from_monotonic_ms(deadline_ms: u64) -> Instant {
    instant_from_monotonic_ms_at(deadline_ms, Instant::now(), MonoInstant::now().as_millis())
}

fn instant_from_monotonic_ms_at(deadline_ms: u64, now: Instant, mono_now_ms: u64) -> Instant {
    let remaining_ms = deadline_ms
        .saturating_sub(mono_now_ms)
        .min(MAX_DEADLINE_HORIZON_MS);
    now + Duration::from_millis(remaining_ms)
}

fn timespec_to_duration(tv_sec: i64, tv_nsec: i64) -> Duration {
    let secs = tv_sec.max(0) as u64;
    let nanos = tv_nsec.clamp(0, 999_999_999) as u32;
    Duration::new(secs, nanos)
}

#[cfg(test)]
mod tests;
