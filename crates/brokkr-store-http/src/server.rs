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

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{
    CoordinationStore, EventLog, PortLock, PortLockOutcome, PortStoreIdentity, ProjectionStore,
};
use brokkr_store::StoreError;
use serde::Serialize;
use uuid::Uuid;

use crate::body::{LockReply, Refusal};
use crate::lock_subject::{LockSubject, RequestSubjects};
use crate::token::TokenDigests;
use crate::HttpStoreError;

mod config;
pub(crate) mod dispatch;
pub(crate) mod http;
pub(crate) mod lock;
mod request;
mod session;
pub(crate) mod shipped;
mod stream;
mod transport;

#[cfg(test)]
mod tests;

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
    Held(Arc<AtomicBool>),
    Stream(
        brokkr_store::ports::subscription::Cursor,
        brokkr_store::ports::subscription::Subscribe,
    ),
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
    streaming: AtomicUsize,
    #[cfg(test)]
    requests: Arc<AtomicUsize>,
}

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
    dispatch_guard: DispatchGuard,
}

impl<B> Backend<B> {
    fn insert_lock(&mut self, proof: Uuid, held: HeldLock) -> Arc<AtomicBool> {
        let closed = Arc::new(AtomicBool::new(false));
        self.locks.insert(
            proof,
            ActiveLock {
                subject: held.subject,
                hold: held.hold,
                closed: Arc::clone(&closed),
            },
        );
        closed
    }

    fn invalidate_proof(&mut self, proof: Uuid) {
        if let Some(active) = self.locks.remove(&proof) {
            active.closed.store(true, Ordering::SeqCst);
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
        let Some(active) = self.locks.get_mut(&proof) else {
            return false;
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
        for &proof in proofs {
            self.verify_one_proof(proof, subjects);
        }
        if subjects.dispatch {
            let _ = self.verify_dispatch_guard();
        }
    }

    /// Revalidate relevant sessions before routing. Labels travel in the
    /// request, so even after a restart an expired proof only fences its
    /// subject. A live proof must agree with the subject it was issued for.
    fn partition_locks(
        &mut self,
        locks: &[crate::body::LockProof],
        subjects: &RequestSubjects,
    ) -> Result<(lock::LostLocks, Vec<Uuid>), StoreError> {
        let mut live = BTreeSet::new();
        for entry in locks {
            let proof = entry.proof.0;
            if self
                .locks
                .get(&proof)
                .is_some_and(|active| active.subject != entry.subject)
            {
                return Err(StoreError::LockLost);
            }
            if self.verify_one_proof(proof, subjects) {
                live.insert(proof);
            }
        }
        Ok(lock::LostLocks::from_request(locks, &live))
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
        Self::build(backend, ports, None, config, tokens, DispatchGuard::None)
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
    ) -> Result<Self, HttpStoreError> {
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
    ) -> Result<Self, HttpStoreError> {
        let borrowed = ports(&backend);
        if let Err(brokkr_store::StoreError::UnsupportedTopology(refusal)) =
            PortStoreIdentity::check_composition(
                borrowed.event_log.store_identity(),
                borrowed.projections.store_identity(),
                borrowed.coordination.store_identity(),
            )
        {
            return Err(HttpStoreError::UnsupportedTopology(refusal));
        }
        Ok(Server {
            backend: Mutex::new(Backend {
                value: backend,
                locks: BTreeMap::new(),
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
            streaming: AtomicUsize::new(0),
            #[cfg(test)]
            requests: Arc::new(AtomicUsize::new(0)),
        })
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
                let issued = Uuid::new_v4();
                let reply = self.answer(&request, issued);
                stream.deadline(Instant::now() + self.config.read_wait);
                let _ = send(self, &mut stream, reply, issued, stop, active);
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
    pub(crate) fn has_active_proof_for_test(&self, proof: &crate::body::LockProof) -> bool {
        self.backend().locks.contains_key(&proof.proof.0)
    }

    #[cfg(test)]
    pub(crate) fn insert_checked_dispatch_for_test(
        &self,
        alive: Arc<AtomicBool>,
    ) -> (crate::body::LockProof, Arc<AtomicBool>) {
        self.insert_checked_lock_for_test(LockSubject::Dispatch, move || {
            alive.load(Ordering::SeqCst)
        })
    }

    #[cfg(test)]
    pub(crate) fn insert_lock_for_test(
        &self,
        subject: LockSubject,
        held: PortLock,
    ) -> (crate::body::LockProof, Arc<AtomicBool>) {
        let proof = Uuid::new_v4();
        let held = HeldLock {
            subject,
            hold: Hold::Backend { held },
        };
        let subject = held.subject.clone();
        let closed = self.backend().insert_lock(proof, held);
        (
            crate::body::LockProof {
                subject,
                proof: crate::wire::Text(proof),
            },
            closed,
        )
    }

    #[cfg(test)]
    pub(crate) fn insert_checked_lock_for_test(
        &self,
        subject: LockSubject,
        check: impl FnMut() -> bool + Send + 'static,
    ) -> (crate::body::LockProof, Arc<AtomicBool>) {
        self.insert_lock_for_test(subject, PortLock::checked(|| {}, check))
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
    proof: Uuid,
    stop: &AtomicBool,
    active: Active<'_>,
) -> io::Result<()> {
    match reply {
        Reply::Whole(status, body) => {
            let advertised = (status != Status::Unauthorized).then_some(server.config.body_max());
            http::write_answer(stream, status, &body, advertised)?;
        }
        Reply::Stream(cursor, open) => {
            drop(active);
            server.stream_events(stream, cursor, open, stop)?;
        }
        Reply::Held(closed) => {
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
