//! #1091: every way Brokkr starts a seat's shell hands it a temporary
//! directory it can write, its own, outside the worktree. Each kind runs
//! `mktemp` with no arguments, then `mktemp -d` (on macOS, the unboxed
//! dispatch gives each a template under `TMPDIR`), in the environment that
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
    let owner = Session::placed_under(root, work, "test");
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
        let ran = execute(spec, work, artifacts, reach, &owner, command, timeout).unwrap();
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

/// The part marker of the call's umask role (#1091 ar3): its value, in
/// octal, is the umask the role makes its session and call under.
#[cfg(target_os = "linux")]
const CALL_UMASK_ROLE: &str = "BROKKR_HANDS_CALL_UMASK_ROLE";

/// The modes of `paths`, in octal, as one line.
#[cfg(target_os = "linux")]
fn modes(paths: &[PathBuf]) -> String {
    let mode = |path: &PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let modes: Vec<String> = paths
        .iter()
        .map(|path| format!("{:o}", mode(path)))
        .collect();
    modes.join(" ")
}

/// The part this binary plays when [`played_under`] re-executes it: alone
/// in its process, so the umask it sets races no parallel test. Under the
/// umask its marker names, set once the fixture stands, it makes a session
/// and runs a real boxed call. Once the box holds its handles, the
/// session, the call's scratch and its home and tmp are read: each is
/// 0700. The call's `mktemp` lands in the box's `/tmp`. Run on its own, it
/// plays none.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn call_umask_role() {
    let Some(umask) = std::env::var_os(CALL_UMASK_ROLE) else {
        return;
    };
    let umask = u32::from_str_radix(umask.to_str().unwrap(), 8).unwrap();
    let Some(boxed) = boxable() else {
        return;
    };
    let seen = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let (record, root) = (seen.clone(), boxed.root.clone());
    rustix::process::umask(rustix::fs::Mode::from_bits_truncate(umask));
    let owner = Session::placed_under(&root, &boxed.work, "umask");
    let at = owner.path().to_path_buf();
    super::super::sealed::OPENED.set(Some(Box::new(move || {
        let call = std::fs::read_dir(&at).unwrap().flatten();
        let call = call
            .map(|entry| entry.path())
            .find(|path| path.is_dir())
            .unwrap();
        let paths = [
            at.clone(),
            call.clone(),
            call.join("home"),
            call.join("tmp"),
        ];
        *record.borrow_mut() = modes(&paths);
    })));
    let (spec, work, long) = (&boxed.spec, &boxed.work, Duration::from_secs(30));
    let (artifacts, reach) = (&boxed.artifacts, &boxed.reach);
    let ran = execute(spec, work, artifacts, reach, &owner, MKTEMP, long);
    rustix::process::umask(rustix::fs::Mode::from_bits_truncate(0o022));
    let ran = ran.unwrap();
    assert_eq!(ran.exit_code, 0, "under {umask:o}: {}", ran.render());
    made_under(&ran.stdout, "/tmp");
    assert_eq!(*seen.borrow(), "700 700 700 700", "under umask {umask:o}");
}

/// [`call_umask_role`] played under `umask`, only in the child this execs;
/// libtest's `--exact` with no match exits 0 with nothing run, so
/// "1 passed" is the proof the role ran.
#[cfg(target_os = "linux")]
fn played_under(umask: &str) {
    let exact = "hands::tests::tmpdir::call_umask_role";
    let seen = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", exact, "--ignored", "--nocapture"])
        .env(CALL_UMASK_ROLE, umask)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&seen.stdout);
    let err = String::from_utf8_lossy(&seen.stderr);
    assert!(seen.status.success(), "under {umask}: {out}{err}");
    assert!(out.contains("1 passed"), "the role ran: {out}");
}

/// #1091 ar3, G3: a real boxed call makes its session, its call scratch
/// and the scratch's home and tmp owner-only, and its `mktemp` lands in the
/// box's `/tmp`, under every umask: none, Ubuntu's 002, one that masks the
/// owner's read, and every bit.
#[cfg(target_os = "linux")]
#[test]
fn a_boxed_call_makes_its_session_and_scratch_owner_only_under_every_umask() {
    for umask in ["000", "002", "400", "777"] {
        played_under(umask);
    }
}

/// #1091 ar3, G3: a call whose scratch cannot be made in its session, a
/// session its owner cannot write, refuses in the scratch's own words
/// before any box is built, and nothing is made. The refusal is bound at
/// its typed seam first (#1091 ar4): `ScratchUnmade`, at `call-<uuid>` in
/// that session, the kernel's `EACCES` its cause.
#[cfg(target_os = "linux")]
#[test]
fn a_call_whose_scratch_cannot_be_made_refuses_in_its_own_words() {
    let (_dir, root, _) = fixture();
    let shut = root.join("session");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).unwrap();
    let held = crate::hands::Anchor::open(&shut).unwrap();
    let crate::hands::session::ScratchUnmade { path, cause } =
        crate::hands::session::call_scratch(&held).unwrap_err();
    assert_eq!(path.parent(), Some(shut.as_path()));
    let name = path.file_name().unwrap().to_str().unwrap();
    assert!(name.starts_with("call-"), "{name}");
    assert_eq!(cause.raw_os_error(), Some(libc::EACCES));
    assert_eq!(names(&shut), BTreeSet::new(), "nothing made");
    let Some(boxed) = boxable() else {
        return;
    };
    let owner = Session::placed_under(&boxed.root, &boxed.work, "shut");
    let session = owner.path().to_path_buf();
    std::fs::set_permissions(&session, std::fs::Permissions::from_mode(0o500)).unwrap();
    let (spec, long) = (&boxed.spec, Duration::from_secs(30));
    let ran = execute(
        spec,
        &boxed.work,
        &boxed.artifacts,
        &boxed.reach,
        &owner,
        MKTEMP,
        long,
    );
    let refused = ran.unwrap_err();
    let (head, tail) = (
        format!("hands call scratch '{}/call-", session.display()),
        "' could not be made in its session: Permission denied (os error 13)",
    );
    assert!(
        refused.starts_with(&head) && refused.ends_with(tail),
        "{refused}"
    );
    let lock = BTreeSet::from([".owner.lock".to_string()]);
    assert_eq!(names(&session), lock, "nothing made beside the lock");
}

/// How a test replaces the call's checked `tmp` once the box holds its
/// handles: by another directory, or by a link to one.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy)]
enum Replacement {
    Directory,
    Link,
}

/// #1091 ar3, G1, in real namespaces: the box mounts only the very `tmp`
/// the walk opened and checked. Once the box holds its handles (the window
/// `sealed::OPENED` steps into), a marker is written into that `tmp`,
/// which is then moved aside and replaced by another directory, or by a
/// link to one, holding only a `replacement` file. Since its final
/// admission holds the name to the descriptor (#1091 ar7, B3), the call
/// refuses, and nothing is written into the replacement: it is never
/// mounted.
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
        .unwrap_err();
        // The held `tmp` passes its last admission only while its name
        // still reaches it (#1091 ar7, B3): the call refuses, as G1 allows.
        let changed = format!(
            "hands namespace: hands private directory '{}' is not the directory made and checked \
             there: something replaced it",
            tmp.display()
        );
        assert_eq!(ran, changed, "{replacement:?}");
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

/// A spec of the one bind `path`, at `mode`.
pub(super) fn one_bind(path: &str, mode: BindMode) -> HandsSpec {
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
    // The source is the sealed, canonical path (`/private/tmp/…` on macOS),
    // the target the destination as spelled; each pinned (#1091 ar4).
    let source = std::fs::canonicalize(below).unwrap();
    let triple = ["--ro-bind-fd", source.to_str().unwrap(), below];
    assert!(argv.windows(3).any(|words| words == triple), "{argv:?}");
}

/// #1091 ar3, G2: a mask names one file of its bind. One named `..`, `.`,
/// or with a `/` refuses where the spec is parsed, in its own words, so no
/// such mask reaches a box.
#[test]
fn a_mask_that_names_no_one_file_refuses_at_parse() {
    let expected = crate::hands::BindRefusal::MaskName {
        path: "/tmp/x".to_string(),
    };
    for name in ["..", ".", "a/b", ""] {
        let raw = json!({"kind": "workspace", "binds": [
            {"path": "/tmp/x", "mode": "ro", "mask": [name]}
        ]});
        assert_eq!(
            HandsSpec::checked(&raw),
            Err(crate::hands::SpecRefusal::Bind(expected.clone())),
            "{name}"
        );
        assert_eq!(
            HandsSpec::parse(&raw).unwrap_err(),
            expected.to_string(),
            "{name}"
        );
    }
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
    // The scratch is its caller's, held before the box is built, as
    // `execute` holds one (#1091 ar10, P3): the box made nothing in it.
    let made = std::fs::read_dir(root.join("scratch")).map_or(0, Iterator::count);
    built
        .map_err(refused)
        .inspect_err(|_| assert_eq!(made, 0, "nothing made"))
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
    // The sealed worktree's canonical source, the workdir as spelled for
    // its target: equal on Linux, `/private/tmp/…` and `/tmp/…` on macOS.
    let source = std::fs::canonicalize(&below).unwrap();
    let triple = ["--bind-fd", source.to_str().unwrap(), at];
    assert!(argv.windows(3).any(|words| words == triple), "{argv:?}");
    #[cfg(target_os = "linux")]
    launched_in(&below);
}

/// The destination of every mount in `argv`, the words after a box's
/// private `/tmp`, in order, up to where the box enters its workdir.
fn destinations_in(argv: &[String]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < argv.len() {
        let (arity, destination) = match argv[at].as_str() {
            "--bind" | "--ro-bind" | "--bind-try" | "--ro-bind-try" | "--bind-fd"
            | "--ro-bind-fd" => (3, 2),
            "--overlay" => (4, 3),
            "--tmpfs" | "--dir" | "--tmp-overlay" | "--ro-overlay" => (2, 1),
            "--setenv" => (3, 0),
            "--overlay-src" | "--perms" => (2, 0),
            "--chdir" | "--" => break,
            other => panic!("an argv word this walk does not know: {other}"),
        };
        if destination > 0 {
            found.push(PathBuf::from(&argv[at + destination]));
        }
        at += arity;
    }
    found
}

/// #1091 ar4, A3: no mount bubblewrap is given after the private `/tmp`,
/// authored or emitted, reaches its argv unchecked. A box over a Git
/// worktree holding its artifact root, with a read-only, a writable and a
/// masked overlay bind: every destination the argv names after the
/// private `/tmp` is one the one destination check admitted, in order.
#[test]
fn every_destination_the_box_mounts_after_its_private_tmp_was_checked() {
    let (_dir, root, work) = fixture();
    super::git(&work, &["init", "-q"]);
    let (tools, pad, layer) = (root.join("tools"), root.join("pad"), root.join("layer"));
    for made in [&tools, &pad, &layer, &work.join(".forge/artifacts")] {
        std::fs::create_dir_all(made).unwrap();
    }
    std::fs::write(layer.join("secret"), "").unwrap();
    let spec = spec_of(json!({"kind": "workspace", "binds": [
        {"path": tools, "mode": "ro"}, {"path": pad, "mode": "rw"},
        {"path": layer, "mode": "overlay", "mask": ["secret"]}
    ]}));
    let reach = sealed(&spec, &work, &root.join("home"));
    let artifacts = work.join(".forge/artifacts");
    let boxed = held_from(&spec, &work, &artifacts, &reach, &root).unwrap();
    let argv = boxed.argv();
    let tmp = (argv.windows(3))
        .position(|words| words[0] == "--bind-fd" && words[2] == "/tmp")
        .expect("the private /tmp is mounted by its descriptor");
    let after = destinations_in(&argv[tmp + 3..]);
    assert!(after.contains(&work), "{after:?}");
    assert!(after.contains(&work.join(".git/config")), "{after:?}");
    assert!(after.contains(&layer.join("secret")), "{after:?}");
    // An overlay's lower layer, held, is mounted read-only at the overlay's
    // own target before the overlay (`Bind::held`): one checked
    // destination, two mounts there.
    let unchecked: Vec<_> = (after.iter())
        .filter(|at| !boxed.checked().contains(at))
        .collect();
    assert_eq!(unchecked, Vec::<&PathBuf>::new(), "{argv:?}");
    let mut once = after.clone();
    once.dedup();
    assert_eq!(once, boxed.checked());
}

/// A call of `command` in a real namespace, over `work` or else the box's
/// own fresh worktree, or `None` with the proof skipped where no namespace
/// can be built here ([`boxable`]).
#[cfg(target_os = "linux")]
pub(super) fn ran_in(work: Option<&Path>, command: &str) -> Option<Executed> {
    let boxed = boxable()?;
    let work = work.unwrap_or(&boxed.work);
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
        command,
        Duration::from_secs(30),
    );
    Some(ran.unwrap())
}

/// In a real namespace, where one can be built: a call over `work` runs.
#[cfg(target_os = "linux")]
fn launched_in(work: &Path) {
    let Some(ran) = ran_in(Some(work), "pwd") else {
        return;
    };
    let pwd = format!("{}\n", work.display());
    assert_eq!(
        (ran.exit_code, ran.stdout.as_str()),
        (0, pwd.as_str()),
        "{}",
        ran.render()
    );
}

/// A bind whose spelling expands to no absolute path has no destination in
/// the box, and is refused with its own words. An empty HOME no longer
/// reaches it: that reach refuses first, typed (#1091 ar17, L4), so the
/// relative destination is spelled so here, under the absolute HOME.
#[test]
fn a_bind_that_expands_to_no_absolute_destination_is_refused() {
    let refused = bound(&one_bind("tools", BindMode::Ro), None);
    let at = PathBuf::from("tools");
    let expected = BindRefused::Relative {
        bind: "tools".to_string(),
        at,
    };
    assert_eq!(refused, Err(expected.clone()));
    assert_eq!(
        expected.to_string(),
        "hands.binds entry 'tools' expands to 'tools', which is not an absolute path"
    );
}

/// [`MKTEMP`] with a template under `TMPDIR` given to each `mktemp`: what
/// the unboxed seat shell runs on macOS, whose `mktemp` takes its directory
/// from the system, not from `TMPDIR`, unless a template names it (decision
/// 0043, #1504).
const TEMPLATED: &str = "f=$(mktemp \"$TMPDIR/tmp.XXXXXX\") && \
    d=$(mktemp -d \"$TMPDIR/tmp.XXXXXX\") && \
    printf '%s\\n' \"$f\" \"$d\" \"$TMPDIR\" \"$TMP\" \"$TEMP\"";

/// The unboxed dispatch, under `harness` and `open`: `mktemp` lands in
/// the temporary directory its caller made for the attempt, which
/// [`unboxed_environment`] names, never the engine's own: Linux's bare, and
/// macOS's given a template there ([`TEMPLATED`]). Not confined to Linux:
/// this is the seat shell CI's macOS leg runs.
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
    let script = if cfg!(target_os = "macos") {
        TEMPLATED
    } else {
        MKTEMP
    };
    let out = Command::new("/bin/sh")
        .args(["-c", script])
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

/// #1091 M2: once `private_tmp` arms the destination check, `overlay`, `made`
/// (`tmpfs`) and `mask` targeting `/tmp` each refuse without emitting argv.
#[cfg(target_os = "linux")]
#[test]
fn overlay_tmpfs_and_mask_covering_private_tmp_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let lower = dir.path().join("lower");
    std::fs::create_dir(&lower).unwrap();
    let assert_refused = |emit: &dyn Fn(&mut Namespace)| {
        let mut ns = Namespace::open(Profile::Workspace, false);
        ns.private_tmp(dir.path());
        emit(&mut ns);
        let err = ns.uncovered().unwrap_err();
        assert_eq!(
            err.get_ref().and_then(|e| e.downcast_ref::<BindRefused>()),
            Some(&BindRefused::Emitted(PathBuf::from("/tmp")))
        );
    };

    assert_refused(&|ns| {
        ns.overlay(
            &lower,
            "/tmp",
            vec!["--overlay".to_string(), "/tmp".to_string()],
            Vec::new(),
        );
    });
    assert_refused(&|ns| ns.tmpfs("/tmp"));
    assert_refused(&|ns| ns.mask("/tmp"));
}
