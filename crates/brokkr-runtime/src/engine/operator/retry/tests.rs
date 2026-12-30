use super::*;
use crate::engine::carry::fixture_tests::*;
use crate::engine::carry::{RecordId, Refusal};
use crate::engine::tests::git_commit;
use crate::engine::SeatBody;
use brokkr_core::{fold::Refusal as FoldRefusal, EventType};
use serde_json::{json, Value};

#[test]
fn member_admission_keeps_order_checks_secret_inputs_and_writes_nothing_on_refusal() {
    let (dir, mut runtime) = parked(body(), true);
    let before = events(&runtime).len();
    for store in [None, Some(dir.path().join("other.env"))] {
        relaunched_with(&mut runtime, store);
        assert!(
            matches!(retry(&mut runtime, &["b"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::InputMoved { effects }))
            if effects == events(&runtime).iter().find(|e| e.event_type == EventType::EffectRequested).unwrap().payload["effect_id"].as_str().unwrap())
        );
        assert_eq!(events(&runtime).len(), before);
    }
    relaunched_with(&mut runtime, Some(dir.path().join("ops.env")));
    assert!(matches!(
        retry(&mut runtime, &["b", "a"]),
        MemberRetryOutcome::Disposed(FencedCommandOutcome::Accepted { .. })
    ));
    let journal = events(&runtime);
    let commanded = journal
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::OperatorCommanded)
        .unwrap();
    assert_eq!(commanded.payload["args"], json!({"members":["a","b"]}));
    let tip = journal.len();
    assert!(matches!(
        Engine::read_member_retry(&mut runtime.store, &runtime.run_id).unwrap(),
        Err(MemberRetryOutcome::FoldRefused(
            FoldRefusal::RunNotAwaitingOperator
        ))
    ));
    assert_eq!(events(&runtime).len(), tip);
}

#[test]
fn member_refusals_precede_writes_and_unread_records_precede_building_the_engine() {
    let (_dir, mut runtime) = parked(body(), false);
    let before = events(&runtime).len();
    assert!(
        matches!(retry(&mut runtime, &["missing"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::UnknownMember { name, tags })) if name == "missing" && tags == "a, b")
    );
    assert!(
        matches!(retry(&mut runtime, &["a"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::Unsettled { members })) if members == "b")
    );
    git_commit(&runtime.repo, "moved");
    assert!(matches!(
        retry(&mut runtime, &["b"]),
        MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::HeadMoved { .. }))
    ));
    assert_eq!(events(&runtime).len(), before);
    // A malformed terminal is journal-edge data, refused even when all members are named.
    let (_dir, mut unread_runtime) = parked_record(body(), false, |record| {
        record["tree"] = json!({"at_start":"unknown","at_end":"clean"});
    });
    assert!(
        matches!(Engine::read_member_retry(&mut unread_runtime.store, &unread_runtime.run_id).unwrap(),
        Err(MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::RecordUnread { record: RecordId::Attempt(id), field, .. }))) if id == "source" && field == "tree")
    );
}

#[test]
fn retry_members_returns_carry_refused_when_a_prior_started_refusal_is_unreadable() {
    let (_dir, mut runtime) =
        crate::engine::effect_replay::tests::worktree_engine(body(), &["work:a", "work:b"]);
    let mut bad_seq = 0;
    parked_at_source_with(
        &mut runtime,
        |runtime, effect_id| {
            append(
                runtime,
                EventType::EffectStarted,
                json!({"effect_id": effect_id, "attempt_id": "prior", "driver": "panel"}),
            );
            append(
                runtime,
                EventType::EffectFailed,
                json!({
                    "effect_id": effect_id, "attempt_id": "prior", "error": "failed",
                    "refused_after_start": [{"member": null}]
                }),
            );
            bad_seq = events(runtime).last().unwrap().seq;
        },
        |_| {},
    );
    let before = events(&runtime).len();
    let outcome = retry(&mut runtime, &["b"]);
    let expected = format!(
        "event {bad_seq} field 'refused_after_start' does not read as effect-refused-after-start/v1"
    );
    assert!(
        matches!(
            &outcome,
            MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::RecordUnread {
                record: RecordId::Attempt(id),
                field,
                error,
            })) if id == "source" && field == "refused_after_start" && error == &expected
        ),
        "{outcome:?}"
    );
    assert_eq!(events(&runtime).len(), before);
}

fn fold_refusal(runtime: &mut Engine) -> FoldRefusal {
    let before = events(runtime).len();
    let outcome = Engine::read_member_retry(&mut runtime.store, &runtime.run_id).unwrap();
    assert_eq!(events(runtime).len(), before);
    match outcome {
        Err(MemberRetryOutcome::FoldRefused(refusal)) => refusal,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("admitted"),
    }
}

#[test]
fn every_fold_word_a_retry_can_meet_refuses_before_anything_is_written() {
    let (_dir, mut runtime) = crate::engine::tests::engine(body());
    runtime.drive_once().unwrap();
    assert_eq!(
        fold_refusal(&mut runtime),
        FoldRefusal::RunNotAwaitingOperator
    );
    let (_dir, mut runtime) = crate::engine::tests::engine(SeatBody::Select {
        cases: Default::default(),
        default: None,
    });
    assert_eq!(
        runtime.drive().unwrap().state.run.status(),
        brokkr_core::fold::Status::AwaitingOperator
    );
    assert_eq!(fold_refusal(&mut runtime), FoldRefusal::NoPhaseToRetry);
    let (_dir, mut runtime) = parked(body(), false);
    let stopped =
        crate::engine::stop_as(&mut runtime.store, &runtime.run_id, "test", "enough").unwrap();
    assert!(matches!(stopped, FencedCommandOutcome::Accepted { .. }));
    assert_eq!(
        runtime.drive().unwrap().state.run.status(),
        brokkr_core::fold::Status::Stopped
    );
    assert_eq!(fold_refusal(&mut runtime), FoldRefusal::AfterTerminal);
}

fn drifted_request(dir: &std::path::Path, runtime: &Engine) -> crate::launch::LaunchRequest {
    crate::launch::LaunchRequest {
        workspace: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        bundle: crate::launch::BundleSource::Dir(crate::launch::tests::bundle_at(dir, false)),
        journal: runtime.store.path().to_path_buf(),
        repo: Some(runtime.repo.clone()),
        secrets: None,
        host_path: std::env::var_os("PATH").unwrap_or_default(),
        crew: None,
        shelf: None,
    }
}

#[test]
fn a_drifted_bundle_is_refused_by_resume_after_the_records_and_before_any_panel_fact() {
    let (dir, runtime) = parked(body(), false);
    let before = events(&runtime).len();
    // A live driver holds the run, and the retry is lawful anyway: it
    // journals its command without taking the run lock (decision 0108
    // ruling 2).
    let _held = crate::run_lock::take(&runtime.store, &runtime.run_id).unwrap();
    for names in [vec!["b"], vec!["unknown"], vec!["a", "b"]] {
        let names: Vec<String> = names.into_iter().map(str::to_owned).collect();
        let refusal = crate::launch::operator_retry_members_with_host(
            drifted_request(dir.path(), &runtime),
            &runtime.run_id,
            &names,
            "test",
            "again",
            Ok(dir.path().join("no-host/secrets.env")),
        )
        .expect_err("refused");
        assert!(
            matches!(refusal, crate::launch::LaunchError::Engine(EngineError::ManifestMismatch { ref run_id, .. }) if *run_id == runtime.run_id),
            "{refusal}"
        );
        assert!(refusal
            .to_string()
            .starts_with(&format!("run '{}' pins a different bundle", runtime.run_id)));
    }
    assert_eq!(events(&runtime).len(), before);
    let (dir, unread) = parked_record(body(), false, |record| {
        record["head"] = json!({"at_start":"not a head"});
    });
    let _held = crate::run_lock::take(&unread.store, &unread.run_id).unwrap();
    for names in [vec!["b"], vec!["a", "b"]] {
        let names: Vec<String> = names.into_iter().map(str::to_owned).collect();
        let outcome = crate::launch::operator_retry_members_with_host(
            drifted_request(dir.path(), &unread),
            &unread.run_id,
            &names,
            "test",
            "again",
            Ok(dir.path().join("no-host/secrets.env")),
        )
        .unwrap();
        assert!(
            matches!(outcome, MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::RecordUnread { record: RecordId::Attempt(ref id), ref field, .. })) if id == "source" && field == "head"),
            "{outcome:?}"
        );
    }
}

/// Plain `operator retry` takes no run lock either, and its command is
/// lawful for a run a live driver holds (decision 0108 ruling 2).
#[test]
fn a_plain_retry_is_lawful_for_a_run_another_driver_holds() {
    let (_dir, runtime) = parked(body(), false);
    let run = runtime.run_id.clone();
    let mut store = runtime.into_store();
    let _held = crate::run_lock::take(&store, &run).unwrap();
    let outcome = crate::engine::operator_command(
        &mut store,
        &run,
        OperatorCommand::Retry,
        "test",
        "recover",
    )
    .unwrap();
    assert!(matches!(outcome, FencedCommandOutcome::Accepted { .. }));
}

/// A member retry is lawful for a run a live driver holds: it reads and
/// commands the run without taking its lock, and journals the command
/// (decision 0108 ruling 2).
#[test]
fn a_member_retry_is_lawful_for_a_run_another_driver_holds() {
    let (_dir, runtime) = parked(body(), true);
    let run = runtime.run_id.clone();
    let bundle = runtime.bundle.clone();
    let repo = Some(runtime.repo.clone());
    let secrets = runtime.secrets_file.clone();
    let store = runtime.into_store();
    let _held = crate::run_lock::take(&store, &run).unwrap();
    let mut retried = Engine::resumed(
        crate::engine::EngineStore::sqlite(store),
        bundle,
        &run,
        repo,
    )
    .unwrap();
    retried.secrets_file = secrets;
    let read = Engine::read_member_retry(&mut retried.store, &run)
        .unwrap()
        .unwrap();
    let names = ["b".to_string(), "a".to_string()];
    let outcome = retried
        .retry_members(read, &names, "test", "recover")
        .unwrap();
    assert!(
        matches!(outcome, MemberRetryOutcome::Disposed(_)),
        "{outcome:?}"
    );
    let commanded = events(&retried)
        .into_iter()
        .rev()
        .find(|event| event.event_type == EventType::OperatorCommanded)
        .expect("the retry command is journaled");
    assert_eq!(commanded.payload["args"], json!({"members":["a","b"]}));
}

fn commanded_args(runtime: &Engine) -> Value {
    events(runtime)
        .iter()
        .rev()
        .find(|e| e.event_type == EventType::OperatorCommanded)
        .unwrap()
        .payload["args"]
        .clone()
}

#[test]
fn the_panel_facts_and_exact_tags_are_asked_at_the_command() {
    let (_dir, mut runtime) = parked(crate::engine::tests::single_body(command(clean())), false);
    assert!(
        matches!(retry(&mut runtime, &["a"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::NoPanel { phase })) if phase == "work")
    );
    let (_dir, mut runtime) = parked(panel_after_chief(), false);
    assert!(
        matches!(retry(&mut runtime, &["positions:b"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::PanelStepFollows { step, first })) if step == "positions" && first == "chief")
    );
    let positions = ["correctness", "security", "spec-compliance", "simplicity"];
    let review = SeatBody::Sequence {
        steps: vec![
            panel_step("positions", positions.map(|name| (name, clean())).to_vec()),
            single_step("chief", clean()),
        ],
    };
    let (_dir, mut runtime) = parked_record(review, false, |record| {
        record["settled_members"] = json!({
            "positions:security": {"result":"clean"},
            "positions:spec-compliance": {"result":"clean"},
            "positions:simplicity": {"result":"clean"},
        });
    });
    assert!(
        matches!(retry(&mut runtime, &["correctness"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::UnknownMember { name, tags })) if name == "correctness" && tags == "positions:correctness, positions:security, positions:spec-compliance, positions:simplicity")
    );
    assert!(matches!(
        retry(&mut runtime, &["positions:correctness"]),
        MemberRetryOutcome::Disposed(FencedCommandOutcome::Accepted { .. })
    ));
    assert_eq!(
        commanded_args(&runtime),
        json!({"members":["positions:correctness"]})
    );
    let nested = SeatBody::Sequence {
        steps: vec![panel_step("p", vec![("x", clean()), ("p:x", clean())])],
    };
    let (_dir, mut runtime) = parked_record(nested, false, |record| {
        record["settled_members"] = json!({"p:p:x": {"result":"clean"}});
    });
    assert!(
        matches!(retry(&mut runtime, &["x"]), MemberRetryOutcome::CarryRefused(CarryRefusal(Refusal::UnknownMember { name, tags })) if name == "x" && tags == "p:x, p:p:x")
    );
    assert!(matches!(
        retry(&mut runtime, &["p:x"]),
        MemberRetryOutcome::Disposed(FencedCommandOutcome::Accepted { .. })
    ));
    assert_eq!(commanded_args(&runtime), json!({"members":["p:x"]}));
}

fn admitted(runtime: &mut Engine) -> RetryRead {
    Engine::read_member_retry(&mut runtime.store, &runtime.run_id)
        .unwrap()
        .unwrap()
}

/// Keep the post-command race proof for the two-step disposition. The
/// member journal now seals both events together, closing this window.
#[test]
fn a_peer_retry_after_the_command_loses_the_original_fence() {
    let (_dir, mut runtime) = parked(body(), false);
    let run = runtime.run_id.clone();
    let read = admitted(&mut runtime);
    let mut once = false;
    let outcome = super::super::disposed(
        &mut runtime.store,
        &run,
        Commanded {
            command: OperatorCommand::Retry,
            operator: "member",
            reason: "again",
            args: json!({"members":["b"]}),
        },
        read.deciding,
        |store| {
            if !once {
                once = true;
                let peer = crate::engine::operator_command(
                    store,
                    &run,
                    OperatorCommand::Retry,
                    "peer",
                    "again",
                )
                .unwrap();
                assert!(matches!(peer, FencedCommandOutcome::Accepted { .. }));
            }
        },
    )
    .unwrap()
    .outcome();
    assert!(
        matches!(outcome, FencedCommandOutcome::Rejected { reason, .. } if reason == "lost_fence")
    );
    let journal = events(&runtime);
    let accepted: Vec<_> = journal
        .iter()
        .filter(|e| e.event_type == EventType::OperatorAccepted)
        .collect();
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].payload["operator"], "peer");
}

fn with_journals(mut check: impl FnMut(&mut Engine, &mut EngineStore)) {
    use crate::engine::tests::fs_journal;
    for split in [false, true] {
        let (dir, mut runtime) = parked(body(), false);
        let mut peer = if split {
            let root = dir.path().join("split");
            let journal = fs_journal(&root);
            let run = &runtime.run_id;
            let manifest = runtime.store.manifest(run).unwrap();
            journal
                .import_ndjson(run, &manifest, &runtime.store.export_ndjson(run).unwrap())
                .unwrap();
            runtime.store = EngineStore::ports(journal, Some(root.clone()));
            EngineStore::ports(fs_journal(&root), Some(root))
        } else {
            EngineStore::sqlite(brokkr_store::Store::open(runtime.store.path()).unwrap())
        };
        peer.carry(brokkr_core::summary::Account::whole(
            &runtime.run_id,
            &events(&runtime),
        ));
        check(&mut runtime, &mut peer);
    }
}

fn peer_append(peer: &mut EngineStore, run: &str, event_type: EventType, payload: Value) {
    peer.append_checked(crate::engine::journal::AppendAsk {
        run_id: run,
        expected_head: None,
        event_type,
        payload,
        causation_id: None,
        attempt_id: None,
    })
    .unwrap();
}

fn peer_request(peer: &mut EngineStore, run: &str, command: OperatorCommand) {
    let ask = json!({"command_id":"peer","command":command.as_str(),"operator":"peer","args":{}});
    peer_append(peer, run, EventType::OperatorCommanded, ask);
}

fn peer_command(peer: &mut EngineStore, run: &str, command: OperatorCommand) {
    peer_request(peer, run, command);
    let accepted = json!({"command_id":"peer","operator":"peer","reason":"again"});
    peer_append(peer, run, EventType::OperatorAccepted, accepted);
}

#[test]
fn member_retry_records_one_linked_disposition_even_when_a_peer_retries_first() {
    for race in [false, true] {
        with_journals(|runtime, peer| {
            let run = runtime.run_id.clone();
            let read = admitted(runtime);
            let start = read.events.len();
            let mut ids = Vec::new();
            let outcome = runtime
                .retry_members_racing(read, &["b".into()], "member", "again", |id| {
                    ids.push(id.to_owned());
                    if race && ids.len() == 1 {
                        peer_command(peer, &run, OperatorCommand::Retry);
                    }
                })
                .unwrap();
            let journal = peer.load(&run).unwrap();
            let added = if race { 4 } else { 2 };
            assert_eq!(journal.len(), start + added);
            let [cause, command, disposition] = &journal[journal.len() - 3..] else {
                panic!()
            };
            let id = Uuid::parse_str(&ids[0]).unwrap().to_string();
            assert_eq!(ids, vec![id.clone(); added / 2]);
            assert_eq!(command.event_type, EventType::OperatorCommanded);
            assert_eq!(command.causation_id.as_ref(), Some(&cause.event_id));
            assert_eq!(
                command.payload,
                json!({"command":"retry","operator":"member","command_id":id,"args":{"members":["b"]}})
            );
            assert_eq!(disposition.causation_id.as_ref(), Some(&command.event_id));
            let (kind, reason) = if race {
                (EventType::OperatorRejected, "lost_fence")
            } else {
                (EventType::OperatorAccepted, "again")
            };
            assert_eq!(disposition.event_type, kind);
            assert_eq!(
                disposition.payload,
                json!({"command_id":id,"operator":"member","reason":reason})
            );
            let head_seq = disposition.seq;
            let head_hash = disposition.event_hash.clone();
            let expected = if race {
                FencedCommandOutcome::Rejected {
                    reason: reason.into(),
                    head_seq,
                    head_hash,
                }
            } else {
                FencedCommandOutcome::Accepted {
                    head_seq,
                    head_hash,
                }
            };
            assert!(matches!(outcome, MemberRetryOutcome::Disposed(actual) if actual == expected));
        });
    }
}

#[test]
fn member_retry_loses_its_fence_even_when_the_new_head_still_allows_retry() {
    with_journals(|runtime, peer| {
        let run = runtime.run_id.clone();
        let read = admitted(runtime);
        let start = read.events.len();
        let mut attempts = 0;
        let outcome = runtime
            .retry_members_racing(read, &["b".into()], "member", "again", |_| {
                attempts += 1;
                if attempts == 1 {
                    peer_request(peer, &run, OperatorCommand::Retry);
                    let fresh = Engine::read_member_retry(peer, &run).unwrap().unwrap();
                    assert_eq!(
                        fresh.deciding.0.run.status(),
                        brokkr_core::fold::Status::AwaitingOperator
                    );
                }
            })
            .unwrap();
        assert_eq!(attempts, 2);
        let journal = peer.load(&run).unwrap();
        assert_eq!(journal.len(), start + 3);
        let disposition = &journal[start + 2];
        assert_eq!(disposition.event_type, EventType::OperatorRejected);
        assert_eq!(disposition.payload["reason"], "lost_fence");
        assert!(
            matches!(outcome, MemberRetryOutcome::Disposed(FencedCommandOutcome::Rejected { reason, head_seq, head_hash })
            if reason == "lost_fence" && head_seq == disposition.seq && head_hash == disposition.event_hash)
        );
    });
}

#[test]
fn terminal_before_the_member_command_or_before_admission_writes_nothing() {
    with_journals(|runtime, peer| {
        let run = runtime.run_id.clone();
        let read = admitted(runtime);
        let start = read.events.len();
        let outcome = runtime
            .retry_members_racing(read, &["b".into()], "member", "again", |_| {
                peer_command(peer, &run, OperatorCommand::Stop);
                peer_append(
                    peer,
                    &run,
                    EventType::RunStopped,
                    json!({"reason":"enough"}),
                );
            })
            .unwrap();
        assert!(matches!(
            outcome,
            MemberRetryOutcome::FoldRefused(FoldRefusal::AfterTerminal)
        ));
        assert_eq!(fold_refusal(runtime), FoldRefusal::AfterTerminal);
        let journal = peer.load(&run).unwrap();
        assert_eq!(journal.len(), start + 3);
        assert_eq!(journal[start + 2].event_type, EventType::RunStopped);
    });
}

#[test]
fn a_moving_head_exhausts_the_member_fence_without_an_orphan_command() {
    with_journals(|runtime, peer| {
        let run = runtime.run_id.clone();
        let read = admitted(runtime);
        let start = read.deciding.1.seq;
        let err = runtime
            .retry_members_racing(read, &["b".into()], "member", "again", |_| {
                peer_append(
                    peer,
                    &run,
                    EventType::OperatorRejected,
                    json!({"command_id":"peer","operator":"peer","reason":"lost_fence"}),
                );
            })
            .unwrap_err();
        assert!(
            matches!(err, EngineError::JournalMoved {run_id, expected_seq, found_seq}
            if run_id == run && expected_seq == start+3 && found_seq == start+4)
        );
        assert_eq!(peer.load(&run).unwrap().len() as u64, start + 4);
    });
}

#[test]
fn member_retry_rolls_back_the_pair_and_summary_on_an_ignored_insert() {
    for offset in [2, 1] {
        let (_dir, mut runtime) = parked(body(), false);
        let run = runtime.run_id.clone();
        let before = runtime.store.head(&run).unwrap();
        let db = rusqlite::Connection::open(runtime.store.path()).unwrap();
        let folded = || {
            db.query_row(
                "SELECT folded_seq, folded_hash FROM run_summary WHERE run_id = ?1",
                [&run],
                |row| Ok((row.get::<_, u64>(0)?, row.get::<_, String>(1)?)),
            )
            .unwrap()
        };
        assert_eq!(folded(), before);
        let ignored = before.0 + offset;
        db.execute_batch(&format!(
            "CREATE TRIGGER ignore_retry BEFORE INSERT ON events WHEN NEW.seq = {ignored}
             BEGIN SELECT RAISE(IGNORE); END;"
        ))
        .unwrap();
        let read = admitted(&mut runtime);
        let result = runtime.retry_members(read, &["b".into()], "member", "again");
        assert!(
            matches!(result, Err(EngineError::Store(StoreError::AppendConflict { seq })) if seq == ignored),
            "{result:?}"
        );
        assert_eq!(runtime.store.head(&run).unwrap(), before);
        assert_eq!(folded(), before);
    }
}

#[test]
fn member_preflight_and_a_failed_summary_leave_the_original_head() {
    let (dir, mut runtime) = parked(body(), false);
    let run = runtime.run_id.clone();
    let before = runtime.store.head(&run).unwrap();
    let mut attempt = |reason| {
        let read = admitted(&mut runtime);
        runtime.retry_members(read, &["b".into()], "member", reason)
    };
    let outcome = attempt(" ").unwrap();
    assert!(
        matches!(outcome, MemberRetryOutcome::Disposed(FencedCommandOutcome::Rejected {reason,head_seq,head_hash})
        if reason == "empty_reason" && head_seq == before.0 && head_hash == before.1)
    );
    rusqlite::Connection::open(dir.path().join("forge.db"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_retry BEFORE UPDATE OF folded_seq ON run_summary
         BEGIN SELECT RAISE(ABORT, 'summary refused'); END;",
        )
        .unwrap();
    assert!(matches!(
        attempt("again"),
        Err(EngineError::Store(StoreError::Sqlite(_)))
    ));
    assert_eq!(runtime.store.head(&run).unwrap(), before);
}
