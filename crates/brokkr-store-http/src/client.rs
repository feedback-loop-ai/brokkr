//! [`HttpStore`]: the storage ports over the `/v1` contract (decision
//! 0151 rulings 2 to 4).
//!
//! Each port method is one POST of a closed JSON body, answered with its
//! JSON result (200), a typed store refusal (409), or a refusal of the
//! request itself. The client speaks only to a validated
//! [`Endpoint`](crate::endpoint::Endpoint), follows no redirect and
//! reads no proxy from the environment, so its bearer token goes to the
//! store's own host and nowhere else.

use std::fmt;
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use brokkr_store::ports::PortLock;
use brokkr_store::StoreError;
use serde::de::DeserializeOwned;
use serde::Serialize;
use ureq::http::Response;
use ureq::{Agent, Body};

use crate::body::{FenceReq, LockReply, Refusal};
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
/// store's `/v1` contract (decision 0151).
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
}

/// A route fence standing on one thread while its fenced append runs.
struct Fence {
    thread: ThreadId,
    run_id: String,
    routes: FenceReq,
    used: bool,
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
            }),
        })
    }

    /// POST `req` to `op`, without reading the answer.
    fn post<Q: Serialize>(&self, op: Op, req: &Q) -> Result<Response<Body>, HttpStoreError> {
        let body = serde_json::to_vec(req).expect("a request body is plain JSON");
        self.inner
            .agent
            .post(self.inner.endpoint.url(&op.path()))
            .header("Authorization", self.inner.token.bearer())
            .content_type("application/json")
            .send(&body[..])
            .map_err(|source| HttpStoreError::Transport {
                op: op.name(),
                source,
            })
    }

    /// Call `op` with `req` and read its answer.
    pub(crate) fn call<Q: Serialize, R: DeserializeOwned>(
        &self,
        op: Op,
        req: &Q,
    ) -> Result<R, StoreError> {
        let mut response = self.post(op, req)?;
        let status = response.status().as_u16();
        let body = read(op, &mut response)?;
        match status {
            200 => decode(op, &body),
            _ => Err(refused(op, status, &body)),
        }
    }

    /// Ask for `op`'s lock, holding the answer's connection open for as
    /// long as the lock is held: the server releases it when the
    /// connection closes, so a client that dies releases it too.
    fn lock<Q: Serialize>(&self, op: LockOp, req: &Q) -> Result<Locked, StoreError> {
        let op = Op::Lock(op);
        let mut response = self.post(op, req)?;
        let status = response.status().as_u16();
        if status != 200 {
            let body = read(op, &mut response)?;
            return Err(refused(op, status, &body));
        }
        let mut held = BufReader::new(response.into_body().into_reader());
        let mut line = Vec::new();
        let _ = std::io::Read::take(&mut held, LOCK_LINE_MAX)
            .read_until(b'\n', &mut line)
            .map_err(StoreError::Io)?;
        Ok(match decode(op, &line)? {
            LockReply::Acquired => Locked::Acquired(PortLock::new(move || drop(held))),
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
        let appended = append();
        let mut fences = self.fences();
        let at = fences
            .iter()
            .rposition(|fence| fence.thread == thread)
            .expect("the fence this call stood");
        let fence = fences.remove(at);
        match appended {
            Ok(_) if !fence.used => Err(HttpStoreError::FenceUnused(fence.run_id).into()),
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
