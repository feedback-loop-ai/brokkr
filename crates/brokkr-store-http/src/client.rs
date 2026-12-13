//! [`HttpStore`]: the storage ports over the `/v1` contract (decision
//! 0156 rulings 2 to 4).
//!
//! Each port method is one POST of a closed JSON body, answered with its
//! JSON result (200), a typed store refusal (409), or a refusal of the
//! request itself. The client speaks only to a validated
//! [`Endpoint`](crate::endpoint::Endpoint), follows no redirect and
//! reads no proxy from the environment, so its bearer token goes to the
//! store's own host and nowhere else.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::io::{self, BufRead, BufReader};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use brokkr_store::ports::PortLock;
use brokkr_store::StoreError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use ureq::http::Response;
use ureq::{Agent, Body};
use uuid::Uuid;

use crate::body::{FenceReq, LockReply, Refusal, LOCK_HEADER};
use crate::endpoint::Endpoint;
use crate::op::{LockOp, Op};
use crate::wire::WireError;
use crate::{HttpStoreError, Token};

mod coordination;
mod ports;

/// The largest answer a client reads, in bytes.
const ANSWER_MAX: u64 = 1 << 30;

/// The longest first line of a lock's answer, in bytes.
const LOCK_LINE_MAX: u64 = 64;

/// How long a client waits to connect, and then for an answer's head.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
const ANSWER_WAIT: Duration = Duration::from_secs(300);

/// The storage ports of a store served over HTTP: [`EventLog`],
/// [`ProjectionStore`] and [`CoordinationStore`] each a POST to the
/// store's `/v1` contract (decision 0156).
///
/// Clones share one connection pool and one table of route fences, so a
/// [`Journal`] built over clones of one store keeps a fenced append inside
/// its fence.
///
/// [`EventLog`]: brokkr_store::ports::EventLog
/// [`ProjectionStore`]: brokkr_store::ports::ProjectionStore
/// [`CoordinationStore`]: brokkr_store::ports::CoordinationStore
/// [`Journal`]: brokkr_store::ports::Journal
#[derive(Clone)]
pub struct HttpStore {
    inner: Arc<Client>,
}

struct Client {
    endpoint: Endpoint,
    token: Token,
    agent: Agent,
    fences: Mutex<Vec<Fence>>,
    locks: Mutex<Vec<HeldLock>>,
}

/// Who owns a held lock proof: this client directly, or a downstream server
/// lock proof when a [`Server`](crate::Server) proxies this client.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LockOwner {
    Direct,
    Forwarded(Uuid),
}

/// A lock subject, parameterized by how a run is identified (decision 0156
/// ruling 4.4).
#[derive(Clone, Copy)]
pub(crate) enum Subject<R> {
    Run(R),
    Dispatch,
    CooldownAppend,
}

/// What a held lock guards.
pub(crate) type LockSubject = Subject<String>;

/// Which run subjects one client call touches.
#[derive(Clone, Copy)]
pub(crate) enum RunTarget<'a> {
    One(&'a str),
    All,
}

impl RunTarget<'_> {
    fn matches(self, held: &str) -> bool {
        match self {
            RunTarget::One(run_id) => held == run_id,
            RunTarget::All => true,
        }
    }
}

/// A lock subject touched by one client call.
pub(crate) type SubjectRef<'a> = Subject<RunTarget<'a>>;

impl<'a> SubjectRef<'a> {
    pub(crate) fn run(run_id: &'a str) -> Self {
        Subject::Run(RunTarget::One(run_id))
    }

    pub(crate) const ALL_RUNS: Self = Subject::Run(RunTarget::All);
}

impl LockSubject {
    fn as_ref(&self) -> SubjectRef<'_> {
        match self {
            Subject::Run(run_id) => SubjectRef::run(run_id),
            Subject::Dispatch => Subject::Dispatch,
            Subject::CooldownAppend => Subject::CooldownAppend,
        }
    }

    pub(crate) fn matches(&self, target: SubjectRef<'_>) -> bool {
        match (self, target) {
            (Subject::Run(held), Subject::Run(run)) => run.matches(held),
            (Subject::Dispatch, Subject::Dispatch)
            | (Subject::CooldownAppend, Subject::CooldownAppend) => true,
            (Subject::Run(_), Subject::Dispatch | Subject::CooldownAppend)
            | (Subject::Dispatch, Subject::Run(_) | Subject::CooldownAppend)
            | (Subject::CooldownAppend, Subject::Run(_) | Subject::Dispatch) => false,
        }
    }
}

struct HeldLock {
    owner: LockOwner,
    subject: LockSubject,
    proof: Uuid,
}

struct LockScope {
    incoming: Vec<Uuid>,
    issued: Uuid,
}

thread_local! {
    static LOCK_SCOPE: RefCell<Option<LockScope>> = const { RefCell::new(None) };
    static SERVED_LOG_ID: Cell<Option<Uuid>> = const { Cell::new(None) };
}

struct ScopeGuard(Option<LockScope>);

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        LOCK_SCOPE.with(|slot| {
            *slot.borrow_mut() = self.0.take();
        });
    }
}

struct ServedLogGuard(Option<Uuid>);

impl Drop for ServedLogGuard {
    fn drop(&mut self) {
        SERVED_LOG_ID.set(self.0);
    }
}

/// Bind upstream lock acquisition and proof forwarding during a proxied server
/// call to the downstream request's lock proofs and newly issued proof.
pub(crate) fn with_lock_scope<T>(incoming: &[Uuid], issued: Uuid, call: impl FnOnce() -> T) -> T {
    let previous = LOCK_SCOPE.with(|slot| {
        slot.borrow_mut().replace(LockScope {
            incoming: incoming.to_vec(),
            issued,
        })
    });
    let _guard = ScopeGuard(previous);
    call()
}

/// Bind a proxied served rebuild to the log identity the server accepted.
pub(crate) fn with_served_log_id<T>(id: Uuid, call: impl FnOnce() -> T) -> T {
    let _guard = ServedLogGuard(SERVED_LOG_ID.replace(Some(id)));
    call()
}

pub(crate) fn served_log_id() -> Option<Uuid> {
    SERVED_LOG_ID.get()
}

fn lock_applies(held: &HeldLock, scope: Option<&LockScope>, subjects: &[SubjectRef<'_>]) -> bool {
    let owned = match held.owner {
        LockOwner::Direct => true,
        LockOwner::Forwarded(id) => scope.is_some_and(|scope| scope.incoming.contains(&id)),
    };
    owned
        && subjects
            .iter()
            .any(|&subject| held.subject.matches(subject))
}

/// A route fence standing on one thread while its fenced append runs.
struct Fence {
    thread: ThreadId,
    run_id: String,
    routes: FenceReq,
    used: bool,
}

/// The top fence for this thread, removed on both return and unwind.
struct StandingFence<'a> {
    store: &'a HttpStore,
    thread: ThreadId,
}

impl StandingFence<'_> {
    fn position(&self, fences: &[Fence]) -> usize {
        fences
            .iter()
            .rposition(|fence| fence.thread == self.thread)
            .expect("the fence this call stood")
    }
}

impl Drop for StandingFence<'_> {
    fn drop(&mut self) {
        let mut fences = self.store.fences();
        let at = self.position(&fences);
        fences.remove(at);
    }
}

/// What a lock request came to on the client.
enum Locked {
    Acquired(PortLock),
    Contended,
    Unneeded,
}

impl fmt::Debug for HttpStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpStore")
            .field("endpoint", &self.inner.endpoint)
            .field("token", &self.inner.token)
            .finish_non_exhaustive()
    }
}

impl HttpStore {
    /// A store at `url` reached with `token`: `https://`, or `http://` to
    /// a loopback host only, and never a URL that carries credentials, a
    /// query or a fragment.
    pub fn connect(url: &str, token: Token) -> Result<HttpStore, HttpStoreError> {
        let endpoint = Endpoint::parse(url)?;
        let config = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .timeout_connect(Some(CONNECT_WAIT))
            .timeout_recv_response(Some(ANSWER_WAIT))
            .build();
        Ok(HttpStore {
            inner: Arc::new(Client {
                endpoint,
                token,
                agent: Agent::new_with_config(config),
                fences: Mutex::new(Vec::new()),
                locks: Mutex::new(Vec::new()),
            }),
        })
    }

    /// POST `req` to `op`, carrying any held lock proofs for `subjects`,
    /// without reading the answer.
    fn post<Q: Serialize>(
        &self,
        op: Op,
        req: &Q,
        subjects: &[SubjectRef<'_>],
    ) -> Result<Response<Body>, HttpStoreError> {
        let body = serde_json::to_vec(req).expect("a request body is plain JSON");
        let mut request = self
            .inner
            .agent
            .post(self.inner.endpoint.url(&op.path()))
            .header("Authorization", self.inner.token.bearer())
            .content_type("application/json");
        let proofs = self.inner.proofs_for_call(subjects);
        if !proofs.is_empty() {
            request = request.header(LOCK_HEADER, proofs.join(","));
        }
        request
            .send(&body[..])
            .map_err(|source| HttpStoreError::Transport {
                op: op.name(),
                source,
            })
    }

    /// Call `op` with `req` and read its answer, carrying no subject-scoped
    /// lock proofs.
    pub(crate) fn call<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
    ) -> Result<R, StoreError> {
        self.call_for(op, req, &[])
    }

    /// Call `op` with `req` for one run and read its answer.
    pub(crate) fn call_run<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
        run_id: &str,
    ) -> Result<R, StoreError> {
        self.call_for(op, req, &[SubjectRef::run(run_id)])
    }

    /// Call `op` with `req` as a dispatch claim step and read its answer.
    pub(crate) fn call_dispatch<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
    ) -> Result<R, StoreError> {
        self.call_for(op, req, &[SubjectRef::Dispatch])
    }

    /// Call `op` with `req`, carrying held lock proofs for `subjects`, and
    /// read its answer.
    pub(crate) fn call_for<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
        subjects: &[SubjectRef<'_>],
    ) -> Result<R, StoreError> {
        let mut response = self.post(op, req, subjects)?;
        let status = response.status().as_u16();
        let body = read(op, &mut response)?;
        match status {
            200 => decode(op, &body),
            _ => Err(refused(op, status, &body)),
        }
    }

    /// Ask for `op`'s lock on `subject`, holding the answer's connection open
    /// for as long as the lock is held: the server releases it when the
    /// connection closes, so a client that dies releases it too.
    fn lock<Q: Serialize>(
        &self,
        op: LockOp,
        req: &Q,
        subject: LockSubject,
    ) -> Result<Locked, StoreError> {
        let op = Op::Lock(op);
        let mut response = self.post(op, req, &[subject.as_ref()])?;
        let status = response.status().as_u16();
        if status != 200 {
            let body = read(op, &mut response)?;
            return Err(refused(op, status, &body));
        }
        let proof = response
            .headers()
            .get(LOCK_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|proof| Uuid::parse_str(proof).ok());
        let mut held = BufReader::new(response.into_body().into_reader());
        let mut line = Vec::new();
        let _ = std::io::Read::take(&mut held, LOCK_LINE_MAX)
            .read_until(b'\n', &mut line)
            .map_err(StoreError::Io)?;
        Ok(match decode(op, &line)? {
            LockReply::Acquired => {
                if !line.ends_with(b"\n") {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
                }
                let proof = proof.ok_or(HttpStoreError::LockProof)?;
                let owner = LOCK_SCOPE.with(|slot| match slot.borrow().as_ref() {
                    Some(scope) => LockOwner::Forwarded(scope.issued),
                    None => LockOwner::Direct,
                });
                self.inner.locks().push(HeldLock {
                    owner,
                    subject,
                    proof,
                });
                let client = Arc::clone(&self.inner);
                Locked::Acquired(PortLock::new(move || {
                    client.locks().retain(|held| held.proof != proof);
                    drop(held);
                }))
            }
            LockReply::Contended => Locked::Contended,
            LockReply::Unneeded => Locked::Unneeded,
        })
    }

    /// Stand a route fence for `run_id` on this thread while `append`
    /// runs, and refuse an append that did not go through it.
    fn fenced<T>(
        &self,
        run_id: &str,
        routes: FenceReq,
        append: impl FnOnce() -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let thread = thread::current().id();
        self.fences().push(Fence {
            thread,
            run_id: run_id.to_string(),
            routes,
            used: false,
        });
        let stood = StandingFence {
            store: self,
            thread,
        };
        let appended = append();
        let used = {
            let fences = self.fences();
            fences[stood.position(&fences)].used
        };
        match appended {
            Ok(_) if !used => Err(HttpStoreError::FenceUnused(run_id.to_string()).into()),
            appended => appended,
        }
    }

    /// The route fence standing for `run_id` on this thread, marked used.
    fn fence_for(&self, run_id: &str) -> Option<FenceReq> {
        let thread = thread::current().id();
        let mut fences = self.fences();
        let fence = fences
            .iter_mut()
            .rev()
            .find(|fence| fence.thread == thread && fence.run_id == run_id)?;
        fence.used = true;
        Some(fence.routes.clone())
    }

    fn fences(&self) -> std::sync::MutexGuard<'_, Vec<Fence>> {
        self.inner
            .fences
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl Client {
    fn locks(&self) -> std::sync::MutexGuard<'_, Vec<HeldLock>> {
        self.locks.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn proofs_for_call(&self, subjects: &[SubjectRef<'_>]) -> Vec<String> {
        let locks = self.locks();
        LOCK_SCOPE.with(|slot| {
            let scope = slot.borrow();
            locks
                .iter()
                .filter(|held| lock_applies(held, scope.as_ref(), subjects))
                .map(|held| held.proof.to_string())
                .collect()
        })
    }
}

/// The whole of an answer's body, bounded.
fn read(op: Op, response: &mut Response<Body>) -> Result<Vec<u8>, StoreError> {
    response
        .body_mut()
        .with_config()
        .limit(ANSWER_MAX)
        .read_to_vec()
        .map_err(|source| {
            HttpStoreError::Transport {
                op: op.name(),
                source,
            }
            .into()
        })
}

/// `body` read as `op`'s promised JSON.
fn decode<R: DeserializeOwned>(op: Op, body: &[u8]) -> Result<R, StoreError> {
    serde_json::from_slice(body)
        .map_err(|source| HttpStoreError::Decode {
            op: op.name(),
            source,
        })
        .map_err(StoreError::from)
}

/// The refusal a non-200 answer carries.
fn refused(op: Op, status: u16, body: &[u8]) -> StoreError {
    match status {
        409 => decode::<WireError>(op, body)
            .map_or_else(|undecoded| undecoded, |wire| wire.into_store(op.name())),
        401 => HttpStoreError::Unauthorized(op.name()).into(),
        403 => HttpStoreError::Forbidden(op.name()).into(),
        _ => HttpStoreError::Status {
            op: op.name(),
            status,
            refusal: serde_json::from_slice::<Refusal>(body).map_or_else(
                |_| String::from_utf8_lossy(body).into_owned(),
                |r| r.refusal,
            ),
        }
        .into(),
    }
}
