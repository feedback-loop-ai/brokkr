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
use crate::hands::sealed::BindRefused;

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

/// How a test replaces the call's checked `tmp` once the box holds its
/// handles: by another directory, or by a link to one.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy)]
enum Replacement {
    Directory,
    Link,
}

/// #1091 ar3, G1, in real namespaces: the box mounts the very `tmp` the
/// walk opened and checked. Once the box holds its handles (the window
/// `sealed::OPENED` steps into), a marker is written into that `tmp`,
/// which is then moved aside and replaced by another directory, or by a
/// link to one, holding only a `replacement` file. The box's `/tmp` holds
/// the marker and not the replacement, and nothing is written into the
/// replacement: it is never mounted.
#[cfg(target_os = "linux")]
#[test]
fn a_box_mounts_the_tmp_it_checked_whatever_replaces_it_after_the_walk() {
    let Some(boxed) = boxable() else {
        return;
    };
    let (root, work) = (&boxed.root, &boxed.work);
    for replacement in [Replacement::Directory, Replacement::Link] {
        let scratch = root.join(format!("scratch-{replacement:?}"));
        let (tmp, other) = (
            scratch.join("tmp"),
            root.join(format!("other-{replacement:?}")),
        );
        let (at, elsewhere) = (tmp.clone(), other.clone());
        let step = move || {
            std::fs::write(at.join("held"), "").unwrap();
            std::fs::rename(&at, at.with_extension("old")).unwrap();
            let made = match replacement {
                Replacement::Directory => at.clone(),
                Replacement::Link => elsewhere.clone(),
            };
            std::fs::create_dir(&made).unwrap();
            std::fs::write(made.join("replacement"), "").unwrap();
            if let Replacement::Link = replacement {
                std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
            }
        };
        super::super::sealed::OPENED.set(Some(Box::new(step)));
        let ran = execute_in(
            &require_bwrap().unwrap(),
            &boxed.spec,
            work,
            &boxed.artifacts,
            &boxed.reach,
            &scratch,
            &root.join("session"),
            &[],
            "ls -A /tmp",
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(ran.exit_code, 0, "{replacement:?}: {}", ran.render());
        let stub = work
            .strip_prefix("/tmp")
            .ok()
            .and_then(|rest| rest.iter().next());
        let listed: BTreeSet<&str> = (ran.stdout.lines())
            .filter(|name| stub.is_none_or(|stub| stub.to_str() != Some(name)))
            .collect();
        assert_eq!(listed, BTreeSet::from(["held"]), "{replacement:?}");
        let replaced = match replacement {
            Replacement::Directory => tmp,
            Replacement::Link => other,
        };
        let left = BTreeSet::from(["replacement".to_string()]);
        assert_eq!(names(&replaced), left, "{replacement:?}: never mounted");
    }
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

/// #1091 ar2 review, F4: a box call whose session tree stands in its
/// worktree, outside the run's ignored state (an engine `TMPDIR` that is
/// an ordinary directory of the worktree), refuses before anything is
/// made, so the box's live backing files are never in the change set.
#[test]
fn a_box_call_whose_session_tree_is_in_the_worktree_refuses_before_making_anything() {
    let (_dir, root, work) = fixture();
    let session = work.join("tmp").join("brokkr-hands-serve");
    std::fs::create_dir_all(&session).unwrap();
    let (spec, artifacts) = (HandsSpec::default(), artifact_root(&root));
    let reach = sealed(&spec, &work, &root.join("home"));
    let long = Duration::from_secs(30);
    let refused = execute(&spec, &work, &artifacts, &reach, &session, MKTEMP, long).unwrap_err();
    assert_eq!(
        refused,
        format!(
            "hands session tree '{}' stands inside the worktree '{}' and outside its .forge/, \
             where a seat's change could include it; give the engine a TMPDIR outside the \
             worktree",
            session.display(),
            work.display()
        )
    );
    assert_eq!(names(&session), BTreeSet::new(), "no call scratch is made");
}

/// A spec of the one bind `path`, at `mode`.
fn one_bind(path: &str, mode: BindMode) -> HandsSpec {
    let bind = Bind {
        path: path.to_string(),
        mode,
        mask: Vec::new(),
    };
    HandsSpec {
        binds: vec![bind],
        ..HandsSpec::default()
    }
}

/// The box's argv over a fresh worktree for `spec`, its binds' `~/` under
/// `home`, or the bind refusal carried in its error, by type.
fn bound(spec: &HandsSpec, home: Option<&Path>) -> Result<Vec<String>, BindRefused> {
    let (_dir, root, work) = fixture();
    let home = home.map_or_else(|| root.join("home"), Path::to_path_buf);
    let reach = sealed(spec, &work, &home);
    boxed_from(spec, &work, &artifact_root(&root), &reach, &root).map_err(|error| {
        let refused = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<BindRefused>());
        refused
            .cloned()
            .unwrap_or_else(|| panic!("not a bind refusal: {error}"))
    })
}

/// #1091 review, F2 (and 1091a's F5): a bind whose mounted destination is
/// `/tmp` or above it would be mounted over the call's private `/tmp` and
/// take the seat's `TMPDIR` from it, so the box refuses it, whatever its
/// mode and however it is spelled, before anything is mounted: judged on
/// the destination `~/` expands to, a `..` refused rather than resolved.
/// A bind below `/tmp` still mounts.
#[test]
fn a_bind_whose_destination_covers_the_private_tmp_is_refused_by_type() {
    let tmp = Some(Path::new("/tmp"));
    let covers = |bind: &str| BindRefused::CoversTmp(bind.to_string());
    let parent = |bind: &str| BindRefused::Parent {
        bind: bind.to_string(),
        at: PathBuf::from(bind),
    };
    for (path, mode, home, refused) in [
        ("/tmp", BindMode::Ro, None, covers("/tmp")),
        ("/", BindMode::Rw, None, covers("/")),
        ("~//tmp", BindMode::Ro, None, covers("~//tmp")),
        ("~/", BindMode::Ro, tmp, covers("~/")),
        ("/tmp/..", BindMode::Ro, None, parent("/tmp/..")),
        ("/tmp/../tmp", BindMode::Ro, None, parent("/tmp/../tmp")),
    ] {
        let spec = one_bind(path, mode);
        assert_eq!(bound(&spec, home), Err(refused.clone()), "{path}");
        assert_eq!(
            refused.to_string(),
            match &refused {
                BindRefused::CoversTmp(_) =>
                    format!("hands.binds entry '{path}' covers the call's private /tmp"),
                _ => format!(
                    "hands.binds entry '{path}' names its destination '{path}' through '..'"
                ),
            }
        );
    }
    // A bind whose source is absent is not mounted, so the one below
    // `/tmp` is a directory this test makes there, not a name it hopes for.
    let made = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let below = Path::new("/tmp").join(made.path().file_name().unwrap());
    let below = below.to_str().unwrap();
    let argv = bound(&one_bind(below, BindMode::Ro), None).unwrap();
    let triple = ["--ro-bind-fd", below, below];
    assert!(argv.windows(3).any(|words| words == triple), "{argv:?}");
}

/// #1091 ar3, G2: a mask names one file of its bind. One named `..`, `.`,
/// or with a `/` refuses where the spec is parsed, in its own words, so no
/// such mask reaches a box.
#[test]
fn a_mask_that_names_no_one_file_refuses_at_parse() {
    for name in ["..", ".", "a/b", ""] {
        let raw = json!({"kind": "workspace", "binds": [
            {"path": "/tmp/x", "mode": "ro", "mask": [name]}
        ]});
        let refused = HandsSpec::parse(&raw).unwrap_err();
        let expected = BindRefused::Mask {
            bind: "/tmp/x".to_string(),
            name: format!("\"{name}\""),
        };
        assert_eq!(refused, expected.to_string(), "{name}");
    }
    assert_eq!(
        BindRefused::Mask {
            bind: "/tmp/x".to_string(),
            name: "\"..\"".to_string()
        }
        .to_string(),
        "hands.binds entry '/tmp/x' mask \"..\" names no one file: a mask names one file each, \
         not '.' or '..', and without a slash"
    );
}

/// #1091 ar3, G2: a mask's mount passes the one destination check its
/// bind's does. A mask `..` on a bind directly below `/tmp`, reached past
/// the parse by building the spec itself, would mount `/dev/null` at
/// `/tmp` through a parent component; the box refuses it by type before
/// anything is mounted.
#[test]
fn a_masks_mount_whose_destination_covers_the_private_tmp_is_refused() {
    let made = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let below = Path::new("/tmp").join(made.path().file_name().unwrap());
    let mut spec = one_bind(below.to_str().unwrap(), BindMode::Ro);
    spec.binds[0].mask = vec!["..".to_string()];
    let expected = BindRefused::Parent {
        bind: below.display().to_string(),
        at: below.join(".."),
    };
    assert_eq!(bound(&spec, None), Err(expected));
}

/// The box over the workdir `work`, or the refusal its build met by type.
fn worked(work: &Path) -> Result<Vec<String>, BindRefused> {
    let (_dir, root, _) = fixture();
    let spec = HandsSpec::default();
    let reach = sealed(&spec, work, &root.join("home"));
    let built = boxed_from(&spec, work, &artifact_root(&root), &reach, &root);
    let refused = |error: std::io::Error| {
        let inner = error.get_ref().and_then(|inner| inner.downcast_ref());
        inner
            .cloned()
            .unwrap_or_else(|| panic!("not a bind refusal: {error}"))
    };
    let made = root.join("scratch").exists();
    built
        .map_err(refused)
        .inspect_err(|_| assert!(!made, "nothing made"))
}

/// #1091 ar3, G2: the worktree is mounted after the call's private `/tmp`,
/// so a workdir at `/tmp`, or above it at `/`, refuses by type before
/// anything is made, its words pinned here once. One below `/tmp` is
/// mounted on top of the private `/tmp` as before, flag, source and
/// target together.
#[test]
fn a_workdir_at_or_above_the_private_tmp_refuses_and_one_below_mounts() {
    for work in ["/tmp", "/"] {
        let refused = BindRefused::Workdir(PathBuf::from(work));
        assert_eq!(worked(Path::new(work)), Err(refused), "{work}");
    }
    assert_eq!(
        BindRefused::Workdir(PathBuf::from("/tmp")).to_string(),
        "the box's workdir '/tmp' would be mounted over the call's private /tmp: it is /tmp or \
         above it, or names its way through '..'"
    );
    let made = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
    let below = Path::new("/tmp").join(made.path().file_name().unwrap());
    let argv = worked(&below).unwrap();
    let at = below.to_str().unwrap();
    let triple = ["--bind-fd", at, at];
    assert!(argv.windows(3).any(|words| words == triple), "{argv:?}");
    #[cfg(target_os = "linux")]
    launched_in(&below);
}

/// In a real namespace, where one can be built: a call over `work` runs.
#[cfg(target_os = "linux")]
fn launched_in(work: &Path) {
    let Some(boxed) = boxable() else {
        return;
    };
    let reach = sealed(&boxed.spec, work, &boxed.root.join("home"));
    let ran = execute_in(
        &require_bwrap().unwrap(),
        &boxed.spec,
        work,
        &boxed.artifacts,
        &reach,
        &boxed.root.join("scratch"),
        &boxed.root.join("session"),
        &[],
        "pwd",
        Duration::from_secs(30),
    )
    .unwrap();
    let pwd = format!("{}\n", work.display());
    assert_eq!(
        (ran.exit_code, ran.stdout.as_str()),
        (0, pwd.as_str()),
        "{}",
        ran.render()
    );
}

/// A bind whose spelling expands to no absolute path, under an empty HOME,
/// has no destination in the box, and is refused with its own words.
#[test]
fn a_bind_that_expands_to_no_absolute_destination_is_refused() {
    let refused = bound(&one_bind("~/tools", BindMode::Ro), Some(Path::new("")));
    let at = PathBuf::from("tools");
    let expected = BindRefused::Relative {
        bind: "~/tools".to_string(),
        at,
    };
    assert_eq!(refused, Err(expected.clone()));
    assert_eq!(
        expected.to_string(),
        "hands.binds entry '~/tools' expands to 'tools', which is not an absolute path"
    );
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
