//! The server's HTTP: authentication, scopes and every refusal of a
//! request it did not read whole, and the client's reading of answers the
//! contract does not promise.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brokkr_store::ports::{CoordinationStore, EventLog, PortLockOutcome};
use brokkr_store::{NewEntry, StoreError};

use super::{config, http_refusal, secret, token, Served};
use crate::server::http::read_request;
use crate::{HttpStore, HttpStoreError, Scope};

/// A POST of `body` to `path`, with `auth` as its Authorization.
fn post(path: &str, auth: Option<&str>, body: &str) -> Vec<u8> {
    let auth = auth.map_or(String::new(), |auth| format!("Authorization: {auth}\r\n"));
    format!(
        "POST {path} HTTP/1.1\r\nHost: x\r\n{auth}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn bearer(scope: Scope) -> String {
    format!("Bearer {}", secret(scope))
}

fn status(answer: &str) -> &str {
    answer.split(' ').nth(1).unwrap()
}

#[test]
fn a_request_without_an_admitted_token_learns_nothing() {
    let served = Served::start();
    for auth in [None, Some("Bearer wrong-token"), Some("Basic abc")] {
        let answer = served.raw(&post("/v1/event-log/list-run-ids", auth, "{}"));
        assert_eq!(status(&answer), "401", "{answer}");
        let answer = served.raw(&post("/v1/no/such", auth, "{}"));
        assert_eq!(status(&answer), "401", "{answer}");
    }
    let answer = served.raw(&post("/v1/no/such", Some(&bearer(Scope::Admin)), "{}"));
    assert_eq!(status(&answer), "404");
    assert!(answer.ends_with(r#"{"refusal":"no operation of the contract is at that path"}"#));
    let wrong =
        HttpStore::connect(&served.url(), crate::Token::new("nope".into()).unwrap()).unwrap();
    let err = wrong.list_run_ids().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Unauthorized("list-run-ids"))
    ));
}

#[test]
fn each_scope_reaches_only_what_it_covers() {
    let served = Served::start();
    let read = served.client(Scope::Read);
    assert_eq!(read.list_run_ids().unwrap(), Vec::<String>::new());
    let err = read.create_run("run-s", &super::manifest("f")).unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Forbidden("create-run"))
    ));
    let new = NewEntry {
        payload: "{}",
        priority: 0,
        waits: &[],
    };
    let worker = served.client(Scope::Worker);
    worker.create_run("run-s", &super::manifest("f")).unwrap();
    let err = worker.enqueue(&new, "2026-12-10T00:00:00Z").unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Forbidden("enqueue"))
    ));
    let admin = served.client(Scope::Admin);
    assert_eq!(admin.enqueue(&new, "2026-12-10T00:00:00Z").unwrap().0, 1);
}

#[test]
fn a_request_the_server_cannot_read_whole_is_refused_by_its_status() {
    let served = Served::start();
    let admin = bearer(Scope::Admin);
    let ok = |extra: &str, body: &str| {
        format!(
            "POST /v1/event-log/list-run-ids HTTP/1.1\r\nAuthorization: {admin}\r\n{extra}\r\n{body}"
        )
    };
    let cases: [(String, &str); 10] = [
        (
            "GET / HTTP/1.1\r\nContent-Length: 0\r\n\r\n".to_string(),
            "405",
        ),
        (ok("", ""), "411"),
        (ok("Content-Length: x\r\n", ""), "400"),
        (
            ok("Content-Length: 2\r\nContent-Length: 2\r\n", "{}"),
            "400",
        ),
        (
            ok(
                &format!("Content-Length: 2\r\nAuthorization: {admin}\r\n"),
                "{}",
            ),
            "400",
        ),
        (
            ok("Transfer-Encoding: chunked\r\nContent-Length: 2\r\n", "{}"),
            "400",
        ),
        (ok("Content-Length: 1\r\n", "{}"), "400"),
        (ok("Content-Length: 9\r\n", "{}"), "400"),
        ("NOT HTTP AT ALL\r\n\r\n".to_string(), "400"),
        (
            "POST /v1/event-log/list-run-ids HTTP/1.1\r\n".to_string(),
            "400",
        ),
    ];
    for (request, expected) in cases {
        let answer = served.raw(request.as_bytes());
        assert_eq!(status(&answer), expected, "{request:?} -> {answer}");
    }
    let huge = format!("X-Pad: {}\r\nContent-Length: 2\r\n", "p".repeat(20 * 1024));
    assert_eq!(status(&served.raw(ok(&huge, "{}").as_bytes())), "431");
    let answer = served.raw(&post("/v1/event-log/head", Some(&admin), "{}"));
    assert_eq!(status(&answer), "400");
    assert!(answer.contains("the request body is not this operation's: missing field `run_id`"));
}

#[test]
fn a_body_past_the_bound_is_refused_too_large() {
    let mut bounded = config();
    bounded.body_max = 64;
    let served = Served::with(bounded);
    let err = served
        .client(Scope::Worker)
        .create_run("run-big", &serde_json::json!({"pad": "p".repeat(200)}))
        .unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Status { status: 413, refusal, .. })
            if refusal == "the request body is too large"
    ));
}

#[test]
fn a_request_that_never_arrives_is_dropped_after_the_read_wait() {
    let mut bounded = config();
    bounded.read_wait = Duration::from_millis(50);
    let served = Served::with(bounded);
    let started = std::time::Instant::now();
    let mut stream = TcpStream::connect(served.addr).unwrap();
    stream
        .write_all(b"POST /v1/event-log/head HTTP/1.1\r\n")
        .unwrap();
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut stream, &mut answer).unwrap();
    assert_eq!(status(&answer), "400");
    let waited = started.elapsed();
    assert!(waited < Duration::from_secs(5), "{waited:?}");
}

/// A one-connection server that reads one request and writes `answer`.
fn fake(answer: &'static str) -> (HttpStore, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://localhost:{}/",
        listener.local_addr().unwrap().port()
    );
    let serving = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        read_request(&mut stream, 1 << 20).unwrap();
        stream.write_all(answer.as_bytes()).unwrap();
    });
    (
        HttpStore::connect(&url, token(Scope::Admin)).unwrap(),
        serving,
    )
}

fn answered(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// What a refusal is expected to be.
type Expected = fn(&HttpStoreError) -> bool;

#[test]
fn an_answer_the_contract_does_not_promise_is_refused_by_what_it_is() {
    let cases: [(&str, Expected); 4] = [
        (leak(answered(200, "not json")), |e| {
            matches!(
                e,
                HttpStoreError::Decode {
                    op: "list-run-ids",
                    ..
                }
            )
        }),
        (leak(answered(409, "not json")), |e| {
            matches!(e, HttpStoreError::Decode { .. })
        }),
        (
            leak(answered(502, "bad gateway")),
            |e| matches!(e, HttpStoreError::Status { status: 502, refusal, .. } if refusal == "bad gateway"),
        ),
        ("HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n[]", |e| {
            matches!(
                e,
                HttpStoreError::Transport {
                    op: "list-run-ids",
                    ..
                }
            )
        }),
    ];
    for (answer, expected) in cases {
        let (client, serving) = fake(answer);
        let err: StoreError = client.list_run_ids().unwrap_err();
        assert!(expected(http_refusal(&err).unwrap()), "{answer} -> {err:?}");
        serving.join().unwrap();
    }
}

#[test]
fn a_lock_answer_is_read_for_what_each_lock_can_mean() {
    let (client, serving) = fake(leak(answered(200, "\"unneeded\"")));
    assert!(matches!(
        client.try_lock_run("r").unwrap(),
        PortLockOutcome::LocalFilesystem
    ));
    serving.join().unwrap();
    let (client, serving) = fake(leak(answered(200, "\"contended\"")));
    let err = client.lock_cooldown_append().unwrap_err();
    assert!(matches!(
        err,
        StoreError::Contended {
            operation: "lock_cooldown_append",
            ..
        }
    ));
    serving.join().unwrap();
    let (client, serving) = fake(leak(answered(200, "\"unneeded\"")));
    assert!(client.lock_cooldown_append().unwrap().is_none());
    serving.join().unwrap();
    let (client, serving) = fake(leak(answered(200, "bogus")));
    let err = client.try_lock_dispatch().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Decode { op: "dispatch", .. })
    ));
    serving.join().unwrap();
}
