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
use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, BufRead, BufReader};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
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

use crate::body::{
    FenceReq, LockProof, LockReply, LockSubject, Refusal, RequestBody, BODY_MAX_HEADER, LOCK_HEADER,
};
use crate::endpoint::Endpoint;
use crate::op::{LockOp, LogOp, Op};
use crate::wire::{Text, WireError};
use crate::{HttpStoreError, Token};

mod coordination;
mod ports;
#[cfg(test)]
pub(crate) use ports::unknown_to_server;
mod sync;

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

static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(1);

struct Client {
    id: u64,
    endpoint: Endpoint,
    token: Token,
    agent: Agent,
    fences: Mutex<Vec<Fence>>,
    locks: Mutex<Vec<HeldLock>>,
    body_max: AtomicUsize,
}

/// Who owns a held lock proof: this client directly, or a downstream server
/// lock proof when a [`Server`](crate::Server) proxies this client.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LockOwner {
    Direct,
    Forwarded(Uuid),
}

struct HeldLock {
    owner: LockOwner,
    subject: LockSubject,
    proof: Uuid,
}

struct LockScope {
    incoming: Vec<Uuid>,
    lost: Vec<LockSubject>,
    issued: Uuid,
}

thread_local! {
    static LOST_PROOFS: RefCell<Vec<(u64, Vec<LockSubject>)>> = const { RefCell::new(Vec::new()) };
    static LOCK_SCOPE: RefCell<Option<LockScope>> = const { RefCell::new(None) };
    static SERVED_LOG_ID: Cell<Option<Uuid>> = const { Cell::new(None) };
    static ACTIVE_HTTP_FENCE: Cell<bool> = const { Cell::new(false) };
}

struct ScopeGuard(Option<LockScope>);

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        LOCK_SCOPE.with(|slot| {
            *slot.borrow_mut() = self.0.take();
        });
    }
}

struct LostProofsGuard;

impl Drop for LostProofsGuard {
    fn drop(&mut self) {
        LOST_PROOFS.with(|slot| {
            slot.borrow_mut().pop();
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
/// call to the downstream request's live proofs, lost subjects and newly issued
/// proof.
pub(crate) fn with_lock_scope<T>(
    incoming: &[Uuid],
    lost: &[LockSubject],
    issued: Uuid,
    call: impl FnOnce() -> T,
) -> T {
    let previous = LOCK_SCOPE.with(|slot| {
        slot.borrow_mut().replace(LockScope {
            incoming: incoming.to_vec(),
            lost: lost.to_vec(),
            issued,
        })
    });
    let _guard = ScopeGuard(previous);
    call()
}

/// Bind a served rebuild and its upstream reads to the log identity the server
/// accepted.
pub(crate) fn with_served_log_id<T>(id: Uuid, call: impl FnOnce() -> T) -> T {
    let _guard = ServedLogGuard(SERVED_LOG_ID.replace(Some(id)));
    call()
}

pub(crate) fn served_log_id() -> Option<Uuid> {
    SERVED_LOG_ID.get()
}

fn lock_applies(held: &HeldLock, scope: Option<&LockScope>) -> bool {
    match held.owner {
        LockOwner::Direct => true,
        LockOwner::Forwarded(id) => scope.is_some_and(|scope| scope.incoming.contains(&id)),
    }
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
        ACTIVE_HTTP_FENCE.set(false);
        let mut fences = self.store.fences();
        let at = self.position(&fences);
        fences.remove(at);
    }
}

/// Result of one POST call when the caller can handle a 413 refusal or inspect
/// the `x-brokkr-body-max` header advertised on that response.
pub(crate) enum CallOutcome<R> {
    Ok(R, Option<usize>),
    TooLarge(StoreError, Option<usize>),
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
        Ok(Self::at(endpoint, token, None))
    }

    /// Connect to a validated endpoint, trusting the given DER roots when
    /// provided and the built-in WebPKI roots otherwise.
    pub fn at(endpoint: Endpoint, token: Token, roots: Option<&[Vec<u8>]>) -> HttpStore {
        let mut config = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .timeout_connect(Some(CONNECT_WAIT))
            .timeout_recv_response(Some(ANSWER_WAIT));
        if let Some(roots) = roots {
            let certs = roots
                .iter()
                .map(|der| ureq::tls::Certificate::from_der(der).to_owned());
            config = config.tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(certs.into())
                    .build(),
            );
        }
        HttpStore {
            inner: Arc::new(Client {
                id: NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed),
                endpoint,
                token,
                agent: Agent::new_with_config(config.build()),
                fences: Mutex::new(Vec::new()),
                locks: Mutex::new(Vec::new()),
                body_max: AtomicUsize::new(0),
            }),
        }
    }

    /// Serialize the closed request envelope, including scoped lock proofs.
    fn payload<Q: Serialize>(&self, op: Op, req: &Q) -> Vec<u8> {
        let expected_log_id = (op != Op::Log(LogOp::Identity))
            .then(served_log_id)
            .flatten()
            .map(Text);
        let envelope = RequestBody {
            locks: self.inner.proofs_for_call(),
            expected_log_id,
            body: req,
        };
        serde_json::to_vec(&envelope).expect("a request body is plain JSON")
    }

    /// POST serialized JSON `body` to `op`, without reading the answer.
    fn post_bytes(
        &self,
        op: Op,
        body: &[u8],
    ) -> Result<(Response<Body>, Option<usize>), HttpStoreError> {
        let response = self
            .inner
            .agent
            .post(self.inner.endpoint.url(&op.path()))
            .header("Authorization", self.inner.token.bearer())
            .content_type("application/json")
            .send(body)
            .map_err(|source| HttpStoreError::Transport {
                op: op.name(),
                source,
            })?;
        let advertised = self.inner.observe_body_max(&response);
        Ok((response, advertised))
    }

    /// POST `req` to `op`, without reading the answer.
    fn post<Q: Serialize>(&self, op: Op, req: &Q) -> Result<Response<Body>, HttpStoreError> {
        let body = self.payload(op, req);
        self.post_bytes(op, &body).map(|(response, _)| response)
    }

    /// The upstream server's advertised `body_max`, once observed.
    pub(crate) fn body_max(&self) -> Option<usize> {
        self.inner.body_max()
    }

    /// Clear any cached upstream `body_max` when a probe confirms the server
    /// does not advertise one.
    pub(crate) fn clear_body_max(&self) {
        self.inner.body_max.store(0, Ordering::Relaxed);
    }

    /// Call `op` with `req`, surfacing HTTP 413 and any advertised `body_max`
    /// so chunkable requests can adapt to the upstream bound.
    pub(crate) fn call_sized<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
    ) -> Result<CallOutcome<R>, StoreError> {
        let payload = self.payload(op, req);
        let (mut response, advertised) = self.post_bytes(op, &payload)?;
        let status = response.status().as_u16();
        let body = read(op, &mut response)?;
        match status {
            200 => decode(op, &body).map(|value| CallOutcome::Ok(value, advertised)),
            413 => Ok(CallOutcome::TooLarge(
                refused(op, status, &body),
                advertised,
            )),
            _ => Err(refused(op, status, &body)),
        }
    }

    /// Call `op` with `req`, carrying every held lock proof in the request
    /// body, and read its answer.
    pub(crate) fn call<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
    ) -> Result<R, StoreError> {
        match self.call_sized(op, req)? {
            CallOutcome::Ok(value, _) => Ok(value),
            CallOutcome::TooLarge(err, _) => Err(err),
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
        let mut response = self.post(op, req)?;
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
        if ACTIVE_HTTP_FENCE.get() {
            return Err(brokkr_store::TopologyRefusal::NestedRouteFence.into());
        }
        ACTIVE_HTTP_FENCE.set(true);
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

    /// Carry synthetic lost subjects only on calls made through this store
    /// instance (and its clones) on the current thread.
    fn with_lost_proofs<T>(
        &self,
        lost: impl IntoIterator<Item = LockSubject>,
        call: impl FnOnce() -> T,
    ) -> T {
        let subjects: Vec<LockSubject> = lost.into_iter().collect();
        LOST_PROOFS.with(|slot| {
            slot.borrow_mut().push((self.inner.id, subjects));
        });
        let _guard = LostProofsGuard;
        call()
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

    fn proofs_for_call(&self) -> Vec<LockProof> {
        let locks = self.locks();
        LOCK_SCOPE.with(|slot| {
            let scope = slot.borrow();
            let mut proofs: Vec<LockProof> = locks
                .iter()
                .filter(|held| lock_applies(held, scope.as_ref()))
                .map(|held| LockProof {
                    subject: held.subject.clone(),
                    proof: Text(held.proof),
                })
                .collect();
            let mut lost = BTreeSet::new();
            if let Some(scope) = scope.as_ref() {
                lost.extend(scope.lost.iter().cloned());
            }
            LOST_PROOFS.with(|slot| {
                lost.extend(
                    slot.borrow()
                        .iter()
                        .filter(|(client_id, _)| *client_id == self.id)
                        .flat_map(|(_, subjects)| subjects.iter().cloned()),
                );
            });
            proofs.extend(lost.into_iter().map(|subject| LockProof {
                subject,
                proof: Text(Uuid::nil()),
            }));
            proofs
        })
    }

    fn body_max(&self) -> Option<usize> {
        NonZeroUsize::new(self.body_max.load(Ordering::Relaxed)).map(NonZeroUsize::get)
    }

    fn observe_body_max(&self, response: &Response<Body>) -> Option<usize> {
        let limit = response
            .headers()
            .get(BODY_MAX_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|text| text.parse::<NonZeroUsize>().ok())
            .map(NonZeroUsize::get);
        if let Some(limit) = limit {
            self.body_max.store(limit, Ordering::Relaxed);
        }
        limit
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

/// The [`HttpStoreError`] carried inside a [`StoreError::Io`], if any.
pub(super) fn http_store_error(err: &StoreError) -> Option<&HttpStoreError> {
    match err {
        StoreError::Io(io) => io
            .get_ref()
            .and_then(|source| source.downcast_ref::<HttpStoreError>()),
        _ => None,
    }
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
