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

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use brokkr_store::ports::{check_port_topology, CoordinationStore, EventLog, ProjectionStore};
use serde::Serialize;
use uuid::Uuid;

use crate::body::{LockReply, Refusal};
use crate::op::Op;
use crate::token::Tokens;
use crate::{HttpStoreError, Scope, Token};

pub(crate) mod dispatch;
pub(crate) mod http;
pub(crate) mod lock;
pub(crate) mod shipped;

use http::Status;
pub(crate) use lock::{Hold, Leases};

/// How a [`Server`] is admitted to and bounded.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// The tokens it admits, each with its scope.
    pub tokens: Vec<(Scope, Token)>,
    /// The largest request body it reads, in bytes.
    pub body_max: usize,
    /// The most connections it serves at once; one more is answered busy.
    pub connections_max: usize,
    /// How long it waits for a request's bytes before it drops the
    /// connection.
    pub read_wait: Duration,
}

impl ServerConfig {
    /// A configuration admitting `tokens`, bounded as the server's
    /// defaults bound it: 64 MiB bodies, 64 connections and 30 seconds
    /// of waiting for a request.
    pub fn new(tokens: Vec<(Scope, Token)>) -> ServerConfig {
        ServerConfig {
            tokens,
            body_max: 64 << 20,
            connections_max: 64,
            read_wait: Duration::from_secs(30),
        }
    }
}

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
    /// A lock, held until the client closes the connection.
    Held(Hold),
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

/// The `/v1` contract served over one backend.
pub struct Server<B> {
    backend: Mutex<Backend<B>>,
    ports: fn(&B) -> Ports<'_>,
    tokens: Tokens,
    config: ServerConfig,
    leases: Leases,
    log_id: Uuid,
    open: AtomicUsize,
}

/// Lock release and a request relying on that lock share the backend mutex.
struct Backend<B> {
    value: B,
    locks: BTreeSet<Uuid>,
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
        let borrowed = ports(&backend);
        if let Err(brokkr_store::StoreError::UnsupportedTopology(refusal)) = check_port_topology(
            borrowed.event_log.store_identity(),
            borrowed.projections.store_identity(),
            borrowed.coordination.store_identity(),
        ) {
            return Err(HttpStoreError::UnsupportedTopology(refusal));
        }
        Ok(Server {
            backend: Mutex::new(Backend {
                value: backend,
                locks: BTreeSet::new(),
            }),
            ports,
            tokens: Tokens::new(&config.tokens)?,
            config,
            leases: Leases::default(),
            log_id: Uuid::new_v4(),
            open: AtomicUsize::new(0),
        })
    }

    /// Serve every connection `listener` accepts, each on its own thread,
    /// until a connection arrives after `stop` is set; the caller wakes a
    /// stopped server by connecting to it once. Returns when every
    /// connection it served has closed.
    pub fn serve(&self, listener: &TcpListener, stop: &AtomicBool) {
        thread::scope(|scope| {
            for stream in listener.incoming().flatten() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if self.open.fetch_add(1, Ordering::SeqCst) >= self.config.connections_max {
                    self.open.fetch_sub(1, Ordering::SeqCst);
                    turn_away(stream);
                    continue;
                }
                scope.spawn(move || {
                    self.connection(stream);
                    self.open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }

    /// Read, answer and close one connection.
    pub(crate) fn connection(&self, mut stream: TcpStream) {
        let started = Instant::now();
        let mut reader = RequestRead::new(
            self.config.read_wait,
            || started.elapsed(),
            |buf, left| {
                stream.set_read_timeout(Some(left))?;
                stream.read(buf)
            },
        );
        match http::read_request(&mut reader, self.config.body_max) {
            Ok(request) => {
                let proof = Uuid::new_v4();
                let reply = self.answer(&request, proof);
                let _ = send(self, &mut stream, reply, proof);
            }
            Err(unread) => {
                let (status, text) = unread.answer();
                refuse(stream, status, text);
            }
        }
    }

    /// The answer to one request: its token first, then its path, then its
    /// scope, so a caller without a token learns nothing of the contract.
    pub(crate) fn answer(&self, request: &http::Request, issued: Uuid) -> Reply {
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
        let backend = self.backend();
        let ctx = dispatch::DispatchCtx {
            ports: (self.ports)(&backend.value),
            leases: &self.leases,
            live_locks: &backend.locks,
            log_id: self.log_id,
            issued,
        };
        dispatch::dispatch(&ctx, op, &request.body)
    }

    fn backend(&self) -> std::sync::MutexGuard<'_, Backend<B>> {
        self.backend.lock().unwrap_or_else(PoisonError::into_inner)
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

/// How long a turned-away connection is drained for, per read, and how
/// much of it.
const DRAIN_WAIT: Duration = Duration::from_millis(200);
const DRAIN_MAX: u64 = 64 * 1024;

/// Answer a connection past the bound busy.
fn turn_away(stream: TcpStream) {
    let busy = "the store is serving all the connections it may";
    refuse(stream, Status::Busy, busy);
}

/// Answer a request that was not read whole: the answer first, then what
/// is left of the request drained, bounded, so the client reads the
/// answer rather than a reset.
fn refuse(mut stream: TcpStream, status: Status, text: &str) {
    let body = serde_json::to_vec(&Refusal {
        refusal: text.to_owned(),
    })
    .expect("a refusal is plain JSON");
    let _ = http::write_answer(&mut stream, status, &body);
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(DRAIN_WAIT));
    let _ = io::copy(&mut io::Read::take(&mut stream, DRAIN_MAX), &mut io::sink());
}

/// Send the response. A held connection lives until the transport closes.
fn send<B: Send>(
    server: &Server<B>,
    stream: &mut TcpStream,
    reply: Reply,
    proof: Uuid,
) -> io::Result<()> {
    match reply {
        Reply::Whole(status, body) => http::write_answer(stream, status, &body),
        Reply::Held(hold) => {
            server.backend().locks.insert(proof);
            let result = hold_connection(stream, proof);
            let mut backend = server.backend();
            backend.locks.remove(&proof);
            drop(hold);
            result
        }
    }
}

fn hold_connection(stream: &mut TcpStream, proof: Uuid) -> io::Result<()> {
    let line = serde_json::to_vec(&LockReply::Acquired).expect("a lock reply is JSON");
    http::write_held(stream, &line, proof)?;
    stream.set_read_timeout(None)?;
    let _ = io::copy(stream, &mut io::sink());
    Ok(())
}
