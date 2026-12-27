//! Unit tests for native `dsh 0.2.2-rc.5` `--json --session-id` resume
//! standing binding, cross-visit engine-home validation, mode isolation,
//! control conflicts, `check_final` parity, and `first_seq` accounting.

#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::adapter_data::{DshRejoinStanding, DshStreamMode, ACCESS};
use crate::adapters::dsh_hands::Selection;
use crate::adapters::dsh_launch::{invoke_dsh_launch_observed, DshCommand};
use crate::adapters::dsh_watch::{DshDisposition, DshRootWatch, DshStreamLine};
use crate::adapters::mcp::tests::reach;
use crate::adapters::mcp::DshIsolation;
use crate::adapters::resume_gate::ResumeGate;
use crate::adapters::tests::{dsh_version_shim, executable};
use crate::adapters::{
    dsh_launch_with, dsh_launch_with_gate, fold_dsh_stream_event, DshLaunch, DshObservation,
    Emitted, Ident, LaunchHold, LaunchTerminal, ProbeAnswer, Row, Transcript, DSH_TRANSCRIPT_V4,
};
use crate::drivers::dsh::{dsh_argv, dsh_command, dsh_control_conflict, dsh_launch_command};
use crate::env_guard::EnvGuard;
use crate::hands::{HandsSpec, SEALED_REACH};
use crate::native_controls::{
    SealedAssessment, SealedBoundary, SealedDialect, SealedFence, SealedIsolation, SealedServers,
    SealedServing, ARTIFACT_ROOT, SERVING_INPUTS,
};

use super::{
    dsh_rejoin_standing, dsh_session_file_v4, owned_dsh_root_engine_with, qualify_launch,
    read_sequence, stream_transcript_name, DshStoreError, OwnedDshTargetError, QualifyContext,
    VersionProbeTarget, MEASURED_DASHSCOPE,
};

#[cfg(target_os = "linux")]
mod version_guard_tests;

fn make_dir_0700(path: &Path) {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap();
}

const WORK: DshRejoinStanding = DshRejoinStanding::HeadlessWork;
const BOXED: DshRejoinStanding = DshRejoinStanding::HeadlessBoxedNamespace;
const SESSION: &str = "session-1";
const RETAINED: &str = "sessions/brokkr/seat-1";
const RELEASE: &str = "0.2.2-rc.5";

struct NativeWorld {
    dir: tempfile::TempDir,
    workdir: PathBuf,
    base: PathBuf,
    env: EnvGuard,
}

impl NativeWorld {
    fn new() -> Self {
        let mut env = EnvGuard::lock();
        let dir = tempfile::tempdir().unwrap();
        env.set("HOME", dir.path());
        let workdir = dir.path().join("work");
        make_dir_0700(&workdir);
        let base = crate::transcript::DshHome::engine_homes_base().unwrap();
        make_dir_0700(&base);
        Self {
            dir,
            workdir,
            base,
            env,
        }
    }

    fn plant(&self, label: &str, steps: &[(u64, u64, u64, u64)]) -> (PathBuf, PathBuf) {
        let home = self.base.join(format!("engine-home-{label}"));
        let file = plant_v4_session(&home, RETAINED, SESSION, steps);
        (home, file)
    }

    fn plan(&self, shim: &Path, input: &Value, offered: Option<&str>) -> DshLaunch {
        dsh_launch_with_gate(
            shim.to_str().unwrap(),
            &model_pin(),
            self.workdir.to_str().unwrap(),
            offered,
            input,
            |_| panic!("native must not compute legacy composite"),
            pre_version_gate,
        )
        .unwrap()
    }

    fn warm_watch(&self) -> (DshRootWatch, LaunchHold, PathBuf) {
        let (home, file) = self.plant("watch", &[(26, 100, 10, 0)]);
        let shim = dsh_version_shim(self.dir.path(), "dsh-watch", RELEASE);
        let launch = self.plan(
            &shim,
            &warm_input(&self.workdir, WORK, &home),
            Some(SESSION),
        );
        let hold = LaunchHold::new("deepseek", launch.plan());
        let watch = DshRootWatch::new(&launch, Transcript::dsh_at(launch.persistence_home.clone()));
        (watch, hold, file)
    }
}

fn model_pin() -> [String; 2] {
    ["--model".into(), "deepseek-flash".into()]
}

fn native_script(body: &str) -> String {
    format!("{NATIVE_ROOT_SCRIPT}{body}")
}

fn append(path: &Path, text: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn plant_v4_session(
    home: &Path,
    locator: &str,
    session_id: &str,
    steps: &[(u64, u64, u64, u64)],
) -> PathBuf {
    let session_dir = home.join(locator).join("--w--").join(session_id);
    make_dir_0700(&session_dir);
    let file = session_dir.join(DSH_TRANSCRIPT_V4);
    let mut lines = vec![json!({
        "type": "session", "version": 4, "id": session_id, "delegationDepth": 0,
    })
    .to_string()];
    for &(seq, input, output, cache_read) in steps {
        lines.push(
            json!({
                "type": "assistant/message",
                "seq": seq,
                "data": {
                    "turn": 1, "step": 1,
                    "message": {"source": {"model": "deepseek-flash"}},
                    "usage": {
                        "inputTokens": input,
                        "outputTokens": output,
                        "cacheReadTokens": cache_read,
                        "cacheCreationTokens": 0,
                    }
                }
            })
            .to_string(),
        );
    }
    std::fs::write(&file, format!("{}\n", lines.join("\n"))).unwrap();
    file
}

fn native_assessment(shape: &str, version: &str, boundary: &str, hands: &str) -> Value {
    json!({
        shape: {
            "status": "supported",
            "identity": {"version": version, "applies_to": version},
            "classes": ["work"],
            "boundaries": [boundary],
            "hands": hands,
            "evidence": {
                "interface": "measured", "restrictions": "measured",
                "root": "measured", "accounting": "measured",
            }
        }
    })
}

fn sealed_serving(stands: Option<SealedBoundary>, resume_measured: bool) -> Value {
    let (standing, servers, spec) = if stands.is_some() {
        (BOXED, SealedServers::Hands, Some(HandsSpec::default()))
    } else {
        (WORK, SealedServers::Empty, None)
    };
    let assessment = if resume_measured {
        SealedAssessment::Measured
    } else {
        SealedAssessment::Unmeasured
    };
    SealedServing {
        dialect: SealedDialect {
            stands,
            ..SealedDialect::default()
        },
        pins: model_pin().to_vec(),
        spec,
        isolation: SealedIsolation {
            servers,
            cold: SealedAssessment::Measured,
            replacement: SealedAssessment::Measured,
            resume: [(standing.shape().into(), assessment)].into(),
            fence: SealedFence::Lifted,
            measured_versions: Vec::new(),
        },
    }
    .value()
}

fn native_input(workdir: &Path, standing: DshRejoinStanding) -> Value {
    let boxed = standing == BOXED;
    let mut input = json!({
        "workdir": workdir,
        "boundary": standing.boundary(),
        "hands": standing.hands(),
        SERVING_INPUTS: sealed_serving(boxed.then_some(SealedBoundary::Namespace), true),
        "resume_context": {
            "assessment": native_assessment(standing.shape(), RELEASE, standing.boundary(), standing.hands()),
        }
    });
    if boxed {
        input[ACCESS] = json!("writes");
        input[ARTIFACT_ROOT] = json!(workdir.with_file_name("artifacts"));
        input[SEALED_REACH] = serde_json::to_value(reach()).unwrap();
    }
    input
}

fn warm_input(workdir: &Path, standing: DshRejoinStanding, home: &Path) -> Value {
    let mut input = native_input(workdir, standing);
    let ctx = &mut input["resume_context"];
    ctx["originating_harness_version"] = json!(RELEASE);
    ctx["originating_boundary"] = json!(standing.boundary());
    ctx["owned_target"] = owned_offer(home.to_str().unwrap(), RETAINED, SESSION)["resume_context"]
        ["owned_target"]
        .take();
    input
}

fn dsh_sealed_input(base: Value, extra: &[String], hands_required: bool) -> Value {
    use crate::native_controls::{
        AllowIntent, Application, Expected, HandsIntent, Identity, LaunchRecord, LocalExpectation,
        NativeExpectation, Origin, SandboxIntent, Segment, TemplateExpectation,
    };
    let mut input = crate::adapters::tests::engine_input(
        base,
        crate::fixtures_tests::dsh_plan::plan(false, false),
        extra,
        0,
    );
    let record = LaunchRecord {
        expected: Expected {
            identity: Identity {
                provider: "dsh".into(),
                harness: "dsh".into(),
                model: Some("deepseek-flash".into()),
            },
            native: NativeExpectation::Known {
                held: Vec::new(),
                denied: vec!["web-fetch".into(), "web-search".into()],
            },
            hands: if hands_required {
                HandsIntent::Required
            } else {
                HandsIntent::None
            },
            local: LocalExpectation {
                allow: AllowIntent::Unspecified,
                sandbox: SandboxIntent::Unspecified,
                application: if hands_required {
                    Application::Dormant
                } else {
                    Application::Unrestricted
                },
            },
            template: TemplateExpectation::None,
        },
        segments: vec![Segment {
            origin: Origin::Template,
            argv: extra.to_vec(),
        }],
    };
    input["launch_record"] = record.value();
    input
}

fn run_warm_native_case(
    world: &NativeWorld,
    script: &str,
    mode_is_native: bool,
) -> (Vec<Value>, crate::adapters::Invocation) {
    let label = uuid::Uuid::new_v4().to_string();
    let (engine_home, file) = world.plant(&label, &[(18, 100, 20, 500), (26, 50, 10, 600)]);
    append(&file, MISSING_SEQUENCE);
    let shim = executable(
        world.dir.path(),
        &format!("dsh-{label}"),
        &native_script(script),
    );
    let input = warm_input(&world.workdir, WORK, &engine_home);
    let mut launch = world.plan(&shim, &input, Some(SESSION));
    if !mode_is_native {
        // Finding 12: plant a valid v3 baseline matching `first_seq` (26) so
        // `DshRootWatch::new` succeeds and ONLY LegacyPlugin rejecting a
        // native `session` event causes the refusal.
        let v3_dir = engine_home.join("sessions/brokkr/seat-1/--w--/session-1");
        std::fs::write(
            v3_dir.join(super::DSH_TRANSCRIPT),
            concat!(
                "{\"type\":\"session\",\"version\":3,\"id\":\"session-1\",\"delegationDepth\":0}\n",
                "{\"type\":\"assistant/message\",\"seq\":26,\"data\":{\"turn\":1,\"step\":1,\"message\":{\"source\":{\"model\":\"deepseek-flash\"}},\"usage\":{\"inputTokens\":100,\"outputTokens\":10,\"cacheReadTokens\":0,\"cacheCreationTokens\":0}}}\n"
            ),
        )
        .unwrap();
        launch.stream_mode = Some(DshStreamMode::LegacyPlugin);
    }
    let mut emitted = Vec::new();
    let inv = invoke_native(launch, &mut |e| emitted.push(e.row.clone()), &mut |_| {}).unwrap();
    (emitted, inv)
}

fn invoke_native(
    launch: DshLaunch,
    emit: &mut impl FnMut(&Emitted),
    observe: &mut impl FnMut(&DshObservation),
) -> Result<crate::adapters::Invocation, std::io::Error> {
    invoke_native_with_probe(launch, false, emit, observe)
}

fn invoke_native_with_probe(
    launch: DshLaunch,
    probe: bool,
    emit: &mut impl FnMut(&Emitted),
    observe: &mut impl FnMut(&DshObservation),
) -> Result<crate::adapters::Invocation, std::io::Error> {
    let mut cmd = launch.command.clone();
    cmd.push("follow up".into());
    invoke_dsh_launch_observed(
        launch,
        DshCommand::argv_only(cmd),
        &[],
        &mut ProbeAnswer::new(probe),
        emit,
        |child| {
            child
                .try_wait()
                .map(|s| s.map(crate::adapters::lost::exit_code))
        },
        observe,
    )
    .map_err(std::io::Error::other)
}

const MISSING_SEQUENCE: &str =
    "{\"type\":\"assistant/message\",\"data\":{\"usage\":{\"outputTokens\":2001}}}\n";

fn pre_version_gate(
    input: &Value,
    isolation: DshIsolation,
    has_boxed_hands: bool,
) -> (Option<DshRejoinStanding>, ResumeGate) {
    super::pre_version_gate(input, isolation, has_boxed_hands, "linux")
}

#[test]
fn non_linux_declines_native_resume_but_retains_the_legacy_gate() {
    let world = NativeWorld::new();
    let (home, _) = world.plant("host", &[(26, 100, 10, 0)]);
    let shim = dsh_version_shim(world.dir.path(), "dsh-host", RELEASE);
    let mut input = warm_input(&world.workdir, WORK, &home);
    let mac_gate =
        |input: &Value, isolation, hands| super::pre_version_gate(input, isolation, hands, "macos");
    let launch = dsh_launch_with_gate(
        shim.to_str().unwrap(),
        &model_pin(),
        world.workdir.to_str().unwrap(),
        Some(SESSION),
        &input,
        |_| panic!("native must not compute legacy composite"),
        mac_gate,
    )
    .unwrap();
    assert_eq!(launch.refusal, Some("restrictions-unavailable"));
    assert_eq!(
        (launch.rejoining, launch.stream_mode, launch.observed),
        (None, None, None)
    );

    input["resume_context"]["assessment"]["headless-work"]["identity"]["wrapper_digest"] =
        json!("a".repeat(64));
    let engine = DshIsolation::Engine {
        rejoins_boxed: false,
        rejoins_work: true,
    };
    let (standing, gate) = mac_gate(&input, engine, false);
    assert_eq!(standing, Some(WORK));
    assert!(matches!(gate, ResumeGate::Enabled { pin } if pin.applies_to == RELEASE));
}

#[test]
fn standing_gate_refuses_missing_unlisted_and_cross_standing() {
    let runner = false;
    let hands = true;
    let engine_both = DshIsolation::Engine {
        rejoins_boxed: true,
        rejoins_work: true,
    };
    let work_assess = native_assessment("headless-work", "0.2.2-rc.5", "not applicable", "none");
    let boxed_assess = native_assessment("headless-boxed", "0.2.2-rc.5", "namespace", "boxed");

    assert!(matches!(
        pre_version_gate(&json!({}), engine_both, runner),
        (None, ResumeGate::Disabled("unsupported-resume"))
    ));
    assert!(matches!(
        pre_version_gate(
            &json!({"resume_context": {"assessment": {}}}),
            engine_both,
            runner
        ),
        (None, ResumeGate::Disabled("unsupported-resume"))
    ));
    assert!(matches!(
        pre_version_gate(
            &json!({"resume_context": {"assessment": work_assess}}),
            engine_both,
            runner
        ),
        (None, ResumeGate::Disabled("restrictions-unavailable"))
    ));
    assert!(matches!(
        pre_version_gate(
            &json!({"boundary": "seatbelt", "hands": "boxed", "resume_context": {"assessment": work_assess}}),
            engine_both,
            hands
        ),
        (None, ResumeGate::Disabled("restrictions-unavailable"))
    ));

    let cross_boxed = json!({
        "boundary": "namespace",
        "hands": "boxed",
        SERVING_INPUTS: sealed_serving(Some(SealedBoundary::Namespace), true),
        "resume_context": {"assessment": boxed_assess}
    });
    assert!(matches!(
        pre_version_gate(&cross_boxed, engine_both, runner),
        (
            Some(DshRejoinStanding::HeadlessBoxedNamespace),
            ResumeGate::Disabled("restrictions-unavailable")
        )
    ));
    let wrong_boundary = json!({
        "boundary": "namespace",
        "hands": "boxed",
        SERVING_INPUTS: sealed_serving(Some(SealedBoundary::Seatbelt), true),
        "resume_context": {"assessment": boxed_assess}
    });
    assert!(matches!(
        pre_version_gate(&wrong_boundary, engine_both, hands),
        (
            Some(DshRejoinStanding::HeadlessBoxedNamespace),
            ResumeGate::Disabled("restrictions-unavailable")
        )
    ));
    assert!(matches!(
        pre_version_gate(
            &json!({"boundary": "not applicable", "hands": "none", "resume_context": {"assessment": work_assess}}),
            engine_both,
            hands
        ),
        (
            Some(DshRejoinStanding::HeadlessWork),
            ResumeGate::Disabled("restrictions-unavailable")
        )
    ));
}

#[test]
fn standing_gate_admits_boxed_namespace_only_with_measured_isolation() {
    let hands = true;
    let boxed_input = json!({
        "boundary": "namespace",
        "hands": "boxed",
        SERVING_INPUTS: sealed_serving(Some(SealedBoundary::Namespace), true),
        "resume_context": {
            "assessment": native_assessment("headless-boxed", "0.2.2-rc.5", "namespace", "boxed")
        }
    });
    let engine_both = DshIsolation::Engine {
        rejoins_boxed: true,
        rejoins_work: true,
    };
    assert!(matches!(
        pre_version_gate(&boxed_input, engine_both, hands),
        (
            Some(DshRejoinStanding::HeadlessBoxedNamespace),
            ResumeGate::Enabled { ref pin }
        ) if pin.applies_to == "0.2.2-rc.5"
    ));
    let boxed_unmeasured = DshIsolation::Engine {
        rejoins_boxed: false,
        rejoins_work: true,
    };
    assert!(matches!(
        pre_version_gate(&boxed_input, boxed_unmeasured, hands),
        (
            Some(DshRejoinStanding::HeadlessBoxedNamespace),
            ResumeGate::Disabled("restrictions-unavailable")
        )
    ));
    assert_eq!(
        dsh_rejoin_standing(&boxed_input),
        Some(DshRejoinStanding::HeadlessBoxedNamespace)
    );
    assert_eq!(
        stream_transcript_name(Some(DshStreamMode::NativeJson(
            DshRejoinStanding::HeadlessWork
        ))),
        DSH_TRANSCRIPT_V4
    );
}

#[test]
fn native_qualification_requires_engine_home_exact_version_and_absent_wrapper_digest() {
    let dir = tempfile::tempdir().unwrap();
    let shim_ok = dsh_version_shim(dir.path(), "dsh-ok", "0.2.2-rc.5");
    let shim_drift = dsh_version_shim(dir.path(), "dsh-drift", "0.2.2-rc.1");
    let runner = Selection::Runner(None);
    let engine = DshIsolation::Engine {
        rejoins_boxed: false,
        rejoins_work: true,
    };
    let gate = ResumeGate::exact("0.2.2-rc.5");
    let input = warm_input(dir.path(), WORK, dir.path());

    let op_ctx = QualifyContext {
        version: &VersionProbeTarget::in_workdir(shim_ok.to_str().unwrap(), ""),
        bindings: &[],
        home: dir.path(),
        session: Some("session-1"),
        input: &input,
        isolation: DshIsolation::Operator,
        selection: &runner,
        model: Some("deepseek-flash"),
        route_overlay: None,
    };
    let op = qualify_launch(&op_ctx, Some(WORK), &gate, |_| {
        panic!("native path never computes legacy composite")
    });
    assert_eq!((op.mode, op.refusal), (None, Some("unverified-harness")));

    let ok_ctx = QualifyContext {
        isolation: engine,
        ..op_ctx
    };
    let ok = qualify_launch(&ok_ctx, Some(WORK), &gate, |_| {
        panic!("native path never computes legacy composite")
    });
    assert_eq!(
        ok.mode,
        Some(DshStreamMode::NativeJson(DshRejoinStanding::HeadlessWork))
    );
    assert_eq!(
        (ok.observed.as_deref(), ok.wrapper_digest, ok.refusal),
        (Some("0.2.2-rc.5"), None, None)
    );

    let drift_ctx = QualifyContext {
        version: &VersionProbeTarget::in_workdir(shim_drift.to_str().unwrap(), ""),
        ..ok_ctx
    };
    let drift = qualify_launch(&drift_ctx, Some(WORK), &gate, |_| panic!("no composite"));
    assert_eq!(
        (drift.mode, drift.refusal),
        (None, Some("unverified-harness"))
    );

    let missing = dir.path().join("no-executable");
    for (ctx, standing) in [
        (
            QualifyContext {
                version: &VersionProbeTarget::in_workdir(missing.to_str().unwrap(), ""),
                ..ok_ctx
            },
            Some(WORK),
        ),
        (QualifyContext { ..ok_ctx }, None),
    ] {
        let q = qualify_launch(&ctx, standing, &gate, |_| panic!("no composite"));
        assert_eq!(
            (q.mode, q.observed, q.refusal),
            (None, None, Some("unverified-harness"))
        );
    }

    let mut other_origin = input.clone();
    other_origin["resume_context"]["originating_harness_version"] = json!("0.2.2-rc.1");
    let other_ctx = QualifyContext {
        input: &other_origin,
        ..ok_ctx
    };
    let other = qualify_launch(&other_ctx, Some(WORK), &gate, |_| panic!("no composite"));
    assert_eq!(
        (other.mode, other.observed.as_deref(), other.refusal),
        (None, Some(RELEASE), Some("unverified-harness"))
    );

    let mut legacy_origin = input.clone();
    legacy_origin["resume_context"]["originating_wrapper_digest"] = json!("a".repeat(64));
    let leg_ctx = QualifyContext {
        input: &legacy_origin,
        ..ok_ctx
    };
    let leg = qualify_launch(&leg_ctx, Some(WORK), &gate, |_| panic!("no composite"));
    assert_eq!((leg.mode, leg.refusal), (None, Some("unverified-harness")));
}

fn owned_offer(home: &str, locator: &str, provider: &str) -> Value {
    json!({
        "resume_context": {
            "owned_target": {
                "provider_id": provider,
                "persistence_locator": locator,
                "persistence_home": home,
            }
        }
    })
}

#[test]
fn owned_dsh_root_engine_accepts_valid_home_and_rejects_traversal_symlink_and_toctou() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join(".local/state/brokkr/dsh-homes");
    make_dir_0700(&base);
    let good_home = base.join("engine-home-abc123");
    make_dir_0700(&good_home);
    plant_v4_session(
        &good_home,
        "sessions/brokkr/seat-1",
        "session-1",
        &[(18, 10, 5, 2)],
    );
    let euid = rustix::process::geteuid().as_raw();
    let good = good_home.to_str().unwrap();

    let validated = owned_dsh_root_engine_with(
        Some(&base),
        euid,
        &owned_offer(good, "sessions/brokkr/seat-1", "session-1"),
        "session-1",
        &dsh_session_file_v4,
    )
    .unwrap();
    assert_eq!(
        validated.recorded_home,
        std::fs::canonicalize(&good_home).unwrap()
    );
    assert_eq!(
        (validated.root, validated.first_seq),
        (validated.recorded_home.join("sessions/brokkr/seat-1"), 18)
    );

    assert_eq!(
        owned_dsh_root_engine_with(
            Some(&base),
            euid,
            &owned_offer(good, "sessions/brokkr/seat-1", "--bad"),
            "--bad",
            &dsh_session_file_v4,
        )
        .unwrap_err(),
        OwnedDshTargetError::InvalidSessionId
    );

    let trav = format!("{}/../dsh-homes/engine-home-abc123", base.display());
    assert_eq!(
        owned_dsh_root_engine_with(
            Some(&base),
            euid,
            &owned_offer(&trav, "sessions/brokkr/seat-1", "session-1"),
            "session-1",
            &dsh_session_file_v4,
        )
        .unwrap_err(),
        OwnedDshTargetError::NonNormalHome
    );

    let link = base.join("engine-home-link");
    std::os::unix::fs::symlink(&good_home, &link).unwrap();
    assert_eq!(
        owned_dsh_root_engine_with(
            Some(&base),
            euid,
            &owned_offer(
                link.to_str().unwrap(),
                "sessions/brokkr/seat-1",
                "session-1"
            ),
            "session-1",
            &dsh_session_file_v4,
        )
        .unwrap_err(),
        OwnedDshTargetError::HomeNotDirectory
    );

    assert_eq!(
        owned_dsh_root_engine_with(
            Some(&base),
            euid,
            &owned_offer(good, "sessions/brokkr/seat-1", "session-1"),
            "session-1",
            &|_, _| Err(DshStoreError::NoOfferedHeader),
        )
        .unwrap_err(),
        OwnedDshTargetError::Store(DshStoreError::NoOfferedHeader)
    );
}

#[test]
fn owned_dsh_root_engine_rejects_wrong_parent_prefix_uid_and_writable_mode() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join(".local/state/brokkr/dsh-homes");
    make_dir_0700(&base);
    let euid = rustix::process::geteuid().as_raw();
    let check = |home: &Path, uid: u32| {
        let offer = owned_offer(
            home.to_str().unwrap(),
            "sessions/brokkr/seat-1",
            "session-1",
        );
        owned_dsh_root_engine_with(Some(&base), uid, &offer, "session-1", &dsh_session_file_v4)
            .unwrap_err()
    };
    let good = base.join("engine-home-owner");
    let outside = dir.path().join("engine-home-outside");
    let bad_prefix = base.join("other-dir-1");
    let writable = base.join("engine-home-writable");
    for home in [&good, &outside, &bad_prefix, &writable] {
        make_dir_0700(home);
        plant_v4_session(
            home,
            "sessions/brokkr/seat-1",
            "session-1",
            &[(18, 10, 5, 2)],
        );
    }
    std::fs::set_permissions(&writable, std::fs::Permissions::from_mode(0o770)).unwrap();

    for path in [outside, good.join("engine-home-child")] {
        assert_eq!(check(&path, euid), OwnedDshTargetError::OutsideEngineHomes);
    }
    assert_eq!(
        check(&good, euid.wrapping_add(1)),
        OwnedDshTargetError::OtherOwner
    );
    for (home, variant, message) in [
        (
            bad_prefix,
            OwnedDshTargetError::WrongHomePrefix,
            "dsh driver: the recorded persistence home does not match the engine-home prefix",
        ),
        (
            writable,
            OwnedDshTargetError::WritableHome,
            "dsh driver: the recorded persistence home is group- or world-writable",
        ),
    ] {
        let error = check(&home, euid);
        assert_eq!(error, variant);
        assert_eq!(error.to_string(), message);
        assert_eq!(error.refusal(), "unverified-harness");
    }
}

#[test]
fn native_control_conflicts_and_dsh_command_shapes_match() {
    for flag in [
        "--session-id",
        "--session-id=session-1",
        "--permission-mode",
        "--permission-mode=read-only",
        "--approval-policy",
        "--approval-policy=never",
        "--add-dir",
        "--add-dir=/tmp",
        "--json",
    ] {
        assert_eq!(
            dsh_control_conflict(&[flag.to_string()]),
            Some("a session or restriction control the engine owns"),
            "{flag}"
        );
        let err = dsh_argv(&[flag.to_string()], &json!({}), false)
            .err()
            .expect("refused");
        assert!(
            err.to_string().contains("session or restriction control"),
            "{flag}: {err}"
        );
    }

    let lead = [
        "dsh",
        "--profile",
        "headless",
        "--patch",
        "/o.yml",
        "--json",
    ];
    let expect = |tail: &[&str]| {
        lead.iter()
            .chain(tail.iter())
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>()
    };
    let boxed = Some(DshStreamMode::NativeJson(
        DshRejoinStanding::HeadlessBoxedNamespace,
    ));
    let work = Some(DshStreamMode::NativeJson(DshRejoinStanding::HeadlessWork));
    assert_eq!(
        dsh_command("dsh", "/o.yml", boxed, None),
        expect(&["--approval-policy", "never"])
    );
    assert_eq!(
        dsh_command("dsh", "/o.yml", boxed, Some("session-42")),
        expect(&["--session-id", "session-42", "--approval-policy", "never"])
    );
    assert_eq!(
        dsh_command("dsh", "/o.yml", work, None),
        expect(&["--approval-policy", "never"])
    );
    assert_eq!(
        dsh_command("dsh", "/o.yml", work, Some("session-42")),
        expect(&["--session-id", "session-42", "--approval-policy", "never"])
    );
}

#[test]
fn native_check_final_parity_holds_for_unboxed_and_boxed_launches() {
    let world = NativeWorld::new();
    let shim = dsh_version_shim(world.dir.path(), "dsh", RELEASE);
    for standing in [WORK, BOXED] {
        let input = dsh_sealed_input(
            native_input(&world.workdir, standing),
            &model_pin(),
            standing == BOXED,
        );
        let launch = world.plan(&shim, &input, None);
        assert_eq!(
            launch.stream_mode,
            Some(DshStreamMode::NativeJson(standing))
        );
        let checked = dsh_launch_command(
            shim.to_str().unwrap(),
            &launch,
            &model_pin(),
            "do work",
            world.workdir.to_str().unwrap(),
            &input,
        )
        .unwrap();
        assert!(checked.contains(&"--json".into()));
        assert!(!checked.contains(&"--permission-mode".into()));
        assert_eq!(checked.last().map(String::as_str), Some("-"));
    }
}

const NATIVE_ROOT_SCRIPT: &str = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "0.2.2-rc.5"; exit 0; fi
patch=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--patch" ]; then patch="$2"; shift 2; continue; fi
  shift
done
root=$(awk '/root:/ {print $2}' "$patch" | tr -d "'\"")
"#;

const NATIVE_WARM_OK_SCRIPT: &str = r#"f="$root/--w--/session-1/session.v4.jsonl"
printf '{"type":"session","sessionId":"session-1","cwd":"."}\n'
printf '{"type":"assistant/message","seq":48,"data":{"turn":2,"step":1,"message":{"source":{"model":"deepseek-flash"}},"usage":{"inputTokens":381,"outputTokens":352,"cacheReadTokens":5888,"cacheCreationTokens":0}}}\n' >> "$f"
printf '{"type":"assistant/message","seq":56,"data":{"turn":2,"step":2,"message":{"source":{"model":"deepseek-flash"}},"usage":{"inputTokens":235,"outputTokens":271,"cacheReadTokens":6400,"cacheCreationTokens":0}}}\n' >> "$f"
f3="$root/--w--/session-1/session.v3.jsonl"
if [ -f "$f3" ]; then
  printf '{"type":"assistant/message","seq":48,"data":{"turn":2,"step":1,"message":{"source":{"model":"deepseek-flash"}},"usage":{"inputTokens":381,"outputTokens":352,"cacheReadTokens":5888,"cacheCreationTokens":0}}}\n' >> "$f3"
fi
printf '{"type":"final","sessionId":"session-1","reason":"end","text":"OK"}\n'
"#;

#[test]
fn native_warm_rejoin_confirms_and_folds_only_past_first_seq() {
    let world = NativeWorld::new();

    let script = NATIVE_WARM_OK_SCRIPT.replace(
        "f3=",
        &format!("printf '%s' '{MISSING_SEQUENCE}' >> \"$f\"\nf3="),
    );
    let (emitted, inv) = run_warm_native_case(&world, &script, true);
    let launched = emitted
        .iter()
        .find(|row| row["step"] == "harness-started")
        .expect("confirmed native warm launch row");
    assert_eq!(launched["launch"], "resumed");
    assert_eq!(launched["root_session"]["id"], "session-1");
    assert_eq!(launched["root_session"]["harness_version"], "0.2.2-rc.5");
    assert!(launched["root_session"].get("wrapper_digest").is_none());
    assert_eq!(inv.session_meta["num_turns"], 2);
    assert_eq!(inv.session_meta["input_tokens"], 12904);
    assert_eq!(inv.session_meta["output_tokens"], 623);

    let (emitted_legacy, _) = run_warm_native_case(&world, NATIVE_WARM_OK_SCRIPT, false);
    assert!(emitted_legacy
        .iter()
        .all(|row| row["step"] != "harness-started" || row.get("root_session").is_none()));
}

#[test]
fn native_warm_rejoin_accepts_session_event_after_store_growth() {
    let world = NativeWorld::new();
    let mut lines = NATIVE_WARM_OK_SCRIPT.lines();
    let file = lines.next().unwrap();
    let session_event = lines.next().unwrap();
    let work = lines.collect::<Vec<_>>().join("\n");
    let script = format!("{file}\n{work}\n{session_event}\n");
    let (_, inv) = run_warm_native_case(&world, &script, true);
    assert_eq!(inv.launch, LaunchTerminal::Resumed);
    assert_eq!(inv.session_meta["output_tokens"], 623);
}

#[test]
fn native_warm_rejoin_refuses_legacy_init_sibling_root_and_unknown_session() {
    let world = NativeWorld::new();

    let legacy_init = r#"printf '{"type":"system","subtype":"init","session_id":"session-1"}\n'
printf '{"type":"assistant/message","seq":48,"data":{"turn":2,"step":1,"message":{"source":{"model":"deepseek-flash"}},"usage":{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,"cacheCreationTokens":0}}}\n' >> "$root/--w--/session-1/session.v4.jsonl"
"#;
    let sibling = r#"mkdir -p "$root/--w--/session-sibling"
printf '{"type":"session","version":4,"id":"session-sibling","delegationDepth":0}\n' > "$root/--w--/session-sibling/session.v4.jsonl"
printf '{"type":"session","sessionId":"session-1","cwd":"."}\n'
printf '{"type":"assistant/message","seq":48,"data":{"turn":2,"step":1,"message":{"source":{"model":"deepseek-flash"}},"usage":{"inputTokens":10,"outputTokens":5,"cacheReadTokens":0,"cacheCreationTokens":0}}}\n' >> "$root/--w--/session-1/session.v4.jsonl"
"#;
    let unknown = r#"echo 'dsh: session "session-1" does not exist; omit --session-id to start a new Session' >&2
exit 1
"#;

    for (label, script, expected_exit) in [
        ("legacy_init", legacy_init, 0),
        ("sibling_root", sibling, 0),
        ("unknown_session", unknown, 1),
    ] {
        let (emitted, inv) = run_warm_native_case(&world, script, true);
        assert_eq!(inv.exit_code, expected_exit, "{label}");
        assert!(
            emitted
                .iter()
                .all(|row| row["step"] != "harness-started" || row.get("root_session").is_none()),
            "{label} must never confirm: {emitted:?}"
        );
        assert!(inv.session_meta.get("num_turns").is_none(), "{label}");
    }
}

#[test]
fn owned_dsh_target_distinguishes_missing_coordinates() {
    let offer = |target: Value| json!({"resume_context": {"owned_target": target}});
    for (target, expected) in [
        (
            json!({"provider_id": SESSION, "persistence_home": "/home"}),
            "locator",
        ),
        (
            json!({"provider_id": SESSION, "persistence_locator": RETAINED}),
            "home",
        ),
    ] {
        let Err(error) = super::parse_owned_dsh_target(&offer(target), SESSION) else {
            panic!("an incomplete owned target must be refused");
        };
        let observed = match error {
            OwnedDshTargetError::MissingLocator => "locator",
            OwnedDshTargetError::MissingHome => "home",
            other => panic!("unexpected refusal: {other}"),
        };
        assert_eq!(observed, expected);
        assert_eq!(error.refusal(), "unverified-harness");
    }
}

#[test]
fn owned_dsh_root_refuses_a_session_id_outside_the_grammar() {
    let dir = tempfile::tempdir().unwrap();
    for id in ["bad id", "-flag"] {
        let error = super::owned_dsh_root(
            dir.path(),
            &json!({}),
            id,
            &crate::adapters::dsh_session_file,
        )
        .unwrap_err();
        assert!(
            matches!(error, OwnedDshTargetError::InvalidSessionId),
            "{id}"
        );
        assert_eq!(
            error.to_string(),
            "dsh driver: the offered session id is outside the admitted grammar"
        );
    }
}

#[test]
fn dsh_native_read_only_env_never_injects_workspace_write() {
    let mut world = NativeWorld::new();
    world.env.set("DSH_PERMISSION_MODE", "read-only");
    let shim = dsh_version_shim(world.dir.path(), "dsh", RELEASE);
    let model_pin = model_pin();
    let input = dsh_sealed_input(native_input(&world.workdir, WORK), &model_pin, false);
    let launch = world.plan(&shim, &input, None);
    assert_eq!(
        launch.stream_mode,
        Some(DshStreamMode::NativeJson(DshRejoinStanding::HeadlessWork))
    );
    assert!(launch.staged.is_none());
    let checked = dsh_launch_command(
        shim.to_str().unwrap(),
        &launch,
        &model_pin,
        "inspect only",
        world.workdir.to_str().unwrap(),
        &input,
    )
    .unwrap();
    assert!(checked.contains(&"--json".to_string()));
    assert!(checked.contains(&"--approval-policy".to_string()));
    assert!(!checked.contains(&"--permission-mode".to_string()));
    assert!(!checked.contains(&"workspace-write".to_string()));
}

#[test]
fn owned_dsh_root_engine_refuses_symlink_alias_inode_swap_and_trailing_slash() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("dsh-homes");
    let good_home = base.join("engine-home-toctou");
    make_dir_0700(&base);
    make_dir_0700(&good_home);
    plant_v4_session(
        &good_home,
        "sessions/brokkr/seat-a",
        "session_test",
        &[(18, 100, 10, 0)],
    );
    plant_v4_session(
        &good_home,
        "sessions/brokkr/seat-b",
        "session_test",
        &[(18, 100, 10, 0)],
    );
    let euid = rustix::process::geteuid().as_raw();
    let good = good_home.to_str().unwrap();

    let ok = owned_dsh_root_engine_with(
        Some(&base),
        euid,
        &owned_offer(good, "sessions/brokkr/seat-a", "session_test"),
        "session_test",
        &dsh_session_file_v4,
    )
    .unwrap();
    assert_eq!(ok.first_seq, 18);

    std::os::unix::fs::symlink(
        good_home.join("sessions/brokkr/seat-a"),
        good_home.join("sessions/brokkr/seat-alias"),
    )
    .unwrap();
    let err = owned_dsh_root_engine_with(
        Some(&base),
        euid,
        &owned_offer(good, "sessions/brokkr/seat-alias", "session_test"),
        "session_test",
        &dsh_session_file_v4,
    )
    .unwrap_err();
    assert_eq!(err.refusal(), "unverified-harness");
    assert_eq!(err, OwnedDshTargetError::LocatorSymlink);
    assert_eq!(
        err.to_string(),
        "dsh driver: the owned persistence locator traverses a symlink"
    );

    let swapped_file = good_home.join("sessions/brokkr/seat-b/--w--/session_test/session.v4.jsonl");
    let err = owned_dsh_root_engine_with(
        Some(&base),
        euid,
        &owned_offer(good, "sessions/brokkr/seat-a", "session_test"),
        "session_test",
        &|_, _| Ok(swapped_file.clone()),
    )
    .unwrap_err();
    assert_eq!(err.refusal(), "unverified-harness");
    assert_eq!(
        err,
        OwnedDshTargetError::Store(DshStoreError::SelectionDrift)
    );
    assert_eq!(
        err.to_string(),
        "dsh driver: the stored session drifted between admission reads"
    );

    let link = base.join("engine-home-link");
    std::os::unix::fs::symlink(&good_home, &link).unwrap();
    let trailing = format!("{}/", link.display());
    let err = owned_dsh_root_engine_with(
        Some(&base),
        euid,
        &owned_offer(&trailing, "sessions/brokkr/seat-a", "session_test"),
        "session_test",
        &dsh_session_file_v4,
    )
    .unwrap_err();
    assert_eq!(err.refusal(), "unverified-harness");
    assert!(matches!(err, OwnedDshTargetError::TrailingSeparator));
    for dotted in [
        format!("{}/.", link.display()),
        format!("{}/./engine-home-toctou", base.display()),
    ] {
        let err = super::validate_engine_home(Some(&base), euid, &dotted).unwrap_err();
        assert!(matches!(err, OwnedDshTargetError::NonNormalHome), "{err}");
    }
}

#[test]
fn retained_session_file_identity_requires_a_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
    for path in [dir.path(), &alias] {
        assert_eq!(
            super::file_identity(path),
            Err(DshStoreError::FileNotRegular)
        );
    }
}

#[test]
fn native_admission_with_a_sibling_root_plans_cold() {
    let world = NativeWorld::new();
    let (home, _) = world.plant("admission-sibling", &[(26, 100, 10, 0)]);
    let shim = dsh_version_shim(world.dir.path(), "dsh", RELEASE);
    let input = warm_input(&world.workdir, WORK, &home);

    let warm = world.plan(&shim, &input, Some(SESSION));
    assert_eq!(
        (warm.rejoining.as_deref(), warm.first_seq),
        (Some(SESSION), Some(26))
    );

    plant_v4_session(&home, RETAINED, "session-sibling", &[]);
    let cold = world.plan(&shim, &input, Some(SESSION));
    assert_eq!(cold.refusal, Some("unverified-harness"));
    assert_eq!(
        (cold.rejoining, cold.first_seq, cold.stream_mode),
        (None, None, None)
    );
    assert_eq!(&cold.command[1..4], ["--profile", "headless", "--patch"]);
    assert_eq!(cold.command.len(), 5);
    assert!(cold.root.starts_with(&cold.persistence_home));
    assert_ne!(cold.persistence_home, warm.persistence_home);
    let error = dsh_session_file_v4(&warm.root, SESSION).unwrap_err();
    assert_eq!(error, DshStoreError::MultipleNativeRoots);
    assert_eq!(
        error.to_string(),
        "dsh driver: the native retained root has more than one depth-zero session"
    );
}

#[test]
fn native_warm_launch_never_spawns_when_baseline_vanishes_or_mutates_before_spawn() {
    let world = NativeWorld::new();
    for (standing, label) in [
        (WORK, "vanished"),
        (BOXED, "appended"),
        (WORK, "inode"),
        (BOXED, "boxed-vanished"),
    ] {
        let (home, file) = world.plant(label, &[(26, 100, 10, 0)]);
        let marker = world.dir.path().join(format!("spawned-{label}.marker"));
        let shim = executable(
            world.dir.path(),
            &format!("dsh-prespawn-{label}"),
            &format!(
                "#!/bin/sh\ntouch '{}'\nif [ \"$1\" = \"--version\" ]; then echo '{RELEASE}'; fi\n",
                marker.display(),
            ),
        );
        let input = warm_input(&world.workdir, standing, &home);
        let launch = world.plan(&shim, &input, Some(SESSION));
        assert_eq!(launch.rejoining.as_deref(), Some(SESSION));
        // Planning already measured the release. From here the sentinel
        // records any subprocess, including the boxed composition probe.
        std::fs::remove_file(&marker).unwrap();
        match label {
            "appended" => append(&file, "{\"type\":\"assistant/message\",\"seq\":30}\n"),
            "inode" => {
                let replacement = file.with_extension("replacement");
                std::fs::copy(&file, &replacement).unwrap();
                std::fs::rename(replacement, &file).unwrap();
            }
            _ => std::fs::remove_file(&file).unwrap(),
        }
        let last = launch.engine_file.as_ref().unwrap().last_seq();
        assert_eq!(last, (label == "appended").then_some(30), "{label}");
        let err = invoke_native(
            launch,
            &mut |_| panic!("{label}: refused launch emitted a row"),
            &mut |_| {},
        )
        .err();
        assert!(!marker.exists(), "{label}: dsh was invoked");
        assert_eq!(
            err.map(|error| error.to_string()).as_deref(),
            Some("dsh driver: pre-spawn session baseline is missing, ambiguous, or drifted; refusing to spawn warm rejoin"),
            "{label}",
        );
    }
}

#[test]
fn boxed_rejoin_rechecks_the_baseline_after_composition() {
    let world = NativeWorld::new();
    let (home, file) = world.plant("boxed-probe", &[(26, 100, 10, 0)]);
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo '{RELEASE}'; exit 0; fi
if [ "$5" = "--dump-config" ]; then
  : > '{file}'
  cat <<'YAML'
- id: {policy}
  name: '@deepseek-ai/dsh-sandbox-policy'
  config:
    mode: workspace-write
- id: {hands}
  name: '{client}'
YAML
else
  touch '{spawned}'
fi
"#,
        file = file.display(),
        policy = crate::adapters::dsh_hands::SANDBOX_POLICY,
        hands = crate::adapters::dsh_hands::HANDS_ID,
        client = crate::adapters::dsh_hands::MCP_CLIENT,
        spawned = world.workdir.join("spawned").display(),
    );
    let shim = executable(world.dir.path(), "dsh-boxed-probe", &script);
    let launch = world.plan(
        &shim,
        &warm_input(&world.workdir, BOXED, &home),
        Some(SESSION),
    );
    let err = invoke_native(
        launch,
        &mut |_| panic!("refused launch emitted a row"),
        &mut |_| {},
    )
    .err()
    .unwrap();
    assert_eq!(err.to_string(), "dsh driver: pre-spawn session baseline is missing, ambiguous, or drifted; refusing to spawn warm rejoin");
    assert!(!world.workdir.join("spawned").exists());
    assert_eq!(std::fs::metadata(file).unwrap().len(), 0);
}

#[test]
fn settled_rejoin_rejects_a_contradictory_session_event() {
    let world = NativeWorld::new();
    let (mut watch, mut hold, file) = world.warm_watch();
    let mode = DshStreamMode::NativeJson(WORK);
    let mut meta = Map::new();
    let mut emit = |_: &Emitted| {};
    let offered = json!({"type": "session", "sessionId": SESSION});
    fold_dsh_stream_event(
        &Row::new(&offered, &[]),
        mode,
        &mut watch,
        &mut hold,
        &mut meta,
        &mut emit,
    );
    append(&file, "{\"type\":\"assistant/message\",\"seq\":30}\n");
    watch.settle(
        DshStreamLine::Event,
        &mut hold,
        &mut meta,
        &mut emit,
        &mut |obs| {
            assert_eq!(obs.disposition, DshDisposition::Confirmed);
        },
    );
    let matching = Ident::from_offered(SESSION);
    assert!(watch.named(&matching, SESSION, &mut hold, &mut emit));

    let other = "session-2";
    let conflicting = json!({"type": "session", "sessionId": other});
    fold_dsh_stream_event(
        &Row::new(&conflicting, &[]),
        mode,
        &mut watch,
        &mut hold,
        &mut meta,
        &mut emit,
    );
    assert_eq!(meta["session_id"], SESSION);
    assert!(!watch.named(&Ident::from_offered(other), other, &mut hold, &mut emit));
    assert!(watch.mismatched);
    assert!(!watch.named(&matching, SESSION, &mut hold, &mut emit));
    assert_eq!(hold.terminal(), LaunchTerminal::Mismatch);
    assert!(!watch.may_fold());
}

#[test]
fn refused_rejoin_keeps_its_disposition_after_later_session_events() {
    let world = NativeWorld::new();
    let (mut watch, mut hold, file) = world.warm_watch();
    let mut meta = Map::new();
    let mut emit = |_: &Emitted| panic!("refused rejoin published a row");
    let mut dispositions = Vec::new();
    let mut observe = |obs: &DshObservation| dispositions.push(obs.disposition);

    watch.unread(DshStreamLine::Malformed);
    append(&file, "{\"type\":\"user/message\",\"seq\":27}\n");
    for name in ["session-2", SESSION] {
        watch.named(&Ident::from_offered(name), name, &mut hold, &mut emit);
        watch.settle(
            DshStreamLine::Event,
            &mut hold,
            &mut meta,
            &mut emit,
            &mut observe,
        );
    }

    assert_eq!(dispositions, [DshDisposition::Refused; 2]);
    assert_eq!(hold.terminal(), LaunchTerminal::Unconfirmed);
    assert!(!watch.may_fold());
}

#[test]
fn live_sequence_below_baseline_is_refused() {
    let world = NativeWorld::new();
    for suffix in ["", "{"] {
        let (mut watch, mut hold, _) = world.warm_watch();
        let (_, file) = world.plant("watch", &[(25, 100, 10, 0)]);
        append(&file, suffix);
        watch.settle(
            DshStreamLine::Idle,
            &mut hold,
            &mut Map::new(),
            &mut |_| {},
            &mut |obs| {
                assert_eq!(
                    (obs.last_seq, obs.disposition),
                    (suffix.is_empty().then_some(25), DshDisposition::Refused)
                );
            },
        );
    }
}

#[test]
fn unusable_transcript_has_no_sequence() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DSH_TRANSCRIPT_V4);
    for bytes in ["", "{", "{\"type\":\"session\"}\n{ "] {
        std::fs::write(&path, bytes).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        assert!(read_sequence(file, 2).is_none(), "{bytes:?}");
    }
}

#[test]
fn native_pending_rejoin_waits_for_a_partial_row() {
    let world = NativeWorld::new();
    let (home, _) = world.plant("pending-append", &[(26, 100, 10, 0)]);
    let observed = world.dir.path().join("observed-partial");
    let script = format!(
        r#"
f="$root/--w--/session-1/session.v4.jsonl"
printf '{{"type":"user/message","seq":27' >> "$f"
printf '{{"type":"session","sessionId":"session-1"}}\n'
i=0
while [ ! -f '{observed}' ] && [ "$i" -lt 200 ]; do sleep 0.01; i=$((i + 1)); done
[ -f '{observed}' ] || exit 9
printf '}}\n' >> "$f"
"#,
        observed = observed.display(),
    );
    let shim = executable(world.dir.path(), "dsh-pending", &native_script(&script));
    let launch = world.plan(
        &shim,
        &warm_input(&world.workdir, WORK, &home),
        Some(SESSION),
    );
    let mut first = None;
    let inv = invoke_native(launch, &mut |_| {}, &mut |obs| {
        if first.is_none() {
            first = Some((obs.line, obs.last_seq, obs.disposition));
            std::fs::write(&observed, b"").unwrap();
        }
    })
    .unwrap();
    assert_eq!(
        first,
        Some((DshStreamLine::Event, None, DshDisposition::Pending))
    );
    assert_eq!((inv.exit_code, inv.launch), (0, LaunchTerminal::Resumed));
}

#[test]
fn native_warm_probe_keeps_its_answer_when_stopped_mid_append() {
    let world = NativeWorld::new();
    let (home, file) = world.plant("probe-append", &[(26, 100, 10, 0)]);
    let script = r#"
printf '{"type":"user/message","seq":27}\n' >> "$root/--w--/session-1/session.v4.jsonl"
printf '{"type":"session","sessionId":"session-1"}\n'
sleep 5
"#;
    let shim = executable(world.dir.path(), "dsh-probe-append", &native_script(script));
    let launch = world.plan(
        &shim,
        &warm_input(&world.workdir, WORK, &home),
        Some(SESSION),
    );
    let mut final_read = None;
    let inv = invoke_native_with_probe(launch, true, &mut |_| {}, &mut |obs| {
        match obs.line {
            DshStreamLine::Event if obs.disposition == DshDisposition::Confirmed => {
                // Hold an unfinished append in view before the driver can
                // fold the complete answer and stop the shim.
                append(
                    &file,
                    concat!(
                        "{\"type\":\"assistant/message\",\"seq\":28,\"data\":{\"usage\":{\"outputTokens\":42}}}\n",
                        "{\"type\":\"user/message\",\"seq\":29",
                    ),
                );
            }
            DshStreamLine::ProbeStopped => final_read = Some(obs.disposition),
            _ => {}
        }
    })
    .unwrap();
    assert_eq!(inv.launch, LaunchTerminal::Resumed);
    assert_eq!(final_read, Some(DshDisposition::Confirmed));
    let answer = inv.answer.unwrap();
    assert_eq!(answer["step"], "seat-turn");
    assert_eq!(answer["output_tokens"], 42);
}

#[test]
fn native_cold_probe_can_read_an_answer_after_the_child_exits() {
    let world = NativeWorld::new();
    let shim = executable(
        world.dir.path(),
        "dsh-cold-probe",
        &native_script(r#"printf '%s\n' '{"type":"session","sessionId":"session-1"}'"#),
    );
    let launch = world.plan(&shim, &native_input(&world.workdir, WORK), None);
    let file = plant_v4_session(&launch.root, "", SESSION, &[]);
    let command = launch.command.clone();
    let mut last_line = None;
    let mut reaped = false;
    let inv = invoke_dsh_launch_observed(
        launch,
        DshCommand::argv_only(command),
        &[],
        &mut ProbeAnswer::new(true),
        &mut |_| {},
        |child| {
            assert!(child.wait()?.success());
            if std::mem::replace(&mut reaped, true) {
                return Ok(Some(0));
            }
            // The complete answer is published on the tick after reaping.
            append(&file, "{\"type\":\"assistant/message\",\"seq\":1,\"data\":{\"usage\":{\"outputTokens\":42}}}\n");
            Ok(None)
        },
        &mut |obs| last_line = Some(obs.line),
    )
    .unwrap();
    assert_eq!(
        (inv.exit_code, inv.launch, last_line),
        (0, LaunchTerminal::Cold, Some(DshStreamLine::End))
    );
    assert_eq!(inv.answer.unwrap()["output_tokens"], 42);
}

#[test]
fn confirmed_rejoin_retracts_after_a_conflicting_session_event() {
    let world = NativeWorld::new();
    let (home, file) = world.plant("warm-conflict", &[(26, 100, 10, 0)]);
    let script = r#"
printf '{"type":"user/message","seq":27}\n' >> "$root/--w--/session-1/session.v4.jsonl"
printf '%s\n' '{"type":"session","sessionId":"session-1"}' '{"type":"session","sessionId":"session-2"}' '{"type":"session","sessionId":"session-2"}' '{"type":"session","sessionId":"session-1"}'
"#;
    let shim = executable(
        world.dir.path(),
        "dsh-warm-conflict",
        &native_script(script),
    );
    let launch = world.plan(
        &shim,
        &warm_input(&world.workdir, WORK, &home),
        Some(SESSION),
    );
    let mut observations = Vec::new();
    let mut rows = Vec::new();
    let inv = invoke_native_with_probe(launch, true, &mut |e| rows.push(e.row.clone()), &mut |obs| {
        if matches!(obs.line, DshStreamLine::Event | DshStreamLine::End) {
            observations.push((obs.line, obs.disposition));
            if observations.len() == 2 {
                append(&file, "{\"type\":\"assistant/message\",\"seq\":28,\"data\":{\"usage\":{\"outputTokens\":42}}}\n");
            }
        }
    })
    .unwrap();
    assert_eq!((inv.exit_code, inv.launch), (0, LaunchTerminal::Mismatch));
    assert_eq!(inv.session_meta["session_id"], SESSION);
    assert_eq!(inv.session_meta.get("output_tokens"), None);
    assert_eq!(inv.answer, None);
    assert_eq!(
        observations,
        [
            (DshStreamLine::Event, DshDisposition::Confirmed),
            (DshStreamLine::Event, DshDisposition::Mismatched),
            (DshStreamLine::Event, DshDisposition::Mismatched),
            (DshStreamLine::Event, DshDisposition::Mismatched),
            (DshStreamLine::End, DshDisposition::Mismatched),
        ]
    );
    let roots: Vec<_> = rows
        .iter()
        .filter_map(|row| row.get("root_session").map(|root| (&row["step"], root)))
        .collect();
    let published = json!({"kind": "dsh-session", "id": SESSION, "harness_version": RELEASE, "persistent": true});
    let mut retracted = published.clone();
    retracted["persistent"] = json!(false);
    assert_eq!(
        roots,
        [
            (&json!("harness-started"), &published),
            (&json!("root-retracted"), &retracted)
        ]
    );
}

// The observer releases the child only after confirmation, then acknowledges
// the precise snapshot that contains a partial row or a complete sibling.
fn late_store_case(
    sibling_depth: u32,
    finish_append: bool,
    record_root: bool,
) -> (crate::adapters::Invocation, Vec<Value>) {
    use crate::adapters::DshDisposition;
    let world = NativeWorld::new();
    let (home, file) = world.plant("late-store", &[(26, 100, 10, 0)]);
    let confirmed = world.dir.path().join("confirmed");
    let observed = world.dir.path().join("observed");
    let sibling = file
        .parent()
        .unwrap()
        .with_file_name("session-sibling")
        .join(DSH_TRANSCRIPT_V4);
    let late_write = format!(
        r#"
printf '{{"type":"step_end","step":2}}\n'
i=0
while [ ! -f '{confirmed}' ] && [ "$i" -lt 200 ]; do sleep 0.01; i=$((i + 1)); done
mkdir -p "$(dirname '{sibling}')"
printf '{{"type":"session","id":"session-sibling","delegationDepth":%s' '{depth}' > '{sibling}'
printf '{{"type":"user/message","seq":57' >> "$f"
printf '{{"type":"step_end","step":3}}\n'
i=0
while [ ! -f '{observed}' ] && [ "$i" -lt 200 ]; do sleep 0.01; i=$((i + 1)); done
{finish_append}
printf '}}\n' >> '{sibling}'
"#,
        finish_append = if finish_append {
            r#"printf '}\n' >> "$f""#
        } else {
            ""
        },
        confirmed = confirmed.display(),
        observed = observed.display(),
        sibling = sibling.display(),
        depth = sibling_depth,
    );
    let script = NATIVE_WARM_OK_SCRIPT.replace("f3=", &format!("{late_write}\nf3="));
    let shim = executable(world.dir.path(), "dsh-late-store", &native_script(&script));
    let mut launch = world.plan(
        &shim,
        &warm_input(&world.workdir, WORK, &home),
        Some(SESSION),
    );
    if !record_root {
        launch.observed = None;
    }
    let mut rows = Vec::new();
    let inv = invoke_native(launch, &mut |e| rows.push(e.row.clone()), &mut |obs| {
        if obs.disposition == DshDisposition::Confirmed && !confirmed.exists() {
            std::fs::write(&confirmed, b"").unwrap();
        }
        if sibling.exists() && std::fs::read_to_string(&file).unwrap().ends_with("57") {
            std::fs::write(&observed, b"").unwrap();
        }
    })
    .unwrap();
    assert!(confirmed.exists(), "child waited for live confirmation");
    assert!(
        observed.exists(),
        "child waited for the driver to observe the partial store"
    );
    (inv, rows)
}

#[test]
fn native_warm_rejoin_lets_partial_live_rows_finish_before_exit_census() {
    use crate::adapters::LaunchTerminal;
    let (inv, rows) = late_store_case(1, true, true);
    assert_eq!(inv.launch, LaunchTerminal::Resumed);
    assert_eq!(inv.session_meta["output_tokens"], 623);
    assert_eq!(rows.last().unwrap()["step"], "seat-turn");
}

#[test]
fn native_warm_rejoin_retracts_a_partial_row_at_normal_exit() {
    let (inv, rows) = late_store_case(1, false, true);
    assert_eq!((inv.exit_code, inv.launch), (0, LaunchTerminal::Mismatch));
    assert_eq!(rows.last().unwrap()["step"], "root-retracted");

    let (inv, rows) = late_store_case(1, false, false);
    assert_eq!(inv.launch, LaunchTerminal::Mismatch);
    assert_eq!(rows.iter().find_map(|r| r.get("root_session")), None);
}

#[test]
fn native_warm_rejoin_refuses_sibling_root_created_after_confirmation() {
    use crate::adapters::LaunchTerminal;
    let (inv, rows) = late_store_case(0, true, true);
    assert_eq!(inv.launch, LaunchTerminal::Mismatch);
    let retracted = rows.last().unwrap();
    assert_eq!(retracted["step"], "root-retracted");
    assert_eq!(
        retracted["root_session"],
        json!({"kind": "dsh-session", "id": SESSION, "harness_version": RELEASE, "persistent": false}),
    );
}

#[test]
fn native_cold_visit_refuses_sibling_and_folds_only_the_named_root() {
    use crate::adapters::LaunchTerminal;
    let world = NativeWorld::new();
    for depth in [1, 0] {
        let shim = dsh_version_shim(world.dir.path(), "dsh-cold-version", RELEASE);
        let launch = world.plan(&shim, &native_input(&world.workdir, WORK), None);
        let sibling = plant_v4_session(&launch.root, "", "session-0", &[(10, 500, 300, 0)]);
        let body = std::fs::read_to_string(&sibling).unwrap().replace(
            "\"delegationDepth\":0",
            &format!("\"delegationDepth\":{depth}"),
        );
        std::fs::write(&sibling, body).unwrap();
        plant_v4_session(&launch.root, "", SESSION, &[(10, 100, 20, 0)]);
        let shim = executable(
            world.dir.path(),
            "dsh-cold-session",
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"session\",\"sessionId\":\"session-1\"}'\n",
        );
        let mut launch = launch;
        launch.command[0] = shim.to_str().unwrap().into();
        let mut rows = Vec::new();
        let inv = invoke_native(launch, &mut |e| rows.push(e.row.clone()), &mut |_| {}).unwrap();
        let persistent_root = rows.iter().find_map(|r| r.get("root_session"));
        if depth == 0 {
            assert_eq!(inv.launch, LaunchTerminal::Mismatch);
            assert_eq!(
                (persistent_root, inv.session_meta.get("output_tokens")),
                (None, None)
            );
        } else {
            assert_eq!(inv.launch, LaunchTerminal::Cold);
            assert_eq!(inv.session_meta["output_tokens"], 20);
            assert_eq!(persistent_root.unwrap()["id"], SESSION);
        }
    }
}

#[test]
fn native_cold_success_requires_the_named_depth_zero_root() {
    let world = NativeWorld::new();
    let shim = executable(
        world.dir.path(),
        "dsh-cold-unverified",
        &native_script(
            r#"printf '%s\n' '{"type":"session","sessionId":""}' '{"type":"session","sessionId":"session-1"}'"#,
        ),
    );
    for stored in [None, Some("session-2")] {
        let launch = world.plan(&shim, &native_input(&world.workdir, WORK), None);
        if let Some(id) = stored {
            plant_v4_session(&launch.root, "", id, &[]);
        }
        let mut rows = Vec::new();
        let inv = invoke_native(launch, &mut |e| rows.push(e.row.clone()), &mut |_| {}).unwrap();
        assert_eq!((inv.exit_code, inv.launch), (0, LaunchTerminal::Mismatch));
        assert_eq!(inv.session_meta["session_id"], SESSION);
        assert_eq!(rows.iter().find_map(|r| r.get("root_session")), None);
    }
}

#[test]
fn native_cold_probe_refuses_contradictory_session_events() {
    let world = NativeWorld::new();
    let shim = executable(
        world.dir.path(),
        "dsh-cold-contradiction",
        &native_script(
            r#"printf '%s\n' '{"type":"session","sessionId":"session-1"}' '{"type":"session","sessionId":"session-2"}'"#,
        ),
    );
    let launch = world.plan(&shim, &native_input(&world.workdir, WORK), None);
    let root = launch.root.clone();
    let mut events = 0;
    let mut rows = Vec::new();
    let inv = invoke_native_with_probe(
        launch,
        true,
        &mut |e| rows.push(e.row.clone()),
        &mut |obs| {
            if obs.line == DshStreamLine::Event {
                events += 1;
                // Make the answer available as soon as the contradictory name is read.
                if events == 2 {
                    plant_v4_session(&root, "", SESSION, &[(10, 100, 20, 0)]);
                }
            }
        },
    )
    .unwrap();
    assert_eq!(events, 2);
    assert_eq!(inv.answer, None);
    assert_eq!(inv.launch, LaunchTerminal::Mismatch);
    assert_eq!(inv.session_meta["session_id"], SESSION);
    assert_eq!(inv.session_meta.get("output_tokens"), None);
    assert_eq!(rows.iter().find_map(|r| r.get("root_session")), None);
}

#[test]
fn native_cold_exit_without_a_flushed_root_keeps_the_exit_code() {
    let world = NativeWorld::new();
    let script = r#"
d="$root/--w--/session-1"
mkdir -p "$d"
printf '{"type":"session"' > "$d/session.v4.jsonl"
printf '{"type":"session","sessionId":"session-1"}\n'
exit 7
"#;
    let shim = executable(world.dir.path(), "dsh-cold-crash", &native_script(script));
    let launch = world.plan(&shim, &native_input(&world.workdir, WORK), None);
    let mut rows = Vec::new();
    let inv = invoke_native(launch, &mut |e| rows.push(e.row.clone()), &mut |_| {}).unwrap();
    assert_eq!((inv.exit_code, inv.launch), (7, LaunchTerminal::Cold));
    assert_eq!(rows.iter().find_map(|r| r.get("root_session")), None);
}

#[test]
fn dsh_fold_targets_offered_session_and_skips_missing_seq_on_warm_visit() {
    use crate::adapters::row::Ident;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("seat");
    let sib_dir = root.join("--a-old--/session-0");
    make_dir_0700(&sib_dir);
    std::fs::write(
        sib_dir.join(DSH_TRANSCRIPT_V4),
        concat!(
            "{\"type\":\"session\",\"version\":4,\"id\":\"session-0\",\"delegationDepth\":0}\n",
            "{\"type\":\"assistant/message\",\"seq\":100,\"data\":{\"message\":{\"source\":{\"model\":\"deepseek-flash\"}},\"usage\":{\"inputTokens\":999,\"outputTokens\":777,\"cacheReadTokens\":0}}}\n"
        ),
    )
    .unwrap();

    plant_v4_session(dir.path(), "seat", "session-1", &[(26, 100, 10, 0)]);
    let offered = root.join("--w--/session-1/session.v4.jsonl");
    let mut off_body = std::fs::read_to_string(&offered).unwrap();
    off_body.push_str(
        "{\"type\":\"assistant/message\",\"data\":{\"message\":{\"source\":{\"model\":\"deepseek-flash\"}},\"usage\":{\"inputTokens\":500,\"outputTokens\":555,\"cacheReadTokens\":0}}}\n",
    );
    off_body.push_str(
        "{\"type\":\"assistant/message\",\"seq\":48,\"data\":{\"message\":{\"source\":{\"model\":\"deepseek-flash\"}},\"usage\":{\"inputTokens\":100,\"outputTokens\":42,\"cacheReadTokens\":0}}}\n",
    );
    std::fs::write(&offered, off_body).unwrap();

    let mut tail = crate::adapters::DshTail::default();
    let mut turns = 0u64;
    let mut meta = serde_json::Map::new();
    let mut probe = ProbeAnswer::new(false);
    crate::adapters::DshFold::new(
        &mut tail,
        &root,
        Some(26),
        &mut turns,
        &mut meta,
        &[],
        &mut probe,
    )
    .targeting(Some(&Ident::from_offered("session-1")), None)
    .drain(&mut |_| {});
    assert_eq!(turns, 1, "only offered session seq>26 row folds");
    assert_eq!(meta["output_tokens"], 42);
    assert_eq!(meta["input_tokens"], 100);

    let missing = Ident::from_offered("session-missing");
    assert!(crate::adapters::find_dsh_transcript(&root, Some(&missing)).is_none());
    let mut tail2 = crate::adapters::DshTail::default();
    let mut turns2 = 0u64;
    let mut meta2 = serde_json::Map::new();
    let mut probe2 = ProbeAnswer::new(false);
    crate::adapters::DshFold::new(
        &mut tail2,
        &root,
        Some(26),
        &mut turns2,
        &mut meta2,
        &[],
        &mut probe2,
    )
    .targeting(Some(&missing), None)
    .drain(&mut |_| {});
    assert_eq!(turns2, 0);
    assert!(meta2.get("output_tokens").is_none());
}

#[test]
fn unlisted_standing_declines_before_resume_version_probe() {
    let world = NativeWorld::new();
    let dir = &world.dir;
    let workdir = &world.workdir;
    let log = dir.path().join("version-probes.log");
    let shim = executable(
        dir.path(),
        "dsh-probe-sentinel",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo probe >> '{}'; echo '0.2.2-rc.5'; exit 0; fi\nexit 0\n",
            log.display()
        ),
    );
    let model_pin = model_pin();

    let unlisted_unboxed = json!({
        "workdir": workdir,
        "boundary": "container",
        "hands": "none",
        SERVING_INPUTS: sealed_serving(None, true),
        "resume_context": {
            "assessment": native_assessment("headless-work", "0.2.2-rc.5", "not applicable", "none"),
            "originating_harness_version": "0.2.2-rc.5",
            "originating_boundary": "not applicable",
        }
    });
    let launch = dsh_launch_with(
        shim.to_str().unwrap(),
        &model_pin,
        workdir.to_str().unwrap(),
        Some("session-1"),
        &unlisted_unboxed,
        |_| panic!("no composite"),
    )
    .unwrap();
    assert_eq!(launch.refusal, Some("restrictions-unavailable"));
    assert!(launch.stream_mode.is_none());
    assert!(launch.observed.is_none());
    assert!(
        !log.exists(),
        "unlisted unboxed standing must run 0 --version probes"
    );

    let unlisted_boxed = json!({
        "workdir": workdir,
        "boundary": "container",
        "hands": "boxed",
        ACCESS: "writes",
        ARTIFACT_ROOT: dir.path().join("artifacts"),
        SEALED_REACH: serde_json::to_value(reach()).unwrap(),
        SERVING_INPUTS: sealed_serving(Some(SealedBoundary::Container), true),
        "resume_context": {
            "assessment": native_assessment("headless-boxed", "0.2.2-rc.5", "namespace", "boxed"),
            "originating_harness_version": "0.2.2-rc.5",
            "originating_boundary": "namespace",
        }
    });
    let launch_b = dsh_launch_with_gate(
        shim.to_str().unwrap(),
        &model_pin,
        workdir.to_str().unwrap(),
        Some("session-1"),
        &unlisted_boxed,
        |_| panic!("no composite"),
        |input, isolation, has_hands| {
            assert!(
                !log.exists(),
                "boxed release was probed before the resume gate"
            );
            pre_version_gate(input, isolation, has_hands)
        },
    )
    .unwrap();
    assert_eq!(launch_b.refusal, Some("restrictions-unavailable"));
    assert!(launch_b.stream_mode.is_none());
    assert!(launch_b.observed.is_none());
    let probes = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        probes.lines().count(),
        1,
        "only cold boxed release probe runs; 0 resume probes"
    );
}

fn qualify_native_case(
    shim: &Path,
    input: &Value,
    standing: DshRejoinStanding,
    model: Option<&str>,
    route_overlay: Option<&[u8]>,
) -> super::QualifiedLaunch {
    let runner = Selection::Runner(None);
    let engine_both = DshIsolation::Engine {
        rejoins_boxed: true,
        rejoins_work: true,
    };
    let gate = ResumeGate::exact("0.2.2-rc.5");
    let ctx = QualifyContext {
        version: &VersionProbeTarget::in_workdir(shim.to_str().unwrap(), ""),
        bindings: &[],
        home: shim.parent().unwrap(),
        session: Some(SESSION),
        input,
        isolation: engine_both,
        selection: &runner,
        model,
        route_overlay,
    };
    qualify_launch(&ctx, Some(standing), &gate, |_| panic!("no composite"))
}

#[test]
fn native_qualification_refuses_cross_standing_rejoin() {
    let dir = tempfile::tempdir().unwrap();
    let shim = dsh_version_shim(dir.path(), "dsh-ok", "0.2.2-rc.5");
    for (standing, orig_boundary, label) in [
        (
            DshRejoinStanding::HeadlessWork,
            Some("namespace"),
            "boxed->unboxed",
        ),
        (
            DshRejoinStanding::HeadlessBoxedNamespace,
            Some("not applicable"),
            "unboxed->boxed",
        ),
        (
            DshRejoinStanding::HeadlessWork,
            None,
            "missing originating_boundary",
        ),
        (
            DshRejoinStanding::HeadlessWork,
            Some("unknown-boundary"),
            "unknown originating_boundary",
        ),
    ] {
        let mut input = native_input(dir.path(), standing);
        let rc = &mut input["resume_context"];
        rc["originating_harness_version"] = json!(RELEASE);
        if let Some(b) = orig_boundary {
            rc["originating_boundary"] = json!(b);
        }
        let q = qualify_native_case(&shim, &input, standing, Some("deepseek-flash"), None);
        assert_eq!(
            (q.mode, q.refusal),
            (None, Some("restrictions-unavailable")),
            "{label}"
        );
    }
}

#[test]
fn native_qualification_enforces_measured_route_scope() {
    use DshRejoinStanding::{HeadlessBoxedNamespace as Boxed, HeadlessWork as Work};
    let dir = tempfile::tempdir().unwrap();
    let shim = dsh_version_shim(dir.path(), "dsh-ok", "0.2.2-rc.5");
    let modified = std::str::from_utf8(MEASURED_DASHSCOPE)
        .unwrap()
        .lines()
        .map(|line| {
            if line.trim_start().starts_with("baseURL:") {
                "        baseURL: https://unmeasured.example/v1"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let model = "dashscope/qwen4-max";
    crate::adapters::route_overlay::validate(MEASURED_DASHSCOPE, model).unwrap();
    crate::adapters::route_overlay::validate(modified.as_bytes(), model).unwrap();
    let unverified = Some("unverified-harness");
    let unavailable = Some("restrictions-unavailable");
    let cases = [
        (Work, Some("deepseek-flash"), None, None),
        (
            Work,
            Some("dashscope/qwen4-max"),
            Some(MEASURED_DASHSCOPE),
            None,
        ),
        (
            Work,
            Some("dashscope/qwen4-max"),
            Some(modified.as_bytes()),
            unverified,
        ),
        (Work, Some("dashscope/qwen4-max"), None, unverified),
        (Work, Some("deepseek-official/deepseek-flash"), None, None),
        (Work, None, None, unverified),
        (Work, Some("deepseek-v4-pro"), None, unverified),
        (
            Work,
            Some("deepseek-flash"),
            Some(MEASURED_DASHSCOPE),
            unverified,
        ),
        (
            Work,
            Some("dashscope/qwen3.8-flash"),
            Some(MEASURED_DASHSCOPE),
            unverified,
        ),
        (Work, Some("spark/qwen3.8-flash"), None, unavailable),
        (
            Work,
            Some("spark-glm/GLM-5.3-Flash-EXL3"),
            None,
            unavailable,
        ),
        (Work, Some("meta/meta/muse-spark-1.3"), None, unavailable),
        (
            Work,
            Some("meta-contributor/meta/muse-spark-1.3-contributor"),
            None,
            unavailable,
        ),
        (Boxed, Some("deepseek-flash"), None, None),
        (
            Boxed,
            Some("dashscope/qwen4-max"),
            Some(MEASURED_DASHSCOPE),
            unavailable,
        ),
        (
            Boxed,
            Some("spark-glm/GLM-5.3-Flash-EXL3"),
            None,
            unavailable,
        ),
    ];
    for (standing, model, route_overlay, refusal) in cases {
        let input = warm_input(dir.path(), standing, dir.path());
        let q = qualify_native_case(&shim, &input, standing, model, route_overlay);
        let mode = refusal
            .is_none()
            .then_some(DshStreamMode::NativeJson(standing));
        assert_eq!(
            (q.mode, q.refusal),
            (mode, refusal),
            "{standing:?} {model:?}"
        );
    }
}

#[test]
fn native_warm_visit_cleans_up_empty_scratch_home_while_retaining_originating_home() {
    let world = NativeWorld::new();
    let (home, retained) = world.plant("origin", &[(26, 100, 10, 0)]);
    let shim = executable(
        world.dir.path(),
        "dsh-warm-cleanup",
        &native_script(NATIVE_WARM_OK_SCRIPT),
    );
    let launch = world.plan(
        &shim,
        &warm_input(&world.workdir, WORK, &home),
        Some(SESSION),
    );
    let scratch_home = launch.home.path().to_path_buf();
    assert_ne!(scratch_home, launch.persistence_home);
    assert!(scratch_home.is_dir());

    let inv = invoke_native(launch, &mut |_| {}, &mut |_| {}).unwrap();
    assert_eq!(inv.launch, crate::adapters::LaunchTerminal::Resumed);
    assert!(
        !scratch_home.exists(),
        "warm visit must clean up its scratch home"
    );
    assert!(
        retained.is_file(),
        "the originating home retains its transcript"
    );
}
