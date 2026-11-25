use super::*;

/// The reach a default box in `work` is sealed as `--reach` carries it,
/// its HOME beside the worktree (U8a2c), made 0700 and canonical: the
/// test's own, which the run state's root stands under (#1091 ar14, W2).
fn reach(work: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let home = work.parent().unwrap().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (spec, home) = (hands::HandsSpec::default(), home.canonicalize().unwrap());
    let sealed = hands::seal(&spec, &home, work, &hands::git_facts(work), None);
    let key = hands::StateKey::of(&work.parent().unwrap().join("state"));
    serde_json::to_string(&sealed.for_run_state(key)).unwrap()
}

/// A test's seat scratch root made by the production private-directory
/// walk under its own HOME. CLI doctor and sweep use the same fixture.
pub(crate) fn keyed_scratch(dir: &Path) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;

    let home = dir.join("home");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&home)
        .unwrap();
    let keyed = Keyed::of(&home, &dir.join(".forge"));
    let anchor = keyed.anchor().unwrap();
    let scratch = Path::new(hands::SEAT_SCRATCH);
    hands::private_dir(&anchor, scratch, hands::Existing::Keep).unwrap();
    anchor.path().join(scratch)
}

/// The session seam of a verb refused before any session is made.
fn unreached(_: &str, _: &Placement) -> Result<Session, SessionError> {
    panic!("no session is made")
}

/// U8a2c: a reach that does not read refuses both verbs with MB3's
/// identity cause before any session or box is made.
#[test]
fn a_reach_that_does_not_read_refuses_both_verbs_before_any_box() {
    let tmp = tempfile::tempdir().unwrap();
    let (workdir, artifacts) = (tmp.path().to_path_buf(), tmp.path().join("artifacts"));
    let serve = HandsCommand::Serve {
        workdir: workdir.clone(),
        artifacts: artifacts.clone(),
        reach: "{".to_string(),
        spec: "\"workspace\"".to_string(),
    };
    let exec = HandsCommand::Exec {
        workdir,
        artifacts,
        reach: "{\"home\":\"/h\"}".to_string(),
        bundle_root: None,
        spec: "\"workspace\"".to_string(),
        command: vec!["true".to_string()],
    };
    let cause = format!("--reach: {}", brokkr_protocol::broker::Refusal::Identity);
    let serve = run_with(serve, unreached).unwrap_err().to_string();
    assert_eq!(
        serve,
        format!("{cause}: EOF while parsing an object at line 1 column 1")
    );
    let exec = run_with(exec, unreached).unwrap_err().to_string();
    let missing = "missing field `worktree` at line 1 column 13";
    assert_eq!(exec, format!("{cause}: {missing}"));
}

/// U8h (operator ruling 1 of 2026-10-23): a reach sealed before the store
/// was sealed in it, its every other field as admission writes it, no
/// longer reads, and refuses both verbs with MB3's identity cause before
/// any session or box is made, never a box that hides nothing.
#[test]
fn a_reach_sealed_without_the_store_refuses_both_verbs_before_any_box() {
    let tmp = tempfile::tempdir().unwrap();
    let (workdir, artifacts) = (tmp.path().join("work"), tmp.path().join("artifacts"));
    std::fs::create_dir(&workdir).unwrap();
    let mut sealed: serde_json::Value = serde_json::from_str(&reach(&workdir)).unwrap();
    assert_eq!(sealed["store"], serde_json::Value::Null);
    sealed.as_object_mut().unwrap().remove("store");
    let legacy = sealed.to_string();
    let serve = HandsCommand::Serve {
        workdir: workdir.clone(),
        artifacts: artifacts.clone(),
        reach: legacy.clone(),
        spec: "\"workspace\"".to_string(),
    };
    let exec = HandsCommand::Exec {
        workdir,
        artifacts,
        reach: legacy.clone(),
        bundle_root: None,
        spec: "\"workspace\"".to_string(),
        command: vec!["true".to_string()],
    };
    let refused = format!(
        "--reach: {}: missing field `store` at line 1 column {}",
        brokkr_protocol::broker::Refusal::Identity,
        legacy.len()
    );
    assert_eq!(run_with(serve, unreached).unwrap_err().to_string(), refused);
    assert_eq!(run_with(exec, unreached).unwrap_err().to_string(), refused);
}

#[test]
fn both_hands_verbs_preserve_typed_missing_home_and_key() {
    use hands::Rootless;
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let artifacts = dir.path().join("elsewhere/artifacts");
    std::fs::create_dir(&workdir).unwrap();
    let reach = reach(&workdir);
    for (field, expected) in [
        ("home", Rootless::Homeless(PathBuf::new())),
        ("run_state", Rootless::Keyless),
    ] {
        let mut sealed: serde_json::Value = serde_json::from_str(&reach).unwrap();
        sealed.as_object_mut().unwrap().remove(field).unwrap();
        let serve = HandsCommand::Serve {
            workdir: workdir.clone(),
            artifacts: artifacts.clone(),
            reach: sealed.to_string(),
            spec: "\"workspace\"".to_string(),
        };
        let exec = HandsCommand::Exec {
            workdir: workdir.clone(),
            artifacts: artifacts.clone(),
            reach: sealed.to_string(),
            bundle_root: None,
            spec: "\"workspace\"".to_string(),
            command: vec!["true".to_string()],
        };
        for command in [serve, exec] {
            let refused = run_with(command, unreached).unwrap_err();
            assert_eq!(refused.downcast_ref::<Rootless>(), Some(&expected));
        }
    }
}

/// Decision 0043 through the in-process verb: a boxed command runs whole
/// and returns its own code, built from the reach `--reach` carries
/// (U8a2c), and a spec that does not parse is refused before anything
/// spawns. Linux only, like the boundary. Moved here from the crate's
/// root suite, which sits at its line baseline, by U8a2c.
#[cfg(target_os = "linux")]
#[test]
fn the_hands_exec_verb_boxes_a_command_and_refuses_a_bad_spec() {
    use crate::tests::cli;
    use crate::{run, Cmd};
    use hands::{boundary_evidence_required, skip_boundary_proof, HANDS_BOX_ENV};
    let required = boundary_evidence_required();
    if std::env::var_os(HANDS_BOX_ENV).is_some() {
        skip_boundary_proof(required, "this environment is already a box");
        return;
    }
    let namespace = std::process::Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "--", "true"])
        .output();
    if !namespace.is_ok_and(|output| output.status.success()) {
        let reason = "this environment cannot create a bubblewrap namespace";
        skip_boundary_proof(required, reason);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (work, artifacts) = (dir.path().join("work"), dir.path().join("artifacts"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&artifacts).unwrap();
    let exec = |spec: &str, command: &[&str]| HandsCommand::Exec {
        workdir: work.clone(),
        artifacts: artifacts.clone(),
        reach: reach(&work),
        bundle_root: None,
        spec: spec.to_string(),
        command: command.iter().map(|part| part.to_string()).collect(),
    };
    let boxed = ["--", "bash", "-c", "echo boxed > out.txt; exit 3"];
    let code = run(cli(Cmd::Hands {
        command: exec("\"workspace\"", &boxed),
    }));
    assert_eq!(code.unwrap(), ExitCode::from(3));
    assert_eq!(
        std::fs::read_to_string(work.join("out.txt")).unwrap(),
        "boxed\n"
    );

    // Only the leading separator is the verb's: a command that carries
    // its own `--` keeps it, where the first pass stripped every one.
    let kept = [
        "--",
        "bash",
        "-c",
        "printf '%s\\n' \"$@\" > args.txt",
        "sh",
        "--",
        "kept",
    ];
    let code = run(cli(Cmd::Hands {
        command: exec("\"workspace\"", &kept),
    }));
    assert_eq!(code.unwrap(), ExitCode::SUCCESS);
    assert_eq!(
        std::fs::read_to_string(work.join("args.txt")).unwrap(),
        "--\nkept\n"
    );

    let refused = run(cli(Cmd::Hands {
        command: exec("{\"kind\":\"mitten\"}", &["true"]),
    }));
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("--spec"), "{refused}");
}

/// A session that cannot lock stops `hands serve` before it serves, and
/// the one line the binary prints names the lock and the kernel's words.
#[test]
fn a_session_that_cannot_lock_prints_the_lock_and_the_errno() {
    let tmp = tempfile::tempdir().unwrap();
    let nolck = || std::io::Error::from_raw_os_error(rustix::io::Errno::NOLCK.raw_os_error());
    let tree = tmp.path().join("brokkr-hands-serve-tree");
    let refused = |label: &str, _: &Placement| {
        assert_eq!(label, "serve");
        Err(SessionError::Lock {
            path: tree.join(".owner.lock"),
            cause: nolck(),
        })
    };
    let work = tmp.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let serve = HandsCommand::Serve {
        workdir: work.clone(),
        artifacts: tmp.path().join("artifacts"),
        reach: reach(&work),
        spec: "\"workspace\"".to_string(),
    };
    let error = run_with(serve, refused).unwrap_err();
    let mut stderr = Vec::new();
    assert_eq!(crate::report_to(&error, &mut stderr), ExitCode::from(1));
    assert_eq!(
        String::from_utf8(stderr).unwrap(),
        format!(
            "error: hands session: cannot lock {}/.owner.lock: {}\n",
            tree.display(),
            nolck()
        )
    );
}
