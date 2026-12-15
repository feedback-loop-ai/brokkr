//! Owned backend lock guards and session-bound storage ports (decision 0148,
//! decision 0156 ruling 4).

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use super::{CoordinationStore, EventLog, ProjectionStore};

type LivenessCheck = Arc<Mutex<Box<dyn FnMut() -> bool + Send>>>;
type CoGuardHook = Box<dyn Fn(Option<LivenessProbe>) + Send>;

/// Standalone liveness probe cloned from a checked [`PortLock`] so another
/// session's transaction can verify the lock is still held before committing.
pub struct LivenessProbe {
    check: Box<dyn Fn() -> bool + Send>,
    postgres_advisory_lock: Option<(i32, i64, i64)>,
}

impl LivenessProbe {
    /// Whether the probed lock is still held.
    pub fn is_held(&self) -> bool {
        (self.check)()
    }

    /// The PostgreSQL backend PID, advisory key, and fence epoch when this is a PG lock.
    pub fn postgres_advisory_lock(&self) -> Option<(i32, i64, i64)> {
        self.postgres_advisory_lock
    }
}

/// Session-bound storage ports backed by the exact database session holding a
/// [`PortLock`] (for example, a PostgreSQL connection holding a session
/// advisory lock; decision 0156 ruling 4).
pub struct SessionPorts {
    pub event_log: Option<Box<dyn EventLog + Send>>,
    pub projections: Option<Box<dyn ProjectionStore + Send>>,
    pub coordination: Option<Box<dyn CoordinationStore + Send>>,
}

/// Owned backend lock guard (such as a PostgreSQL session advisory lock held on
/// a dedicated connection) released automatically when dropped (decision 0071
/// ruling 2 closure seam).
pub struct PortLock {
    release: Option<Box<dyn FnOnce() + Send>>,
    check: Option<LivenessCheck>,
    session: Option<SessionPorts>,
    co_guard: Option<CoGuardHook>,
    postgres_advisory_lock: Option<(i32, i64, i64)>,
}

impl PortLock {
    /// Wrap a release closure invoked once on drop.
    pub fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
            check: None,
            session: None,
            co_guard: None,
            postgres_advisory_lock: None,
        }
    }

    /// Wrap a release closure beside a liveness check invoked before
    /// re-granting work under this lock (such as verifying a remote advisory
    /// lock session is still connected).
    pub fn checked(
        release: impl FnOnce() + Send + 'static,
        check: impl FnMut() -> bool + Send + 'static,
    ) -> Self {
        Self {
            release: Some(Box::new(release)),
            check: Some(Arc::new(Mutex::new(Box::new(check)))),
            session: None,
            co_guard: None,
            postgres_advisory_lock: None,
        }
    }

    /// Wrap a release closure, liveness check, and session-bound storage ports
    /// executing writes through the same database session that holds the lock.
    pub fn with_session(
        release: impl FnOnce() + Send + 'static,
        check: impl FnMut() -> bool + Send + 'static,
        session: SessionPorts,
    ) -> Self {
        Self {
            release: Some(Box::new(release)),
            check: Some(Arc::new(Mutex::new(Box::new(check)))),
            session: Some(session),
            co_guard: None,
            postgres_advisory_lock: None,
        }
    }

    /// Attach a closure seam that binds or clears an additional peer-lock check
    /// inside this session's transactions (used when a single write requires
    /// two held locks, such as `CreateRunWithEventsFenced`; decision 0156
    /// ruling 4).
    pub fn with_co_guard_hook(
        mut self,
        hook: impl Fn(Option<LivenessProbe>) + Send + 'static,
    ) -> Self {
        self.co_guard = Some(Box::new(hook));
        self
    }

    /// Identify this advisory lock and its fence epoch so another PostgreSQL
    /// session can serialize against it inside its own committing transaction.
    pub fn with_postgres_advisory_lock(mut self, pid: i32, key: i64, epoch: i64) -> Self {
        self.postgres_advisory_lock = Some((pid, key, epoch));
        self
    }

    /// Whether the underlying backend lock is still held. Locks without a
    /// remote session check (such as local `flock` guards) report `true`.
    pub fn is_held(&mut self) -> bool {
        self.check
            .as_ref()
            .is_none_or(|check| (check.lock().unwrap_or_else(PoisonError::into_inner))())
    }

    /// Clone a standalone liveness probe for this lock when it carries a
    /// liveness check, so a peer session's transaction can verify this lock is
    /// still held before committing.
    pub fn liveness_probe(&self) -> Option<LivenessProbe> {
        self.check.as_ref().map(|check| {
            let check = Arc::clone(check);
            LivenessProbe {
                check: Box::new(move || (check.lock().unwrap_or_else(PoisonError::into_inner))()),
                postgres_advisory_lock: self.postgres_advisory_lock,
            }
        })
    }

    /// Bind or clear an additional peer-lock check for this lock's session
    /// transactions. Returns `true` when the lock carries a co-guard hook.
    pub fn set_peer_guard(&self, check: Option<LivenessProbe>) -> bool {
        match self.co_guard.as_ref() {
            Some(hook) => {
                hook(check);
                true
            }
            None => false,
        }
    }

    /// Session-bound storage ports executing writes on the session that holds
    /// this lock, when the backend provides them (such as PostgreSQL).
    pub fn session_ports(&self) -> Option<&SessionPorts> {
        self.session.as_ref()
    }
}

impl Drop for PortLock {
    fn drop(&mut self) {
        self.release.take().expect("PortLock dropped once")();
    }
}

impl fmt::Debug for PortLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortLock").finish_non_exhaustive()
    }
}

/// Outcome of attempting to acquire a backend-level run or dispatch lock
/// through [`CoordinationStore`] (decision 0071 ruling 3).
#[derive(Debug)]
pub enum PortLockOutcome {
    /// This caller acquired the lock and holds it until the guard drops.
    Acquired(PortLock),
    /// Another active process or session holds the lock.
    Contended,
    /// This backend relies on local filesystem locks (`flock`) beside its
    /// configured local path rather than remote session locks.
    LocalFilesystem,
}

/// Queue-entry state observed during subject resolution and pinned inside the
/// committing `queue_adopt_port` / `queue_spawn_port` transaction (decision
/// 0156 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryPin {
    /// Entry was `Claimed` for this exact `run_id`.
    Claimed(String),
    /// Entry was not `Claimed` (for example `Launching` with `run_id IS NULL`,
    /// or absent), so any concurrent `LinkPort` moving it to `Claimed` refuses.
    NotClaimed,
}
