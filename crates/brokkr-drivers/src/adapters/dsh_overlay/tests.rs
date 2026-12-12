use serde_json::json;

use super::*;
use crate::adapters::{
    dsh_launch_command, dsh_launch_with, invoke_dsh_launch,
    spawn::Unstarted,
    tests::{dsh_test_home, engine_input, sealed_pair, Seal},
};
use crate::fixtures_tests::{dsh_plan::plan, OFF_ROW};

/// The seat overlay with Brokkr's sandbox rows: a linked worktree's scoped
/// runner (decision 0054) or a boxed seat's hands rows (#896). It is one
/// patch file because `--patch` is the launcher's only override channel.
pub(in crate::adapters) fn dsh_seat_overlay_with(
    model: Option<&str>,
    effort: Option<&str>,
    root: &std::path::Path,
    route: Option<&[u8]>,
    sandbox: Option<&str>,
) -> Result<DshSeatOverlay, String> {
    dsh_seat_overlay_in(model, effort, root, route, sandbox, create_patch)
}

fn create_patch() -> std::io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new()
        .prefix("brokkr-dsh-seat-")
        .suffix(".yml")
        .tempfile()
}

// Test-only observation that `dsh_seat_overlay_in` was entered, so a
// refusing planner path can prove that staging never happened: an error
// or an absent retained directory does not establish that fact (task
// 8.10; answer U's R3). The planner is synchronous and the counter is
// thread-local, so parallel tests never observe one another's staging;
// a process-global counter would.
thread_local! {
    static DSH_STAGING_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(in crate::adapters) fn dsh_staging_calls() -> usize {
    DSH_STAGING_CALLS.with(std::cell::Cell::get)
}

pub(in crate::adapters) fn reset_dsh_staging_calls() {
    DSH_STAGING_CALLS.with(|calls| calls.set(0));
}

/// The seat overlay over an injected file, so the ways staging can fail
/// are reachable from a test without a full disk. The injected creator
/// stages the patch; the settings document, when one is needed, is
/// staged beside it under its own prefix. Every row after the model's
/// is composed first and written once, so the one way the write can
/// fail is the one way a test can make it fail.
///
/// The validated route rows, when the seat carries one, are folded AHEAD
/// of the transcript, model and settings rows, so the launcher receives
/// exactly one `--patch` and Brokkr's own rows apply last (AS3; design D6
/// mechanism 1). The route bytes are already grammar-checked and their
/// provenance is the bound manifest digest the bundle digest covers.
pub(in crate::adapters) fn dsh_seat_overlay_in(
    model: Option<&str>,
    effort: Option<&str>,
    root: &std::path::Path,
    route: Option<&[u8]>,
    sandbox: Option<&str>,
    create: impl FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
) -> Result<DshSeatOverlay, String> {
    stage(
        SeatPatch {
            model,
            effort,
            root,
            route,
            sandbox,
            web: None,
        },
        &std::env::temp_dir(),
        create,
    )
}

pub(super) fn note_staging() {
    DSH_STAGING_CALLS.with(|calls| calls.set(calls.get() + 1));
}

#[test]
fn the_staged_dsh_web_row_answers_for_both_tools() {
    let (_env, _dir, root) = dsh_test_home();
    let workdir = root.to_str().unwrap();
    let bin = "/nonexistent/dsh";
    for (fetch, search, expected) in [
        (false, false, OFF_ROW),
        (
            true,
            false,
            "- id: tool-web\n  config:\n    fetch: true\n    search: false\n",
        ),
        (
            false,
            true,
            "- id: tool-web\n  config:\n    fetch: false\n    search: true\n",
        ),
        (
            true,
            true,
            "- id: tool-web\n  config:\n    fetch: true\n    search: true\n",
        ),
    ] {
        let input = engine_input(json!({"workdir": workdir}), plan(fetch, search), &[], 0);
        let input = sealed_pair(input, &[], Seal::authored(0));
        let launch = dsh_launch_with(bin, &[], workdir, None, &input, |_| {
            panic!("a cold launch with resume disabled never probes the composite")
        })
        .unwrap();
        let command = dsh_launch_command(bin, &launch, &[], "prompt", workdir, &input).unwrap();
        let expected_patch = dsh_transcript_row(&launch.root).unwrap() + expected;
        assert_eq!(
            std::fs::read_to_string(&command[4]).unwrap(),
            expected_patch
        );
    }
}

/// An absent executable still goes through staging and drops the real
/// patch and settings on spawn failure. Inspect the launch's own files,
/// which a child shim cannot record in this case.
#[test]
fn dsh_overlay_staging_is_observed_without_any_child_execution() {
    let (_env, _dir, root) = dsh_test_home();
    let workdir = root.to_str().unwrap();
    let absent = root.join("missing-dsh");
    let extra = [
        "--model",
        "deepseek/deepseek-v4-flash",
        "--effort",
        "medium",
    ]
    .map(str::to_owned);
    let input = json!({"workdir": root});
    let launch = dsh_launch_with(
        absent.to_str().unwrap(),
        &extra,
        workdir,
        None,
        &input,
        |_| panic!("a cold launch with resume disabled never probes the composite"),
    )
    .unwrap();
    let patch = launch.overlay.path().to_path_buf();
    let settings = launch
        .overlay
        .settings
        .as_ref()
        .unwrap()
        .path()
        .to_path_buf();
    let host_tmp = Path::new("/tmp").canonicalize().unwrap();
    for path in [&patch, &settings] {
        assert_eq!(path.parent(), Some(host_tmp.as_path()));
        assert!(path.is_file(), "{} was staged", path.display());
    }

    let problem = invoke_dsh_launch(launch, "prompt", workdir, &[], &mut |_| {}, |_| {
        panic!("a missing executable cannot reach wait")
    })
    .err()
    .expect("the absent executable fails to spawn");
    assert_eq!(
        problem,
        Unstarted::Spawn(rustix::io::Errno::NOENT.into()).to_string()
    );
    for path in [patch, settings] {
        assert_eq!(
            std::fs::symlink_metadata(&path).unwrap_err().kind(),
            std::io::ErrorKind::NotFound,
            "{} was removed after failed spawn",
            path.display()
        );
    }
}

#[test]
fn boxed_dsh_keeps_web_disabled() {
    use crate::adapters::dsh_hands::{Mode, Release};
    use crate::native_controls::{compose_launch, managed};

    let sandbox = Selection::Hands {
        rows: String::new(),
        mode: Mode::ReadOnly,
        release: Release::V0_2_1,
        observed: String::new(),
    };
    let web = |fetch| {
        let controls = managed(&json!({"native_controls": plan(fetch, false)}))
            .unwrap()
            .unwrap();
        compose_launch("dsh", &[], &[], &controls)
            .unwrap()
            .1
            .unwrap()
    };
    assert_eq!(web_for(web(false), &sandbox), Ok(None));
    assert_eq!(web_for(web(true), &sandbox), Err(StageRefusal::Boxed));
}

#[test]
fn dsh_refuses_staging_when_a_seat_can_reach_the_host_temp_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let input = json!({"scratch_dir": "/tmp"});
    let argv = crate::adapters::dsh_argv(&[], &input, false).unwrap();
    assert!(matches!(
        stage_launch(&argv, root, None, &Selection::Runner(None), (root.to_str().unwrap(), &input)),
        Err(StageRefusal::Write(words))
            if words == "the host temporary directory is inside the seat's paths"
    ));
}
