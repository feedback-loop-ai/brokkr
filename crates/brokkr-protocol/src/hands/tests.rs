use super::*;
use std::io::Cursor;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;

#[cfg(target_os = "linux")]
mod checked;
#[cfg(target_os = "linux")]
mod entry;
mod evidence;
mod held;
#[cfg(target_os = "linux")]
mod launcher;
#[cfg(target_os = "linux")]
mod masked;
#[cfg(target_os = "linux")]
mod provision;
mod sealed;
mod server;
#[cfg(target_os = "linux")]
mod sources;
#[cfg(target_os = "linux")]
mod store;
mod tmpdir;

fn spec_of(raw: Value) -> HandsSpec {
    HandsSpec::parse(&raw).unwrap()
}

fn one(text: &str) -> Vec<String> {
    vec![text.to_string()]
}

/// The engine's artifact root as it makes one beside a worktree under
/// `dir`: `dir/artifacts`, outside every mount of the box (U8a).
fn artifact_root(dir: &Path) -> PathBuf {
    let root = dir.join("artifacts");
    std::fs::create_dir_all(&root).unwrap();
    root
}

/// The reach a box of `spec` in `work` is built from, sealed now under
/// `home` as admission seals it, Git asked where its directories are
/// (U8a2c).
fn sealed(spec: &HandsSpec, work: &Path, home: &Path) -> Sealed {
    seal(spec, home, work, &git_facts(work), None)
}

/// A canonical temporary root holding an existing worktree, `work`. The
/// session's placement tests share it.
pub(in crate::hands) fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    std::fs::create_dir(&work).unwrap();
    (dir, root, work)
}

/// The root of the run state `tmp` names under a HOME of the test's own,
/// `tmp/home`, made (#1091 ar14, W2): no test's run-state root stands
/// under the real HOME.
pub(in crate::hands) fn homed(tmp: &Path) -> super::Keyed {
    use std::os::unix::fs::PermissionsExt;
    let home = tmp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    for made in [tmp, &home] {
        std::fs::set_permissions(made, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    super::Keyed::of(&home, tmp)
}

/// The argv of a workspace box of `spec` over `work`, handed `artifacts`
/// and built from `reach`, its private tree and its session under `dir`
/// (the box makes them), no git identity and no bundle (U8a2c).
fn boxed_from(
    spec: &HandsSpec,
    work: &Path,
    artifacts: &Path,
    reach: &Sealed,
    dir: &Path,
) -> std::io::Result<Vec<String>> {
    held_from(spec, work, artifacts, reach, dir).map(described)
}

/// [`boxed_from`]'s box itself, holding the handles it mounts (U8k).
fn held_from(
    spec: &HandsSpec,
    work: &Path,
    artifacts: &Path,
    reach: &Sealed,
    dir: &Path,
) -> std::io::Result<Boxed> {
    // Bound first: Rust 1.88, the MSRV, does not extend a temporary's life
    // into a struct literal.
    let session = Anchor::open(&dir.join("session"))?;
    let writes = OverlayWrites::Session(&session);
    let scratch = Anchor::open(dir)?.below(Path::new("scratch"))?;
    let workspace = Workspace {
        masks: super::sealed::Masks::Named,
        spec,
        workdir: work,
        artifacts,
        sealed: reach,
        scratch: &scratch,
        writes,
        identity: &[],
        bundle_root: None,
    };
    allow_boxed_without_sysfs();
    workspace.boxed(&one("true"))
}

/// Inside a seat's hands box (`BROKKR_HANDS_BOX=1`), `/sys` is unmounted, so
/// unit tests building a box against the live host plant an empty loop list
/// unless they already planted one. Outside a box (including CI), the real
/// `/sys/block` is read unchanged (#1091 ar22, H7).
pub(super) fn allow_boxed_without_sysfs() {
    #[cfg(target_os = "linux")]
    if server::boxed() {
        super::sealed::LOOP_BACKINGS.with_borrow_mut(|slot| {
            if slot.is_none() {
                *slot = Some(Ok(Vec::new()));
            }
        });
    }
}

/// A box's argv, each descriptor it mounts, or reads an overlay's lower
/// layer through, named by the host path its handle was opened at (U8k):
/// what an argv pin reads.
fn described(boxed: Boxed) -> Vec<String> {
    let numbers: Vec<(String, String)> = (boxed.held().iter())
        .map(|(path, fd)| (fd.as_raw_fd().to_string(), path.display().to_string()))
        .collect();
    let mut argv = boxed.into_argv();
    for at in 1..argv.len() {
        let held = match argv[at - 1].as_str() {
            "--bind-fd" | "--ro-bind-fd" => Some(argv[at].as_str()),
            "--overlay-src" => argv[at].strip_prefix("/proc/self/fd/"),
            _ => None,
        };
        let named = (numbers.iter()).find(|(number, _)| held == Some(number.as_str()));
        if let Some((_, path)) = named {
            argv[at] = path.clone();
        }
    }
    argv
}

/// The argv of a workspace box over `dir`: its workdir at `work`, its
/// reach sealed under `dir/home` ([`boxed_from`]) — the skeleton most argv
/// pins start from. #570 moved it here out of its second copy.
fn workspace_argv(spec: &HandsSpec, work: &Path, dir: &Path) -> std::io::Result<Vec<String>> {
    let reach = sealed(spec, work, &dir.join("home"));
    boxed_from(spec, work, &artifact_root(dir), &reach, dir)
}

/// `git` run with `args` in `repo`, which must succeed.
pub(in crate::hands) fn git(repo: &Path, args: &[&str]) {
    let ran = Command::new("git").args(args).current_dir(repo).output();
    let ran = ran.unwrap();
    assert!(
        ran.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

/// A repository at `repo` with one commit, made by an identity of its own.
fn committed(repo: &Path) {
    std::fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q"]);
    std::fs::write(repo.join("file"), "base\n").unwrap();
    git(repo, &["add", "file"]);
    let who = [
        "-c",
        "user.name=Seat",
        "-c",
        "user.email=seat@example.invalid",
    ];
    git(
        repo,
        &[&who[..], &["commit", "-qm", "base", "--no-gpg-sign"]].concat(),
    );
}

/// A repository at `main` with one commit, and a linked worktree of it,
/// detached, at `linked`.
fn linked_worktree(main: &Path, linked: &Path) {
    committed(main);
    git(
        main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &linked.to_string_lossy(),
        ],
    );
}

#[cfg(target_os = "linux")]
/// Whether a boundary proof can build a real namespace here. A proof
/// that cannot is logged as a skip, or failed outright on a host that
/// declared [`BOUNDARY_EVIDENCE_ENV`]: a skipped proof prints `... ok`
/// and is otherwise indistinguishable from a pass (decision 0054).
fn can_create_namespace() -> bool {
    if std::env::var_os(HANDS_BOX_ENV).is_some() {
        return false;
    }
    let Ok(bwrap) = require_bwrap() else {
        return false;
    };
    Command::new(bwrap)
        .args(["--ro-bind", "/", "/", "--", "true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Each further user namespace a boxed command tries to make, and what it
/// says failing (U8j): the box's own limit, ENOSPC, in util-linux's words
/// and bubblewrap's, where a host restricting them itself says EPERM.
#[cfg(target_os = "linux")]
const NESTED: [(&str, &str); 2] = [
    (
        "unshare -Ur true",
        "unshare: unshare failed: No space left on device\n",
    ),
    (
        "bwrap --ro-bind / / true",
        "bwrap: Creating new namespace failed: nesting depth or \
         /proc/sys/user/max_*_namespaces exceeded (ENOSPC)\n",
    ),
];

#[test]
fn the_spec_vocabulary_is_closed_and_the_string_is_the_default() {
    assert_eq!(spec_of(json!("workspace")), HandsSpec::default());
    let full = spec_of(json!({
        "kind": "workspace",
        "network": true,
        "binds": [
            {"path": "~/.cargo", "mode": "rw", "mask": ["credentials.toml"]},
            {"path": "/opt/toolchain", "mode": "ro"},
            {"path": "~/.cache", "mode": "overlay"}
        ]
    }));
    assert!(full.network);
    assert_eq!(full.binds.len(), 3);
    assert_eq!(full.binds[0].mode, BindMode::Rw);
    assert_eq!(full.binds[0].mask, ["credentials.toml"]);
    assert_eq!(full.binds[1].mode, BindMode::Ro);
    assert_eq!(full.binds[2].mode, BindMode::Overlay);
    assert_eq!(HandsSpec::parse(&full.to_value()).unwrap(), full);
    assert_eq!(spec_of(json!({"kind": "workspace"})), HandsSpec::default());

    for (bad, names) in [
        (json!("gloves"), "not a known kind"),
        (json!(7), "must be \"workspace\" or an object"),
        (
            json!({"kind": "workspace", "gloves": 1}),
            "unknown key 'gloves'",
        ),
        (json!({"kind": "mitten"}), "kind must be"),
        (json!({}), "kind must be"),
        (
            json!({"kind": "workspace", "network": "yes"}),
            "network must be a boolean",
        ),
        (
            json!({"kind": "workspace", "binds": {}}),
            "binds must be an array",
        ),
        (
            json!({"kind": "workspace", "binds": [7]}),
            "entry must be an object",
        ),
        (
            json!({"kind": "workspace", "binds": [{"path": "/x", "mode": "ro", "extra": 1}]}),
            "unknown key 'extra'",
        ),
        (
            json!({"kind": "workspace", "binds": [{"mode": "ro"}]}),
            "needs a non-empty 'path'",
        ),
        (
            json!({"kind": "workspace", "binds": [{"path": "", "mode": "ro"}]}),
            "needs a non-empty 'path'",
        ),
        (
            json!({"kind": "workspace", "binds": [{"path": "/x", "mode": "rwx"}]}),
            "needs mode",
        ),
        (
            json!({"kind": "workspace", "binds": [{"path": "/x", "mode": "ro", "mask": "a"}]}),
            "mask must be an array",
        ),
        (
            json!({"kind": "workspace", "binds": [{"path": "/x", "mode": "ro", "mask": ["a/b"]}]}),
            "without a slash",
        ),
        (
            json!({"kind": "workspace", "binds": [{"path": "/x", "mode": "ro", "mask": [""]}]}),
            "without a slash",
        ),
    ] {
        let error = HandsSpec::parse(&bad).unwrap_err();
        assert!(error.contains(names), "{bad}: {error}");
    }
}

#[test]
fn home_expands_only_the_tilde_prefix() {
    let home = Path::new("/home/runner");
    assert_eq!(
        expand_home("~/.cargo", home),
        PathBuf::from("/home/runner/.cargo")
    );
    assert_eq!(expand_home("/opt/x", home), PathBuf::from("/opt/x"));
    assert_eq!(expand_home("~tilde", home), PathBuf::from("~tilde"));
}

/// Unix only: the argv it checks names Unix paths, and the box is Linux's.
#[cfg(unix)]
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn the_namespace_is_built_from_an_empty_root_and_binds_what_the_spec_names() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let (cargo, npm) = (home.join(".cargo"), home.join(".npm"));
    let (workdir, bundle) = (dir.path().join("work"), dir.path().join("bundle"));
    for made in [&cargo, &npm, &workdir, &bundle] {
        std::fs::create_dir_all(made).unwrap();
    }
    std::fs::write(cargo.join("credentials.toml"), "secret").unwrap();
    let (scratch, session) = (dir.path().join("scratch"), dir.path().join("session"));
    let artifacts = artifact_root(dir.path());
    let spec = spec_of(json!({
        "kind": "workspace",
        "binds": [
            {"path": "~/.cargo", "mode": "overlay", "mask": ["credentials.toml", "absent.toml"]},
            {"path": "~/.rustup", "mode": "ro"},
            {"path": "/opt/scratchpad", "mode": "rw"},
            {"path": "~/.npm", "mode": "overlay"}
        ]
    }));
    let none: &[(String, String)] = &[];
    // A box beside the engine's artifact root, its overlays in the session,
    // built from the reach sealed for it in its workdir as it stands.
    // Its scratch is made below the scratch's parent, held as the walk's
    // anchor, as a session's is (#1091 ar7).
    let build = |spec, workdir: &Path, scratch: &Path, identity, bundle_root: Option<&Path>| {
        let at = &Anchor::open(scratch.parent().unwrap())?;
        let scratch = &at.below(Path::new(scratch.file_name().unwrap()))?;
        let held = Anchor::open(&session)?;
        let (writes, artifacts) = (OverlayWrites::Session(&held), &artifacts);
        let sealed = &sealed(spec, workdir, &home);
        let workspace = Workspace {
            masks: super::sealed::Masks::Named,
            spec,
            workdir,
            artifacts,
            sealed,
            scratch,
            writes,
            identity,
            bundle_root,
        };
        allow_boxed_without_sysfs();
        workspace.boxed(&one("true")).map(described)
    };
    let argv = build(&spec, &workdir, &scratch, none, Some(&bundle)).unwrap();
    let text = argv.join(" ");
    assert_eq!(argv[0], "bwrap");
    assert!(text.contains("--unshare-net"), "no network by default");
    assert!(text.contains("--clearenv"));
    assert!(text.contains("--setenv BROKKR_HANDS_BOX 1"));
    assert!(!text.contains("--bind / /"), "never the host root");
    // Each source is bound from the handle on the path sealed for it
    // (U8a2c, U8k), canonical, at the path the box names it by: they differ
    // where the temporary directory lies behind a link, as macOS's /var does.
    let real = |path: &Path| std::fs::canonicalize(path).unwrap();
    let w = workdir.display();
    assert!(
        text.contains(&format!("--bind-fd {} {w}", real(&workdir).display())),
        "{text}"
    );
    assert!(text.contains(&format!("--ro-bind {} {SANDBOX_BUNDLE}", bundle.display())));
    let upper = session.join("overlay/0/upper");
    let work = session.join("overlay/0/work");
    assert!(
        text.contains(&format!(
            "--ro-bind-fd {s} {c} --overlay-src {s} --overlay {u} {k} {c}",
            s = real(&cargo).display(),
            c = cargo.display(),
            u = upper.display(),
            k = work.display()
        )),
        "{text}"
    );
    assert!(
        upper.is_dir() && work.is_dir(),
        "the upper layer lives in the session"
    );
    assert!(text.contains(&format!(
        "--ro-bind /dev/null {}",
        cargo.join("credentials.toml").display()
    )));
    assert!(
        !text.contains("absent.toml"),
        "a mask over nothing binds nothing"
    );
    // A source sealed absent, with no identity, has no handle and is not
    // mounted at all (U8k), read-only or writable.
    let rustup = home.join(".rustup");
    assert!(!text.contains(&format!("{r} {r}", r = rustup.display())));
    assert!(
        text.contains("--ro-bind-try /usr/include /usr/include"),
        "the libc headers are toolchain, or a boxed gate cannot compile C"
    );
    assert!(!text.contains("/opt/scratchpad /opt/scratchpad"));
    assert!(text.contains(&format!("--setenv NPM_CONFIG_CACHE {}", npm.display())));
    assert!(text
        .contains("--setenv GIT_CONFIG_PARAMETERS 'commit.gpgsign'='false' --setenv CARGO_HOME"));
    assert!(!text.contains("--tmpfs"), "no git, nothing to mask");
    assert!(text.ends_with(&format!("--chdir {} -- true", workdir.display())));
    assert!(scratch.join("etc/passwd").is_file());
    assert!(scratch.join("home").is_dir());

    // A primary checkout: the git dir sits inside the worktree, so it is
    // not bound again, but its hooks are hidden and its config read-only.
    let primary = dir.path().join("main");
    committed(&primary);
    let identity = [("GIT_AUTHOR_NAME".to_string(), "Seat".to_string())];
    let argv = build(&spec, &primary, &scratch, &identity, None).unwrap();
    let text = argv.join(" ");
    assert!(!text.contains(&format!("{g} {g}", g = primary.join(".git").display())));
    assert!(text.contains(&format!("--tmpfs {}", primary.join(".git/hooks").display())));
    assert!(text.contains(&format!(
        "--ro-bind-fd {s} {c}",
        s = real(&primary).join(".git/config").display(),
        c = primary.join(".git/config").display()
    )));
    assert!(text.contains("--setenv GIT_AUTHOR_NAME Seat"));

    // A `git worktree`: the common dir is elsewhere and must be bound.
    let (second, linked) = (dir.path().join("second"), dir.path().join("wt"));
    linked_worktree(&second, &linked);
    // Git names the common directory by its canonical path, as the
    // worktree's own `.git` file records it, so the box binds it there.
    let common = real(&second.join(".git"));
    let argv = build(&spec, &linked, &scratch, none, None).unwrap();
    let text = argv.join(" ");
    assert!(text.contains(&format!("--bind-fd {g} {g}", g = common.display())));
    assert!(text.contains(&format!("--tmpfs {}", common.join("hooks").display())));

    let open = spec_of(json!({"kind": "workspace", "network": true}));
    let argv = build(&open, &workdir, &scratch, none, None).unwrap();
    assert!(!argv.iter().any(|part| part == "--unshare-net"));

    assert_relative_workdir(|workdir| build(&open, workdir, &scratch, none, None));

    // A scratch that cannot be created is an error, never a half box;
    // and so is an overlay layer that cannot be made.
    let blocked = dir.path().join("file");
    std::fs::write(&blocked, "").unwrap();
    assert!(build(&open, &workdir, &blocked, none, None).is_err());
    let overlay_only =
        spec_of(json!({"kind": "workspace", "binds": [{"path": "/opt/x", "mode": "overlay"}]}));
    let reach = sealed(&overlay_only, &workdir, &home);
    let layered = dir.path().join("layered");
    let (held, at) = (
        Anchor::open(&layered).unwrap(),
        Anchor::open(dir.path()).unwrap(),
    );
    std::fs::write(layered.join("overlay"), "").unwrap();
    let scratch = at.below(Path::new("scratch")).unwrap();
    let workspace = Workspace {
        masks: super::sealed::Masks::Named,
        spec: &overlay_only,
        workdir: &workdir,
        artifacts: &artifacts,
        sealed: &reach,
        scratch: &scratch,
        writes: OverlayWrites::Session(&held),
        identity: none,
        bundle_root: None,
    };
    assert!(workspace.boxed(&one("true")).is_err());
}

/// A relative workdir is bound and entered at its absolute path — a
/// relative destination would land the worktree over the box's root
/// and shadow /runtime before the bundle mounts there — and the empty
/// path, which has no absolute form, is an error rather than a box
/// rooted nowhere. Inside a seat's hands box, `.` is a bind-mounted
/// host block filesystem while `/dev` hides block devices and `/sys` is
/// unmounted, so H5 rightly refuses it (#1091 ar21, H5).
#[cfg(unix)]
fn assert_relative_workdir(build: impl Fn(&Path) -> std::io::Result<Vec<String>>) {
    if server::boxed() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "a seat's hands box hides /dev block devices and /sys, so H5 refuses a bind-mounted host workdir",
        );
    } else {
        let relative = build(Path::new(".")).unwrap();
        let here = std::path::absolute(".").unwrap();
        let here = namespace_path(&here);
        let relative_text = relative.join(" ");
        assert!(
            relative_text.contains(&format!("--bind-fd {here} {here}")),
            "{relative_text}"
        );
        assert!(relative_text.contains(&format!("--chdir {here} --")));
        assert!(!relative.iter().any(|part| part == "."));
    }
    assert!(build(Path::new("")).is_err());
}

/// A stand-in `bwrap` in `dir` that records the argv its caller hands it,
/// each argument NUL-terminated, and exits 0: a real caller's argv,
/// captured without opening a box. It is staged beside its path and
/// renamed in, so no writer still holds it when it runs (ETXTBSY).
#[cfg(unix)]
fn recording_bwrap(dir: &Path) -> (PathBuf, PathBuf) {
    let (bwrap, record) = (dir.join("bwrap"), dir.join("argv"));
    let staged = dir.join("bwrap.staged");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\000' \"$@\" > '{}'\n",
        record.display()
    );
    std::fs::write(&staged, script).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&staged, mode).unwrap();
    std::fs::rename(&staged, &bwrap).unwrap();
    (bwrap, record)
}

/// The argv the recording `bwrap` was last run with, its own name first.
#[cfg(unix)]
fn recorded(record: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(record).unwrap();
    let arguments = text.split_terminator('\0').map(String::from);
    std::iter::once("bwrap".to_string())
        .chain(arguments)
        .collect()
}

/// `argv` with the number each descriptor mount names read as `<fd>`: it
/// is the launching process's own (U8k).
#[cfg(unix)]
fn unnumbered(mut argv: Vec<String>) -> Vec<String> {
    for at in 1..argv.len() {
        match argv[at - 1].as_str() {
            "--bind-fd" | "--ro-bind-fd" => argv[at] = "<fd>".to_string(),
            "--overlay-src" if argv[at].starts_with("/proc/self/fd/") => {
                argv[at] = "/proc/self/fd/<fd>".to_string();
            }
            _ => {}
        }
    }
    argv
}

/// The whole argv, flag by flag and mount by mount, that the workspace
/// box's caller `execute_in` and the exec box's caller `run_boxed_in`
/// each hand bubblewrap: the namespace builder's prefix, toolchain and
/// identity, then the workspace's own mounts, environment and command.
/// Order is part of the boundary, because a later mount shadows an
/// earlier one (U6c3); both argv are captured from the callers, never
/// rebuilt beside them (U6c4).
#[cfg(unix)]
#[test]
fn the_workspace_and_exec_argv_keep_their_exact_order_and_identity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = root.join("home");
    let cargo = home.join(".cargo");
    std::fs::create_dir_all(&cargo).unwrap();
    std::fs::write(cargo.join("credentials.toml"), "secret").unwrap();
    for bound in ["tools", "pad"] {
        std::fs::create_dir(home.join(bound)).unwrap();
    }
    let (work, bundle) = (root.join("work"), root.join("bundle"));
    // A linked worktree, its Git common directory outside it.
    let (main, common) = (root.join("main"), root.join("main/.git"));
    linked_worktree(&main, &work);
    let artifacts = artifact_root(&work.join(".forge"));
    let (scratch, session) = (root.join("scratch"), root.join("session"));
    let git = [("GIT_AUTHOR_NAME".to_string(), "Seat".to_string())];
    let spec = spec_of(json!({"kind": "workspace", "binds": [
        {"path": "~/.cargo", "mode": "overlay", "mask": ["credentials.toml"]},
        {"path": "~/tools", "mode": "ro"},
        {"path": "~/pad", "mode": "rw"}
    ]}));
    let reach = sealed(&spec, &work, &home);
    let (bwrap, record) = recording_bwrap(&root);
    let expected = |net: &str, bundle: &str, overlay: String, exec: &str, run: &str| {
        let mut argv: Vec<String> = format!(
            "bwrap --die-with-parent --new-session --unshare-user --disable-userns \
             --assert-userns-disabled --unshare-pid --unshare-ipc --unshare-uts \
             --unshare-cgroup-try --cap-drop ALL {net} --clearenv \
             --setenv {HANDS_BOX_ENV} 1 --proc /proc --dev /dev --dir /runtime --dir /etc \
             --dir /home --dir /root --dir /run --dir /usr"
        )
        .split_whitespace()
        .map(String::from)
        .collect();
        for host in HOST_TOOLCHAIN_BINDS {
            argv.extend(["--ro-bind-try", host, host].map(String::from));
        }
        let (w, c) = (work.display(), common.display());
        let (k, h) = (cargo.display(), home.display());
        // The identity is mounted from the handles it was written
        // through, in the call's held scratch (#1091 ar7).
        argv.extend(
            format!(
                "--ro-bind-fd <fd> /etc/passwd --ro-bind-fd <fd> /etc/group \
                 --ro-bind-fd <fd> /etc/hosts \
                 --ro-bind-fd <fd> /etc/nsswitch.conf \
                 --bind-fd <fd> {SANDBOX_HOME} --bind-fd <fd> /tmp --bind-fd <fd> {w} \
                 {bundle} --bind-fd <fd> {c} --tmpfs {c}/hooks \
                 --ro-bind-fd <fd> {c}/config --bind-fd <fd> {w}/.forge {overlay} \
                 --ro-bind /dev/null {k}/credentials.toml --ro-bind-fd <fd> {h}/tools \
                 --bind-fd <fd> {h}/pad {exec} \
                 --ro-bind-fd <fd> {w}/.forge/artifacts --setenv HOME {SANDBOX_HOME} \
                 --setenv USER runner --setenv LOGNAME runner --setenv TMPDIR /tmp \
                 --setenv TMP /tmp --setenv TEMP /tmp \
                 --setenv PATH /runtime:{k}/bin:/usr/local/bin:/usr/bin:/bin \
                 --setenv LANG C.UTF-8 --setenv LC_ALL C.UTF-8 --setenv CI true \
                 --setenv DISABLE_AUTOUPDATER 1 --setenv DISABLE_TELEMETRY 1 \
                 --setenv GIT_CONFIG_PARAMETERS 'commit.gpgsign'='false' \
                 --setenv CARGO_HOME {k} \
                 --setenv GIT_AUTHOR_NAME Seat --chdir {w} -- {run}"
            )
            .split_whitespace()
            .map(String::from),
        );
        argv
    };
    let k = cargo.display();
    let layer = session.join("overlay/0");
    let lower = format!("--ro-bind-fd <fd> {k} --overlay-src /proc/self/fd/<fd>");
    let workspace = format!(
        "{lower} --overlay {u} {v} {k}",
        u = layer.join("upper").display(),
        v = layer.join("work").display()
    );
    // One call of the workspace tool: its session's overlays, no bundle.
    let timeout = Duration::from_secs(30);
    allow_boxed_without_sysfs();
    let called = execute_in(
        &bwrap, &spec, &work, &artifacts, &reach, &scratch, &session, &git, "true", timeout,
    );
    assert_eq!(called.unwrap().exit_code, 0);
    assert_eq!(
        unnumbered(recorded(&record)),
        expected("--unshare-net", "", workspace, "", "/bin/bash -lc true")
    );

    assert_exec_box_argv(
        (&bwrap, &record, &work, &home, &artifacts, &session, &bundle),
        (&spec.binds, &git, &lower, &k),
        |network, bundled, overlay, exec, run| expected(network, bundled, overlay, exec, run),
    );
}

fn assert_exec_box_argv(
    paths: (&Path, &Path, &Path, &Path, &Path, &Path, &Path),
    extra: (&[Bind], &[(String, String)], &str, &std::path::Display<'_>),
    expected: impl Fn(&str, &str, String, &str, &str) -> Vec<String>,
) {
    let (bwrap, record, work, home, artifacts, session, bundle) = paths;
    let (binds, git, lower, k) = extra;
    let mut exec_spec = spec_of(json!({"kind": "workspace", "network": true}));
    exec_spec.binds = binds.to_vec();
    let exec_reach = sealed(&exec_spec, work, home);
    allow_boxed_without_sysfs();
    let boxed = run_boxed_in(
        bwrap,
        &exec_spec,
        work,
        artifacts,
        &exec_reach,
        session,
        git,
        Some(bundle),
        &one("true"),
    );
    assert_eq!(boxed, Ok(0));
    let ram = format!("{lower} --tmp-overlay {k}");
    let bundled = format!("--ro-bind {} {SANDBOX_BUNDLE}", bundle.display());
    let exe = std::env::current_exe().unwrap();
    let exec = format!("--ro-bind-fd <fd> {}", exe.display());
    assert_eq!(
        unnumbered(recorded(record)),
        expected("", &bundled, ram, &exec, "true")
    );
}

/// The identity the namespace builder generates for every box: the
/// engine's own ids under `runner`, a files-only resolver, and nothing
/// copied from the host's /etc (U6c3).
#[test]
fn the_generated_identity_is_the_engines_own_and_resolves_from_files() {
    let dir = tempfile::tempdir().unwrap();
    let held = Anchor::open(&dir.path().canonicalize().unwrap()).unwrap();
    let etc_dir = held.path().join("etc");
    let mut namespace = Namespace::open(Profile::Workspace, false);
    namespace.identity(&held, Path::new("etc")).unwrap();
    let (uid, gid) = ids();
    let etc = |name: &str| std::fs::read_to_string(etc_dir.join(name)).unwrap();
    assert_eq!(
        etc("passwd"),
        format!("runner:x:{uid}:{gid}:brokkr hands:{SANDBOX_HOME}:/bin/sh\n")
    );
    assert_eq!(etc("group"), format!("runner:x:{gid}:\n"));
    assert_eq!(
        etc("hosts"),
        "127.0.0.1 localhost\n::1 localhost ip6-localhost ip6-loopback\n"
    );
    assert_eq!(etc("nsswitch.conf"), "hosts: files\n");
}

#[test]
fn overlays_need_a_bubblewrap_that_has_them() {
    assert_eq!(parse_version("bubblewrap 0.11.0"), Some((0, 11, 0)));
    assert_eq!(parse_version("bubblewrap 0.9.0"), Some((0, 9, 0)));
    assert_eq!(parse_version("bubblewrap 1.2"), Some((1, 2, 0)));
    assert_eq!(parse_version("bubblewrap"), None);
    assert_eq!(parse_version(""), None);
    assert_eq!(parse_version("bubblewrap x.y"), None);

    let plain = HandsSpec::default();
    let overlaid =
        spec_of(json!({"kind": "workspace", "binds": [{"path": "/opt/x", "mode": "overlay"}]}));
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-bwrap");
    assert!(
        overlay_supported(&plain, &missing).is_ok(),
        "no overlay, no question"
    );
    let refusal = overlay_supported(&overlaid, &missing).unwrap_err();
    assert!(refusal.contains("0.11 or newer"), "{refusal}");
    // The rule on the reported string: no script is written and executed
    // here, because another test's fork can hold a fresh file open and
    // turn its exec into "text file busy". 0.10.0 parses neither
    // `--overlay-src` nor `--tmp-overlay`: both first ship in 0.11.0.
    assert_eq!(
        overlay_supported_by("bubblewrap 0.10.0", &missing).unwrap_err(),
        format!(
            "hands bind mode 'overlay' needs bubblewrap 0.11 or newer; {} reports \"bubblewrap 0.10.0\"",
            missing.display()
        )
    );
    for (reported, ok) in [
        ("bubblewrap 0.9.0", false),
        ("bubblewrap 0.10.0", false),
        ("bubblewrap 0.10.9", false),
        ("bubblewrap 0.11.0", true),
        ("bubblewrap 0.12.0", true),
        ("", false),
    ] {
        assert_eq!(
            overlay_supported_by(reported, &missing).is_ok(),
            ok,
            "{reported:?}"
        );
    }
    #[cfg(target_os = "linux")]
    if let Ok(real) = require_bwrap() {
        assert!(
            overlay_supported(&overlaid, &real).is_ok(),
            "this machine's bwrap has overlays"
        );
    }
}

#[test]
fn bwrap_is_required_not_simulated() {
    let dir = tempfile::tempdir().unwrap();
    let error = bwrap_on(dir.path().as_os_str()).unwrap_err();
    assert!(error.contains("never simulated"));
    let fake = dir.path().join("bwrap");
    std::fs::write(&fake, "").unwrap();
    assert_eq!(bwrap_on(dir.path().as_os_str()).unwrap(), fake);
    assert_eq!(
        io_context::<()>(Err(std::io::Error::other("boom")), "doing"),
        Err("hands doing: boom".to_string())
    );
    assert_eq!(io_context(Ok(1), "doing"), Ok(1));
    let session = Session::create_under(dir.path(), "test").unwrap();
    assert!(session.path().is_dir());
}

#[test]
fn the_rendering_labels_every_section_and_output_is_bounded_while_draining() {
    let full = Executed {
        stdout: "out".into(),
        stderr: "err".into(),
        exit_code: 3,
        timed_out: true,
    };
    assert_eq!(
        full.render(),
        "out\n[stderr]\nerr\n[timed out]\n[exit code: 3]"
    );
    let quiet = Executed {
        stdout: String::new(),
        stderr: String::new(),
        exit_code: 0,
        timed_out: false,
    };
    assert_eq!(quiet.render(), "[exit code: 0]");
    assert_eq!(rendered(b"small", false), "small");
    let big = vec![b'a'; OUTPUT_BYTES + 10];
    let (kept, truncated) = drain_bounded(Cursor::new(big));
    assert_eq!(kept.len(), OUTPUT_BYTES);
    assert!(truncated);
    assert!(rendered(&kept, truncated)
        .ends_with(&format!("[output truncated at {OUTPUT_BYTES} bytes]")));
    let (kept, truncated) = drain_bounded(Cursor::new(b"tiny".to_vec()));
    assert_eq!((kept.as_slice(), truncated), (&b"tiny"[..], false));
    // Exactly the bound fits whole: nothing was cut (#419).
    let (kept, truncated) = drain_bounded(Cursor::new(vec![b'a'; OUTPUT_BYTES]));
    assert_eq!((kept.len(), truncated), (OUTPUT_BYTES, false));
}

/// A toolchain variable follows its own bind and no other: a box that
/// binds none of the three toolchain homes is handed none of them (#419).
#[test]
fn a_toolchain_variable_is_set_by_its_own_bind_only() {
    let dir = tempfile::tempdir().unwrap();
    // A worktree beside the HOME, never holding it (#1091 ar14, W4).
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let toolchain = |raw: Value| -> Vec<String> {
        let argv = workspace_argv(&spec_of(raw), &work, dir.path()).unwrap();
        argv.windows(2)
            .filter(|pair| pair[0] == "--setenv")
            .map(|pair| pair[1].clone())
            .filter(|key| ["CARGO_HOME", "RUSTUP_HOME", "NPM_CONFIG_CACHE"].contains(&key.as_str()))
            .collect()
    };
    let bind = |path: &str| json!({"kind": "workspace", "binds": [{"path": path, "mode": "ro"}]});
    assert_eq!(toolchain(bind("/opt/scratchpad")), Vec::<String>::new());
    assert_eq!(toolchain(bind("~/.rustup")), ["RUSTUP_HOME"]);
}

/// The box's `runner` is the engine's own uid and gid, as the host's
/// `id` reports them (#419).
#[test]
fn the_box_identity_is_the_engines_own() {
    let id = |flag: &str| -> u32 {
        let out = Command::new("/usr/bin/id").arg(flag).output().unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    };
    assert_eq!(ids(), (id("-u"), id("-g")));
}

fn fake_run(
    _: &HandsSpec,
    _: &Path,
    _: &Path,
    _: &Path,
    command: &str,
    timeout: Duration,
) -> Result<Executed, String> {
    if command == "explode" {
        return Err("the box refused".to_string());
    }
    Ok(Executed {
        stdout: format!("ran {command} for {}ms", timeout.as_millis()),
        stderr: String::new(),
        exit_code: if command == "false" { 1 } else { 0 },
        timed_out: false,
    })
}

#[test]
fn the_server_speaks_mcp_over_newline_delimited_json_rpc() {
    let workdir = Path::new("/work");
    let spec = HandsSpec::default();
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"workspace","arguments":{"command":"ls","timeoutMs":500}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"workspace","arguments":{"command":"false"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"workspace","arguments":{"command":"explode"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":7,"method":"resources/list"}"#,
        "\n",
        "not json",
        "\n",
    );
    let mut output = Vec::new();
    serve(
        Cursor::new(input),
        &mut output,
        workdir,
        Path::new("/artifacts"),
        workdir,
        &spec,
        &fake_run,
    )
    .unwrap();
    let replies: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        replies.len(),
        8,
        "one reply per request, none per notification"
    );
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "brokkr-hands");
    assert_eq!(replies[1]["result"]["tools"][0]["name"], TOOL_NAME);
    assert_eq!(
        replies[2]["result"]["content"][0]["text"],
        "ran ls for 500ms\n[exit code: 0]"
    );
    assert_eq!(replies[2]["result"]["isError"], false);
    assert_eq!(replies[3]["result"]["isError"], true);
    assert_eq!(
        replies[4]["result"]["content"][0]["text"],
        "the box refused"
    );
    assert_eq!(replies[4]["result"]["isError"], true);
    assert_eq!(replies[5]["result"], json!({}));
    assert_eq!(replies[6]["error"]["code"], -32601);
    assert_eq!(replies[7]["error"]["code"], -32700);
    assert_eq!(replies[7]["id"], Value::Null);

    // The default protocol version when the client names none.
    let reply = handle(
        r#"{"jsonrpc":"2.0","id":9,"method":"initialize"}"#,
        workdir,
        Path::new("/artifacts"),
        workdir,
        &spec,
        &fake_run,
    )
    .unwrap();
    assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn tool_arguments_are_exactly_the_two_the_schema_names() {
    let workdir = Path::new("/work");
    let spec = HandsSpec::default();
    for (params, names) in [
        (
            json!({"name": "other", "arguments": {"command": "ls"}}),
            "unknown tool",
        ),
        (
            json!({"name": "workspace", "arguments": {"command": "ls", "shell": "zsh"}}),
            "unknown argument",
        ),
        (
            json!({"name": "workspace", "arguments": {"command": "   "}}),
            "1-16384",
        ),
        (
            json!({"name": "workspace", "arguments": {"command": "a".repeat(16_385)}}),
            "1-16384",
        ),
        (json!({"name": "workspace"}), "1-16384"),
        (
            json!({"name": "workspace", "arguments": {"command": "ls", "timeoutMs": 5}}),
            "timeoutMs",
        ),
        (
            json!({"name": "workspace", "arguments": {"command": "ls", "timeoutMs": "long"}}),
            "timeoutMs",
        ),
    ] {
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params})
            .to_string();
        let reply = handle(
            &line,
            workdir,
            Path::new("/artifacts"),
            workdir,
            &spec,
            &fake_run,
        )
        .unwrap();
        assert_eq!(reply["error"]["code"], -32602, "{params}");
        assert!(
            reply["error"]["message"].as_str().unwrap().contains(names),
            "{params}: {reply}"
        );
    }
    let (command, timeout) =
        call_arguments(&json!({"name": "workspace", "arguments": {"command": "ls"}})).unwrap();
    assert_eq!(
        (command.as_str(), timeout),
        ("ls", Duration::from_millis(DEFAULT_TIMEOUT_MS))
    );
}

struct FailingWriter;
impl Write for FailingWriter {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("closed"))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn transport_errors_surface_instead_of_being_swallowed() {
    let spec = HandsSpec::default();
    let w = Path::new("/w");
    let request = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    assert!(serve(
        Cursor::new(request),
        FailingWriter,
        w,
        Path::new("/artifacts"),
        w,
        &spec,
        &fake_run
    )
    .is_err());
    let invalid: &[u8] = &[0xff, b'\n'];
    let mut sink = Vec::new();
    assert!(serve(
        Cursor::new(invalid),
        &mut sink,
        w,
        Path::new("/artifacts"),
        w,
        &spec,
        &fake_run
    )
    .is_err());
}

#[test]
fn the_harness_config_names_this_binary_and_the_spec() {
    let spec = spec_of(json!({"kind": "workspace", "network": true}));
    let (work, artifacts) = (Path::new("/work"), Path::new("/state/artifacts"));
    let reach = seal(&spec, Path::new("/home"), work, &GitFacts::default(), None);
    let brokkr = Path::new("/usr/local/bin/brokkr");
    let config = mcp_config(brokkr, work, artifacts, &reach, &spec);
    assert_eq!(
        config["mcpServers"][SERVER_NAME]["command"],
        "/usr/local/bin/brokkr"
    );
    let args = serve_args(work, artifacts, &reach, &spec);
    let carried = [
        "--workdir",
        "/work",
        "--artifacts",
        "/state/artifacts",
        "--reach",
    ];
    assert_eq!(&args[..7], [&["hands", "serve"][..], &carried].concat());
    assert_eq!(serde_json::from_str::<Sealed>(&args[7]).unwrap(), reach);
    assert_eq!(args[8], "--spec");
    assert_eq!(
        HandsSpec::parse(&serde_json::from_str(&args[9]).unwrap()).unwrap(),
        spec
    );
    assert_eq!(config["mcpServers"][SERVER_NAME]["args"], json!(args));
    let definition = tool_definition();
    assert_eq!(definition["inputSchema"]["required"], json!(["command"]));
}

/// The box, for real: Linux with bubblewrap on PATH, which is where the
/// boundary is meant to hold and the only place it is claimed to.
#[cfg(target_os = "linux")]
#[test]
fn the_box_hides_the_host_and_holds_the_worktree() {
    if !can_create_namespace() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::write(workdir.join("note.txt"), "inside\n").unwrap();
    let host_secret = dir.path().join("host-secret");
    std::fs::write(&host_secret, "never\n").unwrap();
    let spec = HandsSpec::default();
    let owner = Session::placed_under(dir.path(), &workdir, "test");
    let (long, artifacts) = (Duration::from_secs(30), artifact_root(dir.path()));
    // The workspace tool over the worktree and session, beside the
    // engine's artifact root, built from the reach sealed for it.
    let run = |spec: &HandsSpec, command: &str, timeout| {
        let (reach, at) = (sealed(spec, &workdir, &dir.path().join("home")), &owner);
        execute(spec, &workdir, &artifacts, &reach, at, command, timeout).unwrap()
    };

    let seen = run(&spec, "cat note.txt && echo $HOME && pwd", long);
    assert_eq!(seen.exit_code, 0, "{}", seen.render());
    assert!(seen.stdout.contains("inside"));
    assert!(seen.stdout.contains(SANDBOX_HOME));
    assert!(seen.stdout.contains(&workdir.display().to_string()));

    let hidden = run(&spec, &format!("cat {}", host_secret.display()), long);
    assert_ne!(hidden.exit_code, 0, "the host file must be unreachable");
    assert!(!hidden.stdout.contains("never"));

    let wrote = run(&spec, "echo written > made.txt", long);
    assert_eq!(wrote.exit_code, 0, "{}", wrote.render());
    assert_eq!(
        std::fs::read_to_string(workdir.join("made.txt")).unwrap(),
        "written\n"
    );

    let killed = run(&spec, "kill -9 $$", long);
    assert!(!killed.timed_out);
    // bwrap reports a child killed by a signal as 128 + the signal.
    assert_eq!(killed.exit_code, 137, "{}", killed.render());

    let slow = run(&spec, "sleep 5", Duration::from_millis(300));
    assert!(slow.timed_out);
    assert!(slow.render().contains("[timed out]"));

    // Overlay: a write lands in the session's upper layer, never on the
    // host, and it is still there on the next call of the same session.
    let tool = dir.path().join("toolchain");
    std::fs::create_dir_all(tool.join("bin")).unwrap();
    std::fs::write(tool.join("bin/cargo"), "#!/bin/sh\necho host cargo\n").unwrap();
    let overlaid = spec_of(json!({
        "kind": "workspace",
        "binds": [{"path": tool.to_string_lossy(), "mode": "overlay"}]
    }));
    let bin = tool.join("bin/cargo");
    let wrote = run(
        &overlaid,
        &format!("echo evil > {b} && cat {b}", b = bin.display()),
        long,
    );
    assert_eq!(wrote.exit_code, 0, "{}", wrote.render());
    assert!(wrote.stdout.contains("evil"), "the box sees its own write");
    assert!(
        std::fs::read_to_string(&bin)
            .unwrap()
            .contains("host cargo"),
        "the host does not"
    );
    let again = run(&overlaid, &format!("cat {}", bin.display()), long);
    assert!(
        again.stdout.contains("evil"),
        "the upper layer lives for the session"
    );

    // A bwrap that is not there, and a scratch that cannot be made.
    let reach = sealed(&spec, &workdir, dir.path());
    let missing = execute_in(
        &dir.path().join("no-bwrap"),
        &spec,
        &workdir,
        &artifacts,
        &reach,
        &dir.path().join("scratch"),
        owner.path(),
        &[],
        "true",
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(missing.contains("could not spawn bwrap"));
    let file = dir.path().join("plain");
    std::fs::write(&file, "").unwrap();
    let blocked = execute_in(
        &require_bwrap().unwrap(),
        &spec,
        &workdir,
        &artifacts,
        &reach,
        &file.join("scratch"),
        owner.path(),
        &[],
        "true",
        Duration::from_secs(1),
    )
    .unwrap_err();
    // Its parent, a file, is no anchor to make it in (#1091 ar7).
    assert_eq!(blocked, "hands scratch: Not a directory (os error 20)");
}

/// #504: a single-shot exec box's overlay writes to a tmpfs inside the
/// box. The argv names no upper layer on the host, and the box sees its
/// own write while the host's file and the session's tree do not, so the
/// box's init has no host disk to sync as it unmounts.
#[cfg(target_os = "linux")]
#[test]
fn an_exec_box_writes_its_overlays_to_ram() {
    let dir = tempfile::tempdir().unwrap();
    let (workdir, tool) = (dir.path().join("work"), dir.path().join("toolchain"));
    std::fs::create_dir_all(&workdir).unwrap();
    std::fs::create_dir_all(&tool).unwrap();
    std::fs::write(tool.join("cargo"), "host\n").unwrap();
    let path = tool.to_string_lossy().into_owned();
    let spec = spec_of(json!({"kind": "workspace", "binds": [{"path": path, "mode": "overlay"}]}));
    let (home, none) = (dir.path().join("home"), &[]);
    let (at, artifacts) = (Anchor::open(dir.path()).unwrap(), artifact_root(dir.path()));
    let (reach, scratch) = (
        sealed(&spec, &workdir, &home),
        at.below(Path::new("scratch")),
    );
    let workspace = Workspace {
        masks: super::sealed::Masks::Named,
        spec: &spec,
        workdir: &workdir,
        artifacts: &artifacts,
        sealed: &reach,
        scratch: &scratch.unwrap(),
        writes: OverlayWrites::Ram,
        identity: none,
        bundle_root: None,
    };
    allow_boxed_without_sysfs();
    let boxed = workspace.boxed(&one("true")).unwrap();
    let argv = boxed.argv();
    let at = argv
        .iter()
        .position(|part| part == "--overlay-src")
        .unwrap();
    // The overlay's lower layer is read through the handle it is mounted
    // from beneath it (U8k); it lands where the spec names it.
    let (fd, held) = (&argv[at - 2], format!("/proc/self/fd/{}", argv[at - 2]));
    assert_eq!(
        argv[at - 3..at + 4],
        [
            "--ro-bind-fd",
            fd,
            &path,
            "--overlay-src",
            &held,
            "--tmp-overlay",
            &path
        ]
    );
    if !can_create_namespace() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
        return;
    }
    let session = dir.path().join("session");
    let write = format!("echo box > {path}/cargo && grep -qx box {path}/cargo");
    let command = ["/bin/sh".to_string(), "-c".to_string(), write];
    let bwrap = require_bwrap().unwrap();
    let ran = run_boxed_in(
        &bwrap, &spec, &workdir, &artifacts, &reach, &session, none, None, &command,
    );
    assert_eq!(ran, Ok(0), "the box sees its own write");
    assert_eq!(
        std::fs::read_to_string(tool.join("cargo")).unwrap(),
        "host\n"
    );
    let kept: Vec<_> = std::fs::read_dir(&session)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(kept, ["call"], "no upper layer in the session");
}

/// Ruling 6, for real: git works inside the box for a `git worktree`,
/// the seat commits unsigned under the host's identity, and neither
/// hooks nor config can be written from inside.
#[cfg(target_os = "linux")]
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn git_works_in_the_box_and_cannot_plant_a_hook() {
    if !can_create_namespace() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    let git = |cwd: &Path, args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["config", "user.name", "Host Operator"]);
    git(&main, &["config", "user.email", "host@example.invalid"]);
    git(&main, &["config", "commit.gpgsign", "true"]);
    git(&main, &["config", "gpg.program", "/nonexistent/gpg"]);
    std::fs::write(main.join("a.txt"), "a\n").unwrap();
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-q", "--no-gpg-sign", "-m", "base"]);
    let worktree = dir.path().join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            worktree.to_str().unwrap(),
            "-b",
            "slice",
        ],
    );
    let hooks = main.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\nexit 0\n").unwrap();

    let facts = git_facts(&worktree);
    // Git names the common directory by its canonical path.
    let common = std::fs::canonicalize(main.join(".git")).unwrap();
    assert_eq!(facts.common_dir.as_deref(), Some(common.as_path()));
    assert_eq!(
        facts.git_dir.as_deref(),
        Some(common.join("worktrees/wt").as_path()),
        "the per-worktree directory is distinct from the shared one"
    );
    assert!(facts
        .identity
        .iter()
        .any(|(k, v)| k == "GIT_COMMITTER_EMAIL" && v == "host@example.invalid"));
    git(&main, &["config", "user.name", ""]);
    assert!(!git_facts(&worktree)
        .identity
        .iter()
        .any(|(key, _)| key == "GIT_AUTHOR_NAME"));
    git(&main, &["config", "user.name", "Host Operator"]);
    // Not a repository: no git dir to mask (the identity is the host's
    // global one either way).
    assert_eq!(git_facts(dir.path()).git_dir, None);
    assert_eq!(git_facts(dir.path()).common_dir, None);

    let spec = HandsSpec::default();
    let owner = Session::placed_under(dir.path(), &worktree, "git");
    let (long, artifacts) = (Duration::from_secs(30), artifact_root(dir.path()));
    let reach = sealed(&spec, &worktree, dir.path());
    let run = |command: &str| execute(&spec, &worktree, &artifacts, &reach, &owner, command, long);
    let status = run("git status --porcelain && echo ok").unwrap();
    assert_eq!(status.exit_code, 0, "{}", status.render());
    let committed = run(
        "echo b > b.txt && git add b.txt && git commit -q -m boxed && git log -1 --format='%an <%ae> %G?'",
    )
    .unwrap();
    assert_eq!(committed.exit_code, 0, "{}", committed.render());
    assert!(
        committed
            .stdout
            .contains("Host Operator <host@example.invalid> N"),
        "unsigned, as the host: {}",
        committed.render()
    );
    assert_eq!(
        git(&worktree, &["log", "-1", "--format=%s"]),
        "boxed",
        "the commit reached the host's common dir"
    );
    let common = main.join(".git");
    let hooked = run(&format!(
        "ls {c}/hooks | wc -l; echo evil > {c}/hooks/post-checkout",
        c = common.display()
    ))
    .unwrap();
    assert!(
        hooked.stdout.starts_with('0'),
        "hooks are an empty tmpfs: {}",
        hooked.render()
    );
    assert!(
        !hooks.join("post-checkout").exists(),
        "nothing written to a hook reaches the host"
    );
    let config = run("git config --local core.hooksPath /evil").unwrap();
    assert_ne!(
        config.exit_code,
        0,
        "config is read-only: {}",
        config.render()
    );
    assert!(!std::fs::read_to_string(common.join("config"))
        .unwrap()
        .contains("evil"));
}

/// #717: a plain repository's `.git` stands inside the worktree, as in a
/// folder `brokkr init` scaffolded, and is writable in the box with it: a
/// seat stages and commits there, unsigned, as the host, while the hooks
/// stay an empty tmpfs.
#[cfg(target_os = "linux")]
#[test]
fn a_plain_repositorys_seat_commits_in_the_box() {
    if !can_create_namespace() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
        return;
    }
    let (_dir, root, work) = fixture();
    committed(&work);
    for (key, value) in [
        ("user.name", "Host Operator"),
        ("user.email", "host@example.invalid"),
        ("commit.gpgsign", "true"),
        ("gpg.program", "/nonexistent/gpg"),
    ] {
        git(&work, &["config", key, value]);
    }
    let spec = HandsSpec::default();
    let owner = Session::placed_under(&root, &work, "plain");
    let (artifacts, reach) = (
        artifact_root(&root),
        sealed(&spec, &work, &root.join("home")),
    );
    let command = "echo b > b.txt && git add b.txt && git commit -q -m boxed \
                   && git log -1 --format='%s %an %G?' && ls .git/hooks | wc -l";
    let long = Duration::from_secs(30);
    let ran = execute(&spec, &work, &artifacts, &reach, &owner, command, long).unwrap();
    assert_eq!(
        (ran.exit_code, ran.stdout.as_str()),
        (0, "boxed Host Operator N\n0\n"),
        "{}",
        ran.render()
    );
    let host = Command::new("git")
        .args(["log", "-1", "--format=%s"])
        .current_dir(&work)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&host.stdout), "boxed\n");
}

/// Decision 0054: a boundary proof that cannot open a namespace logs a
/// skip on a developer's laptop and FAILS on the host whose job is to
/// produce the evidence. Both answers are reachable from one process
/// because the requirement is passed in rather than read at the call
/// site, so neither arm rests on a process-wide environment change.
#[test]
fn a_skipped_boundary_proof_passes_only_where_the_evidence_is_optional() {
    skip_boundary_proof(false, "no bubblewrap here");
    // An empty value is not a declaration: a workflow expanding an unset
    // variable must not arm the gate for a leg with no namespace to open.
    assert!(!boundary_evidence_declared(None));
    assert!(!boundary_evidence_declared(Some(std::ffi::OsString::new())));
    assert!(boundary_evidence_declared(Some("1".into())));
    // And the host's own answer reads that same variable.
    let _ = boundary_evidence_required();
    assert_eq!(BOUNDARY_EVIDENCE_ENV, "BROKKR_REQUIRE_BOUNDARY_EVIDENCE");
}

#[test]
#[should_panic(expected = "must produce real boundary evidence")]
fn a_required_boundary_proof_may_not_skip() {
    skip_boundary_proof(true, "no bubblewrap here");
}

/// Decision 0054: the two git paths arrive one per line, so a path that
/// itself spans a line makes the answer ambiguous — and an ambiguous git
/// directory is no git directory. The box then has no git to bind, which
/// is the fail-closed reading.
#[cfg(unix)]
#[test]
fn a_git_directory_whose_path_spans_a_line_is_not_a_git_directory() {
    let dir = tempfile::tempdir().unwrap();
    let weird = dir.path().join("line\nbreak");
    std::fs::create_dir_all(&weird).unwrap();
    let out = Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&weird)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let facts = git_facts(&weird);
    assert_eq!(facts.git_dir, None);
    assert_eq!(facts.common_dir, None);
}

/// The same ambiguity read directly, so every arm of the parse is a plain
/// test: two non-empty lines and nothing else is the only shape that names
/// a git directory.
#[test]
fn two_non_empty_lines_and_nothing_else_are_a_git_directory() {
    let two = |reported: &str| {
        let (git_dir, common_dir) = parse_git_dirs(reported);
        (git_dir.map(|p| p.display().to_string()), common_dir)
    };
    assert_eq!(
        two("/repo/.git\n/repo/.git"),
        (
            Some("/repo/.git".to_string()),
            Some(PathBuf::from("/repo/.git"))
        )
    );
    // No trim: a path may end in a space.
    assert_eq!(
        two("/repo/.git \n/repo/.git \n"),
        (
            Some("/repo/.git ".to_string()),
            Some(PathBuf::from("/repo/.git "))
        )
    );
    // An empty line on either side, a missing line, or a third line makes
    // the answer ambiguous and both stay absent.
    for reported in ["", "\n", "/repo/.git\n\n", "\n/repo/.git\n", "/a\n/b\n/c\n"] {
        assert_eq!(two(reported), (None, None), "{reported:?}");
    }
}

// ─────────────── decision 0046 ruling 4: the unboxed exec dispatch

fn engine_env(home: &Path) -> std::collections::BTreeMap<String, String> {
    [
        ("HOME", home.display().to_string()),
        ("PATH", "/usr/local/bin:/usr/bin:/bin".to_string()),
        ("USER", "carol".to_string()),
        ("LOGNAME", "carol".to_string()),
        ("GH_TOKEN", "ghp_secret".to_string()),
        ("ANTHROPIC_API_KEY", "sk-secret".to_string()),
        ("SSH_AUTH_SOCK", "/run/user/1000/ssh".to_string()),
        ("NPM_CONFIG_CACHE", "/elsewhere/npm".to_string()),
        ("USERPROFILE", "C:\\Users\\carol".to_string()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value))
    .collect()
}

/// The fixed environment is the box's own table outside a namespace: a
/// proof about the ENVIRONMENT, not the filesystem — the same script
/// naming the operator's home by absolute path reads it.
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn the_unboxed_environment_hands_nothing_of_the_engines_over() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join(".cargo")).unwrap();
    std::fs::write(home.join(".ssh/id"), "private key\n").unwrap();
    std::fs::write(home.join(".cargo/credentials.toml"), "token\n").unwrap();
    let private_home = dir.path().join("attempt/home");
    let private_tmp = dir.path().join("attempt/tmp");
    std::fs::create_dir_all(&private_home).unwrap();
    std::fs::create_dir_all(&private_tmp).unwrap();
    let engine = engine_env(&home);
    assert_eq!(home_dir(&engine), home);
    // The shipped verify seat's binds: the overlay cargo home whose mask
    // is declared and not enforced here, and the read-only rustup.
    let spec = spec_of(json!({
        "kind": "workspace", "network": false,
        "binds": [
            {"path": "~/.cargo", "mode": "overlay", "mask": ["credentials.toml", "credentials"]},
            {"path": "~/.rustup", "mode": "ro"}
        ]
    }));
    let identity = vec![
        ("GIT_AUTHOR_NAME".to_string(), "Seat".to_string()),
        (
            "GIT_COMMITTER_EMAIL".to_string(),
            "seat@example.invalid".to_string(),
        ),
    ];
    let table = unboxed_environment(
        &engine,
        &home,
        &spec,
        &identity,
        &private_home,
        &private_tmp,
    );
    assert_eq!(table["HOME"], private_home.display().to_string());
    for name in ["TMPDIR", "TMP", "TEMP"] {
        assert_eq!(table[name], private_tmp.display().to_string(), "{name}");
    }
    assert_eq!(table["PATH"], "/usr/local/bin:/usr/bin:/bin");
    assert_eq!(table["USER"], "carol");
    assert_eq!(table["LOGNAME"], "carol");
    assert_eq!(
        table["CARGO_HOME"],
        home.join(".cargo").display().to_string()
    );
    assert_eq!(
        table["RUSTUP_HOME"],
        home.join(".rustup").display().to_string()
    );
    assert_eq!(table["LANG"], "C.UTF-8");
    assert_eq!(table["LC_ALL"], "C.UTF-8");
    assert_eq!(table["CI"], "true");
    assert_eq!(table["DISABLE_AUTOUPDATER"], "1");
    assert_eq!(table["DISABLE_TELEMETRY"], "1");
    assert_eq!(table["GIT_CONFIG_PARAMETERS"], "'commit.gpgsign'='false'");
    assert_eq!(table["GIT_AUTHOR_NAME"], "Seat");
    assert_eq!(table["GIT_COMMITTER_EMAIL"], "seat@example.invalid");
    for absent in [
        "GH_TOKEN",
        "ANTHROPIC_API_KEY",
        "SSH_AUTH_SOCK",
        "NPM_CONFIG_CACHE",
        HANDS_BOX_ENV,
        "USERPROFILE",
    ] {
        assert!(!table.contains_key(absent), "{absent} leaked");
    }

    // A spawned shell in that table cannot find the planted key through
    // its home; the locator still names the planted cargo home.
    #[cfg(unix)]
    {
        let read = Command::new("sh")
            .args(["-c", "cat \"$HOME/.ssh/id\""])
            .env_clear()
            .envs(&table)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!read.success(), "the private home holds no key");
        let planted = Command::new("sh")
            .args(["-c", "test -f \"$CARGO_HOME/credentials.toml\""])
            .env_clear()
            .envs(&table)
            .status()
            .unwrap();
        assert!(planted.success(), "the mask is declared, not enforced");
    }

    // The locators follow the binds, never the engine's environment: an
    // npm bind gives `NPM_CONFIG_CACHE` under the engine's home.
    let npm =
        spec_of(json!({"kind": "workspace", "binds": [{"path": "~/.npm", "mode": "overlay"}]}));
    let table = unboxed_environment(&engine, &home, &npm, &[], &private_home, &private_tmp);
    assert_eq!(
        table["NPM_CONFIG_CACHE"],
        home.join(".npm").display().to_string()
    );
    assert!(!table.contains_key("CARGO_HOME"));
    // The marker is inherited exactly when the engine already stands in
    // a box, and never set by the dispatch; `USER` and `LOGNAME` are set
    // only when the engine has them.
    let mut boxed = engine.clone();
    boxed.insert(HANDS_BOX_ENV.to_string(), "1".to_string());
    boxed.remove("USER");
    boxed.remove("LOGNAME");
    let table = unboxed_environment(&boxed, &home, &npm, &[], &private_home, &private_tmp);
    assert_eq!(table[HANDS_BOX_ENV], "1");
    assert!(!table.contains_key("USER"));
    assert!(!table.contains_key("LOGNAME"));
    // No HOME: the home is empty and nothing panics, whatever else the
    // table names.
    assert_eq!(home_dir(&std::collections::BTreeMap::new()), PathBuf::new());
    let profiled: std::collections::BTreeMap<String, String> =
        [("USERPROFILE".to_string(), "C:\\Users\\carol".to_string())].into();
    assert_eq!(home_dir(&profiled), PathBuf::new());
}

/// The network prefix's eight tokens, and the probe's arms: no
/// `unshare` on the dispatch's path answers no without spawning, a
/// planted non-zero one answers no, a planted zero one answers yes.
#[test]
fn the_network_prefix_is_eight_tokens_and_the_probe_asks_the_dispatchs_path() {
    let prefix = network_prefix(1000, 1000);
    assert_eq!(
        prefix,
        [
            "unshare",
            "--map-root-user",
            "--net",
            "--",
            "sh",
            "-c",
            "ip link set lo up && exec unshare --map-user=1000 --map-group=1000 -- \"$@\"",
            "sh",
        ]
        .map(String::from)
    );
    let dir = tempfile::tempdir().unwrap();
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let env_with = |path: &Path| -> std::collections::BTreeMap<String, String> {
        [("PATH".to_string(), path.display().to_string())].into()
    };
    assert!(!probe_network_prefix(&env_with(&empty), 1000, 1000));
    assert!(!probe_network_prefix(
        &std::collections::BTreeMap::new(),
        1000,
        1000
    ));
    #[cfg(unix)]
    {
        // Staged and renamed in by the adapters' helper (#255): a shim
        // written at the path it is exec'd from is Text file busy while a
        // child forked by a parallel test still holds its writer, and the
        // probe would answer no for that reason alone.
        let plant = |name: &str, script: &str| {
            let bin = dir.path().join(name);
            std::fs::create_dir_all(&bin).unwrap();
            crate::adapters::tests::executable(&bin, "unshare", script);
            bin
        };
        let failing = plant("failing", "#!/bin/sh\nexit 1\n");
        assert!(!probe_network_prefix(&env_with(&failing), 1000, 1000));
        // A file of the name that cannot be run answers no as well.
        let inert = dir.path().join("inert");
        std::fs::create_dir_all(&inert).unwrap();
        std::fs::write(inert.join("unshare"), "not a program").unwrap();
        assert!(!probe_network_prefix(&env_with(&inert), 1000, 1000));
        // The planted `unshare` sees the prefix around `true`: seven
        // tokens after its own name, the last being the probe's command.
        let passing = plant(
            "passing",
            "#!/bin/sh\n[ \"$1\" = --map-root-user ] && [ \"$8\" = true ] && exit 0\nexit 3\n",
        );
        assert!(probe_network_prefix(&env_with(&passing), 1000, 1000));
    }
}

/// The complete table, key for key, on both supported hosts: nothing
/// beyond the allow-list is inherited, whatever the engine's environment
/// carries.
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn the_unboxed_environment_has_exact_keys_on_both_platforms() {
    use std::collections::{BTreeMap, BTreeSet};

    let home = Path::new("engine-home");
    let private_home = Path::new("private-home");
    let private_tmp = Path::new("private-tmp");
    let spec = spec_of(json!({"kind": "workspace", "binds": [
        {"path": "~/.cargo", "mode": "ro"},
        {"path": "~/.rustup", "mode": "ro"},
        {"path": "~/.npm", "mode": "ro"}
    ]}));
    let identity = [
        ("GIT_AUTHOR_NAME".to_string(), "Seat".to_string()),
        (
            "GIT_AUTHOR_EMAIL".to_string(),
            "seat@example.invalid".to_string(),
        ),
        ("GIT_COMMITTER_NAME".to_string(), "Seat".to_string()),
        (
            "GIT_COMMITTER_EMAIL".to_string(),
            "seat@example.invalid".to_string(),
        ),
    ];
    // The process-startup names a Windows host sets: no supported host
    // inherits them (decision 0063).
    let windows_names = [
        "USERPROFILE",
        "HOMEDRIVE",
        "HOMEPATH",
        "SystemRoot",
        "SYSTEMDRIVE",
        "windir",
        "ComSpec",
        "PATHEXT",
        "TEMP",
        "TMP",
        "USERNAME",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
    ];
    let mut engine = engine_env(home);
    for name in windows_names {
        engine.insert(name.to_string(), format!("value-for-{name}"));
    }
    engine.insert("TEMP".to_string(), String::new());
    engine.insert("BROKKR_HANDS_BOX".to_string(), "1".to_string());
    for name in [
        "CARGO_HOME",
        "RUSTUP_HOME",
        "SYSTEMROOT_SECRET",
        "PathSecret",
    ] {
        engine.insert(name.to_string(), "must-not-be-inherited".to_string());
    }

    let table = unboxed_environment(&engine, home, &spec, &identity, private_home, private_tmp);
    let mut expected: BTreeSet<&str> = [
        "HOME",
        "TMPDIR",
        "TMP",
        "TEMP",
        "PATH",
        "USER",
        "LOGNAME",
        "BROKKR_HANDS_BOX",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "NPM_CONFIG_CACHE",
        "LANG",
        "LC_ALL",
        "CI",
        "DISABLE_AUTOUPDATER",
        "DISABLE_TELEMETRY",
        "GIT_CONFIG_PARAMETERS",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ]
    .into();
    assert_eq!(
        table.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        expected
    );
    for (key, dir) in [
        ("CARGO_HOME", ".cargo"),
        ("RUSTUP_HOME", ".rustup"),
        ("NPM_CONFIG_CACHE", ".npm"),
    ] {
        assert_eq!(table[key], home.join(dir).display().to_string(), "{key}");
    }
    // `TMP` and `TEMP` are set to the private tmp, never inherited (#1091).
    for key in ["TMP", "TEMP"] {
        assert_eq!(table[key], private_tmp.display().to_string(), "{key}");
    }

    // Names are matched exactly: another spelling of an allowed name is
    // not that name, and is not inherited.
    let mut mixed = engine.clone();
    for (canonical, spelling) in [
        ("PATH", "Path"),
        ("USER", "User"),
        ("LOGNAME", "LogName"),
        ("BROKKR_HANDS_BOX", "brokkr_hands_box"),
    ] {
        let value = mixed.remove(canonical).unwrap();
        mixed.insert(spelling.to_string(), value);
        expected.remove(canonical);
    }
    let mixed_table =
        unboxed_environment(&mixed, home, &spec, &identity, private_home, private_tmp);
    assert_eq!(
        mixed_table
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        expected
    );

    // Nothing inherited is synthesized when absent, including the marker
    // and undeclared locators.
    let minimal = unboxed_environment(
        &BTreeMap::new(),
        home,
        &HandsSpec::default(),
        &[],
        private_home,
        private_tmp,
    );
    let expected: BTreeSet<&str> = [
        "HOME",
        "TMPDIR",
        "TMP",
        "TEMP",
        "LANG",
        "LC_ALL",
        "CI",
        "DISABLE_AUTOUPDATER",
        "DISABLE_TELEMETRY",
        "GIT_CONFIG_PARAMETERS",
    ]
    .into();
    assert_eq!(
        minimal.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        expected
    );
}

/// The part marker of the umask control: its presence plays the part,
/// its value names the file the private dirs' modes are written to
/// (#570).
const UMASK_RECORD: &str = "BROKKR_HANDS_TEST_UMASK_RECORD";

/// The part this test binary plays when the umask control re-executes it
/// (#570): it drives `workspace_argv` over a scratch tree under whatever
/// umask the exec'ing shell set and writes the two private dirs' modes
/// down. Run on its own, it plays none.
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn umask_role() {
    let Some(record) = std::env::var_os(UMASK_RECORD) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    std::fs::create_dir(&workdir).unwrap();
    workspace_argv(&HandsSpec::default(), &workdir, dir.path()).unwrap();
    std::fs::write(record, private_modes(dir.path())).unwrap();
}

/// The modes of the private home and tmp `workspace_argv` made under
/// `dir`, in octal, as one line (#570).
fn private_modes(dir: &Path) -> String {
    let mode = |name: &str| {
        std::fs::metadata(dir.join("scratch").join(name))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    };
    format!("{:o} {:o}\n", mode("home"), mode("tmp"))
}

/// #570: a private home and tmp that already exist at a group-writable
/// mode are narrowed to owner-only, not kept: mkdir(2)'s mode reaches
/// only a directory it makes. The 775 is set outright, so no umask is
/// needed to plant it.
#[test]
fn box_argv_narrows_private_dirs_that_already_exist() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    std::fs::create_dir(&workdir).unwrap();
    for name in ["home", "tmp"] {
        let path = dir.path().join("scratch").join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o775)).unwrap();
    }
    workspace_argv(&HandsSpec::default(), &workdir, dir.path()).unwrap();
    assert_eq!(private_modes(dir.path()), "700 700\n");
}

/// #570, the removal control that needs no namespace: it is the box's
/// argv builder, not the running box, that makes the private home and tmp
/// owner-only, so the pin holds on every host. The caller's umask is 002
/// only in the child shell that execs this binary — never in this test
/// process, where it would race every parallel test — and the modes come
/// back as exact bytes: 700 under the fix, 775 if `create_dir_all` ever
/// returns.
#[test]
fn box_argv_makes_the_private_dirs_owner_only_under_umask_002() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("record");
    let seen = Command::new("sh")
        .args([
            "-c",
            "umask 002; exec \"$0\" --exact hands::tests::umask_role --ignored",
            std::env::current_exe().unwrap().to_str().unwrap(),
        ])
        .env(UMASK_RECORD, &record)
        .output()
        .unwrap();
    assert!(
        seen.status.success(),
        "{}",
        String::from_utf8_lossy(&seen.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        "700 700\n",
        "the private home and tmp are owner-only whatever the caller's \
         umask; the child said: {}",
        String::from_utf8_lossy(&seen.stderr)
    );
}
