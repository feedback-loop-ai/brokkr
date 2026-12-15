//! The thin authenticated server over any storage backend (decision
//! 0156 rulings 4 and 5).
//!
//! It serves the `/v1` contract for one backend that implements all three
//! storage ports: each connection carries one POST, its bearer token is
//! checked against the configured tokens' digests in constant time, its
//! scope is checked against the operation's, and its body is read whole,
//! bounded, and decoded closed before the backend is called. The backend
//! does every check it does for a local caller, the `expected_head` fence
//! and the hash chain among them, so a remote caller can do no less than
//! a local one.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{
    CoordinationStore, EventLog, PortLock, PortLockOutcome, ProjectionStore,
};
use brokkr_store::StoreError;
use serde::Serialize;
use uuid::Uuid;

use crate::body::{LockReply, Refusal};
use crate::lock_subject::{LockSubject, RequestSubjects};
use crate::op::Op;
use crate::token::TokenDigests;
use crate::wire::WireError;
use crate::HttpStoreError;

mod config;
pub(crate) mod dispatch;
pub(crate) mod http;
pub(crate) mod lock;
mod session;
pub(crate) mod shipped;
mod transport;

pub use config::ServerConfig;
use dispatch::{DispatchReply, WorkOp};
use http::Status;
pub(crate) use lock::{DispatchGuard, HeldLock, Hold, Leases, Locks};
use session::{ActiveLocks, PeerGuardReset};
use transport::Transport;

/// The three storage ports a served backend answers with, borrowed for
/// one request.
#[derive(Clone, Copy)]
pub struct Ports<'a> {
    pub event_log: &'a dyn EventLog,
    pub projections: &'a dyn ProjectionStore,
    pub coordination: &'a dyn CoordinationStore,
}

/// Every port of a backend that is all three.
fn every_port<B: EventLog + ProjectionStore + CoordinationStore>(backend: &B) -> Ports<'_> {
    Ports {
        event_log: backend,
        projections: backend,
        coordination: backend,
    }
}

/// An answer to one request.
pub(crate) enum Reply {
    /// A whole JSON answer.
    Whole(Status, Vec<u8>),
    /// A lock, held until the client closes the connection or the backend lock is lost.
    Held(HeldLock),
}

impl Reply {
    /// `value` as a whole JSON answer with `status`.
    pub(crate) fn json(status: Status, value: &impl Serialize) -> Reply {
        Reply::Whole(
            status,
            serde_json::to_vec(value).expect("an answer is plain JSON"),
        )
    }

    /// A refusal outside the store, by its text.
    pub(crate) fn refusal(status: Status, text: &str) -> Reply {
        Reply::json(
            status,
            &Refusal {
                refusal: text.to_string(),
            },
        )
    }
}

type RunLockHook<B> = fn(&B, &str) -> Result<PortLockOutcome, StoreError>;

/// The `/v1` contract served over one backend.
pub struct Server<B> {
    backend: Mutex<Backend<B>>,
    ports: fn(&B) -> Ports<'_>,
    run_lock: Option<RunLockHook<B>>,
    tokens: TokenDigests,
    config: ServerConfig,
    leases: Leases,
    log_id: Uuid,
    open: AtomicUsize,
    requesting: AtomicUsize,
    #[cfg(test)]
    requests: Arc<AtomicUsize>,
}

/// Bounded history of invalidated/released proof subjects so stale proofs on
/// an unrelated subject do not trigger false refusals while unknown proofs
/// (such as from before a server restart) still fail closed.
const LOST_LOCKS_MAX: usize = 1024;

/// A held lock owned under the backend mutex so every request using its proof
/// can verify the underlying backend lock is still held and close its HTTP
/// connection immediately on loss.
struct ActiveLock {
    subject: LockSubject,
    hold: Hold,
    closed: Arc<AtomicBool>,
}

/// Lock release and a request relying on that lock share the backend mutex.
struct Backend<B> {
    value: B,
    locks: BTreeMap<Uuid, ActiveLock>,
    lost_locks: VecDeque<(Uuid, LockSubject)>,
    dispatch_guard: DispatchGuard,
}

impl<B> Backend<B> {
    fn record_lost(&mut self, proof: Uuid, subject: LockSubject) {
        if self.lost_locks.len() >= LOST_LOCKS_MAX {
            self.lost_locks.pop_front();
        }
        self.lost_locks.push_back((proof, subject));
    }

    fn insert_lock(&mut self, proof: Uuid, held: HeldLock, closed: Arc<AtomicBool>) {
        self.locks.insert(
            proof,
            ActiveLock {
                subject: held.subject,
                hold: held.hold,
                closed,
            },
        );
    }

    fn invalidate_proof(&mut self, proof: Uuid) {
        if let Some(active) = self.locks.remove(&proof) {
            active.closed.store(true, Ordering::SeqCst);
            self.record_lost(proof, active.subject);
            drop(active.hold);
        }
    }

    fn invalidate_dispatch(&mut self) {
        let dispatch_proofs: Vec<Uuid> = self
            .locks
            .iter()
            .filter(|(_, active)| active.subject == LockSubject::Dispatch)
            .map(|(proof, _)| *proof)
            .collect();
        for proof in dispatch_proofs {
            self.invalidate_proof(proof);
        }
    }

    fn verify_dispatch_guard(&mut self) -> bool {
        match &mut self.dispatch_guard {
            DispatchGuard::None => true,
            DispatchGuard::Lost => false,
            DispatchGuard::Held(guard) => {
                if guard.is_held() {
                    true
                } else {
                    self.dispatch_guard.mark_lost();
                    self.invalidate_dispatch();
                    false
                }
            }
        }
    }

    fn verify_one_proof(&mut self, proof: Uuid, subjects: &RequestSubjects) -> bool {
        if subjects.is_empty() {
            return true;
        }
        let Some(active) = self.locks.get_mut(&proof) else {
            // An opaque proof from a restart or an eviction has no known
            // subject. Only the subject-less case above can safely admit it.
            return self
                .lost_locks
                .iter()
                .find(|(id, _)| *id == proof)
                .is_some_and(|(_, subject)| !subjects.covers(subject));
        };
        if !subjects.covers(&active.subject) {
            return true;
        }
        match active.subject {
            LockSubject::Dispatch => {
                let alive = match &mut self.dispatch_guard {
                    DispatchGuard::Held(guard) => guard.is_held(),
                    DispatchGuard::Lost => false,
                    DispatchGuard::None => active.hold.is_held(),
                };
                if !alive {
                    self.dispatch_guard.mark_lost();
                    self.invalidate_dispatch();
                    return false;
                }
                true
            }
            LockSubject::Run(_) | LockSubject::CooldownAppend => {
                if !active.hold.is_held() {
                    self.invalidate_proof(proof);
                    return false;
                }
                true
            }
        }
    }

    fn reverify_after_fault(&mut self, proofs: &[Uuid], subjects: Option<&RequestSubjects>) {
        let Some(subjects) = subjects else {
            return;
        };
        let _ = self.verify_locks(proofs, subjects);
        if subjects.dispatch {
            let _ = self.verify_dispatch_guard();
        }
    }

    fn verify_locks(&mut self, proofs: &[Uuid], subjects: &RequestSubjects) -> bool {
        proofs
            .iter()
            .all(|&proof| self.verify_one_proof(proof, subjects))
    }

    fn dispatch_lock(&self, proofs: &[Uuid]) -> Option<&PortLock> {
        self.dispatch_guard.port_lock().or_else(|| {
            proofs.iter().find_map(|proof| {
                let active = self.locks.get(proof)?;
                if active.subject == LockSubject::Dispatch {
                    active.hold.port_lock()
                } else {
                    None
                }
            })
        })
    }

    fn run_lock(
        &self,
        proofs: &[Uuid],
        subjects: &RequestSubjects,
        op: &WorkOp,
    ) -> Result<Option<&PortLock>, StoreError> {
        if subjects.any_run && self.has_unpresented_run_session(proofs) {
            return Err(StoreError::RunLockHeld);
        }
        let mut covered = proofs.iter().filter_map(|proof| {
            let active = self.locks.get(proof)?;
            if matches!(active.subject, LockSubject::Run(_)) && subjects.covers(&active.subject) {
                active.hold.port_lock()
            } else {
                None
            }
        });
        let mut sessions = covered
            .clone()
            .filter(|lock| lock.session_ports().is_some());
        let Some(primary) = sessions.next() else {
            return Ok(covered.next());
        };
        let needs_one_session = subjects.any_run || matches!(op, WorkOp::SyncPending);
        if needs_one_session && sessions.any(|lock| !std::ptr::eq(primary, lock)) {
            return Err(StoreError::MultipleRunSessions);
        }
        Ok(Some(primary))
    }

    fn has_unpresented_run_session(&self, proofs: &[Uuid]) -> bool {
        self.locks.iter().any(|(proof, active)| {
            matches!(active.subject, LockSubject::Run(_))
                && !proofs.contains(proof)
                && active.hold.session_ports().is_some()
        })
    }

    fn cooldown_session(&self, proofs: &[Uuid]) -> Option<&PortLock> {
        proofs.iter().find_map(|proof| {
            let active = self.locks.get(proof)?;
            (active.subject == LockSubject::CooldownAppend)
                .then(|| active.hold.port_lock())
                .flatten()
        })
    }

    fn local_dispatch_probe(
        &self,
        work: &WorkOp,
        proofs: &[Uuid],
        subjects: Option<&RequestSubjects>,
    ) -> Option<brokkr_store::ports::LivenessProbe> {
        if subjects.is_some_and(|subjects| subjects.dispatch) && session::is_write_op(work) {
            let lock = self.dispatch_lock(proofs)?;
            if lock.session_ports().is_none() {
                return lock.liveness_probe();
            }
        }
        None
    }

    /// Thread the held lock's session-bound storage port for the port written
    /// by `op` so PostgreSQL writes commit atomically on the advisory-lock
    /// session, refusing split configurations without a required session port
    /// and co-guarding a write when both subjects have held locks
    /// (decision 0156 ruling 4).
    fn ports_for<'a>(
        &'a self,
        ports: Ports<'a>,
        op: &WorkOp,
        proofs: &[Uuid],
        subjects: &RequestSubjects,
    ) -> Result<(Ports<'a>, Option<PeerGuardReset<'a>>), StoreError> {
        let dispatch_lock = subjects
            .dispatch
            .then(|| self.dispatch_lock(proofs))
            .flatten();
        let run_lock = self.run_lock(proofs, subjects, op)?;
        let locks = ActiveLocks {
            dispatch_session: dispatch_lock.filter(|lock| lock.session_ports().is_some()),
            dispatch_lock,
            run_session: run_lock.filter(|lock| lock.session_ports().is_some()),
            run_lock,
            cooldown_lock: subjects
                .cooldown
                .then(|| self.cooldown_session(proofs))
                .flatten(),
        };
        session::route_ports(ports, op, subjects, &locks)
    }
}

impl<B: EventLog + ProjectionStore + CoordinationStore + Send> Server<B> {
    /// Serve `backend`, one value that is all three ports (a co-located
    /// journal), as `config` admits and bounds it.
    pub fn new(backend: B, config: ServerConfig) -> Result<Server<B>, HttpStoreError> {
        Server::with_ports(backend, every_port, config)
    }
}

impl<B: Send> Server<B> {
    /// Serve the ports `ports` borrows from `backend` (split stores, each
    /// port its own value), as `config` admits and bounds it, refusing a
    /// configuration that admits no token.
    pub fn with_ports(
        backend: B,
        ports: fn(&B) -> Ports<'_>,
        config: ServerConfig,
    ) -> Result<Server<B>, HttpStoreError> {
        let tokens = TokenDigests::new(&config.tokens)?;
        Ok(Self::build(
            backend,
            ports,
            None,
            config,
            tokens,
            DispatchGuard::None,
        ))
    }

    /// Serve a journal whose dispatch lock the caller has acquired, using
    /// `run_lock` to take each run lock directly through the backend's own
    /// lock (file `flock` or PostgreSQL advisory lock). The dispatch guard
    /// lives with the server and is verified before granting remote dispatch
    /// leases.
    pub fn for_journal(
        backend: B,
        ports: fn(&B) -> Ports<'_>,
        tokens: TokenDigests,
        dispatch_guard: PortLock,
        run_lock: fn(&B, &str) -> Result<PortLockOutcome, StoreError>,
    ) -> Self {
        Self::build(
            backend,
            ports,
            Some(run_lock),
            ServerConfig::new(Vec::new()),
            tokens,
            DispatchGuard::Held(dispatch_guard),
        )
    }

    fn build(
        backend: B,
        ports: fn(&B) -> Ports<'_>,
        run_lock: Option<RunLockHook<B>>,
        config: ServerConfig,
        tokens: TokenDigests,
        dispatch_guard: DispatchGuard,
    ) -> Self {
        Server {
            backend: Mutex::new(Backend {
                value: backend,
                locks: BTreeMap::new(),
                lost_locks: VecDeque::new(),
                dispatch_guard,
            }),
            ports,
            run_lock,
            tokens,
            config,
            leases: Leases::default(),
            log_id: Uuid::new_v4(),
            open: AtomicUsize::new(0),
            requesting: AtomicUsize::new(0),
            #[cfg(test)]
            requests: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Serve every connection `listener` accepts, each on its own thread,
    /// until `stop` is set. Drains requests already accepted and returns when
    /// every connection it served has closed.
    pub fn serve(&self, listener: &TcpListener, stop: &AtomicBool) {
        let _ = self.serve_until(listener, None, stop);
    }

    /// Serve a TCP listener with optional TLS. On shutdown, finish HTTP
    /// requests already accepted, then close outstanding lock connections.
    pub fn serve_until(
        &self,
        listener: &TcpListener,
        tls: Option<&std::sync::Arc<rustls::ServerConfig>>,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        listener.set_nonblocking(true)?;
        let result = self.serve_connections(|| transport::accept(listener, stop), tls, stop);
        listener.set_nonblocking(false)?;
        result
    }

    pub(crate) fn serve_connections(
        &self,
        mut next: impl FnMut() -> io::Result<Option<TcpStream>>,
        tls: Option<&std::sync::Arc<rustls::ServerConfig>>,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        thread::scope(|scope| {
            while let Some(stream) = next().inspect_err(|_| stop.store(true, Ordering::SeqCst))? {
                let active = Active::new(&self.requesting);
                let open = Active::new(&self.open);
                if open.count > self.config.connections_max {
                    turn_away(stream, tls);
                    continue;
                }
                scope.spawn(move || {
                    let _open = open;
                    self.connection_with(stream, tls, stop, active);
                });
            }
            Ok(())
        })
    }

    /// Read, answer and close one connection.
    #[cfg(test)]
    pub(crate) fn connection(&self, stream: TcpStream) {
        self.connection_with(
            stream,
            None,
            &AtomicBool::new(false),
            Active::new(&self.requesting),
        );
    }

    fn connection_with(
        &self,
        stream: TcpStream,
        tls: Option<&std::sync::Arc<rustls::ServerConfig>>,
        stop: &AtomicBool,
        active: Active<'_>,
    ) {
        #[cfg(test)]
        self.requests.fetch_add(1, Ordering::SeqCst);
        let started = Instant::now();
        let Ok(mut stream) = Transport::new(stream, tls, started + self.config.read_wait) else {
            return;
        };
        let mut reader = RequestRead::new(
            self.config.read_wait,
            || started.elapsed(),
            |buf, _left| stream.read(buf),
        );
        let request = http::read_request(&mut reader, self.config.body_max(), |token| {
            self.tokens.scope_of(token).is_some()
        });
        match request {
            Ok(request) => {
                let reply = self.answer(&request);
                stream.deadline(Instant::now() + self.config.read_wait);
                let _ = send(self, &mut stream, reply, stop, active);
            }
            Err(unread) => {
                let (status, text) = unread.answer();
                let advertised = matches!(
                    unread,
                    http::Unread::TooLarge {
                        authenticated: true
                    }
                )
                .then_some(self.config.body_max());
                refuse(stream, status, text, advertised);
            }
        }
    }

    /// The answer to one request: its token first, then its path, then its
    /// scope, so a caller without a token learns nothing of the contract.
    pub(crate) fn answer(&self, request: &http::Request) -> Reply {
        let Some(scope) = request
            .token
            .as_deref()
            .and_then(|token| self.tokens.scope_of(token))
        else {
            return Reply::refusal(
                Status::Unauthorized,
                "the request's bearer token is refused",
            );
        };
        let Some(op) = Op::parse(&request.path) else {
            return Reply::refusal(
                Status::NotFound,
                "no operation of the contract is at that path",
            );
        };
        if !scope.covers(op.scope()) {
            return Reply::refusal(
                Status::Forbidden,
                "the token's scope does not cover that operation",
            );
        }
        let decoded = match crate::lock_subject::DecodedOp::decode(op, &request.body) {
            Ok(decoded) => decoded,
            Err(err) => {
                return Reply::refusal(
                    Status::BadRequest,
                    &format!("the request body is not this operation's: {err}"),
                );
            }
        };
        self.answer_work_request(request, decoded)
    }

    fn answer_work_request(
        &self,
        request: &http::Request,
        decoded: crate::lock_subject::DecodedOp,
    ) -> Reply {
        use crate::lock_subject::DecodedOp;

        let mut backend = self.backend();
        if let DecodedOp::SyncPending(crate::body::SyncPendingScope::CheckLocks(ref runs)) = decoded
        {
            let targets = crate::lock_subject::subjects_of_decoded(&decoded, &request.body);
            return self.preflight_sync_locks(&mut backend, &request.locks, &targets, runs);
        }
        let needs_subjects = !request.locks.is_empty()
            || backend.dispatch_guard.is_present()
            || matches!(
                decoded,
                DecodedOp::Projection(crate::op::ProjectionOp::RebuildFrom)
            );
        let subjects = match session::resolve_subjects(
            &decoded,
            &request.body,
            needs_subjects,
            (self.ports)(&backend.value).coordination,
        ) {
            Ok(subjects) => subjects,
            Err(err) => return dispatch::refused(err),
        };
        if subjects
            .as_ref()
            .is_some_and(|targets| !backend.verify_locks(&request.locks, targets))
        {
            return Reply::json(Status::Conflict, &WireError::lock_lost());
        }
        let work = match decoded {
            DecodedOp::Lock(lock_op) => {
                return self.answer_lock(&mut backend, lock_op, &request.body);
            }
            DecodedOp::Log(op) => WorkOp::Log(op),
            DecodedOp::Projection(op) => WorkOp::Projection(op),
            DecodedOp::Claim(op) => WorkOp::Claim(op),
            DecodedOp::AdoptPort(req) => WorkOp::AdoptPort(req),
            DecodedOp::SpawnPort(req) => WorkOp::SpawnPort(req),
            DecodedOp::Entry(op) => WorkOp::Entry(op),
            DecodedOp::Cooldown(op) => WorkOp::Cooldown(op),
            DecodedOp::SyncPending(_) => WorkOp::SyncPending,
            DecodedOp::Lift(op) => WorkOp::Lift(op),
        };
        if subjects.as_ref().is_some_and(|s| s.dispatch) && !backend.verify_dispatch_guard() {
            return Reply::json(Status::Conflict, &WireError::lock_lost());
        }
        self.dispatch_work(
            &mut backend,
            work,
            &request.locks,
            subjects.as_ref(),
            &request.body,
        )
    }

    fn preflight_sync_locks(
        &self,
        backend: &mut Backend<B>,
        locks: &[Uuid],
        targets: &RequestSubjects,
        runs: &[String],
    ) -> Reply {
        if !backend.verify_locks(locks, targets) {
            return Reply::json(Status::Conflict, &WireError::lock_lost());
        }
        let base_ports = (self.ports)(&backend.value);
        match backend
            .ports_for(base_ports, &WorkOp::SyncPending, locks, targets)
            .and_then(|(ports, _)| ports.coordination.preflight_sync_cooldowns(runs))
        {
            Ok(()) => Reply::json(Status::Ok, &0u64),
            Err(err) => dispatch::refused(err),
        }
    }

    fn answer_lock(&self, backend: &mut Backend<B>, op: crate::op::LockOp, body: &[u8]) -> Reply {
        let Backend {
            value,
            dispatch_guard,
            ..
        } = backend;
        let value: &B = value;
        let ports = (self.ports)(value);
        let run_lock = self
            .run_lock
            .map(|hook| move |run_id: &str| hook(value, run_id));
        let locks = Locks {
            leases: &self.leases,
            dispatch_guard,
            run_lock: run_lock.as_ref().map(|hook| hook as lock::RunLockFn<'_>),
        };
        let reply = lock::lock(ports, locks, op, body);
        if matches!(backend.dispatch_guard, DispatchGuard::Lost) {
            backend.invalidate_dispatch();
        }
        reply
    }

    fn dispatch_work(
        &self,
        backend: &mut Backend<B>,
        work: WorkOp,
        locks: &[Uuid],
        subjects: Option<&RequestSubjects>,
        body: &[u8],
    ) -> Reply {
        let outcome = {
            let base_ports = (self.ports)(&backend.value);
            let routed = match subjects {
                Some(subjects) => backend.ports_for(base_ports, &work, locks, subjects),
                None => Ok((base_ports, None)),
            };
            match routed {
                Ok((ports, _peer_guard)) => {
                    let probe = backend.local_dispatch_probe(&work, locks, subjects);
                    let write = || dispatch::dispatch(ports, self.log_id, work, body, subjects);
                    if let Some(probe) = probe {
                        brokkr_store::with_sqlite_commit_guard(move || probe.is_held(), write)
                    } else {
                        write()
                    }
                }
                Err(err) => DispatchReply::Store(err),
            }
        };
        match outcome {
            DispatchReply::Ready(reply) => reply,
            DispatchReply::Store(err) => {
                if session::is_session_fault(&err) {
                    backend.reverify_after_fault(locks, subjects);
                }
                dispatch::refused(err)
            }
        }
    }

    fn backend(&self) -> std::sync::MutexGuard<'_, Backend<B>> {
        self.backend.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn request_counter_for_test(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.requests)
    }

    #[cfg(test)]
    pub(crate) fn with_run_lock_for_test(mut self, run_lock: RunLockHook<B>) -> Self {
        self.run_lock = Some(run_lock);
        self
    }

    #[cfg(test)]
    pub(crate) fn has_active_proof_for_test(&self, proof: Uuid) -> bool {
        self.backend().locks.contains_key(&proof)
    }

    #[cfg(test)]
    pub(crate) fn insert_checked_dispatch_for_test(
        &self,
        alive: Arc<AtomicBool>,
    ) -> (Uuid, Arc<AtomicBool>) {
        let proof = Uuid::new_v4();
        let closed = Arc::new(AtomicBool::new(false));
        let held = HeldLock {
            subject: LockSubject::Dispatch,
            hold: Hold::Backend {
                held: PortLock::checked(|| {}, move || alive.load(Ordering::SeqCst)),
            },
        };
        self.backend().insert_lock(proof, held, Arc::clone(&closed));
        (proof, closed)
    }

    #[cfg(test)]
    pub(crate) fn insert_lock_for_test(
        &self,
        subject: LockSubject,
        held: PortLock,
    ) -> (Uuid, Arc<AtomicBool>) {
        let proof = Uuid::new_v4();
        let closed = Arc::new(AtomicBool::new(false));
        let held = HeldLock {
            subject,
            hold: Hold::Backend { held },
        };
        self.backend().insert_lock(proof, held, Arc::clone(&closed));
        (proof, closed)
    }

    #[cfg(test)]
    pub(crate) fn insert_checked_lock_for_test(
        &self,
        subject: LockSubject,
        check: impl FnMut() -> bool + Send + 'static,
    ) -> (Uuid, Arc<AtomicBool>) {
        let proof = Uuid::new_v4();
        let closed = Arc::new(AtomicBool::new(false));
        let held = HeldLock {
            subject,
            hold: Hold::Backend {
                held: PortLock::checked(|| {}, check),
            },
        };
        self.backend().insert_lock(proof, held, Arc::clone(&closed));
        (proof, closed)
    }

    #[cfg(test)]
    pub(crate) fn fill_lost_locks_for_test(&self) -> Uuid {
        let mut backend = self.backend();
        let mut last = Uuid::nil();
        for _ in 0..=LOST_LOCKS_MAX {
            last = Uuid::new_v4();
            backend.record_lost(last, LockSubject::Dispatch);
        }
        last
    }
}

/// Read each part of a request within the same deadline.
pub(crate) struct RequestRead<C, R> {
    wait: Duration,
    elapsed: C,
    read_part: R,
}

impl<C: Fn() -> Duration, R: FnMut(&mut [u8], Duration) -> io::Result<usize>> RequestRead<C, R> {
    pub(crate) fn new(wait: Duration, elapsed: C, read_part: R) -> Self {
        Self {
            wait,
            elapsed,
            read_part,
        }
    }
}

impl<C: Fn() -> Duration, R: FnMut(&mut [u8], Duration) -> io::Result<usize>> Read
    for RequestRead<C, R>
{
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.wait.saturating_sub((self.elapsed)());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let read = (self.read_part)(buf, left);
        if (self.elapsed)() >= self.wait {
            return Err(io::ErrorKind::TimedOut.into());
        }
        read
    }
}

/// Counts connection slots and requests, including on early return.
struct Active<'a> {
    total: &'a AtomicUsize,
    count: usize,
}

impl<'a> Active<'a> {
    fn new(total: &'a AtomicUsize) -> Self {
        let count = total.fetch_add(1, Ordering::SeqCst) + 1;
        Self { total, count }
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.total.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How long a turned-away connection is drained for, and how much of it.
const DRAIN_WAIT: Duration = Duration::from_millis(200);
const DRAIN_MAX: u64 = 64 * 1024;

/// Answer a connection past the bound busy, over the same transport.
fn turn_away(stream: TcpStream, tls: Option<&std::sync::Arc<rustls::ServerConfig>>) {
    if let Ok(stream) = Transport::new(stream, tls, Instant::now() + DRAIN_WAIT) {
        refuse(
            stream,
            Status::Busy,
            "the store is serving all the connections it may",
            None,
        );
    }
}

/// Answer a request that was not read whole: the answer first, then what
/// is left of the request drained, bounded, so the client reads the
/// answer rather than a reset.
fn refuse(mut stream: Transport, status: Status, text: &str, body_max: Option<usize>) {
    let body = serde_json::to_vec(&Refusal {
        refusal: text.to_owned(),
    })
    .expect("a refusal is plain JSON");
    stream.deadline(Instant::now() + DRAIN_WAIT);
    let _ = http::write_answer(&mut stream, status, &body, body_max);
    stream.finish();
    stream.deadline(Instant::now() + DRAIN_WAIT);
    let _ = io::copy(&mut stream.take(DRAIN_MAX), &mut io::sink());
}

/// Send the response. A held connection lives until the transport closes.
fn send<B: Send>(
    server: &Server<B>,
    stream: &mut Transport,
    reply: Reply,
    stop: &AtomicBool,
    active: Active<'_>,
) -> io::Result<()> {
    match reply {
        Reply::Whole(status, body) => {
            let advertised = (status != Status::Unauthorized).then_some(server.config.body_max());
            http::write_answer(stream, status, &body, advertised)?;
        }
        Reply::Held(held) => {
            let proof = Uuid::new_v4();
            let closed = Arc::new(AtomicBool::new(false));
            server
                .backend()
                .insert_lock(proof, held, Arc::clone(&closed));
            let result = hold_connection(stream, proof, stop, &closed, active);
            server.backend().invalidate_proof(proof);
            result?;
        }
    }
    stream.finish();
    Ok(())
}

fn hold_connection(
    stream: &mut Transport,
    proof: Uuid,
    stop: &AtomicBool,
    closed: &AtomicBool,
    active: Active<'_>,
) -> io::Result<()> {
    let line = serde_json::to_vec(&LockReply::Acquired).expect("a lock reply is JSON");
    http::write_held(stream, &line, proof)?;
    let requesting = active.total;
    drop(active);
    stream.hold_until(|| {
        closed.load(Ordering::SeqCst)
            || (stop.load(Ordering::SeqCst) && requesting.load(Ordering::SeqCst) == 0)
    })
}
