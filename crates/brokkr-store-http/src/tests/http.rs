//! The server's HTTP: authentication, scopes and every refusal of a
//! request it did not read whole, and the client's reading of answers the
//! contract does not promise.

use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brokkr_store::ports::{CoordinationStore, EventLog, PortLockOutcome, ProjectionStore};
use brokkr_store::{NewEntry, StoreError};

use super::{config, http_refusal, secret, token, Served};
use crate::op::{ClaimOp, CooldownOp, EntryOp, LiftOp, LogOp, Op, OriginOp, ProjectionOp};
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
fn a_rebuild_refusal_does_not_read_a_snapshot_of_the_source() {
    // The source answers only the identity query. Any snapshot read fails.
    let (source, serving) = fake(leak(answered(
        200,
        r#""00000000-0000-0000-0000-000000000001""#,
    )));
    let served = Served::split();
    let err = served
        .client(Scope::Worker)
        .rebuild_from(&source)
        .unwrap_err();
    assert!(
        matches!(
            http_refusal(&err),
            Some(HttpStoreError::Forbidden("rebuild-from"))
        ),
        "{err:?}"
    );
    serving.join().unwrap();
}

/// The operator's routes and the read-only routes in decision 0156 ruling 5.
fn scope_required(op: Op) -> Scope {
    match op {
        Op::Log(LogOp::ImportRunStream)
        | Op::Projection(ProjectionOp::RebuildFrom)
        | Op::Entry(EntryOp::Enqueue | EntryOp::Repin) => Scope::Admin,
        Op::Log(
            LogOp::Head
            | LogOp::ReadStream
            | LogOp::ReadPendingCooldownStream
            | LogOp::Manifest
            | LogOp::RunMetadata
            | LogOp::RunClaimLease
            | LogOp::ListRunIds
            | LogOp::Identity,
        )
        | Op::Origin(OriginOp::RunOriginHost)
        | Op::Projection(
            ProjectionOp::ListRuns | ProjectionOp::KeptRuns | ProjectionOp::CatchUpRun,
        )
        | Op::Claim(ClaimOp::DispatchHolder | ClaimOp::ClaimLeaseStands)
        | Op::Entry(
            EntryOp::ListQueue
            | EntryOp::QueueEntry
            | EntryOp::ClaimGeneration
            | EntryOp::ClaimLease
            | EntryOp::Spawned,
        )
        | Op::Cooldown(
            CooldownOp::ActiveCooldowns
            | CooldownOp::CooldownRounds
            | CooldownOp::CooldownHeldRounds
            | CooldownOp::PendingRuns,
        )
        | Op::Lift(LiftOp::EffectLifts | LiftOp::LiftHighWater | LiftOp::IsLiftHandled) => {
            Scope::Read
        }
        Op::Log(
            LogOp::CreateRun
            | LogOp::CreateRunWithEvents
            | LogOp::CreateRunWithEventsFenced
            | LogOp::AppendEnvelopes,
        )
        | Op::Origin(OriginOp::CreateRunFrom | OriginOp::CreateRunFencedFrom)
        | Op::Projection(ProjectionOp::ApplyEnvelopes)
        | Op::Claim(
            ClaimOp::ClaimCandidates
            | ClaimOp::ClaimNext
            | ClaimOp::DispatchHold
            | ClaimOp::LinkPort
            | ClaimOp::ReclaimPort
            | ClaimOp::FailPort
            | ClaimOp::ReconcileLink
            | ClaimOp::ReconcileReclaim,
        )
        | Op::AdoptPort
        | Op::SpawnPort
        | Op::Entry(EntryOp::Latch)
        | Op::Cooldown(
            CooldownOp::ApplyCooldowns
            | CooldownOp::ApplyCooldownsCounted
            | CooldownOp::AppendRound
            | CooldownOp::EndProbe
            | CooldownOp::SettleProbeHolds
            | CooldownOp::MarkPending
            | CooldownOp::MarkPendingWriter
            | CooldownOp::ClearPendingWriter
            | CooldownOp::ClearPending,
        )
        | Op::SyncPending
        | Op::Lift(LiftOp::GrantLifts | LiftOp::MarkLiftHandled)
        | Op::Lock(_) => Scope::Worker,
    }
}

#[test]
fn every_route_enforces_its_scope_before_decoding() {
    let served = Served::start();
    for op in Op::all() {
        let path = op.path();
        for (scope, admitted) in [
            (Scope::Read, scope_required(op) == Scope::Read),
            (Scope::Worker, scope_required(op) != Scope::Admin),
            (Scope::Admin, true),
        ] {
            let answer = served.raw(&post(&path, Some(&bearer(scope)), "!"));
            assert_eq!(
                status(&answer),
                if admitted { "400" } else { "403" },
                "{scope:?} {path}"
            );
        }
    }
    let rebuild = Op::Projection(ProjectionOp::RebuildFrom).path();
    let answer = served.raw(&post(
        &rebuild,
        Some(&bearer(Scope::Admin)),
        r#"{"runs":null}"#,
    ));
    assert_eq!(status(&answer), "400", "{answer}");
}

#[test]
fn an_origin_creation_is_a_closed_body_that_names_its_origin() {
    let served = Served::start();
    let worker = bearer(Scope::Worker);
    let path = Op::Origin(OriginOp::CreateRunFrom).path();
    let create = r#"{"run_id":"run-c","manifest":{"engine":"0.18.0","feature":"f","bundle_name":"fast"},"envelopes":[]}"#;
    let body = |rest: &str| format!(r#"{{"body":{{"create":{create}{rest}}}}}"#);

    for refused in [
        body(""),
        body(r#","origin_host":null"#),
        body(r#","origin_host":"h","server_host":"s""#),
    ] {
        let answer = served.raw(&post(&path, Some(&worker), &refused));
        assert_eq!(status(&answer), "400", "{refused}: {answer}");
    }
    assert_eq!(served.client(Scope::Read).list_run_ids().unwrap().len(), 0);

    let answer = served.raw(&post(&path, Some(&worker), &body(r#","origin_host":"h""#)));
    assert_eq!(status(&answer), "200", "{answer}");
    assert_eq!(
        served.client(Scope::Read).run_origin_host("run-c").unwrap(),
        Some("h".to_string())
    );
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
    for bad_body in [
        r#"{}"#,
        r#"{"body":{},"extra":1}"#,
        r#"{"body":{},"locks":[{"subject":"dispatch","proof":"invalid"}]}"#,
    ] {
        let answer = served.raw(&post("/v1/event-log/list-run-ids", Some(&admin), bad_body));
        assert_eq!(status(&answer), "400", "{bad_body} -> {answer}");
    }
    let answer = served.raw(&post("/v1/event-log/head", Some(&admin), r#"{"body":{}}"#));
    assert_eq!(status(&answer), "400");
    assert!(answer.contains("the request body is not this operation's: missing field `run_id`"));
    let answer = served.raw(&post(
        "/v1/lock/run",
        Some(&bearer(Scope::Worker)),
        r#"{"body":{}}"#,
    ));
    assert_eq!(status(&answer), "400");
    assert!(answer.contains("the request body is not this operation's: missing field `run_id`"));
}

#[test]
fn a_body_past_the_bound_is_refused_too_large() {
    let bounded = config().with_body_max(64).unwrap();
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

    // Pre-auth 413 refusals (missing or invalid bearer token) must not
    // advertise x-brokkr-body-max, while an authenticated 413 still does.
    let big = "x".repeat(200);
    for auth in [None, Some("Bearer wrong-token"), Some("Basic abc")] {
        let answer = served.raw(&post("/v1/event-log/head", auth, &big));
        assert_eq!(status(&answer), "413", "{answer}");
        assert!(
            !answer.to_ascii_lowercase().contains("x-brokkr-body-max"),
            "unauthenticated 413 leaked body_max: {answer}"
        );
    }
    let authed = served.raw(&post(
        "/v1/event-log/head",
        Some(&bearer(Scope::Worker)),
        &big,
    ));
    assert_eq!(status(&authed), "413", "{authed}");
    assert!(
        authed
            .to_ascii_lowercase()
            .contains("x-brokkr-body-max: 64\r\n"),
        "authenticated 413 should advertise body_max: {authed}"
    );
}

#[test]
fn a_request_that_never_arrives_is_dropped_after_the_read_wait() {
    for wait in [Duration::ZERO, Duration::from_millis(50)] {
        let mut bounded = config();
        bounded.read_wait = wait;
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
        read_request(&mut stream, 1 << 20, |_| true).unwrap();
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
    let cases: [(&str, Expected); 5] = [
        (leak(answered(200, "not json")), |e| {
            matches!(
                e,
                HttpStoreError::Decode {
                    op: "list-run-ids",
                    ..
                }
            )
        }),
        (
            leak(answered(
                409,
                r#"{"log":{"seat_record":{"seq":1,"path":"/","contract":"unknown"}}}"#,
            )),
            |e| {
                matches!(
                    e,
                    HttpStoreError::Decode {
                        op: "list-run-ids",
                        ..
                    }
                )
            },
        ),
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
    assert!(client.lock_cooldown_append().is_err());
    serving.join().unwrap();

    let (client, serving) = fake(leak(answered(200, "bogus")));
    let err = client.try_lock_dispatch().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::Decode { op: "dispatch", .. })
    ));
    serving.join().unwrap();
    let (client, serving) = fake(leak(answered(200, "\"acquired\"\n")));
    let err = client.try_lock_dispatch().unwrap_err();
    assert!(matches!(
        http_refusal(&err),
        Some(HttpStoreError::LockProof)
    ));
    serving.join().unwrap();
}

#[test]
fn a_parsed_requests_debug_redacts_its_bearer() {
    let path = "/v1/event-log/list-run-ids";
    let auth = bearer(Scope::Admin);
    for (auth, token) in [(Some(auth.as_str()), "Some(<redacted>)"), (None, "None")] {
        let bytes = post(path, auth, "{}");
        let request = read_request(&mut bytes.as_slice(), 1024, |_| false).unwrap();
        assert_eq!(
            format!("{request:?}"),
            format!("Request {{ path: {path:?}, token: {token}, body_len: 2 }}")
        );
    }
}

#[test]
fn the_terminator_counts_towards_the_head_limit_even_on_the_final_read() {
    let limit = 16 * 1024;
    let prefix = "POST / HTTP/1.1\r\nContent-Length: 2\r\nX-Pad: ";
    let tail = "\r\n\r\n";
    let request = |size| {
        let padding = "p".repeat(size - prefix.len() - tail.len());
        format!("{prefix}{padding}{tail}{{}}")
    };
    let allowed = request(limit);
    assert_eq!(
        read_request(&mut allowed.as_bytes(), 2, |_| false)
            .unwrap()
            .body,
        b"{}"
    );
    let served = Served::start();
    for size in [limit + 1, 17 * 1024] {
        let oversized = request(size);
        assert_eq!(status(&served.raw(oversized.as_bytes())), "431");
        assert!(
            matches!(
                read_request(&mut oversized.as_bytes(), 2, |_| false),
                Err(crate::server::http::Unread::HeadTooLarge)
            ),
            "accepted a {size}-byte head"
        );
    }
}

#[test]
fn a_request_must_finish_within_one_wait_across_its_head_and_body() {
    use std::cell::Cell;

    let wait = config().read_wait;
    assert_eq!(wait, Duration::from_secs(30));
    let bytes = post(
        "/v1/event-log/list-run-ids",
        Some(&bearer(Scope::Read)),
        "{}",
    );
    let (head, last) = bytes.split_at(bytes.len() - 1);
    let elapsed = Cell::new(Duration::ZERO);
    let parts = [(head, 0), (last, 20)];
    let mut parts = parts.into_iter();
    let mut reader = crate::server::RequestRead::new(
        wait,
        || elapsed.get(),
        |buf, left| {
            let (part, before) = parts.next().unwrap();
            assert_eq!(left, Duration::from_secs(30 - before));
            buf[..part.len()].copy_from_slice(part);
            elapsed.set(Duration::from_secs(before + 20));
            Ok(part.len())
        },
    );
    assert!(matches!(
        read_request(&mut reader, 1024, |_| false),
        Err(crate::server::http::Unread::Cut)
    ));
    assert_eq!(elapsed.get(), Duration::from_secs(40));

    let mut expired = crate::server::RequestRead::new(
        wait,
        || wait,
        |_, _| panic!("a request at its deadline must not read again"),
    );
    assert!(matches!(
        read_request(&mut expired, 1024, |_| false),
        Err(crate::server::http::Unread::Cut)
    ));
}

#[test]
fn a_lock_line_cut_before_its_terminator_is_refused() {
    let (client, serving) = fake(concat!(
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n",
        "X-Brokkr-Lock: 00000000-0000-0000-0000-000000000001\r\n",
        "Connection: close\r\n\r\n\"acquired\""
    ));
    let err = client.try_lock_run("r").unwrap_err();
    assert!(
        matches!(
            &err,
            StoreError::Io(io) if io.kind() == std::io::ErrorKind::UnexpectedEof
        ),
        "{err:?}"
    );
    serving.join().unwrap();
}

#[test]
fn response_write_budget_starts_after_backend_reply_is_ready() {
    use std::sync::atomic::{AtomicBool, Ordering};

    use brokkr_store::ports::{CoordinationStore, OwnedSqlitePorts};
    use brokkr_store::NewEntry;

    use crate::{Ports, Server};

    fn slow_ports(ports: &OwnedSqlitePorts) -> Ports<'_> {
        thread::sleep(Duration::from_millis(120));
        Ports {
            event_log: ports,
            projections: ports,
            coordination: ports,
        }
    }

    let local = super::Local::new();
    let mut cfg = config();
    cfg.read_wait = Duration::from_millis(60);
    let server = Server::with_ports(local.ports, slow_ports, cfg).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let stop = AtomicBool::new(false);

    thread::scope(|scope| {
        scope.spawn(|| server.serve(&listener, &stop));

        let client = HttpStore::connect(&url, super::token(Scope::Admin)).unwrap();
        let entry = NewEntry {
            payload: r#"{"feature":"delayed"}"#,
            priority: 0,
            waits: &[],
        };
        let result = client.enqueue(&entry, "2026-12-13T00:00:00Z");
        stop.store(true, Ordering::SeqCst);
        assert_eq!(result.unwrap().0, 1);
    });
}

#[test]
fn serve_connections_drains_request_accepted_just_before_stop() {
    use std::io::Read;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::Server;

    let local = super::Local::new();
    let server = Server::new(local.ports, config()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let stop = AtomicBool::new(false);

    thread::scope(|scope| {
        let client = scope.spawn(move || {
            let mut stream = TcpStream::connect(addr).unwrap();
            let req = post(
                "/v1/event-log/list-run-ids",
                Some(&bearer(Scope::Read)),
                r#"{"body":{}}"#,
            );
            stream.write_all(&req).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        });

        let mut accepted = false;
        server
            .serve_connections(
                || {
                    if accepted {
                        return Ok(None);
                    }
                    accepted = true;
                    let (stream, _) = listener.accept()?;
                    stop.store(true, Ordering::SeqCst);
                    Ok(Some(stream))
                },
                None,
                &stop,
            )
            .unwrap();

        let response = client.join().unwrap();
        assert!(
            response.starts_with("HTTP/1.1 200 OK\r\n"),
            "accepted request was dropped instead of drained: {response:?}"
        );
    });
}
