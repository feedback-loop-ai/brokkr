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

use super::{ok_script, parse_stdout, PortWs};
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
        let mut cmd = brokkr([
            "serve",
            "--listen",
            listen,
            "--store",
            &self.target,
            "--tokens",
        ]);
        cmd.arg(&self.tokens).current_dir(self.dir.path());
        cmd
    }

    fn serve(&self, tls: Option<(&Path, &Path)>) -> RunningServer {
        let mut cmd = self.command("127.0.0.1:0");
        if let Some((cert, key)) = tls {
            cmd.arg("--tls-cert").arg(cert).arg("--tls-key").arg(key);
        }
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
    let inspected = ws.cli(&["runs", "inspect", "--run", run, "--store", &url, "--json"]);
    success(&inspected);
    let view = parse_stdout(&inspected);
    assert_eq!(view["summary"]["feature"], "remote-check");
    assert_eq!(view["summary"]["run_id"], run);
    let worker = HttpStore::connect(&url, Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let events = worker.read_stream(run, 1).unwrap();
    assert_eq!(
        events[0].event_type,
        brokkr_core::envelope::EventType::RunStarted
    );
    let entry = worker.queue_entry(brokkr_store::EntryId(1)).unwrap();
    assert!(
        matches!(entry.state, brokkr_store::EntryState::Claimed { run: linked, .. } if linked == run)
    );
    provision(&ws, ADMIN);
    let repaired = ws.cli(&["journal", "reindex", "--store", &url]);
    success(&repaired);
    let repaired = parse_stdout(&repaired);
    assert_eq!(repaired["runs"], 1);
    assert!(repaired["events"].as_u64().unwrap() >= 1);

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

    let store =
        HttpStore::connect(&server.url("http"), Token::new(WORKER.to_owned()).unwrap()).unwrap();
    let PortLockOutcome::Acquired(_held) = store.try_lock_dispatch().unwrap() else {
        panic!("remote dispatcher could not take its lease");
    };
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
