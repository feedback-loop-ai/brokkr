//! A changing peer separates a write's outcome from the next probe's answer.

use super::*;
use crate::body::{RequestBody, SyncPendingReq, SyncPendingScope};
use crate::tests::{http_refusal, token};
use http::Status;

enum Answer {
    Ok(usize),
    Refuse(Option<usize>),
    Disconnect,
}

/// Receive the exact payload a real client sends and record each accepted
/// run. The server may lose a response *after* accepting those runs.
fn sync_with_peer(
    runs: &[String],
    answer: impl Fn(usize, usize, bool) -> Answer + Send + Sync + 'static,
) -> (Result<u64, StoreError>, Vec<String>) {
    let accepted = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let recorded = Arc::clone(&accepted);
    let bound = Arc::new(AtomicUsize::new(0));
    let (addr, stop, handle) = spawn_tcp_loop(move |mut stream| {
        // A regression that keeps re-sending the same refused chunk must fail
        // promptly instead of spinning this fake peer forever.
        if bound.fetch_add(1, Ordering::SeqCst) >= 64 {
            return;
        }
        let Some((_, body)) = read_http_request_raw(&mut stream) else {
            return;
        };
        let request: RequestBody<SyncPendingReq> = serde_json::from_slice(&body).unwrap();
        let write = match request.body.scope {
            SyncPendingScope::Runs(items) => items,
            SyncPendingScope::CheckLocks(_) => Vec::new(),
            SyncPendingScope::All => panic!("a scoped sync widened to the whole store"),
        };
        let mut seen = recorded.lock().unwrap();
        let n = write.len();
        let response = answer(body.len(), seen.len(), n > 0);
        let (status, reply, limit) = match response {
            Answer::Refuse(bound) => (
                Status::PayloadTooLarge,
                r#"{"refusal":"over limit"}"#.to_owned(),
                bound,
            ),
            Answer::Ok(bound) => {
                let added = write.iter().filter(|run| !seen.contains(*run)).count();
                seen.extend(write);
                (Status::Ok, added.to_string(), Some(bound))
            }
            Answer::Disconnect => {
                seen.extend(write);
                return;
            }
        };
        let _ = http::write_answer(&mut stream, status, reply.as_bytes(), limit);
    });
    let store = HttpStore::connect(&format!("http://{addr}"), token(Scope::Worker)).unwrap();
    let result = store.sync_pending_cooldowns_for(Some(runs), &mut |_, _| unreachable!());
    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(addr);
    handle.join().unwrap();
    let writes = accepted.lock().unwrap().clone();
    (result, writes)
}

fn pair() -> [String; 2] {
    ["a".repeat(32), "b".repeat(32)]
}

#[test]
fn a_new_bound_or_another_disconnect_cannot_disprove_a_commit() {
    for repeat_reset in [false, true] {
        let runs = pair();
        let (result, accepted) = sync_with_peer(&runs, move |bytes, seen, write| {
            if seen == 0 {
                if write {
                    Answer::Disconnect
                } else {
                    Answer::Ok(128)
                }
            } else if bytes <= 64 {
                Answer::Ok(if repeat_reset { 128 } else { 64 })
            } else if repeat_reset {
                Answer::Disconnect
            } else {
                Answer::Refuse(Some(64))
            }
        });
        assert_sync_transport_err(&result.unwrap_err());
        assert_eq!(accepted, runs);
    }
}

#[test]
fn a_proxy_can_refuse_a_payload_with_the_larger_origin_bound_attached() {
    let runs = pair();
    let (result, accepted) = sync_with_peer(&runs, |bytes, _, _| {
        if bytes > 64 {
            Answer::Refuse(Some(128))
        } else {
            Answer::Ok(128)
        }
    });
    assert_eq!(result.unwrap(), 2);
    assert_eq!(accepted, runs);
}

#[test]
fn a_bound_that_changes_between_preflight_and_write_only_replans_the_unwritten_suffix() {
    let runs: Vec<_> = (0..4).map(|i| format!("run-{i:028}")).collect();
    let (result, accepted) = sync_with_peer(&runs, |bytes, seen, write| {
        if bytes > 128 {
            Answer::Refuse(Some(128))
        } else if seen >= 2 && write && bytes > 64 {
            Answer::Refuse(Some(64))
        } else {
            Answer::Ok(128)
        }
    });
    assert_eq!(result.unwrap(), 4);
    assert_eq!(accepted, runs);
}

#[test]
fn singleton_refusals_report_the_bound_when_the_peer_supplies_one() {
    for (runs, limit) in [
        (vec!["s".repeat(32)], None),
        (vec!["a".repeat(32), "b".repeat(50)], Some(64)),
    ] {
        let (result, accepted) = sync_with_peer(&runs, move |bytes, _, _| {
            if limit.is_none() || bytes > 100 {
                Answer::Refuse(None)
            } else if bytes > 64 {
                Answer::Refuse(limit)
            } else {
                Answer::Ok(128)
            }
        });
        let err = result.unwrap_err();
        assert!(
            matches!(http_refusal(&err), Some(HttpStoreError::BodyTooLarge { bytes, body_max, .. })
            if *body_max == limit && *bytes == if limit.is_some() {82} else {64}),
            "{err:?}"
        );
        assert!(accepted.is_empty());
    }
}

#[test]
fn a_singleton_refusal_ignores_a_failed_probe_and_reports_the_advertised_bound() {
    let single = vec!["s".repeat(32)];
    let checks = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&checks);
    let (result, accepted) = sync_with_peer(&single, move |_, _, write| {
        if write {
            Answer::Refuse(Some(1))
        } else if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            Answer::Ok(128)
        } else {
            Answer::Disconnect
        }
    });
    let err = result.unwrap_err();
    assert!(
        matches!(
            http_refusal(&err),
            Some(HttpStoreError::BodyTooLarge {
                body_max: Some(1),
                ..
            })
        ),
        "{err:?}"
    );
    assert!(accepted.is_empty());
}

#[test]
fn a_multi_run_refusal_propagates_a_failed_probe_for_the_whole_suffix() {
    let runs = pair();
    let checks = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&checks);
    let (result, accepted) = sync_with_peer(&runs, move |_, _, write| {
        if write {
            Answer::Refuse(Some(1))
        } else if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            Answer::Ok(128)
        } else {
            Answer::Disconnect
        }
    });
    assert_sync_transport_err(&result.unwrap_err());
    assert!(accepted.is_empty());
}
