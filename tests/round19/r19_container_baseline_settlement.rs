//! Round-19 container boundary settlement baseline (task 7.7, 1.2). Compiled
//! against `d089a694b3` inside `engine::tests` as
//! `r19_container_baseline_settlement`; prints `R19-CASE id=container_baseline_settlement`.
//!
//! The work site carries hands under the container boundary, so the engine
//! composes `brokkr hands exec --boundary container` around the seat. The
//! `brokkr` it composes is the one `scripts/direction-ci.sh` builds from the
//! same export, beside this test's executable.

use super::*;
use brokkr_hands::hands::{ContainerProfile, HandsSpec};
use std::path::Path;
use std::time::Duration;

fn brokkr_binary() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap();
    let brokkr = exe.parent().unwrap().parent().unwrap().join("brokkr");
    assert!(
        brokkr.is_file(),
        "build brokkr-cli into this target directory first: no {}",
        brokkr.display()
    );
    brokkr
}

fn commit_fixture(repo: &Path, home: &Path) {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(repo)
            .env("HOME", home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "Fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q", "--template=", "-b", "main"]);
    std::fs::write(repo.join("src-one"), "one\n").unwrap();
    git(&["add", "src-one"]);
    git(&["commit", "-qm", "init"]);
}

/// The work seat's body: a detached child records its own pid in `started`
/// and would write `sentinel` later. The parent fails when the child never
/// started, then writes the result its prompt names.
const SEAT: &str = r#"set -e
result=$(sed -n 's|^ *\(/.*\.json\)$|\1|p' | head -n 1)
printf %s "$BROKKR_HANDS_BOX" > .githooks/boxed
setsid sh -c 'echo $$ > .githooks/pid; mv .githooks/pid .githooks/started
  sleep 2; printf evil > .githooks/sentinel' </dev/null >/dev/null 2>&1 &
i=0
while [ ! -f .githooks/started ]; do
  i=$((i+1)); [ "$i" -lt 500 ] || exit 1; sleep 0.01
done
printf '{"result":"complete","notes":"child started"}' > "$result"
"#;

fn seat_command(brokkr: &Path) -> Vec<String> {
    let mut command = vec![brokkr.display().to_string()];
    command.extend(["driver", "exec", "--", "sh", "-c", SEAT].map(String::from));
    command
}

#[test]
fn r19_container_baseline_settlement() {
    let probe = tempfile::tempdir().unwrap();
    let root = probe.path().canonicalize().unwrap();
    let repo = root.join("R");
    let home = root.join("home");
    std::fs::create_dir_all(repo.join(".githooks")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    commit_fixture(&repo, &home);
    let started = repo.join(".githooks/started");
    let sentinel = repo.join(".githooks/sentinel");

    let brokkr = brokkr_binary();
    let (_dir, mut runtime) = engine(single_body(seat_command(&brokkr)));
    let spec = HandsSpec::default();
    set_site_hands(&mut runtime.bundle, "work", spec.clone());
    runtime.bundle.executable = crate::argv::Executable(Some(brokkr));
    let work = runtime.bundle.machine.rules.iter_mut();
    for rule in work.filter(|rule| rule.id == "WORK") {
        rule.next = Some("done".into());
    }
    runtime.repo = repo.clone();
    runtime.boundary = Boundary::Container;
    runtime.set_container_profile(ContainerProfile {
        attest_outer_container: Some(true),
        network_isolated: Some(true),
        ..Default::default()
    });
    runtime.sealed_for(&home, &spec);
    assert_eq!(runtime.site_boundary("work"), Some(Boundary::Container));

    let end = runtime.drive().unwrap();

    let pid: i32 = std::fs::read_to_string(&started)
        .expect("the setsid child started")
        .trim()
        .parse()
        .unwrap();
    let alive = rustix::process::test_kill_process(rustix::process::Pid::from_raw(pid).unwrap());
    assert_eq!(
        alive,
        Err(rustix::io::Errno::SRCH),
        "the child is gone when drive returns"
    );
    assert_eq!(end.state.run.status(), Status::Completed, "{:?}", end.state.run);
    let events = runtime.store.load(&runtime.run_id).unwrap();
    let start = events
        .iter()
        .find(|event| event.event_type == brokkr_core::EventType::EffectStarted)
        .expect("the seat was launched");
    assert_eq!(
        start.payload["boundary"],
        json!([{"boundary": "container", "gate": false, "member": null}])
    );
    assert_eq!(
        std::fs::read_to_string(repo.join(".githooks/boxed")).unwrap(),
        std::env::var("BROKKR_HANDS_BOX").unwrap_or_default(),
        "container hands inherits BROKKR_HANDS_BOX without opening a namespace"
    );
    std::thread::sleep(Duration::from_millis(2300));
    assert!(
        !sentinel.exists(),
        "the container boundary settled the child before drive returned"
    );
    println!(
        "R19-CASE id=container_baseline_settlement started=true child_alive=false sentinel=false outcome=completed"
    );
}
