//! Exercise the real CLI and serving process across the HTTP boundary.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use brokkr_store::ports::{CoordinationStore, EventLog, PortLockOutcome};
use brokkr_store_http::{HttpStore, HttpStoreError, Token};
use brokkr_store_pg::PgStore;
use rustix::process::{kill_process, Pid, Signal};
use sha2::Digest;

use super::{
    fail_once_script, ok_script, parse_stdout, start_mock_pg, wait_until_completed, PortWs,
};
use crate::built::brokkr;

const READER: &str = "test-read-token-for-http-store";
const WORKER: &str = "test-worker-token-for-http-store";
const ADMIN: &str = "test-admin-token-for-http-store";

struct Owner {
    dir: tempfile::TempDir,
    target: String,
    tokens: PathBuf,
}

impl Owner {
    fn new(scheme: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let target = format!("{scheme}:{}", dir.path().join("journal").display());
        let tokens = dir.path().join("tokens");
        let text = [("read", READER), ("worker", WORKER), ("admin", ADMIN)]
            .map(|(scope, token)| format!("{scope} {:x}\n", sha2::Sha256::digest(token)));
        std::fs::write(&tokens, text.concat()).unwrap();
        Self {
            dir,
            target,
            tokens,
        }
    }

    fn command(&self, listen: &str) -> Command {
        self.command_for(&self.target, listen)
    }

    fn command_for(&self, target: &str, listen: &str) -> Command {
        let mut cmd = brokkr(["serve", "--listen", listen, "--store", target, "--tokens"]);
        cmd.arg(&self.tokens).current_dir(self.dir.path());
        cmd
    }

    fn spawn(mut cmd: Command) -> RunningServer {
        let mut server = RunningServer {
            child: cmd.stdout(Stdio::piped()).spawn().unwrap(),
            address: None,
        };
        let mut stdout = BufReader::new(server.child.stdout.take().unwrap());
        let (ready, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            let _ = ready.send(line);
        });
        let line = wait.recv_timeout(Duration::from_secs(10)).unwrap();
        server.address = Some(
            line.strip_prefix("listening on ")
                .unwrap()
                .trim()
                .parse()
                .unwrap(),
        );
        server
    }

    fn serve(&self, tls: Option<(&Path, &Path)>) -> RunningServer {
        let mut cmd = self.command("127.0.0.1:0");
        if let Some((cert, key)) = tls {
            cmd.arg("--tls-cert").arg(cert).arg("--tls-key").arg(key);
        }
        Self::spawn(cmd)
    }
}

struct RunningServer {
    child: Child,
    address: Option<SocketAddr>,
}

impl RunningServer {
    fn url(&self, scheme: &str) -> String {
        format!("{scheme}://{}/", self.address.unwrap())
    }

    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.child), signal).unwrap();
    }

    fn joined(&mut self) {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(0));
                return;
            }
            assert!(Instant::now() < until, "server did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Leave the last byte for the caller when exercising shutdown in flight.
    fn empty_request(&self, path: &str, token: &str, complete: bool) -> TcpStream {
        let mut stream = TcpStream::connect(self.address.unwrap()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let body = br#"{"body":{}}"#;
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .unwrap();
        let sent = if complete { body.len() } else { body.len() - 1 };
        stream.write_all(&body[..sent]).unwrap();
        stream
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn provision(ws: &PortWs, token: &str) {
    let mut child = brokkr(["system", "secrets", "set", "--host", "BROKKR_STORE_TOKEN"])
        .env("XDG_CONFIG_HOME", ws.path().join(".test-config"))
        .current_dir(ws.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{token}").unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

fn enqueue(ws: &PortWs, url: &str) -> Output {
    ws.cli(&[
        "queue",
        "add",
        "--store",
        url,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "remote-check",
        "--reason",
        "exercise the remote worker",
    ])
}

fn success(out: &Output) -> String {
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout.clone()).unwrap()
}

fn refused(out: &Output, cause: &str) {
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(cause), "{stderr}");
}

fn refused_serve(mut cmd: Command, cause: &str) {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            let out = child.wait_with_output().unwrap();
            refused(&out, cause);
            return;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("second serve unexpectedly kept running instead of refusing with {cause:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn status(mut stream: TcpStream) -> String {
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.lines().next().unwrap().to_owned()
}

#[test]
fn sqlite_http_worker_claims_appends_and_reads_the_enqueued_run() {
    let owner = Owner::new("sqlite");
    let mut server = owner.serve(None);
    let url = server.url("http");
    let ws = PortWs::new(ok_script());
    provision(&ws, ADMIN);
    success(&enqueue(&ws, &url));
    provision(&ws, WORKER);
    let dispatched = success(&ws.cli(&["queue", "dispatch", "--once", "--store", &url]));
    assert!(dispatched.contains("started entry 1 as "), "{dispatched}");
    let rows = ws.cli(&["runs", "--store", &url, "--json"]);
    success(&rows);
    let runs = parse_stdout(&rows);
    let run = runs["runs"][0]["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("{runs}"));
    // Wait for the detached HTTP driver to finish appending through `RunCompleted`
    // before changing credentials, then verify the later driver event through `runs inspect`.
    assert!(
        wait_until_completed(&ws, run, &url),
        "detached HTTP driver never reached completed state for {run}"
    );
    let worker = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let events = worker.read_stream(run, 1).unwrap();
    assert!(events.len() > 1, "expected driver events beyond RunStarted");
    assert_eq!(
        events[0].event_type,
        brokkr_core::envelope::EventType::RunStarted
    );
    assert_eq!(
        events.last().unwrap().event_type,
        brokkr_core::envelope::EventType::RunCompleted
    );
    let inspected = ws.cli(&["runs", "inspect", "--run", run, "--store", &url, "--json"]);
    success(&inspected);
    let view = parse_stdout(&inspected);
    assert_eq!(view["summary"]["feature"], "remote-check");
    assert_eq!(view["summary"]["run_id"], run);
    assert_eq!(view["summary"]["status"], "completed");
    assert_eq!(view["summary"]["phase"], "done");
    assert_eq!(view["summary"]["seq"], events.len() as u64);
    let entry = worker.queue_entry(brokkr_store::EntryId(1)).unwrap();
    assert!(
        matches!(entry.state, brokkr_store::EntryState::Claimed { run: linked, .. } if linked == run)
    );
    provision(&ws, ADMIN);
    let repaired = ws.cli(&["journal", "reindex", "--store", &url]);
    success(&repaired);
    let repaired = parse_stdout(&repaired);
    assert_eq!(repaired["runs"], 1);
    assert_eq!(repaired["events"].as_u64().unwrap(), events.len() as u64);

    server.signal(Signal::INT);
    server.joined();
}

#[test]
fn server_refuses_a_read_token_on_enqueue_and_checks_token_before_path() {
    let owner = Owner::new("sqlite");
    let server = owner.serve(None);
    let ws = PortWs::new(ok_script());
    provision(&ws, READER);
    refused(&enqueue(&ws, &server.url("http")), "not scoped for enqueue");
    assert_eq!(
        status(server.empty_request("/v1/no-such-operation", "wrong", true)),
        "HTTP/1.1 401 Unauthorized"
    );
    assert_eq!(
        status(server.empty_request("/v1/no-such-operation", READER, true)),
        "HTTP/1.1 404 Not Found"
    );
}

#[test]
fn server_drains_requests_before_releasing_dispatch_lock() {
    let owner = Owner::new("sqlite");
    let mut server = owner.serve(None);
    let other = owner.command("127.0.0.1:0").output().unwrap();
    assert_eq!(other.status.code(), Some(1), "{other:?}");
    assert!(String::from_utf8_lossy(&other.stderr).contains("dispatcher"));
    let local = brokkr(["queue", "dispatch", "--once", "--store", &owner.target])
        .current_dir(owner.dir.path())
        .output()
        .unwrap();
    assert_eq!(local.status.code(), Some(1), "{local:?}");
    assert!(String::from_utf8_lossy(&local.stderr).contains("dispatcher"));

    let url = server.url("http");
    let store = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let PortLockOutcome::Acquired(_held) = store.try_lock_dispatch().unwrap() else {
        panic!("remote dispatcher could not take its lease");
    };
    let ws = PortWs::new(ok_script());
    provision(&ws, WORKER);
    let remote_contended = ws.cli(&["queue", "dispatch", "--once", "--store", &url]);
    refused(&remote_contended, "remote store");
    assert!(
        !String::from_utf8_lossy(&remote_contended.stderr).contains("postgres"),
        "HTTP contention must not name postgres: {}",
        String::from_utf8_lossy(&remote_contended.stderr)
    );
    let mut inflight = server.empty_request("/v1/event-log/list-run-ids", WORKER, false);
    assert_eq!(
        status(server.empty_request("/v1/event-log/list-run-ids", WORKER, true)),
        "HTTP/1.1 200 OK"
    );
    server.signal(Signal::TERM);
    inflight.write_all(b"}").unwrap();
    assert_eq!(status(inflight), "HTTP/1.1 200 OK");
    server.joined();
    let mut restarted = owner.serve(None);
    restarted.signal(Signal::TERM);
    restarted.joined();
}

fn self_signed_cert(dir: &Path) -> (PathBuf, PathBuf) {
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    let config = dir.join("openssl.conf");
    std::fs::write(&config, "[req]\nprompt=no\ndistinguished_name=name\nx509_extensions=ext\n[name]\nCN=localhost\n[ext]\nsubjectAltName=IP:127.0.0.1\nbasicConstraints=critical,CA:FALSE\n").unwrap();
    let made = Command::new("openssl")
        .args([
            "req",
            "-new",
            "-x509",
            "-nodes",
            "-days",
            "1",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-config",
        ])
        .arg(&config)
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .output()
        .unwrap();
    success(&made);
    (cert, key)
}

#[test]
fn tls_round_trip_uses_a_trusted_self_signed_certificate() {
    let owner = Owner::new("fs");
    let (cert, key) = self_signed_cert(owner.dir.path());
    let mut server = owner.serve(Some((&cert, &key)));
    let url = server.url("https");
    let ws = PortWs::new(ok_script());
    provision(&ws, READER);
    refused(&ws.cli(&["runs", "--store", &url, "--json"]), "certificate");
    let result = brokkr(["runs", "--store", &url, "--json"])
        .env("BROKKR_STORE_CA", &cert)
        .env("XDG_CONFIG_HOME", ws.path().join(".test-config"))
        .current_dir(ws.path())
        .output()
        .unwrap();
    success(&result);
    assert_eq!(parse_stdout(&result)["runs"], serde_json::json!([]));
    server.signal(Signal::INT);
    server.joined();
}

#[test]
fn serve_refuses_non_loopback_cleartext_and_mints_a_matching_digest() {
    let owner = Owner::new("sqlite");
    refused(
        &owner.command("0.0.0.0:0").output().unwrap(),
        "cannot listen on 0.0.0.0:0 without TLS",
    );
    refused(
        &owner
            .command_for("https://journal.example.net/", "127.0.0.1:0")
            .output()
            .unwrap(),
        "serve requires a journal on this host or PostgreSQL",
    );
    let minted = brokkr(["serve", "token", "--scope", "worker"])
        .output()
        .unwrap();
    let token = success(&minted);
    assert_eq!(token.trim_end().len(), 43);
    assert_eq!(
        String::from_utf8(minted.stderr).unwrap(),
        format!("worker {:x}\n", sha2::Sha256::digest(token.trim_end()))
    );
}

#[test]
fn serve_refuses_second_server_on_sqlite_and_fs_journal_aliases() {
    let owner = Owner::new("sqlite");
    let real_db = owner.dir.path().join("journal.db");
    brokkr_store::Store::open(&real_db).unwrap();
    let link_db = owner.dir.path().join("current.db");
    std::os::unix::fs::symlink(&real_db, &link_db).unwrap();
    let real_target = format!("sqlite:{}", real_db.display());
    let link_target = format!("sqlite:{}", link_db.display());

    // Symlink first, canonical second -> refused.
    let mut first = Owner::spawn(owner.command_for(&link_target, "127.0.0.1:0"));
    refused_serve(owner.command_for(&real_target, "127.0.0.1:0"), "dispatcher");
    first.signal(Signal::TERM);
    first.joined();

    // Canonical first, symlink second -> refused.
    let mut second = Owner::spawn(owner.command_for(&real_target, "127.0.0.1:0"));
    refused_serve(owner.command_for(&link_target, "127.0.0.1:0"), "dispatcher");
    second.signal(Signal::TERM);
    second.joined();

    // fs: lexical alias and symlink alias both refuse a second server.
    let fs_owner = Owner::new("fs");
    let mut fs_server = fs_owner.serve(None);
    let lexical_alias = format!(
        "fs:{}/../journal",
        fs_owner.dir.path().join("journal").display()
    );
    refused_serve(
        fs_owner.command_for(&lexical_alias, "127.0.0.1:0"),
        "dispatcher",
    );
    let fs_link = fs_owner.dir.path().join("journal-link");
    std::os::unix::fs::symlink(fs_owner.dir.path().join("journal"), &fs_link).unwrap();
    let symlink_alias = format!("fs:{}", fs_link.display());
    refused(
        &fs_owner
            .command_for(&symlink_alias, "127.0.0.1:0")
            .output()
            .unwrap(),
        "symlink",
    );
    fs_server.signal(Signal::TERM);
    fs_server.joined();
}

#[test]
fn serve_run_locks_contend_with_local_file_locks_on_fs_and_sqlite() {
    let owner = Owner::new("fs");
    let fs_root = owner.dir.path().join("journal");
    let ws = PortWs::new(fail_once_script());
    // Park a run locally on fs:<dir>, leaving the run ready to be concluded.
    let parked = ws.cli(&[
        "run",
        "--store",
        &owner.target,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "lock-check",
        "--no-view",
    ]);
    assert_eq!(parked.status.code(), Some(2), "{parked:?}");
    let run_id = parse_stdout(&parked)["run_id"].as_str().unwrap().to_owned();

    // Hold the run's real local flock as a detached local driver would, then
    // start `brokkr serve` on that store and issue remote `runs conclude`.
    let local_hold = match brokkr_runtime::dispatch::try_lock_run_file(&fs_root, &run_id).unwrap() {
        PortLockOutcome::Acquired(guard) => guard,
        other => panic!("expected local run lock Acquired, got {other:?}"),
    };
    let mut server = owner.serve(None);
    let url = server.url("http");
    provision(&ws, WORKER);
    let denied = ws.cli(&[
        "runs",
        "conclude",
        "--run",
        &run_id,
        "--store",
        &url,
        "--cause",
        "operator-stopped",
        "--reason",
        "while local driver holds lock",
    ]);
    refused(&denied, "is driven by");

    // Releasing the local driver's lock lets remote `runs conclude` proceed.
    drop(local_hold);
    let concluded = ws.cli(&[
        "runs",
        "conclude",
        "--run",
        &run_id,
        "--store",
        &url,
        "--cause",
        "operator-stopped",
        "--reason",
        "after local driver exited",
    ]);
    assert_eq!(concluded.status.code(), Some(3), "{concluded:?}");
    assert_eq!(parse_stdout(&concluded)["status"], "stopped");

    // Reverse direction on SQLite: a remote run lock held through `serve`
    // blocks a local process taking the same SQLite run lock.
    server.signal(Signal::TERM);
    server.joined();
    let sql_owner = Owner::new("sqlite");
    let sql_path = sql_owner.dir.path().join("journal");
    let mut sql_server = sql_owner.serve(None);
    let client = HttpStore::connect(
        &sql_server.url("http"),
        Token::new(WORKER.to_owned()).unwrap(),
    )
    .unwrap();
    let PortLockOutcome::Acquired(remote_hold) = client.try_lock_run("run-remote-held").unwrap()
    else {
        panic!("expected remote run lock Acquired");
    };
    assert!(matches!(
        brokkr_runtime::dispatch::try_lock_run_file(&sql_path, "run-remote-held").unwrap(),
        PortLockOutcome::Contended
    ));
    drop(remote_hold);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(
        brokkr_runtime::dispatch::try_lock_run_file(&sql_path, "run-remote-held").unwrap(),
        PortLockOutcome::Acquired(_)
    ) {
        assert!(Instant::now() < deadline, "remote run lock never released");
        std::thread::sleep(Duration::from_millis(10));
    }
    sql_server.signal(Signal::TERM);
    sql_server.joined();
}

#[test]
fn serve_refuses_remote_dispatch_lease_after_pg_advisory_lock_session_drops() {
    let (mock_pg, cfg, _owner, mut server) = serve_mock_pg();
    let url = server.url("http");
    let client = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();

    // Server holds the PG dispatch advisory lock and grants a remote lease.
    let local_pg = brokkr_store_pg::PgStore::connect(&cfg).unwrap();
    assert!(matches!(
        local_pg.try_lock_dispatch().unwrap(),
        PortLockOutcome::Contended
    ));
    let PortLockOutcome::Acquired(lease) = client.try_lock_dispatch().unwrap() else {
        panic!("expected remote dispatch lease");
    };
    drop(lease);
    // Remote PG run lock also delegates through PgStore's advisory locks.
    let PortLockOutcome::Acquired(run_lock) = client.try_lock_run("pg-run-1").unwrap() else {
        panic!("expected remote PG run lock");
    };
    assert!(matches!(
        local_pg.try_lock_run("pg-run-1").unwrap(),
        PortLockOutcome::Contended
    ));
    drop(run_lock);
    let deadline = Instant::now() + Duration::from_secs(5);
    while matches!(
        local_pg.try_lock_run("pg-run-1").unwrap(),
        PortLockOutcome::Contended
    ) {
        assert!(Instant::now() < deadline, "PG run lock never released");
        std::thread::sleep(Duration::from_millis(10));
    }

    // Close ONLY the dedicated advisory-lock session while journal connections stay live.
    mock_pg.close_advisory_lock_sessions();
    let PortLockOutcome::Acquired(local_disp) = local_pg.try_lock_dispatch().unwrap() else {
        panic!("local PG dispatcher should acquire lock after server session dropped");
    };
    assert!(client.list_run_ids().unwrap().is_empty());

    let ws = PortWs::new(ok_script());
    provision(&ws, WORKER);
    refused(
        &ws.cli(&["queue", "dispatch", "--once", "--store", &url]),
        "the server lost its journal dispatch lock",
    );
    drop(local_disp);
    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn explicit_secrets_file_resolves_http_store_token_for_queue_add_run_and_resume() {
    let owner = Owner::new("fs");
    let mut server = owner.serve(None);
    let url = server.url("http");

    // Explicit `--secrets-file` works on `queue add`, `run`, and `resume`
    // when no workspace or host secrets store has the token.
    let ws = PortWs::new(fail_once_script());
    let explicit = ws.path().join("explicit-store.env");
    brokkr_hands::secret::store_set(&explicit, "BROKKR_STORE_TOKEN", ADMIN).unwrap();
    let explicit_str = explicit.to_str().unwrap();

    refused(
        &ws.cli_without_host(&[
            "queue",
            "add",
            "--store",
            &url,
            "--bundle",
            ws.bundle().to_str().unwrap(),
            "--feature",
            "missing-flag",
            "--reason",
            "no token without flag",
        ]),
        "BROKKR_STORE_TOKEN",
    );
    success(&ws.cli_without_host(&[
        "queue",
        "add",
        "--store",
        &url,
        "--secrets-file",
        explicit_str,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "with-flag",
        "--reason",
        "token in explicit secrets file",
    ]));
    let parked = ws.cli_without_host(&[
        "run",
        "--store",
        &url,
        "--secrets-file",
        explicit_str,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "run-with-flag",
        "--no-view",
    ]);
    assert_eq!(parked.status.code(), Some(2), "{parked:?}");
    let run_id = parse_stdout(&parked)["run_id"].as_str().unwrap().to_owned();
    std::fs::write(
        ws.path().join("script.json"),
        serde_json::to_string(&ok_script()).unwrap(),
    )
    .unwrap();
    // Record operator retry via the local fs: store, then resume over HTTP
    // using only the explicit `--secrets-file` (no workspace or host token).
    let retried = ws.cli_without_host(&[
        "runs",
        "operator",
        "retry",
        "--run",
        &run_id,
        "--reason",
        "retry before explicit secrets-file resume",
        "--store",
        &owner.target,
    ]);
    success(&retried);
    let resumed = ws.cli_without_host(&[
        "resume",
        "--run",
        &run_id,
        "--store",
        &url,
        "--secrets-file",
        explicit_str,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--no-view",
    ]);
    success(&resumed);
    assert_eq!(parse_stdout(&resumed)["status"], "completed");

    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn http_store_outside_workspace_names_missing_token_and_consults_host_store() {
    let owner = Owner::new("fs");
    let mut server = owner.serve(None);
    let url = server.url("http");

    // Outside any workspace: names missing BROKKR_STORE_TOKEN and consults
    // the host secrets store when provisioned.
    let outside = tempfile::tempdir().unwrap();
    let empty_xdg = outside.path().join("xdg");
    let missing = brokkr(["runs", "--store", &url, "--json"])
        .current_dir(outside.path())
        .env("XDG_CONFIG_HOME", &empty_xdg)
        .env_remove("BROKKR_STORE_URL")
        .output()
        .unwrap();
    refused(&missing, "BROKKR_STORE_TOKEN");
    assert!(
        !String::from_utf8_lossy(&missing.stderr).contains(".brokkr"),
        "outside workspace must not demand .brokkr: {}",
        String::from_utf8_lossy(&missing.stderr)
    );
    let host_secrets = empty_xdg.join("brokkr/secrets.env");
    brokkr_hands::secret::store_set(&host_secrets, "BROKKR_STORE_TOKEN", READER).unwrap();
    let listed = brokkr(["runs", "--store", &url, "--json"])
        .current_dir(outside.path())
        .env("XDG_CONFIG_HOME", &empty_xdg)
        .env_remove("BROKKR_STORE_URL")
        .output()
        .unwrap();
    success(&listed);
    assert_eq!(parse_stdout(&listed)["runs"], serde_json::json!([]));

    server.signal(Signal::TERM);
    server.joined();
}

fn dispatch_holder_count(db: &Path) -> i64 {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.query_row("SELECT COUNT(*) FROM dispatch_holders", [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn assert_sqlite_alias_contends_and_reports_status(
    owner: &Owner,
    serve_path: &Path,
    second_serve_path: &Path,
    local_alias_paths: &[&Path],
    real_db: &Path,
) {
    let serve_target = format!("sqlite:{}", serve_path.display());
    let second_target = format!("sqlite:{}", second_serve_path.display());
    let mut running = Owner::spawn(owner.command_for(&serve_target, "127.0.0.1:0"));
    let before = dispatch_holder_count(real_db);
    assert_eq!(before, 1, "expected exactly 1 holder row after serve start");

    // 1. serve then serve on the alias -> refused, no new generation.
    refused_serve(
        owner.command_for(&second_target, "127.0.0.1:0"),
        "dispatcher",
    );
    assert_eq!(dispatch_holder_count(real_db), before);

    for alias in local_alias_paths {
        let alias_str = alias.to_str().unwrap();
        // 2. serve then local `queue dispatch --once` on the alias -> refused, no new generation.
        let local = brokkr(["queue", "dispatch", "--once", "--db", alias_str])
            .current_dir(owner.dir.path())
            .env_remove("BROKKR_STORE_URL")
            .output()
            .unwrap();
        refused(&local, "dispatcher");
        assert_eq!(
            dispatch_holder_count(real_db),
            before,
            "refused local dispatch on {} must write no generation",
            alias.display()
        );

        // 3. `queue dispatch status` on the alias reports the server's hold.
        let status = brokkr(["queue", "dispatch", "status", "--db", alias_str])
            .current_dir(owner.dir.path())
            .env_remove("BROKKR_STORE_URL")
            .output()
            .unwrap();
        let out = success(&status);
        assert!(
            out.starts_with("held by generation 1 (pid "),
            "dispatch status on {} did not report live server holder generation and pid: {out}",
            alias.display()
        );
    }

    running.signal(Signal::TERM);
    running.joined();
}

/// Operator ruling 2026-12-13 (decision 0156 R7): every CLI verb that opens or
/// locks a SQLite journal refuses a file with `st_nlink > 1` by name (cases A,
/// B and C), identically on Linux and macOS.
fn assert_hard_linked_sqlite_journal_refused_by_cli(owner: &Owner, primary: &Path, hard: &Path) {
    // Case A: start serve while single-link, then hard-link `hard` while running.
    let target_primary = format!("sqlite:{}", primary.display());
    let mut running = Owner::spawn(owner.command_for(&target_primary, "127.0.0.1:0"));
    let _ = running.url("http");
    std::fs::hard_link(primary, hard).unwrap();
    let hard_str = hard.to_str().unwrap();
    for args in [
        vec!["queue", "dispatch", "--once", "--db", hard_str],
        vec!["queue", "dispatch", "status", "--db", hard_str],
        vec!["queue", "sweep", "--dry-run", "--db", hard_str],
        vec!["runs", "--db", hard_str, "--json"],
    ] {
        let out = brokkr(&args)
            .current_dir(owner.dir.path())
            .env_remove("BROKKR_STORE_URL")
            .output()
            .unwrap();
        refused(&out, "WAL");
        refused(&out, "corrupt");
    }
    running.signal(Signal::TERM);
    running.joined();

    // Cases B & C: already hard-linked (regardless of XDG_STATE_HOME / HOME):
    // `serve` and every verb refuse both names.
    let split_env = tempfile::tempdir().unwrap();
    for name in [primary, hard] {
        let serve_target = format!("sqlite:{}", name.display());
        let out = owner
            .command_for(&serve_target, "127.0.0.1:0")
            .env("XDG_STATE_HOME", split_env.path())
            .env("HOME", split_env.path())
            .output()
            .unwrap();
        refused(&out, "WAL");
        refused(&out, "corrupt");
    }
}

#[test]
fn serve_and_local_dispatch_share_one_lock_across_every_sqlite_alias() {
    // 1. Single symlink (both directions: serve on canonical, serve on symlink).
    let owner1 = Owner::new("sqlite");
    let real1 = owner1.dir.path().join("journal.db");
    brokkr_store::Store::open(&real1).unwrap();
    let link1 = owner1.dir.path().join("current.db");
    std::os::unix::fs::symlink(&real1, &link1).unwrap();
    assert_sqlite_alias_contends_and_reports_status(
        &owner1,
        &link1,
        &real1,
        &[&link1, &real1],
        &real1,
    );

    let owner1b = Owner::new("sqlite");
    let real1b = owner1b.dir.path().join("journal.db");
    brokkr_store::Store::open(&real1b).unwrap();
    let link1b = owner1b.dir.path().join("current.db");
    std::os::unix::fs::symlink(&real1b, &link1b).unwrap();
    assert_sqlite_alias_contends_and_reports_status(
        &owner1b,
        &real1b,
        &link1b,
        &[&link1b, &real1b],
        &real1b,
    );

    // 2. Multi-hop dangling symlink chain (a.db -> b.db -> c.db, c.db absent).
    let owner2 = Owner::new("sqlite");
    let c_db = owner2.dir.path().join("c.db");
    let b_db = owner2.dir.path().join("b.db");
    let a_db = owner2.dir.path().join("a.db");
    std::os::unix::fs::symlink("c.db", &b_db).unwrap();
    std::os::unix::fs::symlink("b.db", &a_db).unwrap();
    assert!(!c_db.exists());
    assert_sqlite_alias_contends_and_reports_status(
        &owner2,
        &a_db,
        &c_db,
        &[&a_db, &b_db, &c_db],
        &c_db,
    );

    // 3. `..` through a symlinked directory: /work/link -> /data/sub, so
    //    /work/link/../journal.db opens /data/journal.db (never /work/journal.db).
    let owner3 = Owner::new("sqlite");
    let data_sub = owner3.dir.path().join("data/sub");
    let work_dir = owner3.dir.path().join("work");
    std::fs::create_dir_all(&data_sub).unwrap();
    std::fs::create_dir_all(&work_dir).unwrap();
    std::os::unix::fs::symlink(&data_sub, work_dir.join("link")).unwrap();
    let via_dotdot = work_dir.join("link/../journal.db");
    let data_journal = owner3.dir.path().join("data/journal.db");
    let wrong_work_journal = work_dir.join("journal.db");
    assert_sqlite_alias_contends_and_reports_status(
        &owner3,
        &via_dotdot,
        &data_journal,
        &[&via_dotdot, &data_journal],
        &data_journal,
    );
    assert!(
        !wrong_work_journal.exists(),
        "lexical .. must never open /work/journal.db"
    );

    // 4. Hard links to a SQLite journal are refused by name everywhere.
    let owner4 = Owner::new("sqlite");
    let primary4 = owner4.dir.path().join("journal.db");
    brokkr_store::Store::open(&primary4).unwrap();
    let hard4 = owner4.dir.path().join("archive.db");
    assert_hard_linked_sqlite_journal_refused_by_cli(&owner4, &primary4, &hard4);

    // 5. Symlinked parent directory (models macOS /tmp -> /private/tmp, /var -> /private/var).
    let owner5 = Owner::new("sqlite");
    let real_parent = owner5.dir.path().join("private-dir");
    std::fs::create_dir_all(&real_parent).unwrap();
    let alias_parent = owner5.dir.path().join("public-dir");
    std::os::unix::fs::symlink(&real_parent, &alias_parent).unwrap();
    let real5 = real_parent.join("journal.db");
    let alias5 = alias_parent.join("journal.db");
    brokkr_store::Store::open(&real5).unwrap();
    assert_sqlite_alias_contends_and_reports_status(
        &owner5,
        &real5,
        &alias5,
        &[&alias5, &real5],
        &real5,
    );
}

fn downcast_http_err(err: &brokkr_store::StoreError) -> Option<&brokkr_store_http::HttpStoreError> {
    match err {
        brokkr_store::StoreError::Io(e) => e
            .get_ref()
            .and_then(|s| s.downcast_ref::<brokkr_store_http::HttpStoreError>()),
        _ => None,
    }
}

#[test]
fn serve_refuses_open_remote_dispatch_lease_after_pg_session_drops() {
    use brokkr_store::ports::{ClaimCandidate, ClaimRequest, Judgement};
    use brokkr_store::NewEntry;

    let (mock_pg, cfg, pg_url) = start_mock_pg();
    let (owner, mut server) = serve_pg_url(&pg_url, Some("pw"));
    let url = server.url("http");
    let worker = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let admin = HttpStore::connect(&url, Token::new(ADMIN.to_owned()).unwrap()).unwrap();

    admin
        .enqueue(
            &NewEntry {
                payload: r#"{"feature":"live-lease-test"}"#,
                priority: 0,
                waits: &[],
            },
            "2026-12-13T12:00:00Z",
        )
        .unwrap();

    let PortLockOutcome::Acquired(open_lease) = worker.try_lock_dispatch().unwrap() else {
        panic!("expected open remote dispatch lease");
    };
    let gen = worker.dispatch_hold(std::process::id()).unwrap();

    // Drop ONLY the server's dedicated PG dispatch advisory lock session while `open_lease` stays OPEN.
    mock_pg.close_advisory_lock_session_for("dispatch", "store");

    let local_pg = brokkr_store_pg::PgStore::connect(&cfg).unwrap();
    let PortLockOutcome::Acquired(local_disp) = local_pg.try_lock_dispatch().unwrap() else {
        panic!("local PG dispatcher must acquire lock once server advisory session drops");
    };

    // Remote dispatcher's next claim under its still-open lease is REFUSED (LockLost)
    // BEFORE the local dispatcher advances the generation.
    let ask = ClaimRequest {
        worker: "remote-standing",
        generation: gen,
        now: "2026-12-13T12:00:05Z",
    };
    let claim_err = worker
        .claim_next(&ask, &mut |_: &ClaimCandidate<'_>| Judgement::Admit)
        .unwrap_err();
    assert!(
        matches!(
            downcast_http_err(&claim_err),
            Some(HttpStoreError::LockLost(_))
        ),
        "open remote dispatch lease must fail LockLost after PG session drop: {claim_err:?}"
    );
    let local_gen = local_pg.dispatch_hold(std::process::id()).unwrap();
    let local_ask = ClaimRequest {
        worker: "local-pg",
        generation: local_gen,
        now: "2026-12-13T12:00:06Z",
    };
    let brokkr_store::ports::ClaimOutcome::Claimed(claimed) = local_pg
        .claim_next(&local_ask, &mut |_: &ClaimCandidate<'_>| Judgement::Admit)
        .unwrap()
    else {
        panic!("expected local PG dispatcher to claim entry 1");
    };
    local_pg
        .queue_link_port(claimed.id, "local-pg", local_gen, "run-local-pg", "linked")
        .unwrap();
    local_pg
        .queue_spawn_port(claimed.id, "local-pg", local_gen, "spawned")
        .unwrap();

    drop(local_disp);
    // The real CLI `queue dispatch --once --store postgres://...` entry point takes the PG
    // dispatch lock cleanly and records a fresh generation while the stale remote lease is open.
    let cli_disp = brokkr(["queue", "dispatch", "--once", "--store", &pg_url])
        .current_dir(owner.dir.path())
        .env("PGPASSWORD", "pw")
        .env_remove("BROKKR_STORE_URL")
        .output()
        .unwrap();
    success(&cli_disp);
    let after_cli = local_pg.dispatch_holder().unwrap().expect("cli holder row");
    assert!(
        after_cli.0 .0 > local_gen.0,
        "CLI queue dispatch must record a newer generation: {after_cli:?} vs {local_gen:?}"
    );

    drop(open_lease);
    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn serve_refuses_open_remote_run_lock_after_pg_session_drops() {
    let (mock_pg, cfg, _owner, mut server) = serve_mock_pg();
    let url = server.url("http");
    let driver = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let local_pg = brokkr_store_pg::PgStore::connect(&cfg).unwrap();

    let PortLockOutcome::Acquired(open_disp_lease) = driver.try_lock_dispatch().unwrap() else {
        panic!("expected open remote dispatch lease");
    };
    let PortLockOutcome::Acquired(open_run_lock) = driver.try_lock_run("run-pg-live").unwrap()
    else {
        panic!("expected open remote PG run lock");
    };
    assert!(matches!(
        local_pg.try_lock_run("run-pg-live").unwrap(),
        PortLockOutcome::Contended
    ));

    // Drop ONLY the run-lock advisory session, leaving serve's dispatch session live.
    mock_pg.close_advisory_lock_session_for("run", "run-pg-live");
    let PortLockOutcome::Acquired(local_run) = local_pg.try_lock_run("run-pg-live").unwrap() else {
        panic!("local PG driver must acquire run lock after remote PG run-lock session drops");
    };

    let manifest = serde_json::json!({"engine":"0.18.0","feature":"f","bundle_name":"b"});
    let run_err = driver.create_run("run-pg-live", &manifest).unwrap_err();
    assert!(
        matches!(
            downcast_http_err(&run_err),
            Some(HttpStoreError::LockLost("create-run"))
        ),
        "open remote run lock must fail LockLost after PG run-lock session drop: {run_err:?}"
    );
    // Unrelated run and the still-live dispatch lease both keep working.
    driver.create_run("run-unrelated", &manifest).unwrap();
    driver.dispatch_hold(std::process::id()).unwrap();

    drop((open_disp_lease, open_run_lock, local_run));
    server.signal(Signal::TERM);
    server.joined();
}

/// Prove the next driver owns the lock before the stale write continues.
fn replace_holder_after_check(
    mock_pg: &brokkr_store_pg::test_support::MockPgServer,
    cfg: &brokkr_store_pg::PgConfig,
    namespace: &str,
    subject: &str,
    acquire: impl FnOnce(&brokkr_store_pg::PgCoordinationStore) -> PortLockOutcome + Send + 'static,
) -> std::sync::Arc<std::sync::Mutex<Option<brokkr_store::ports::PortLock>>> {
    use std::sync::{Arc, Mutex};
    let held = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&held);
    let peer = brokkr_store_pg::PgCoordinationStore::connect(cfg).unwrap();
    mock_pg.kill_session_after_next_advisory_check(namespace, subject, move || {
        let PortLockOutcome::Acquired(lock) = acquire(&peer) else {
            panic!("local driver must acquire the lock once the remote session dies");
        };
        *slot.lock().unwrap() = Some(lock);
    });
    held
}

fn assert_pg_run_append_on_killed_session_commits_nothing(
    mock_pg: &brokkr_store_pg::test_support::MockPgServer,
    cfg: &brokkr_store_pg::PgConfig,
    remote: &HttpStore,
    local_pg: &brokkr_store_pg::PgStore,
) {
    use brokkr_core::envelope::EventType;
    use brokkr_store::ports::NewEvent;

    let manifest = serde_json::json!({"engine":"0.18.0","feature":"r2","bundle_name":"b"});
    let ev1 = NewEvent {
        event_type: EventType::RunStarted,
        payload: serde_json::json!({"feature": "r2", "manifest": manifest}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-13T00:00:00Z",
    }
    .seal(
        "run-r2",
        1,
        "ev-r2-1".to_string(),
        brokkr_core::canonical::ZERO_HASH,
    );
    remote
        .create_run_with_events("run-r2", &manifest, std::slice::from_ref(&ev1))
        .unwrap();
    let PortLockOutcome::Acquired(remote_run_lock) = remote.try_lock_run("run-r2").unwrap() else {
        panic!("expected remote PG run lock");
    };

    let local_held = replace_holder_after_check(mock_pg, cfg, "run", "run-r2", |peer| {
        peer.try_lock_run("run-r2").unwrap()
    });

    let ev2 = NewEvent {
        event_type: EventType::PhaseEntered,
        payload: serde_json::json!({"phase": "build", "attempt": 1}),
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-13T00:00:01Z",
    }
    .seal("run-r2", 2, "ev-r2-2".to_string(), &ev1.event_hash);
    let err = remote
        .append_envelopes("run-r2", (1, &ev1.event_hash), &[ev2])
        .unwrap_err();
    assert!(
        matches!(
            downcast_http_err(&err),
            Some(HttpStoreError::LockLost("append-envelopes"))
        ),
        "remote append after post-check run-lock session kill must fail LockLost: {err:?}"
    );
    assert!(local_held.lock().unwrap().is_some());
    assert_eq!(local_pg.head("run-r2").unwrap(), (1, ev1.event_hash));
    drop((remote_run_lock, local_held));
}

fn assert_pg_dispatch_link_on_killed_session_commits_nothing(
    mock_pg: &brokkr_store_pg::test_support::MockPgServer,
    cfg: &brokkr_store_pg::PgConfig,
    remote: &HttpStore,
    local_pg: &brokkr_store_pg::PgStore,
) {
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, Judgement};
    use brokkr_store::{EntryState, NewEntry};

    let entry_id = local_pg
        .enqueue(
            &NewEntry {
                payload: "job-r2",
                priority: 1,
                waits: &[],
            },
            "2026-12-13T00:00:00Z",
        )
        .unwrap();
    let PortLockOutcome::Acquired(remote_disp_lock) = remote.try_lock_dispatch().unwrap() else {
        panic!("expected remote PG dispatch lease");
    };
    let gen = remote.dispatch_hold(std::process::id()).unwrap();
    let ask = ClaimRequest {
        worker: "remote-r2",
        generation: gen,
        now: "2026-12-13T00:00:02Z",
    };
    let ClaimOutcome::Claimed(claimed) =
        remote.claim_next(&ask, &mut |_| Judgement::Admit).unwrap()
    else {
        panic!("expected remote claim_next to succeed while dispatch session is live");
    };
    assert_eq!(claimed.id, entry_id);

    let local_held = replace_holder_after_check(mock_pg, cfg, "dispatch", "store", |peer| {
        peer.try_lock_dispatch().unwrap()
    });

    let err = remote
        .queue_link_port(entry_id, "remote-r2", gen, "run-r2-link", "link")
        .unwrap_err();
    assert!(
        matches!(
            downcast_http_err(&err),
            Some(HttpStoreError::LockLost("link-port"))
        ),
        "remote link_port after post-check dispatch session kill must fail LockLost: {err:?}"
    );
    assert!(local_held.lock().unwrap().is_some());
    assert_eq!(
        local_pg.queue_entry(entry_id).unwrap().state,
        EntryState::Launching
    );
    drop((remote_disp_lock, local_held));
}

/// Operator ruling 2026-12-13 (decision 0156 R4): on PostgreSQL, a remote
/// holder's run-scoped writes go through the run-lock session and dispatch
/// claim steps go through the dispatch session.
#[test]
fn pg_writes_go_through_lock_session_so_post_check_kill_commits_nothing() {
    let (mock_pg, cfg, _owner, mut server) = serve_mock_pg();
    let url = server.url("http");
    let remote = HttpStore::connect(&url, Token::new(ADMIN.to_owned()).unwrap()).unwrap();
    let local_pg = brokkr_store_pg::PgStore::connect(&cfg).unwrap();

    assert_pg_run_append_on_killed_session_commits_nothing(&mock_pg, &cfg, &remote, &local_pg);
    assert_pg_dispatch_link_on_killed_session_commits_nothing(&mock_pg, &cfg, &remote, &local_pg);

    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn http_store_refuses_malformed_brokkr_file_even_with_valid_host_token() {
    let owner = Owner::new("fs");
    let mut server = owner.serve(None);
    let url = server.url("http");

    let bad = tempfile::tempdir().unwrap();
    std::fs::write(bad.path().join(".brokkr"), "not a directory").unwrap();
    let xdg = bad.path().join("xdg");
    let host_secrets = xdg.join("brokkr/secrets.env");
    brokkr_hands::secret::store_set(&host_secrets, "BROKKR_STORE_TOKEN", READER).unwrap();

    let out = brokkr(["runs", "--store", &url, "--json"])
        .current_dir(bad.path())
        .env("XDG_CONFIG_HOME", &xdg)
        .env_remove("BROKKR_STORE_URL")
        .output()
        .unwrap();
    refused(&out, "is not a directory");

    // An unreadable mode-000 `.brokkr` directory also refuses before opening,
    // both with a valid host token and with an explicit `--secrets-file`.
    let unreadable = tempfile::tempdir().unwrap();
    let brokkr_dir = unreadable.path().join(".brokkr");
    std::fs::create_dir(&brokkr_dir).unwrap();
    let explicit = unreadable.path().join("explicit.env");
    brokkr_hands::secret::store_set(&explicit, "BROKKR_STORE_TOKEN", READER).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&brokkr_dir, std::fs::Permissions::from_mode(0o000)).unwrap();

    let out_host = brokkr(["runs", "--store", &url, "--json"])
        .current_dir(unreadable.path())
        .env("XDG_CONFIG_HOME", &xdg)
        .env_remove("BROKKR_STORE_URL")
        .output()
        .unwrap();
    let out_flag = brokkr([
        "runs",
        "--store",
        &url,
        "--secrets-file",
        explicit.to_str().unwrap(),
        "--json",
    ])
    .current_dir(unreadable.path())
    .env("XDG_CONFIG_HOME", &xdg)
    .env_remove("BROKKR_STORE_URL")
    .output()
    .unwrap();
    std::fs::set_permissions(&brokkr_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    refused(&out_host, "Permission denied");
    refused(&out_flag, "Permission denied");

    let state_file_ws = tempfile::tempdir().unwrap();
    std::fs::create_dir(state_file_ws.path().join(".brokkr")).unwrap();
    std::fs::write(state_file_ws.path().join(".brokkr/state"), "not a dir").unwrap();
    let out_state_file = brokkr([
        "runs",
        "--store",
        &url,
        "--secrets-file",
        explicit.to_str().unwrap(),
        "--json",
    ])
    .current_dir(state_file_ws.path())
    .env("XDG_CONFIG_HOME", &xdg)
    .env_remove("BROKKR_STORE_URL")
    .output()
    .unwrap();
    refused(&out_state_file, "Not a directory");

    server.signal(Signal::TERM);
    server.joined();
}

fn start_parked_run_with_secrets_file(ws: &PortWs, url: &str, sf: &str, feature: &str) -> String {
    let parked = ws.cli_without_host(&[
        "run",
        "--store",
        url,
        "--secrets-file",
        sf,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        feature,
        "--no-view",
    ]);
    assert_eq!(parked.status.code(), Some(2), "{parked:?}");
    parse_stdout(&parked)["run_id"].as_str().unwrap().to_owned()
}

fn assert_repin_uses_explicit_secrets_file(ws: &PortWs, owner: &Owner, url: &str, sf: &str) {
    let realms = ws.path().join("realms.json");
    let write_realms = |boundary: &str| {
        let doc = serde_json::json!({
            "schema": "forge.realms/v4",
            "journal": "forge.db",
            "realms": [{
                "name": "here",
                "path": ".",
                "default_branch": "main",
                "boundary": boundary
            }]
        });
        std::fs::write(&realms, serde_json::to_string(&doc).unwrap()).unwrap();
    };
    write_realms("namespace");
    success(&ws.cli(&[
        "queue",
        "add",
        "--store",
        url,
        "--secrets-file",
        sf,
        "--realms",
        realms.to_str().unwrap(),
        "--base",
        "HEAD",
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "sf-repin-entry",
        "--reason",
        "queue entry to latch and repin",
    ]));
    write_realms("open");
    // Real HTTP dispatch pass detects the realms-map drift and latches entry 2.
    success(&ws.cli(&[
        "queue",
        "dispatch",
        "--once",
        "--store",
        url,
        "--secrets-file",
        sf,
    ]));
    let admin = HttpStore::connect(url, Token::new(ADMIN.to_owned()).unwrap()).unwrap();
    assert!(
        admin
            .queue_entry(brokkr_store::EntryId(2))
            .unwrap()
            .latch
            .is_some(),
        "entry 2 must be latched after realms-map drift"
    );

    refused(
        &ws.cli(&["queue", "repin", "2", "--store", url, "--reason", "check"]),
        "BROKKR_STORE_TOKEN",
    );
    let repin_out = ws.cli(&[
        "queue",
        "repin",
        "2",
        "--store",
        url,
        "--secrets-file",
        sf,
        "--reason",
        "explicit secrets file repin",
    ]);
    assert!(
        repin_out.status.success(),
        "authenticated queue repin must succeed: stdout={} stderr={}",
        String::from_utf8_lossy(&repin_out.stdout),
        String::from_utf8_lossy(&repin_out.stderr),
    );
    let repin_stderr = String::from_utf8_lossy(&repin_out.stderr);
    assert!(
        repin_stderr.contains("re-pinned queue entry 2 to the realms map on disk"),
        "expected repin confirmation, got: {repin_stderr}"
    );
    assert!(
        admin
            .queue_entry(brokkr_store::EntryId(2))
            .unwrap()
            .latch
            .is_none(),
        "authenticated repin must clear entry 2's latch in the HTTP store"
    );
    std::fs::remove_file(&realms).unwrap();

    assert_sqlite_only_and_serve_parse_secrets_file(ws, owner, url, sf);
}

fn assert_sqlite_only_and_serve_parse_secrets_file(
    ws: &PortWs,
    owner: &Owner,
    url: &str,
    sf: &str,
) {
    let hold_http = ws.cli(&[
        "queue",
        "hold",
        "1",
        "--reason",
        "check",
        "--store",
        url,
        "--secrets-file",
        sf,
    ]);
    let hold_err = String::from_utf8_lossy(&hold_http.stderr);
    assert!(!hold_http.status.success());
    assert!(
        !hold_err.contains("unexpected argument"),
        "queue hold must parse --secrets-file: {hold_err}"
    );
    assert!(hold_err.contains("SQLite journal only"), "{hold_err}");

    let serve_http = brokkr([
        "serve",
        "--store",
        url,
        "--tokens",
        owner.tokens.to_str().unwrap(),
        "--secrets-file",
        sf,
    ])
    .output()
    .unwrap();
    let serve_err = String::from_utf8_lossy(&serve_http.stderr);
    assert!(!serve_http.status.success());
    assert!(
        !serve_err.contains("unexpected argument"),
        "serve must parse --secrets-file: {serve_err}"
    );
    assert!(
        serve_err.contains("serve does not accept --secrets-file"),
        "{serve_err}"
    );
}

#[test]
fn explicit_secrets_file_works_for_queue_dispatch_and_runs_readouts() {
    let owner = Owner::new("fs");
    let mut server = owner.serve(None);
    let url = server.url("http");

    // `PortWs::new` writes `host.json` for admission without provisioning any
    // host or workspace secrets file, so the token lives only in `explicit`.
    let ws = PortWs::new(ok_script());
    let explicit = ws.path().join("only-here.env");
    brokkr_hands::secret::store_set(&explicit, "BROKKR_STORE_TOKEN", ADMIN).unwrap();
    let sf = explicit.to_str().unwrap();

    refused(
        &ws.cli(&["queue", "dispatch", "--once", "--store", &url]),
        "BROKKR_STORE_TOKEN",
    );
    refused(
        &ws.cli(&["runs", "--store", &url, "--json"]),
        "BROKKR_STORE_TOKEN",
    );
    success(&ws.cli(&[
        "queue",
        "add",
        "--store",
        &url,
        "--secrets-file",
        sf,
        "--bundle",
        ws.bundle().to_str().unwrap(),
        "--feature",
        "sf-dispatched",
        "--reason",
        "explicit secrets file dispatch",
    ]));
    let listed_q = success(&ws.cli(&[
        "queue",
        "list",
        "--store",
        &url,
        "--secrets-file",
        sf,
        "--json",
    ]));
    assert!(listed_q.contains("sf-dispatched"), "{listed_q}");
    success(&ws.cli(&[
        "queue",
        "cooldowns",
        "--store",
        &url,
        "--secrets-file",
        sf,
        "--json",
    ]));
    let dispatched = success(&ws.cli(&[
        "queue",
        "dispatch",
        "--once",
        "--store",
        &url,
        "--secrets-file",
        sf,
    ]));
    assert!(dispatched.contains("started entry 1 as "), "{dispatched}");

    let deadline = Instant::now() + super::DETACHED_DRIVER_TIMEOUT;
    let run_id = loop {
        let out = ws.cli(&["runs", "--store", &url, "--secrets-file", sf, "--json"]);
        let json = parse_stdout(&out);
        if let Some(run) = json["runs"]
            .as_array()
            .and_then(|rows| rows.first())
            .filter(|r| r["status"] == "completed")
        {
            break run["run_id"].as_str().unwrap().to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "dispatched run never completed: {json}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };

    let plain_runs =
        success(&ws.cli_without_host(&["runs", "--store", &url, "--secrets-file", sf]));
    assert!(plain_runs.contains(&run_id), "{plain_runs}");
    let inspected = ws.cli_without_host(&[
        "runs",
        "inspect",
        "--run",
        &run_id,
        "--store",
        &url,
        "--secrets-file",
        sf,
        "--json",
    ]);
    success(&inspected);
    assert_eq!(parse_stdout(&inspected)["summary"]["run_id"], run_id);
    assert_repin_uses_explicit_secrets_file(&ws, &owner, &url, sf);

    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn explicit_secrets_file_works_for_operator_stop_conclude_reindex_and_doctor() {
    let owner = Owner::new("fs");
    let mut server = owner.serve(None);
    let url = server.url("http");

    let ws = PortWs::new(fail_once_script());
    let explicit = ws.path().join("only-ops.env");
    brokkr_hands::secret::store_set(&explicit, "BROKKR_STORE_TOKEN", ADMIN).unwrap();
    let sf = explicit.to_str().unwrap();

    let stop_id = start_parked_run_with_secrets_file(&ws, &url, sf, "sf-stop");
    success(&ws.cli_without_host(&[
        "runs",
        "operator",
        "stop",
        "--run",
        &stop_id,
        "--cause",
        "operator-stopped",
        "--reason",
        "explicit secrets file stop",
        "--store",
        &url,
        "--secrets-file",
        sf,
    ]));

    let conclude_id = start_parked_run_with_secrets_file(&ws, &url, sf, "sf-conclude");
    let concluded = ws.cli_without_host(&[
        "runs",
        "conclude",
        "--run",
        &conclude_id,
        "--cause",
        "withdrawn",
        "--reason",
        "explicit secrets file conclude",
        "--store",
        &url,
        "--secrets-file",
        sf,
    ]);
    assert_eq!(
        concluded.status.code(),
        Some(3),
        "stderr={}",
        String::from_utf8_lossy(&concluded.stderr)
    );
    let concluded_json = parse_stdout(&concluded);
    assert_eq!(concluded_json["status"], "stopped");
    assert_eq!(concluded_json["ending"], "withdrawn");

    success(&ws.cli_without_host(&["journal", "reindex", "--store", &url, "--secrets-file", sf]));
    if let Some(alone) = crate::isolated::alone() {
        // PortWs usually keeps the bundle outside the agents directory.
        // Doctor also compiles the discovered folder, so provide that bundle.
        let folder = ws.path().join(".brokkr");
        std::fs::create_dir_all(folder.join("roles")).unwrap();
        for file in ["policy.json", "bundle.json", "roles/role.md"] {
            std::fs::copy(ws.bundle().join(file), folder.join(file)).unwrap();
        }
        let out = alone
            .brokkr(["doctor", "--store", &url, "--secrets-file", sf])
            .current_dir(ws.path())
            .env("XDG_CONFIG_HOME", ws.path().join(".no-host-config"))
            .env_remove("BROKKR_STORE_URL")
            .env_remove("PGPASSWORD")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let report = success(&out);
        assert!(
            report.contains("HTTP store target") && report.contains(sf),
            "{report}"
        );
    }

    server.signal(Signal::TERM);
    server.joined();
}

/// Independent handles are refused before the server can grant any lease.
/// A journal with a run-lock hook still checks the session returned by that hook.
#[test]
fn pg_http_split_ports_and_incomplete_lock_sessions_fail_closed() {
    use brokkr_store::ports::PortLock;
    use brokkr_store::{StoreError, TopologyRefusal};
    use brokkr_store_http::{Ports, Scope, Server, ServerConfig, TokenDigests};
    use brokkr_store_pg::{PgCoordinationStore, PgEventLog, PgProjectionStore};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let (_mock_split, cfg_split, _) = start_mock_pg();
    let split_backend = (
        PgEventLog::connect(&cfg_split).unwrap(),
        PgProjectionStore::connect(&cfg_split).unwrap(),
        PgCoordinationStore::connect(&cfg_split).unwrap(),
    );
    let refusal = Server::with_ports(
        split_backend,
        |(log, proj, coord)| Ports {
            event_log: log,
            projections: proj,
            coordination: coord,
        },
        ServerConfig::new(vec![(
            Scope::Worker,
            Token::new(WORKER.to_owned()).unwrap(),
        )]),
    )
    .err()
    .expect("unrelated PG handles must be refused at server creation");
    assert!(matches!(
        refusal,
        HttpStoreError::UnsupportedTopology(TopologyRefusal::MixedStoreHandles)
    ));

    let store = PgStore::connect(&cfg_split).unwrap();
    let standalone = PgCoordinationStore::connect(&cfg_split).unwrap();
    let digests = TokenDigests::parse(
        &Token::new(WORKER.to_owned())
            .unwrap()
            .digest_line(Scope::Worker),
    )
    .unwrap();
    let split_server = Server::for_journal(
        (store, standalone),
        |(s, _)| Ports {
            event_log: s,
            projections: s,
            coordination: s,
        },
        digests,
        PortLock::checked(|| {}, || true),
        |(_, coord), run| coord.try_lock_run(run),
    )
    .unwrap();
    let split_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let split_url = format!("http://{}", split_listener.local_addr().unwrap());
    let split_stop = Arc::new(AtomicBool::new(false));
    let split_stop_ref = Arc::clone(&split_stop);
    let split_handle = std::thread::spawn(move || {
        split_server.serve(&split_listener, &split_stop_ref);
    });
    let split_client =
        HttpStore::connect(&split_url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let refusal = split_client.try_lock_run("split-kill").err();
    split_stop.store(true, Ordering::SeqCst);
    let _ = std::net::TcpStream::connect(split_url.trim_start_matches("http://"));
    split_handle.join().unwrap();

    assert!(matches!(refusal, Some(StoreError::SplitSessionUnsupported)));
    let split_check_log = PgEventLog::connect(&cfg_split).unwrap();
    assert!(matches!(
        split_check_log.head("split-kill"),
        Err(StoreError::RunNotFound(_))
    ));
}

fn serve_pg_url(pg_url: &str, password: Option<&str>) -> (Owner, RunningServer) {
    let owner = Owner::new("sqlite");
    let mut cmd = owner.command_for(pg_url, "127.0.0.1:0");
    cmd.env_remove("PGPASSWORD");
    if let Some(password) = password {
        cmd.env("PGPASSWORD", password);
    }
    let server = Owner::spawn(cmd);
    (owner, server)
}

fn serve_mock_pg() -> (
    brokkr_store_pg::test_support::MockPgServer,
    brokkr_store_pg::PgConfig,
    Owner,
    RunningServer,
) {
    let (mock_pg, cfg, pg_url) = start_mock_pg();
    let (owner, server) = serve_pg_url(&pg_url, Some("pw"));
    (mock_pg, cfg, owner, server)
}

/// Run the same listing checks through a real read-only HTTP client.
pub(crate) fn with_pg_reader(
    check: impl FnOnce(&brokkr_store_pg::test_support::MockPgServer, &dyn Fn(&[&str]) -> Output),
) {
    let (mock, _, _owner, server) = serve_mock_pg();
    let ws = PortWs::new(ok_script());
    provision(&ws, READER);
    let url = server.url("http");
    check(&mock, &|args| ws.cli(&[args, &["--store", &url]].concat()));
}

/// High 6 (`CreateRunWithEventsFenced` co-guarded against dispatch session loss
/// after proof verification) and High 7 (proofless `DispatchHold` refused after
/// PG dispatch guard loss), proved end-to-end against `MockPgServer`.
#[test]
fn pg_http_fenced_create_co_guard_and_proofless_dispatch_hold_fail_closed() {
    use brokkr_store::ports::{ClaimLease, ClaimRequest, CoordinationStore, EventLog, Judgement};
    use brokkr_store::{NewEntry, StoreError};

    let manifest = serde_json::json!({"engine":"0.18.0","feature":"s","bundle_name":"b"});
    let (mock_pg, cfg, _owner, mut server) = serve_mock_pg();
    let url = server.url("http");
    let remote = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let local_pg = PgStore::connect(&cfg).unwrap();

    // Enqueue and claim an entry so its lease stands.
    let gen = remote.dispatch_hold(std::process::id()).unwrap();
    let admin = HttpStore::connect(&url, Token::new(ADMIN.to_owned()).unwrap()).unwrap();
    let entry_id = admin
        .enqueue(
            &NewEntry {
                payload: "p",
                priority: 0,
                waits: &[],
            },
            "2026-12-13T00:00:00Z",
        )
        .unwrap();
    let _ = remote
        .claim_next_checked(
            &ClaimRequest {
                worker: "w-co",
                generation: gen,
                now: "2026-12-13T00:00:00Z",
            },
            &mut |_| Judgement::Admit,
            &mut |_| Ok(()),
        )
        .unwrap();

    let PortLockOutcome::Acquired(remote_run) = remote.try_lock_run("run-fenced-co").unwrap()
    else {
        panic!("expected remote run lock");
    };

    // High 6: kill the dispatch session AFTER proof verification; the fenced
    // create on the run session must still roll back and commit nothing.
    mock_pg.kill_session_after_next_advisory_check("dispatch", "store", || {});
    let fenced_err = remote
        .create_run_with_events_fenced(
            "run-fenced-co",
            &manifest,
            &[],
            ClaimLease {
                entry: entry_id,
                worker: "w-co",
                generation: gen,
            },
        )
        .unwrap_err();
    assert!(
        matches!(
            downcast_http_err(&fenced_err),
            Some(HttpStoreError::LockLost("create-run-with-events-fenced"))
        ),
        "expected LockLost when dispatch dies after verify, got {fenced_err:?}"
    );
    assert!(
        matches!(
            local_pg.head("run-fenced-co"),
            Err(StoreError::RunNotFound(_))
        ),
        "fenced create must commit nothing when dispatch session died after verify"
    );
    assert!(
        mock_pg
            .db
            .lock()
            .unwrap()
            .queries
            .iter()
            .any(|sql| { sql.contains("FROM pg_locks") && sql.contains("pid = $2::integer") }),
        "the committing run session must query the lost dispatch lock"
    );
    drop(remote_run);

    // High 7: serve's dispatch guard is now Lost; a fresh proofless client
    // sending DispatchHold must be refused with LockLost and write no holder row.
    let gen_before = local_pg.dispatch_holder().unwrap().map(|(g, _, _)| g);
    let proofless = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let hold_err = proofless.dispatch_hold(9999).unwrap_err();
    assert!(
        matches!(
            downcast_http_err(&hold_err),
            Some(HttpStoreError::LockLost("dispatch-hold"))
        ),
        "proofless DispatchHold must fail LockLost once dispatch guard is Lost: {hold_err:?}"
    );
    assert_eq!(
        local_pg.dispatch_holder().unwrap().map(|(g, _, _)| g),
        gen_before,
        "proofless DispatchHold must not insert a new holder generation"
    );

    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn pg_http_adopt_refuses_when_run_lock_dies_after_verify() {
    assert_queue_write_refuses_lost_peer("adopt-port");
}

#[test]
fn pg_http_spawn_refuses_when_run_lock_dies_after_verify() {
    assert_queue_write_refuses_lost_peer("spawn-port");
}

fn assert_queue_write_refuses_lost_peer(op: &str) {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    use brokkr_store::NewEntry;

    let (mock_pg, cfg, _owner, mut server) = serve_mock_pg();
    let remote =
        HttpStore::connect(&server.url("http"), Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let local = PgStore::connect(&cfg).unwrap();
    let generation = remote.dispatch_hold(5).unwrap();
    let ask = ClaimRequest {
        worker: "first",
        generation,
        now: "2026-12-13T00:00:00Z",
    };
    let run = "run-queue";
    let entry = local
        .enqueue(
            &NewEntry {
                payload: "job",
                priority: 1,
                waits: &[],
            },
            ask.now,
        )
        .unwrap();
    remote.claim_next(&ask, &mut |_| Judgement::Admit).unwrap();
    local
        .queue_link_port(entry, ask.worker, generation, run, "linked")
        .unwrap();
    let lease = local.queue_entry_claim_lease(entry).unwrap().unwrap();
    let PortLockOutcome::Acquired(_run) = remote.try_lock_run(run).unwrap() else {
        panic!("run lock should be free");
    };
    mock_pg.kill_session_after_next_advisory_check("run", run, || {});
    let result = if op == "adopt-port" {
        remote.queue_adopt_port(entry, "second", generation, &lease.0, "adopt")
    } else {
        remote.queue_spawn_port(entry, ask.worker, generation, "spawn")
    };
    let err = result.unwrap_err();
    assert!(
        matches!(downcast_http_err(&err), Some(HttpStoreError::LockLost(route)) if *route == op)
    );
    assert_eq!(local.queue_entry_claim_lease(entry).unwrap(), Some(lease));
    assert!(!local.queue_entry_spawned(entry).unwrap());
    server.signal(Signal::TERM);
    server.joined();
}

#[test]
fn pg_http_rebuild_refuses_when_run_lock_dies_after_verify() {
    use brokkr_store::ports::ProjectionStore;

    let (mock_pg, cfg, _owner, mut server) = serve_mock_pg();
    let remote =
        HttpStore::connect(&server.url("http"), Token::new(ADMIN.to_owned()).unwrap()).unwrap();
    let local = PgStore::connect(&cfg).unwrap();
    let manifest = serde_json::json!({"engine":"0.18.0","feature":"s","bundle_name":"b"});
    local
        .apply_envelopes("projection-held", Some(&manifest), &[])
        .unwrap();
    let before = local.list_runs().unwrap();
    assert_eq!(
        before.first().map(|(run, _, _)| run.as_str()),
        Some("projection-held")
    );
    let PortLockOutcome::Acquired(_run) = remote.try_lock_run("projection-held").unwrap() else {
        panic!("run lock should be free");
    };
    let temp = tempfile::tempdir().unwrap();
    let empty_log = brokkr_store::ports::OwnedSqlitePorts::new(
        brokkr_store::Store::open(&temp.path().join("projection-source.db")).unwrap(),
    );
    mock_pg.kill_session_after_next_advisory_check("run", "projection-held", || {});
    let err = remote.rebuild_from(&empty_log).unwrap_err();
    assert!(matches!(
        downcast_http_err(&err),
        Some(HttpStoreError::LockLost("rebuild-from"))
    ));
    assert_eq!(local.list_runs().unwrap(), before);
    server.signal(Signal::TERM);
    server.joined();
}

mod pg_fence;
mod read_surfaces;
