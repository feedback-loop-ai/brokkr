use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::realms::Boundary;
use brokkr_hands::turn::{Resources, TurnExecutor, Unavailable};
use brokkr_protocol::turn::Reply;
use brokkr_protocol::{Body, Message, ResultStatus, PROTO};
use brokkr_store::Store;
use serde_json::Value;

use super::super::deadline_tests::{approve_work, execute_requested_at};
use super::*;
use crate::bundle::{Aggregate, CompileError, GateAssessment, SeatBody, SeatClass, MICROVM_GATE};
use crate::engine::tests::{draft_then_finish, fail_event, git_commit, member, state};
use crate::{engine::EngineStore, realms::World, Bundle};

#[derive(Clone, Copy)]
enum Mode {
    Ready,
    Missing,
    Leaked,
    Lost,
    Stale,
    StaleAcceptance,
    BadProtocol,
    WrongMessage,
    Failed,
    ForgedEvidence,
    Oversize,
    LateOversize,
    BootCleanup,
    ExecuteCleanup,
    WrongResult,
    BadHello,
    BadHelloProtocol,
    DestroyFailed,
}

type Log = Arc<Mutex<Vec<&'static str>>>;

struct Fake {
    mode: Mode,
    log: Log,
    allocation: Option<String>,
}

impl TurnExecutor for Fake {
    fn probe(&self) -> Result<(), Unavailable> {
        self.log.lock().unwrap().push("probe");
        if matches!(self.mode, Mode::Missing) {
            return Err(Unavailable::Missing);
        }
        Ok(())
    }

    fn boot(&mut self, attempt: &str, hello: Message, budget: Duration) -> Result<Message, Fault> {
        self.log.lock().unwrap().push("boot");
        assert_eq!(hello.proto, PROTO);
        assert!(matches!(hello.body, Body::Hello { .. }));
        assert!(!budget.is_zero());
        self.allocation = Some(attempt.to_owned());
        if matches!(self.mode, Mode::BootCleanup) {
            return Err(Fault::Cleanup);
        }
        if matches!(self.mode, Mode::BadHello) {
            return Ok(hello);
        }
        let mut capabilities = Message::new(Body::Capabilities {
            driver: "fake".into(),
            version: "1".into(),
            supports: vec![],
            probe: None,
        });
        if matches!(self.mode, Mode::BadHelloProtocol) {
            capabilities.proto.clear();
        }
        Ok(capabilities)
    }

    fn execute(&mut self, start: Message) -> Result<Reply, Fault> {
        self.log.lock().unwrap().push("execute");
        assert_eq!(start.proto, PROTO);
        let Body::Start {
            effect_id,
            attempt_id,
            seat,
            input,
            ..
        } = start.body
        else {
            panic!("expected start")
        };
        assert_eq!(self.allocation.as_ref(), Some(&attempt_id));
        assert_eq!(seat, "work");
        assert_eq!(
            input.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["feature", "input_digest"]
        );
        assert_eq!(input["feature"], "test turn");
        if matches!(self.mode, Mode::ExecuteCleanup) {
            return Err(Fault::Cleanup);
        }
        if matches!(self.mode, Mode::Lost) {
            return Err(Fault::Transport);
        }
        let mut accepted = Message::new(Body::Accepted {
            effect_id: effect_id.clone(),
            attempt_id: if matches!(self.mode, Mode::StaleAcceptance) {
                String::new()
            } else {
                attempt_id.clone()
            },
            session_ref: None,
            idempotency_key: None,
        });
        if matches!(self.mode, Mode::BadProtocol) {
            accepted.proto.clear();
        }
        if matches!(self.mode, Mode::WrongMessage) {
            accepted.body = Body::Shutdown;
        }
        let verdict = if matches!(self.mode, Mode::WrongResult) {
            json!({"result":"unknown"})
        } else if matches!(self.mode, Mode::ForgedEvidence) {
            json!({"result":"complete","cleanup":"VERIFIED"})
        } else {
            json!({"result":"complete"})
        };
        let result = Message::new(Body::Result {
            effect_id,
            attempt_id: if matches!(self.mode, Mode::Stale) {
                "stale".into()
            } else {
                attempt_id
            },
            status: if matches!(self.mode, Mode::Failed) {
                ResultStatus::Failed
            } else {
                ResultStatus::Succeeded
            },
            result: Some(verdict),
            error: None,
            refusal: None,
        });
        let mut reply = Reply {
            accepted,
            result,
            patch: Some(b"diff".to_vec()),
            artifacts: vec![b"report".to_vec()],
        };
        let oversize = || vec![0; artifacts::ARTIFACT_BYTES_MAX as usize + 1];
        if matches!(self.mode, Mode::Oversize) {
            reply.patch = Some(oversize());
        }
        if matches!(self.mode, Mode::LateOversize) {
            reply.artifacts.push(oversize());
        }
        Ok(reply)
    }

    fn destroy(&mut self, attempt: &str) -> Result<(), Fault> {
        self.log.lock().unwrap().push("destroy");
        assert_eq!(self.allocation.as_deref(), Some(attempt));
        if !matches!(self.mode, Mode::Leaked) {
            self.allocation = None;
        }
        if matches!(self.mode, Mode::DestroyFailed) {
            return Err(Fault::Transport);
        }
        Ok(())
    }

    fn inspect(&self, _: &str) -> Result<Resources, Fault> {
        self.log.lock().unwrap().push("inspect");
        Ok(if self.allocation.is_none() {
            Resources::Absent
        } else {
            Resources::Present
        })
    }
}

fn compile(root: &Path, boundary: Boundary) -> Bundle {
    compile_as(root, boundary, "work").unwrap()
}

fn compile_as(root: &Path, boundary: Boundary, class: &str) -> Result<Bundle, CompileError> {
    compile_initial(root, boundary, "work", single(class))
}

fn single(class: &str) -> Value {
    json!({"class":class,"role":"role.md","hands":"workspace",
        "driver":{"command":["{brokkr}","driver","exec","--","false"]}})
}

fn compile_initial(
    root: &Path,
    boundary: Boundary,
    initial: &str,
    mut body: Value,
) -> Result<Bundle, CompileError> {
    let dir = root.join("recipe");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("role.md"), "Do work").unwrap();
    fs::write(dir.join("policy.json"),json!({
        "schema":"forge.phase-machine/v1", "phases":[initial,"review","done"],"initial":initial,"terminal":["done"],
        "rules":[{"id":"W","from":initial,"result":"complete","next":"review","reason":"r"},
                 {"id":"R","from":"review","result":"clean","next":"done","reason":"r"}]
    }).to_string()).unwrap();
    body["results"] = json!(["complete"]);
    let mut review = single("work");
    review["results"] = json!(["clean"]);
    fs::write(
        dir.join("bundle.json"),
        json!({"name":"turn","policy":"policy.json","seats":{(initial):body,"review":review}})
            .to_string(),
    )
    .unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Bundle::compile_with_realm(
        &dir,
        &repo.join("agents"),
        &repo.join("adapters"),
        Some("app"),
        None,
        boundary,
    )
}

fn start(
    root: &Path,
    bundle: Bundle,
    mode: Option<Mode>,
    log: &Log,
) -> Result<Engine, EngineError> {
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let map = root.join("realms.json");
    fs::write(
        &map,
        json!({"schema":"forge.realms/v10","journal":"db","realms":[
            {"name":"app","default_branch":"main","path":"repo","boundary":"microvm"}
        ]})
        .to_string(),
    )
    .unwrap();
    Engine::start_with_executor(
        EngineStore::sqlite(Store::open(&root.join("db")).unwrap()),
        bundle,
        "test turn",
        Some(repo),
        (Some(World::load(&map).unwrap()), None),
        (None, None, None),
        mode.map(|mode| {
            Box::new(Fake {
                mode,
                log: log.clone(),
                allocation: None,
            }) as Box<dyn TurnExecutor>
        }),
    )
}

#[test]
fn microvm_pin_is_closed_and_refusal_precedes_the_first_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    use crate::boundary::{offered_with, Offer};
    use brokkr_core::replay::{read_worktree_reach, ReachGap, WorktreeReach};
    for (mode, expected) in [
        (Mode::Missing, Offer::Executor(Unavailable::Missing)),
        (
            Mode::Ready,
            Offer::Offered("ephemeral turn executor".into()),
        ),
    ] {
        let fake = Fake {
            mode,
            log: Log::default(),
            allocation: None,
        };
        assert_eq!(
            offered_with(&|_| None, Some(&fake))[&Boundary::MicroVm],
            expected
        );
    }
    let local = compile(root, Boundary::Namespace);
    let mut remote = compile(root, Boundary::MicroVm);
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../../../contracts/run-manifest.v17.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::draft7::new(&schema).unwrap();
    assert!(validator.is_valid(&remote.manifest));
    let mut invalid_case = remote.manifest.clone();
    invalid_case["select"] = json!({"work":{"turn_executor":remote.manifest["turn_executor"]}});
    assert!(!validator.is_valid(&invalid_case));
    assert_ne!(local.manifest_digest(), remote.manifest_digest());
    assert_eq!(
        read_worktree_reach(Some(&remote.manifest), "work"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableBoundary)
    );
    let mut expected = remote.manifest.clone();
    assert_eq!(
        expected["boundary"],
        json!({"work":"microvm","review":"microvm"})
    );
    expected.as_object_mut().unwrap().remove("turn_executor");
    assert!(!validator.is_valid(&expected));
    expected["boundary"] = json!({"work":"namespace","review":"namespace"});
    assert_eq!(
        serde_json::to_vec(&expected).unwrap(),
        serde_json::to_vec(&local.manifest).unwrap()
    );
    assert_eq!(
        brokkr_core::canonical::sha256_hex(&expected),
        local.manifest_digest()
    );
    let log = Log::default();
    for (mode, reason) in [
        (None, Unavailable::Unconfigured),
        (Some(Mode::Missing), Unavailable::Missing),
    ] {
        let error = start(root, compile(root, Boundary::MicroVm), mode, &log)
            .err()
            .unwrap();
        assert!(matches!(error,EngineError::Executor(r) if r == reason));
    }
    remote.manifest["turn_executor"]["extra"] = json!(true);
    assert!(!validator.is_valid(&remote.manifest));
    assert!(matches!(
        start(root, remote, Some(Mode::Ready), &log),
        Err(EngineError::Invariant("microvm", _))
    ));
    assert_eq!(*log.lock().unwrap(), ["probe", "probe"]);
    assert_eq!(
        Store::open(&root.join("db")).unwrap().list_runs().unwrap(),
        vec![]
    );
}

fn ready(root: &Path, log: &Log) -> Engine {
    start(
        root,
        compile(root, Boundary::MicroVm),
        Some(Mode::Ready),
        log,
    )
    .unwrap()
}

fn run_without_boot(engine: &mut Engine, log: &Log, began: Instant) -> brokkr_core::EventEnvelope {
    execute_requested_at(
        engine,
        began,
        Box::new(|_, _, _, _, _, _| panic!("local provision")),
    );
    assert_eq!(*log.lock().unwrap(), ["probe"]);
    let mut events = engine.store.load(&engine.run_id).unwrap();
    assert!(!events
        .iter()
        .any(|e| e.event_type == EventType::EffectSucceeded));
    events.pop().unwrap()
}

#[test]
fn microvm_rechecks_approved_head_and_cleanliness_before_boot() {
    use brokkr_core::approval::ApprovalGateProblemCode;
    for moved in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::default();
        let mut engine = ready(dir.path(), &log);
        let (head, tree) = approve_work(&mut engine);
        let observed = if moved {
            Some(crate::engine::tests::git_commit(&engine.repo, "moved"))
        } else {
            fs::write(engine.repo.join("approved.txt"), "dirty").unwrap();
            None
        };
        let event = run_without_boot(&mut engine, &log, Instant::now());
        assert_eq!(event.event_type, EventType::EffectIndeterminate);
        let problem = crate::engine::approval::handoff_problem_of(&event).unwrap();
        assert_eq!(problem.code, ApprovalGateProblemCode::HandoffCandidateDrift);
        assert_eq!(problem.verified_commit, Some(head));
        assert_eq!(problem.verified_tree, Some(tree));
        assert_eq!(problem.observed_commit, observed);
    }
}

#[test]
fn microvm_spent_budget_is_indeterminate_before_boot() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::default();
    let mut engine = ready(dir.path(), &log);
    let elapsed = Duration::from_secs(engine.bundle.seats["work"].limits.timeout_seconds);
    let event = run_without_boot(&mut engine, &log, Instant::now() - elapsed);
    assert_eq!(event.event_type, EventType::EffectIndeterminate);
    assert_eq!(
        event.payload["reason"],
        "microvm attempt budget exhausted before boot"
    );
}

fn committed_turn(root: &Path, initial: &str, log: &Log) -> Engine {
    let bundle = compile_initial(root, Boundary::MicroVm, initial, single("work")).unwrap();
    let engine = start(root, bundle, Some(Mode::Ready), log).unwrap();
    fs::write(engine.repo.join(".gitignore"), "/.forge/\n").unwrap();
    git_commit(&engine.repo, "C1");
    engine
}

fn refused_attestation(engine: &mut Engine, phase: &str) -> Vec<Value> {
    let (trees, reads) = crate::engine::heads::TreeReads::counted(vec![]);
    engine.trees = trees;
    let end = engine.drive().unwrap();
    assert_eq!(*reads.lock().unwrap(), 0);
    assert_eq!(end.state.phase.as_deref(), Some(phase));
    assert_eq!(end.state.reviewed_heads, None);
    let events = engine.store.load(&engine.run_id).unwrap();
    let failure = events
        .iter()
        .find(|e| e.event_type == EventType::EffectFailed)
        .unwrap();
    assert_eq!(failure.payload["error"], MICROVM_GATE);
    for event in &events {
        let inputs = &event.payload["inputs"];
        assert_eq!(inputs.get("reviewed_heads"), None);
        assert_eq!(inputs.get("verified_candidate"), None);
    }
    events
        .iter()
        .filter(|e| e.event_type == EventType::EffectSucceeded)
        .map(|e| e.payload["result"].clone())
        .collect()
}

#[test]
fn microvm_work_finishes_but_protected_review_never_boots_or_checks_head() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::default();
    let mut engine = committed_turn(dir.path(), "work", &log);
    // Even an outstanding local span must not cover the remote work result.
    let _ = engine.begin_effect_span(true, true, false).unwrap();
    assert_eq!(
        refused_attestation(&mut engine, "review"),
        [json!({"result":"complete"})]
    );
    assert_eq!(
        *log.lock().unwrap(),
        ["probe", "boot", "execute", "destroy", "inspect"]
    );
}

#[test]
fn microvm_work_class_verify_never_boots_or_binds_the_local_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::default();
    let mut engine = committed_turn(dir.path(), "verify", &log);
    assert!(refused_attestation(&mut engine, "verify").is_empty());
    assert_eq!(*log.lock().unwrap(), ["probe"]);
}

#[test]
fn microvm_passing_verify_result_parks_even_if_dispatch_was_bypassed() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = committed_turn(dir.path(), "verify", &Log::default());
    let verify = state(Some("verify"), brokkr_core::fold::Cursor::RequestEffect);
    engine
        .decide(&verify, json!({"result":"complete"}))
        .unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let decision = events.last().unwrap();
    assert_eq!(decision.event_type, EventType::TransitionDecided);
    assert_eq!(decision.payload["problem"], MICROVM_GATE);
    assert_eq!(decision.payload["next"], Value::Null);
    assert_eq!(decision.payload["inputs"].get("verified_candidate"), None);
}

#[test]
fn microvm_gate_is_refused_at_compile_and_admission() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(matches!(
        compile_as(root, Boundary::MicroVm, "gate"),
        Err(CompileError::Invalid(reason)) if reason == "seat 'work': microvm cannot attest a gate"
    ));
    let gate = compile_as(root, Boundary::Namespace, "gate")
        .unwrap()
        .seats
        .remove("work")
        .unwrap();
    refuse_prebuilt(root, gate);
}

fn refuse_prebuilt(root: &Path, seat: crate::bundle::Seat) {
    let log = Log::default();
    let mut bundle = compile(root, Boundary::MicroVm);
    bundle.seats.insert("work".into(), seat);
    assert!(matches!(
        start(root, bundle, Some(Mode::Ready), &log),
        Err(EngineError::Invariant("microvm", reason)) if reason == MICROVM_GATE
    ));
    assert!(log.lock().unwrap().is_empty());
    assert!(Store::open(&root.join("db"))
        .unwrap()
        .list_runs()
        .unwrap()
        .is_empty());
}

#[test]
fn microvm_admission_checks_every_branch_and_ignores_stale_work_assessments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (case, default) in [("gate", "work"), ("work", "gate")] {
        let select = json!({"select":{"on":"strategy","cases":{"feature":single(case)},"default":single(default)}});
        let mut local = compile_initial(root, Boundary::Namespace, "work", select).unwrap();
        let seat = local.seats.remove("work").unwrap();
        assert!(matches!(seat.gate, GateAssessment::ContainsWork(_)));
        refuse_prebuilt(root, seat);
    }
    let mut local = compile_as(root, Boundary::Namespace, "gate").unwrap();
    let mut gate = local.seats.remove("work").unwrap();
    gate.gate = local.seats["review"].gate.clone();
    assert!(matches!(gate.gate, GateAssessment::ContainsWork(_)));
    refuse_prebuilt(root, gate);
}

#[test]
fn microvm_admission_finds_gate_steps_and_mixed_panels() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut seat = compile(root, Boundary::MicroVm)
        .seats
        .remove("work")
        .unwrap();
    let worker = member("worker", vec!["false".into()]);
    let mut judge = member("judge", vec!["false".into()]);
    judge.class = SeatClass::Gate;
    let members = vec![worker, judge];
    let mut steps = draft_then_finish("role.md", vec![], &["drafted"], members.clone());
    seat.body = SeatBody::Invocation(Invocation::Panel {
        members,
        aggregate: Aggregate::UnanimousPass,
    });
    refuse_prebuilt(root, seat.clone());
    seat.body = SeatBody::Sequence {
        steps: steps.clone(),
    };
    refuse_prebuilt(root, seat.clone());
    steps[1].body = crate::engine::tests::step_body(vec!["false".into()]);
    steps[1].class = SeatClass::Gate;
    seat.body = SeatBody::Sequence { steps };
    refuse_prebuilt(root, seat);
}

#[test]
fn microvm_gate_after_admission_never_boots_or_certifies_head() {
    for (panel, stale_assessment) in [(false, false), (false, true), (true, false)] {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::default();
        let mut engine = ready(dir.path(), &log);
        let mut gate = compile_as(dir.path(), Boundary::Namespace, "gate").unwrap();
        let seat = engine.bundle.seats.get_mut("work").unwrap();
        let replacement = gate.seats.remove("work").unwrap();
        seat.body = if panel {
            let members = ["a", "b"].map(|name| {
                let mut judge = member(name, vec!["false".into()]);
                judge.role_path = dir.path().join("recipe/role.md");
                judge.class = SeatClass::Gate;
                judge
            });
            SeatBody::Invocation(Invocation::Panel {
                members: members.into(),
                aggregate: Aggregate::UnanimousPass,
            })
        } else {
            replacement.body
        };
        if !stale_assessment {
            seat.gate = replacement.gate;
        }
        let event = run_without_boot(&mut engine, &log, Instant::now());
        assert_eq!(event.event_type, EventType::EffectFailed);
        let reason = if panel {
            "microvm requires a single driver turn"
        } else {
            "microvm cannot attest a gate"
        };
        assert_eq!(event.payload["error"], reason);
    }
}

#[test]
fn microvm_requires_a_sealed_artifact_root_and_a_durable_cleanup_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::default();
    let mut engine = ready(dir.path(), &log);
    let root = artifacts::artifact_root(&engine.run_local());
    fs::create_dir_all(root.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(dir.path(), &root).unwrap();
    let event = run_without_boot(&mut engine, &log, Instant::now());
    assert_eq!(event.event_type, EventType::EffectFailed);
    assert_eq!(
        event.payload["error"],
        boxed::Unrooted::Foreign(root).to_string()
    );

    let dir = tempfile::tempdir().unwrap();
    let mut engine = ready(dir.path(), &Log::default());
    fail_event(&dir.path().join("db"), "effect/checkpointed");
    engine.drive_once().unwrap();
    engine.drive_once().unwrap();
    assert!(matches!(
        engine.drive_once(),
        Err(EngineError::Store(brokkr_store::StoreError::Sqlite(_)))
    ));
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(events.last().unwrap().event_type, EventType::EffectStarted);
}

#[test]
fn microvm_host_publishes_only_after_verified_cleanup() {
    let protocol = Some("microvm executor did not confirm the forge-driver/v1 attempt");
    let invalid = Some("microvm executor returned no valid successful verdict");
    let transport = Some("microvm executor transport failed");
    let unpublished = Some("retained artifact could not be published durably");
    for (mode, reason) in [
        (Mode::Ready, None),
        (Mode::StaleAcceptance, protocol),
        (Mode::BadProtocol, protocol),
        (Mode::WrongMessage, protocol),
        (Mode::Failed, invalid),
        (Mode::ForgedEvidence, invalid),
        (Mode::Oversize, unpublished),
        (Mode::LateOversize, unpublished),
        (Mode::Leaked, Some("microvm teardown could not be verified")),
        (
            Mode::DestroyFailed,
            Some("microvm teardown could not be verified"),
        ),
        (Mode::Lost, transport),
        (Mode::ExecuteCleanup, transport),
        (Mode::BootCleanup, transport),
        (Mode::Stale, protocol),
        (Mode::BadHello, protocol),
        (Mode::BadHelloProtocol, protocol),
        (
            Mode::WrongResult,
            Some("microvm verdict outside the site's declared results"),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::default();
        let bundle = compile(dir.path(), Boundary::MicroVm);
        let mut engine = start(dir.path(), bundle, Some(mode), &log).unwrap();
        for _ in 0..3 {
            engine.drive_once().unwrap();
        }
        let events = engine.store.load(&engine.run_id).unwrap();
        let mut steps = vec!["probe", "boot"];
        if !matches!(
            mode,
            Mode::BadHello | Mode::BadHelloProtocol | Mode::BootCleanup
        ) {
            steps.push("execute");
        }
        steps.extend(["destroy", "inspect"]);
        assert_eq!(*log.lock().unwrap(), steps);
        let terminal = events.last().unwrap();
        let checkpoint = &events[events.len() - 2];
        assert_eq!(checkpoint.event_type, EventType::EffectCheckpointed);
        assert_eq!(terminal.attempt_id, checkpoint.attempt_id);
        let cleanup = if matches!(mode, Mode::Leaked | Mode::DestroyFailed) {
            "UNVERIFIED"
        } else {
            "VERIFIED"
        };
        let published = reason.is_none().then(|| {
            json!({
                "patch":sha256_bytes(b"diff"),"artifacts":[sha256_bytes(b"report")]
            })
        });
        assert_eq!(
            checkpoint.payload["microvm"],
            json!({
                "snapshot":"SKIPPED","suspend":"SKIPPED","cleanup":cleanup,"published":published
            })
        );
        assert_eq!(checkpoint.payload["checkpoint"], json!({"step":"microvm"}));
        let schema: Value = serde_json::from_str(include_str!(
            "../../../../../../contracts/effect-boundary.v2.schema.json"
        ))
        .unwrap();
        assert!(jsonschema::draft7::new(&schema)
            .unwrap()
            .is_valid(&checkpoint.payload));
        let local = engine.run_local();
        if let Some(reason) = reason {
            assert_eq!(terminal.event_type, EventType::EffectIndeterminate);
            assert_eq!(terminal.payload["reason"], reason);
            assert!(!artifacts::artifact_root(&local).join("sha256").exists());
        } else {
            assert_eq!(terminal.event_type, EventType::EffectSucceeded);
            assert_eq!(terminal.payload["result"], json!({"result":"complete"}));
            for bytes in [b"diff".as_slice(), b"report"] {
                assert_eq!(
                    artifacts::retained(&local, &sha256_bytes(bytes)).unwrap(),
                    bytes
                );
            }
        }
    }
}
