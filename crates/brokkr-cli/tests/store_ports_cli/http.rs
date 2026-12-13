//! Exercise the real CLI and serving process across the HTTP boundary.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use brokkr_store::ports::{CoordinationStore, EventLog, PortLockOutcome};
use brokkr_store_http::{HttpStore, Token};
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

    fn request(&self, path: &str, token: &str, body: &str) -> TcpStream {
        let mut stream = TcpStream::connect(self.address.unwrap()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(stream, "POST {path} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\n\r\n{body}").unwrap();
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
        status(server.request("/v1/no-such-operation", "wrong", "{}")),
        "HTTP/1.1 401 Unauthorized"
    );
    assert_eq!(
        status(server.request("/v1/no-such-operation", READER, "{}")),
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
    let mut inflight = server.request("/v1/event-log/list-run-ids", WORKER, "{");
    assert_eq!(
        status(server.request("/v1/event-log/list-run-ids", WORKER, "{}")),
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
    let (mock_pg, cfg, pg_url) = start_mock_pg();
    let owner = Owner::new("sqlite");
    let mut cmd = owner.command_for(&pg_url, "127.0.0.1:0");
    cmd.env("PGPASSWORD", "pw");
    let mut server = Owner::spawn(cmd);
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
