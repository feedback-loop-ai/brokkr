use serde_json::json;

use super::*;
use crate::adapters::{
    dsh_launch_command, dsh_launch_with, invoke_dsh_launch,
    spawn::Unstarted,
    tests::{dsh_test_home, engine_input, sealed_pair, Seal},
};
use crate::fixtures_tests::{dsh_plan::plan, OFF_ROW};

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
