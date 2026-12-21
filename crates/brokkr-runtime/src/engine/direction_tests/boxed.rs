//! Boxed engine-level direction-route checks on Linux (design DD12, DD15;
//! task 6.5). Each case drives `Engine::drive` with an actual namespace
//! seat, observes the typed refusal, its settled journal and replay, and
//! requires boundary evidence in CI where the namespace is unavailable.

use std::path::{Path, PathBuf};
use std::process::Command;

use brokkr_core::realms::Boundary;
use brokkr_hands::hands::corpus::{Fixture, Layout, Route};

use super::{driver, single_body};
use crate::bundle::{GateAssessment, SeatBody, WorkSite};
use crate::engine::arm_refusal_tests::engine_for_fixture;
use crate::engine::Engine;

fn namespace_bwrap() -> Option<PathBuf> {
    let probe = brokkr_hands::hands::require_bwrap().ok().filter(|bwrap| {
        Command::new(bwrap)
            .args(["--ro-bind", "/", "/", "--", "true"])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    });
    let found = probe.filter(|_| std::env::var_os(brokkr_hands::hands::HANDS_BOX_ENV).is_none());
    if found.is_none() {
        brokkr_hands::hands::skip_boundary_proof(
            brokkr_hands::hands::boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
    }
    found
}

fn brokkr_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.parent()?.join("brokkr");
    candidate.is_file().then_some(candidate)
}

fn boxed_ready() -> Option<PathBuf> {
    namespace_bwrap()?;
    let found = brokkr_binary();
    if found.is_none() {
        brokkr_hands::hands::skip_boundary_proof(
            brokkr_hands::hands::boundary_evidence_required(),
            "the brokkr binary is not built beside the runtime test executable",
        );
    }
    found
}

fn boxed_body(brokkr: &Path, script: &str, marker: &Path) -> SeatBody {
    let mut base = driver(&serde_json::json!({"result": "complete"}));
    base[2] = format!(
        "set -e\n{}\ntouch '{}'\n{}",
        script,
        marker.display(),
        base[2]
    );
    let command = vec![
        brokkr.display().to_string(),
        "driver".into(),
        "exec".into(),
        "--".into(),
        "sh".into(),
        "-c".into(),
        base[2].clone(),
    ];
    single_body(command)
}

fn boxed_engine(
    fixture: &Fixture,
    brokkr: &Path,
    script: &str,
) -> (tempfile::TempDir, tempfile::TempDir, Engine) {
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let body = boxed_body(brokkr, script, &marker);
    let (dir, mut engine) = engine_for_fixture(
        fixture,
        Boundary::Namespace,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body,
    );
    engine.bundle.executable = crate::argv::Executable(Some(brokkr.to_path_buf()));
    let spec = brokkr_hands::hands::HandsSpec::default();
    crate::engine::tests::set_site_hands(&mut engine.bundle, "work", spec.clone());
    let home = fixture.root.join("home");
    let _ = std::fs::set_permissions(
        fixture.root.as_path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    );
    let _ = std::fs::set_permissions(
        home.as_path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    );
    engine.sealed_for(&home, &spec);
    (probe, dir, engine)
}

fn drive_parked(engine: &mut Engine) -> (Vec<brokkr_core::EventEnvelope>, serde_json::Value) {
    let run = engine.drive().unwrap().state.run;
    assert_eq!(
        run.park_reason(),
        Some(&brokkr_core::fold::ParkReason::GateChangedTree)
    );
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == brokkr_core::envelope::EventType::RunParked)
        .map(|event| event.payload.clone())
        .expect("a refused close parks the run");
    (events, parked)
}

fn canonical(path: &Path) -> String {
    maybe_canonical(path).display().to_string()
}

fn maybe_canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[test]
fn boxed_seat_external_mods_repoint_settles_and_replays() {
    let Some(brokkr) = boxed_ready() else {
        return;
    };
    let fixture = Layout::Route(Route::ExternalMods).build();
    let mods = fixture.repo.join("mods");
    let (probe, dir, mut engine) = boxed_engine(
        &fixture,
        &brokkr,
        "test -L mods\nrm mods\nln -s ../new mods\n",
    );
    let (events, parked) = drive_parked(&mut engine);
    assert!(probe.path().join("ran").exists(), "the boxed body settled");
    assert_eq!(std::fs::read_link(&mods).unwrap(), PathBuf::from("../new"));
    assert_eq!(
        parked["evidence"],
        serde_json::json!({"direction_changed": canonical(&mods)})
    );
    assert_eq!(
        events
            .iter()
            .filter(
                |event| event.event_type == brokkr_core::envelope::EventType::EffectIndeterminate
            )
            .count(),
        1
    );
    let before = engine.store.load(&engine.run_id).unwrap().len();
    let replay = engine.drive().unwrap();
    assert_eq!(
        replay.state.run.park_reason(),
        Some(&brokkr_core::fold::ParkReason::GateChangedTree)
    );
    assert_eq!(engine.store.load(&engine.run_id).unwrap().len(), before);
    drop(dir);
}

#[test]
fn boxed_seat_held_include_edit_settles_and_replays() {
    let Some(brokkr) = boxed_ready() else {
        return;
    };
    use brokkr_hands::hands::corpus::{Held, Route as CorpusRoute};
    for (held, path) in [
        (Held::Lib, "lib"),
        (Held::Vendor, "vendor/lib"),
        (Held::LinkedVendor, "vendor/lib"),
    ] {
        let fixture = Layout::Route(CorpusRoute::Held {
            module: held,
            hook: false,
        })
        .build();
        let include = fixture.repo.join("tools/x.cfg");
        let store = fixture.repo.join(".git/modules").join(path);
        let (probe, dir, mut engine) = boxed_engine(
            &fixture,
            &brokkr,
            "test -f tools/x.cfg\nprintf '[fixture]\\n\\tobservation = boxed-seat\\n' > tools/x.cfg\n",
        );
        let (events, parked) = drive_parked(&mut engine);
        assert!(
            probe.path().join("ran").exists(),
            "{held:?}: did not settle"
        );
        assert_eq!(
            std::fs::read(&include).unwrap(),
            b"[fixture]\n\tobservation = boxed-seat\n"
        );
        assert_eq!(
            parked["evidence"],
            serde_json::json!({"direction_changed": canonical(&include)})
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_type
                    == brokkr_core::envelope::EventType::EffectIndeterminate)
                .count(),
            1
        );
        let replay = engine.drive().unwrap();
        assert_eq!(
            replay.state.run.park_reason(),
            Some(&brokkr_core::fold::ParkReason::GateChangedTree)
        );
        assert_eq!(
            fixture
                .run(
                    &fixture.repo,
                    &[
                        "config",
                        "--file",
                        store.join("config").to_str().unwrap(),
                        "--includes",
                        "--get",
                        "fixture.observation",
                    ],
                )
                .trim(),
            "boxed-seat"
        );
        drop(dir);
    }
}

#[test]
fn boxed_seat_untouched_control_observes_build_and_body_launches() {
    let Some(brokkr) = boxed_ready() else {
        return;
    };
    let fixture = Layout::Route(Route::Include(
        brokkr_hands::hands::corpus::Include::TrackedInclude,
    ))
    .build();
    let (probe, dir, mut engine) = boxed_engine(
        &fixture,
        &brokkr,
        "printf '[fixture]\\n\\tobservation = clean\\n' > unrelated.txt\n",
    );
    let (end, attempts) = brokkr_hands::hands::with_launch_attempts(|| engine.drive().unwrap());
    assert_eq!(
        end.state.run.status(),
        brokkr_core::fold::Status::Completed,
        "{end:?}"
    );
    assert!(probe.path().join("ran").exists(), "the boxed body settled");
    assert!(
        attempts.iter().any(|attempt| {
            attempt
                .argv
                .iter()
                .any(|arg| arg == std::ffi::OsStr::new("config"))
        }),
        "the arm's Git questions were attempted: {attempts:?}"
    );
    assert_eq!(
        std::fs::read(fixture.repo.join("unrelated.txt")).unwrap(),
        b"[fixture]\n\tobservation = clean\n"
    );
    drop(dir);
}
