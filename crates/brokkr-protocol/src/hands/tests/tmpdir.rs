//! #1091: every way Brokkr starts a seat's shell hands it a temporary
//! directory it can write, its own, outside the worktree. Each kind runs
//! `mktemp` with no arguments, then `mktemp -d`, in the environment that
//! kind is handed, and the test reads where both landed: the workspace
//! box's call (Linux), the unboxed `harness` and `open` exec dispatch
//! (Linux and macOS; it is the only seat shell a macOS realm can start,
//! for the `seatbelt` box is not built), and a harness's own shell, whose
//! environment `adapters.rs` builds.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

/// What a seat's shell prints: the file and the directory `mktemp` made
/// with its own defaults, then the `TMPDIR`, `TMP` and `TEMP` it was
/// handed.
const MKTEMP: &str = "f=$(mktemp) && d=$(mktemp -d) && \
    printf '%s\\n' \"$f\" \"$d\" \"$TMPDIR\" \"$TMP\" \"$TEMP\"";

/// The names of the entries directly under `dir`.
fn names(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// The two paths [`MKTEMP`] made, each under `tmp` as the shell saw it,
/// by their names there; `TMPDIR`, `TMP` and `TEMP` were all `tmp`.
fn made_under(stdout: &str, tmp: &str) -> BTreeSet<String> {
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines[2..], [tmp; 3], "{stdout}");
    let prefix = format!("{tmp}/tmp.");
    (lines[..2].iter())
        .map(|path| {
            assert!(path.starts_with(&prefix), "{path} is not under {tmp}");
            path[tmp.len() + 1..].to_string()
        })
        .collect()
}

/// A default workspace box's facts over a fresh worktree under `root`.
#[cfg(target_os = "linux")]
struct Boxable {
    _dir: tempfile::TempDir,
    root: PathBuf,
    work: PathBuf,
    spec: HandsSpec,
    artifacts: PathBuf,
    reach: Sealed,
}

/// [`Boxable`], or `None` with the proof skipped where no namespace can be
/// built here.
#[cfg(target_os = "linux")]
fn boxable() -> Option<Boxable> {
    if !can_create_namespace() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
        return None;
    }
    let (_dir, root, work) = fixture();
    let (spec, artifacts) = (HandsSpec::default(), artifact_root(&root));
    let reach = sealed(&spec, &work, &root.join("home"));
    Some(Boxable {
        _dir,
        root,
        work,
        spec,
        artifacts,
        reach,
    })
}

/// The workspace box: a call's `mktemp` lands in the private `/tmp` bound
/// from the call's own scratch, owner-only, and in neither the worktree
/// nor the engine's temporary directory.
#[cfg(target_os = "linux")]
#[test]
fn a_boxed_calls_mktemp_lands_in_its_own_private_tmp() {
    let Some(Boxable {
        _dir,
        root,
        work,
        spec,
        artifacts,
        reach,
    }) = boxable()
    else {
        return;
    };
    let (scratch, session) = (root.join("scratch"), root.join("session"));
    let ran = execute_in(
        &require_bwrap().unwrap(),
        &spec,
        &work,
        &artifacts,
        &reach,
        &scratch,
        &session,
        &[],
        MKTEMP,
        Duration::from_secs(30),
    )
    .unwrap();
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let made = made_under(&ran.stdout, "/tmp");
    let private = scratch.join("tmp");
    // A worktree under the host's /tmp is mounted over the private one,
    // so bubblewrap made its mount point there: that is not the seat's.
    let mut held = names(&private);
    let stub = work
        .strip_prefix("/tmp")
        .ok()
        .and_then(|rest| rest.iter().next());
    held.retain(|name| stub.is_none_or(|stub| stub.to_str() != Some(name)));
    assert_eq!(held, made, "the box's /tmp is the call's own");
    let mode = std::fs::metadata(&private).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o700);
    assert_eq!(names(&work), BTreeSet::new(), "nothing in the worktree");
    let host = std::env::temp_dir();
    assert!(made.iter().all(|name| !host.join(name).exists()));
}

/// The box's acceptance: a call's `mktemp` succeeds, and when the call
/// ends, by its own end, a kill inside it or its deadline's kill, its
/// private tmp goes with the call's scratch, leaving the session's tree
/// only its lock; the tree goes when the session ends. Each end printed a
/// private path first, so its file existed before the end; one call leaves
/// a 0500 directory holding a file, which only the permission-aware
/// removal walk clears (#1091 review, F3 and F6). A SIGKILLed owner's
/// tree is the hands reaper's (`hands::a_killed_calls_mktemp_file_is_reaped_with_its_servers_tree`,
/// brokkr-cli).
#[cfg(target_os = "linux")]
#[test]
fn a_boxed_calls_mktemp_file_is_gone_when_the_call_ends_however_it_ends() {
    let Some(boxed) = boxable() else {
        return;
    };
    let (root, work, spec) = (&boxed.root, &boxed.work, &boxed.spec);
    let (artifacts, reach) = (&boxed.artifacts, &boxed.reach);
    let owner = Session::create_under(root, "test").unwrap();
    let tree = owner.path().to_path_buf();
    let (long, short) = (Duration::from_secs(30), Duration::from_millis(300));
    let ends = [
        (MKTEMP, long, 0, false),
        ("mktemp && kill -9 $$", long, 137, false),
        ("mktemp && sleep 5", short, 124, true),
        (
            "d=$(mktemp -d) && : >\"$d/f\" && chmod 0500 \"$d\" && echo \"$d\"",
            long,
            0,
            false,
        ),
    ];
    for (command, timeout, code, timed_out) in ends {
        let ran = execute(spec, work, artifacts, reach, &tree, command, timeout).unwrap();
        assert_eq!(
            (ran.exit_code, ran.timed_out),
            (code, timed_out),
            "{command}: {}",
            ran.render()
        );
        assert!(
            ran.stdout.starts_with("/tmp/tmp."),
            "{command}: {}",
            ran.render()
        );
        let left = names(&tree);
        assert_eq!(
            left,
            BTreeSet::from([".owner.lock".to_string()]),
            "{command}"
        );
    }
    drop(owner);
    assert!(!tree.exists(), "the session's end removes its tree");
}

/// #1091 review, F1: the box's private HOME and `/tmp` are walked from the
/// call's session tree, the scratch's parent. A call scratch planted as a
/// link to a directory holding a real `home/` and `tmp/` at 0755 refuses
/// the box before anything is made or set there: neither mode changes,
/// and no identity is written into it.
#[test]
fn a_linked_call_scratch_refuses_the_box_and_leaves_its_target_alone() {
    let (_dir, root, work) = fixture();
    let outside = root.join("outside");
    let held = [outside.clone(), outside.join("home"), outside.join("tmp")];
    for path in &held {
        std::fs::create_dir_all(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::os::unix::fs::symlink(&outside, root.join("scratch")).unwrap();
    let refused = workspace_argv(&HandsSpec::default(), &work, &root).unwrap_err();
    let refusals = [rustix::io::Errno::NOTDIR, rustix::io::Errno::LOOP];
    let refusals = refusals.map(|errno| Some(errno.raw_os_error()));
    assert!(refusals.contains(&refused.raw_os_error()), "{refused}");
    let modes = held.map(|path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777);
    assert_eq!(modes, [0o755; 3], "the link's target is untouched");
    assert_eq!(
        names(&outside),
        BTreeSet::from(["home".into(), "tmp".into()])
    );
}

/// #1091 review, F5: a bind at `/tmp`, or above it, would be mounted over
/// the call's private `/tmp` and take the seat's `TMPDIR` from it, so the
/// box refuses it, whatever its mode, before anything is mounted.
#[test]
fn a_bind_that_covers_the_private_tmp_is_refused() {
    for (path, mode) in [("/tmp", BindMode::Ro), ("/", BindMode::Rw)] {
        let (_dir, root, work) = fixture();
        let bind = Bind {
            path: path.to_string(),
            mode,
            mask: Vec::new(),
        };
        let spec = HandsSpec {
            binds: vec![bind],
            ..HandsSpec::default()
        };
        let refused = workspace_argv(&spec, &work, &root).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("hands.binds entry '{path}' covers the call's private /tmp")
        );
    }
}

/// The unboxed dispatch, under `harness` and `open`: `mktemp` lands in
/// the temporary directory its caller made for the attempt, which
/// [`unboxed_environment`] names, never the engine's own. Not confined to
/// Linux: this is the seat shell CI's macOS leg runs.
#[test]
fn an_unboxed_dispatchs_mktemp_lands_in_the_tmp_its_caller_made() {
    let (_dir, root, work) = fixture();
    let (private_home, private_tmp) = (root.join("attempt/home"), root.join("attempt/tmp"));
    std::fs::create_dir_all(&private_home).unwrap();
    std::fs::create_dir_all(&private_tmp).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    let engine = BTreeMap::from([("PATH".to_string(), path)]);
    let (home, spec) = (root.join("engine-home"), HandsSpec::default());
    let table = unboxed_environment(&engine, &home, &spec, &[], &private_home, &private_tmp);
    let out = Command::new("/bin/sh")
        .args(["-c", MKTEMP])
        .current_dir(&work)
        .env_clear()
        .envs(&table)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let made = made_under(&stdout, private_tmp.to_str().unwrap());
    assert_eq!(names(&private_tmp), made);
    assert_eq!(names(&work), BTreeSet::new(), "nothing in the worktree");
}

/// A harness's own shell (a claude or codex seat's native one, or dsh's
/// child) is started by `adapters::harness_command`, which inherits the
/// engine's environment: its `mktemp` lands in the engine's own temporary
/// directory, shared with the host and never removed with the attempt.
/// Closing it means handing that command a private directory, and
/// `adapters.rs` is held by another branch (#1091).
#[test]
#[ignore = "#1091: adapters.rs held"]
fn a_harness_shells_mktemp_lands_in_a_private_tmp_of_its_own() {
    let (_dir, _root, work) = fixture();
    let command = ["/bin/sh", "-c", MKTEMP].map(String::from);
    let workdir = work.to_str().unwrap();
    let mut harness = crate::adapters::harness_command(&command, workdir, &[], &[]).unwrap();
    let out = harness.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    // What it made is removed before the verdict, so the host keeps none.
    let _ = std::fs::remove_file(lines[0]);
    let _ = std::fs::remove_dir(lines[1]);
    let engines = std::env::temp_dir();
    for path in &lines[..2] {
        assert!(
            !Path::new(path).starts_with(&engines),
            "{path} is in the engine's shared temporary directory {}",
            engines.display()
        );
    }
}
