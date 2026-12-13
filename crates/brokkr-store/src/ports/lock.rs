//! Owned backend lock guards and session-bound storage ports (decision 0148,
//! decision 0156 ruling 4).

use std::fmt;

use super::{CoordinationStore, EventLog, ProjectionStore};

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
    check: Option<Box<dyn FnMut() -> bool + Send>>,
    session: Option<SessionPorts>,
}

impl PortLock {
    /// Wrap a release closure invoked once on drop.
    pub fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
            check: None,
            session: None,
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
            check: Some(Box::new(check)),
            session: None,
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
            check: Some(Box::new(check)),
            session: Some(session),
        }
    }

    /// Whether the underlying backend lock is still held. Locks without a
    /// remote session check (such as local `flock` guards) report `true`.
    pub fn is_held(&mut self) -> bool {
        self.check.as_mut().is_none_or(|check| check())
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
