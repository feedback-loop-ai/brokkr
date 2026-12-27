//! The HTTP store's tests: a [`Server`] over a SQLite journal on a
//! loopback port, reached by [`HttpStore`] clients of each scope, beside a
//! twin journal reached directly, so every behaviour over HTTP is checked
//! against the same behaviour without it.

use std::fmt::Debug;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::ports::{
    CoordinationStore, EventLog, FsEventLog, Journal, NewEvent, OwnedSqlitePorts, ProjectionStore,
    SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{Store, StoreError};
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::{HttpStore, HttpStoreError, Ports, Scope, Server, ServerConfig, Token};

mod cooldowns;
mod endpoint;
mod events;
mod http;
mod kept_runs;
mod locks;
mod locks_advisory;
mod locks_session;
mod origin;
mod proof;
mod queue;
mod sync_pending;
mod wire;

/// The secret of each scope's token.
fn secret(scope: Scope) -> String {
    format!("{scope:?}-token-0123456789").to_lowercase()
}

pub(crate) fn token(scope: Scope) -> Token {
    Token::new(secret(scope)).unwrap()
}

/// A configuration admitting one token of each scope.
pub(crate) fn config() -> ServerConfig {
    ServerConfig::new(
        [Scope::Read, Scope::Worker, Scope::Admin]
            .into_iter()
            .map(|scope| (scope, token(scope)))
            .collect(),
    )
}

/// A fresh SQLite journal's ports, in a directory kept with them.
pub(crate) struct Local {
    pub(crate) ports: OwnedSqlitePorts,
    _dir: TempDir,
}

impl Local {
    pub(crate) fn new() -> Local {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("forge.db")).unwrap();
        Local {
            ports: OwnedSqlitePorts::new(store),
            _dir: dir,
        }
    }
}

/// A server over a fresh SQLite journal, serving on a loopback port until
/// dropped.
pub(crate) struct Served {
    pub(crate) addr: SocketAddr,
    path: PathBuf,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    serving: Option<JoinHandle<()>>,
}

/// Split stores, each port its own file: an event log of files, a
/// projection index and a coordination queue.
pub(crate) struct Split {
    log: FsEventLog,
    projections: SqliteProjectionStore,
    coordination: SqliteCoordinationStore,
    _dir: Option<TempDir>,
}

impl Split {
    pub(crate) fn new() -> Split {
        let dir = tempfile::tempdir().unwrap();
        let mut split = Split::open(dir.path());
        split._dir = Some(dir);
        split
    }

    pub(crate) fn open(dir: &std::path::Path) -> Split {
        Split {
            log: FsEventLog::open(dir.join("runs")).unwrap(),
            projections: SqliteProjectionStore::open(dir.join("index.db")).unwrap(),
            coordination: SqliteCoordinationStore::open(dir.join("queue.db")).unwrap(),
            _dir: None,
        }
    }

    pub(crate) fn journal(&self) -> Dyn<'_> {
        Dyn::new(&self.log, &self.projections, &self.coordination).unwrap()
    }
}

pub(crate) fn split_ports(split: &Split) -> Ports<'_> {
    Ports {
        event_log: &split.log,
        projections: &split.projections,
        coordination: &split.coordination,
    }
}

type FirstRequest<B> = Box<dyn FnOnce(&Server<B>, TcpStream) + Send>;

fn accept_after<B: Send>(server: &Server<B>, listener: &TcpListener, skip: usize) -> TcpStream {
    for _ in 0..skip {
        let (stream, _) = listener.accept().unwrap();
        server.connection(stream);
    }
    listener.accept().unwrap().0
}

impl Served {
    pub(crate) fn start() -> Served {
        Served::with(config())
    }

    pub(crate) fn with(config: ServerConfig) -> Served {
        let local = Local::new();
        let path = local._dir.path().join("forge.db");
        let server = Server::new(local.ports, config).unwrap();
        Served::serving(server, local._dir, path, None)
    }

    /// A server over split stores.
    pub(crate) fn split() -> Served {
        Self::split_first(None)
    }

    pub(crate) fn from_server<B: Send + 'static>(server: Server<B>, path: PathBuf) -> Served {
        Served::serving(server, (), path, None)
    }

    fn split_first(first: Option<FirstRequest<Split>>) -> Served {
        Self::split_after(first.map(|handle| (0, handle)))
    }

    fn split_after(first: Option<(usize, FirstRequest<Split>)>) -> Served {
        let split = Split::new();
        let path = split._dir.as_ref().unwrap().path().join("queue.db");
        let server = Server::with_ports(split, split_ports, config()).unwrap();
        Served::serving(server, (), path, first)
    }

    fn serving<B: Send + 'static>(
        server: Server<B>,
        kept: impl Send + 'static,
        path: PathBuf,
        first: Option<(usize, FirstRequest<B>)>,
    ) -> Served {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = server.request_counter_for_test();
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let serving = thread::spawn(move || {
            thread::scope(|scope| {
                if let Some((skip, first)) = first {
                    let stream = accept_after(&server, &listener, skip);
                    let server = &server;
                    scope.spawn(move || first(server, stream));
                }
                server.serve(&listener, &stopping);
            });
            drop(kept);
        });
        Served {
            addr,
            path,
            requests,
            stop,
            serving: Some(serving),
        }
    }

    /// The served journal's ports on a connection of the test's own.
    pub(crate) fn beside(&self) -> OwnedSqlitePorts {
        OwnedSqlitePorts::new(Store::open(&self.path).unwrap())
    }

    pub(crate) fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub(crate) fn client(&self, scope: Scope) -> HttpStore {
        HttpStore::connect(&self.url(), token(scope)).unwrap()
    }

    /// The raw answer to `request`, written whole on a fresh connection.
    pub(crate) fn raw(&self, request: &[u8]) -> String {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        stream.write_all(request).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }
}

/// Read one HTTP head through `\r\n\r\n`, and whatever followed it.
pub(crate) fn read_head(reader: &mut impl Read) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut head = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = reader.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        head.extend_from_slice(&buf[..n]);
        if let Some(pos) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = head.split_off(pos + 4);
            return Some((head, rest));
        }
    }
}

fn parse_content_length(head: &[u8]) -> usize {
    for line in String::from_utf8_lossy(head).split("\r\n") {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                return value.trim().parse().unwrap_or(0);
            }
        }
    }
    0
}

/// Read one HTTP request whole: its head through `\r\n\r\n`, then its
/// `Content-Length` body, within a bounded wait. A one-shot test server
/// must consume the request before replying: closing a socket with unread
/// request bytes makes the kernel send RST, which on macOS can discard the
/// reply the client already received. `None` when the head or any declared
/// body byte did not arrive.
pub(crate) fn read_request(stream: &mut TcpStream) -> Option<(Vec<u8>, Vec<u8>)> {
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    let (head, mut body) = read_head(stream)?;
    let length = parse_content_length(&head);
    while body.len() < length {
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(length);
    Some((head, body))
}

/// Answer a request already read whole with a bare 413 refusal.
pub(crate) fn write_bare_413(mut stream: TcpStream, refusal: &str) {
    let body = format!(r#"{{"refusal":"{refusal}"}}"#);
    let head = format!(
        "HTTP/1.1 413 Payload Too Large\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}

/// Read one request whole, then answer it with a bare 413 refusal.
pub(crate) fn serve_bare_413(mut stream: TcpStream, refusal: &str) {
    if read_request(&mut stream).is_some() {
        write_bare_413(stream, refusal);
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.serving.take().unwrap().join().unwrap();
    }
}

/// The three ports of one store, as a [`Journal`] reads them.
pub(crate) type Dyn<'a> =
    Journal<&'a dyn EventLog, &'a dyn ProjectionStore, &'a dyn CoordinationStore>;

pub(crate) fn journal<T: EventLog + ProjectionStore + CoordinationStore>(ports: &T) -> Dyn<'_> {
    Dyn::new(ports, ports, ports).unwrap()
}

/// Run `scenario` over HTTP and directly, each on a fresh journal, and
/// require the same result of both.
pub(crate) fn parity<T: Debug + PartialEq>(scenario: impl Fn(&Dyn<'_>) -> T) -> T {
    let served = Served::start();
    let http = served.client(Scope::Admin);
    let local = Local::new();
    let over_http = scenario(&journal(&http));
    let direct = scenario(&journal(&local.ports));
    assert_eq!(over_http, direct);
    over_http
}

/// Run `scenario` over HTTP alone, on a fresh journal.
pub(crate) fn over_http<T>(scenario: impl Fn(&Dyn<'_>) -> T) -> T {
    let served = Served::start();
    let http = served.client(Scope::Admin);
    scenario(&journal(&http))
}

/// Run `scenario` over HTTP to split stores and on split stores reached
/// directly, and require the same result of both.
pub(crate) fn split_parity<T: Debug + PartialEq>(scenario: impl Fn(&Dyn<'_>) -> T) -> T {
    let served = Served::split();
    let http = served.client(Scope::Admin);
    let split = Split::new();
    let over_http = scenario(&journal(&http));
    let direct = scenario(&split.journal());
    assert_eq!(over_http, direct);
    over_http
}

/// The HTTP refusal an HTTP store error carries, if it carries one.
pub(crate) fn http_refusal(err: &StoreError) -> Option<&HttpStoreError> {
    match err {
        StoreError::Io(io) => io.get_ref()?.downcast_ref::<HttpStoreError>(),
        _ => None,
    }
}

pub(crate) fn manifest(feature: &str) -> Value {
    json!({"engine": "0.18.0", "feature": feature, "bundle_name": "fast"})
}

/// A sealed event of `run_id` at `seq` after `prev`.
pub(crate) fn sealed(
    run_id: &str,
    seq: u64,
    prev: &str,
    event_type: EventType,
    payload: Value,
) -> EventEnvelope {
    NewEvent {
        event_type,
        payload,
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-10T00:00:01Z",
    }
    .seal(run_id, seq, format!("ev-{run_id}-{seq}"), prev)
}

/// `run/started` for `run_id`, carrying `manifest`.
pub(crate) fn started(run_id: &str, manifest: &Value) -> EventEnvelope {
    let payload = json!({"feature": manifest["feature"], "manifest": manifest});
    sealed(
        run_id,
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        payload,
    )
}

/// The event after `prev` in its run.
pub(crate) fn next(prev: &EventEnvelope, event_type: EventType, payload: Value) -> EventEnvelope {
    sealed(
        &prev.run_id,
        prev.seq + 1,
        &prev.event_hash,
        event_type,
        payload,
    )
}

/// Start `run_id` through `j`'s event log and projections.
pub(crate) fn start(j: &Dyn<'_>, run_id: &str) -> EventEnvelope {
    let m = manifest("feat");
    let first = started(run_id, &m);
    j.event_log()
        .create_run_with_events(run_id, &m, std::slice::from_ref(&first))
        .unwrap();
    first
}

fn assert_callback_unsupported(err: StoreError) {
    assert!(
        matches!(
            &err,
            StoreError::Io(io)
                if io.kind() == std::io::ErrorKind::Unsupported
                    && io.get_ref().is_some_and(|s| s.is::<brokkr_store::ports::CallbackCheckUnsupported>())
        ),
        "{err:?}"
    );
}

fn split_server(split: Split) -> Server<Split> {
    Server::with_ports(split, split_ports, config()).unwrap()
}
