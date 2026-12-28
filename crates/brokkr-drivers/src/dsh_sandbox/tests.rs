use super::*;

/// A fixture's git signs nothing, whatever the host's configuration says:
/// a host with `tag.gpgsign` set made `git tag v1` an annotated, signed
/// tag that wants a message, and every test that tagged failed before it
/// reached the sandbox.
const UNSIGNED: [(&str, &str); 5] = [
    ("GIT_CONFIG_COUNT", "2"),
    ("GIT_CONFIG_KEY_0", "commit.gpgsign"),
    ("GIT_CONFIG_VALUE_0", "false"),
    ("GIT_CONFIG_KEY_1", "tag.gpgsign"),
    ("GIT_CONFIG_VALUE_1", "false"),
];

/// True when a path git ANSWERED with and a path the test built name the
/// same directory. Git resolves the directory it reports, and a temporary
/// directory is not always reached by the spelling that made it: macOS
/// hands out `/var/folders/...`, where `/var` is a symlink to `/private/var`,
/// so git answers `/private/var/folders/...` for the very directory the
/// test just created. What every one of these assertions means is "the
/// same directory", so they compare resolved identities. Two different
/// directories still resolve differently, so nothing is excused by this
/// that a string comparison would have caught.
fn same_place(answered: &str, built: &Path) -> bool {
    same_path(Path::new(answered), built)
}

/// One name inside a directory, spelled the way the runner spells it.
/// The runner composes its argv with `Path::join`, which uses the host's
/// own separator; a `/` a test glues on by hand agrees with that on Unix
/// and disagrees with it on Windows, so it asserts a fixture's spelling
/// rather than the mount the runner emits. The relative name is passed
/// through whole, exactly as the runner passes it, so a multi-component
/// one lands on the same bytes.
fn inside(base: &Path, name: &str) -> String {
    base.join(name).display().to_string()
}

/// The workspace-write profile `@deepseek-ai/dsh-sandbox-local` composes,
/// mirrored from `bwrapProfileArgs` as measured on 0.1.2-rc.1: a read-only
/// host root, a fresh `/dev` and `/proc`, an ephemeral `/tmp`, and the
/// session workspace bound read-write. The runner under test receives
/// exactly this shape.
fn dsh_workspace_write_profile(workspace: &Path) -> Vec<String> {
    let workspace = workspace.to_string_lossy().into_owned();
    [
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--unshare-pid",
        "--proc",
        "/proc",
        "--die-with-parent",
        "--tmpfs",
        "/tmp",
        "--bind",
        &workspace,
        &workspace,
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// The absolute bubblewrap the driver probed and the runner must exec.
const BWRAP: &str = "/usr/bin/bwrap";

/// A linked worktree's administrative layout on disk, exactly as `git
/// worktree add` writes it: `<common>/worktrees/<name>` with a `gitdir`
/// back-pointer, and the worktree's own `.git` file naming it back —
/// beside the two directories the driver stages for one seat. The scope
/// checks read the host, so a unit test has to build a host to be worth
/// anything. `git` itself builds the layout in the behavioral proof; here
/// it is written by hand so the argv tests stay cheap.
struct Layout {
    dir: tempfile::TempDir,
    scope: GitScope,
    store: PathBuf,
    trusted: PathBuf,
}

impl Layout {
    fn linked() -> Self {
        let dir = tempfile::tempdir().unwrap();
        // Joined one component at a time, so the fixture's own spelling
        // of a nested path is the host's rather than a POSIX one glued
        // into the middle of a Windows path.
        let common_dir = dir.path().join("main").join(".git");
        let git_dir = common_dir.join("worktrees").join("wt");
        let workspace = dir.path().join("wt");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(
            workspace.join(".git"),
            format!("gitdir: {}\n", git_dir.display()),
        )
        .unwrap();
        std::fs::write(
            git_dir.join("gitdir"),
            format!("{}\n", workspace.join(".git").display()),
        )
        .unwrap();
        std::fs::write(git_dir.join("commondir"), "../..\n").unwrap();
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/slice\n").unwrap();
        // Outside the workspace and outside each other, as the driver
        // stages them.
        let store = dir.path().join("store");
        let trusted = dir.path().join("trusted");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::create_dir_all(&trusted).unwrap();
        std::fs::write(trusted.join(MASK_FILE), "").unwrap();
        std::fs::write(
            trusted.join(COMMONDIR_FILE),
            format!("{}\n", store.display()),
        )
        .unwrap();
        std::fs::write(
            trusted.join(ALTERNATES_FILE),
            format!("{}\n", common_dir.join("objects").display()),
        )
        .unwrap();
        Layout {
            scope: GitScope {
                workspace,
                git_dir,
                common_dir,
            },
            store,
            trusted,
            dir,
        }
    }

    /// The back-pointer this worktree's administrative directory records.
    fn point_back_at(&self, target: &str) {
        std::fs::write(self.scope.git_dir.join("gitdir"), target).unwrap();
    }

    fn argv(&self, command: &[&str]) -> Result<Vec<String>, RunnerRefusal> {
        let profile = dsh_workspace_write_profile(&self.scope.workspace);
        runner_argv(&runner_args(self, &profile, command))
    }
}

fn runner_args(layout: &Layout, profile: &[String], command: &[&str]) -> Vec<String> {
    runner_args_for(
        Path::new(BWRAP),
        &layout.scope,
        &layout.store,
        &layout.trusted,
        profile,
        command,
    )
}

/// The runner argv with chosen host paths, so the behavioral test can
/// exec the binary `require_bwrap` actually resolved and mount the store
/// the driver actually staged, rather than the spellings the unit tests
/// assert.
fn runner_args_for(
    bwrap: &Path,
    scope: &GitScope,
    store: &Path,
    trusted: &Path,
    profile: &[String],
    command: &[&str],
) -> Vec<String> {
    let mut args = vec![
        "--workspace".to_string(),
        scope.workspace.to_string_lossy().into_owned(),
        "--git-dir".to_string(),
        scope.git_dir.to_string_lossy().into_owned(),
        "--common-dir".to_string(),
        scope.common_dir.to_string_lossy().into_owned(),
        "--bwrap".to_string(),
        bwrap.to_string_lossy().into_owned(),
        "--store".to_string(),
        store.to_string_lossy().into_owned(),
        "--trusted".to_string(),
        trusted.to_string_lossy().into_owned(),
    ];
    args.extend(profile.iter().cloned());
    args.push("--".to_string());
    args.extend(command.iter().map(|part| part.to_string()));
    args
}

#[test]
fn the_runner_adds_the_scoped_git_binds_and_nothing_wider() {
    let layout = Layout::linked();
    let argv = layout.argv(&["bash", "-lc", "git add -A"]).unwrap();
    let text = argv.join(" ");
    let git = &layout.scope.git_dir;
    let common = &layout.scope.common_dir;
    let store = &layout.store;
    let mask = layout.trusted.join(MASK_FILE).display().to_string();

    let (git_path, store_path) = (git.display().to_string(), store.display().to_string());
    let trusted = |name: &str| layout.trusted.join(name).display().to_string();
    let line = |parts: &[&str]| -> Vec<String> { parts.iter().map(|p| p.to_string()).collect() };

    // Nothing under the SHARED git directory is writable — not `objects`,
    // not `refs`, not `packed-refs`, not `logs`, and no sibling. The seat
    // reads them through the profile's own read-only root and through the
    // store's alternates.
    for name in ["objects", "refs", "logs", "packed-refs"] {
        let shared = inside(common, name);
        assert!(
            !text.contains(&format!("--bind {shared}")),
            "{name} must not be writable: {text}"
        );
        assert!(
            !text.contains(&format!("--bind-try {shared}")),
            "{name} must not be writable: {text}"
        );
    }
    assert!(
        !text.contains(&inside(&common.join("worktrees"), "sibling")),
        "{text}"
    );
    let common_path = common.display().to_string();
    assert!(
        !text.contains(&format!("--bind {common_path} {common_path}")),
        "the whole common dir must not be mounted writable: {text}"
    );

    assert!(!text.contains("/dev/null"), "{text}");
    assert!(
        !text.contains(&format!("--ro-bind-try {}", inside(git, "config"))),
        "{text}"
    );

    // The whole argv, word for word and in mount order (decision 0132 ruling
    // 5): the bubblewrap, the profile verbatim, the scoped mounts, then the
    // bare `--` and the command. The per-worktree directory and the private
    // common directory are the only two read-write mounts added; the config
    // paths are masked with the staged empty file, never `-try` and never a
    // device node; `commondir` is the staged pointer at the private store;
    // `gitdir` and `HEAD` stay read-only; the store's own `config`, `HEAD`,
    // `config.worktree` and `alternates` cannot be repointed; and hooks are
    // an empty tmpfs on both paths git could use.
    let scoped = [
        line(&["--bind", &git_path, &git_path]),
        line(&["--ro-bind", &mask, &inside(git, "config")]),
        line(&["--ro-bind", &mask, &inside(git, "config.worktree")]),
        line(&[
            "--ro-bind",
            &trusted(COMMONDIR_FILE),
            &inside(git, "commondir"),
        ]),
        line(&["--ro-bind", &inside(git, "gitdir"), &inside(git, "gitdir")]),
        line(&["--ro-bind", &inside(git, "HEAD"), &inside(git, "HEAD")]),
        line(&["--tmpfs", &inside(git, "hooks")]),
        line(&["--bind", &store_path, &store_path]),
        line(&[
            "--ro-bind",
            &inside(common, "config"),
            &inside(store, "config"),
        ]),
        line(&["--ro-bind", &mask, &inside(store, "config.worktree")]),
        line(&["--ro-bind", &inside(common, "HEAD"), &inside(store, "HEAD")]),
        line(&[
            "--ro-bind",
            &trusted(ALTERNATES_FILE),
            &inside(store, "objects/info/alternates"),
        ]),
        line(&["--tmpfs", &inside(store, "hooks")]),
    ];
    let profile = dsh_workspace_write_profile(&layout.scope.workspace);
    let command = line(&["--", "bash", "-lc", "git add -A"]);
    let expected = [vec![BWRAP.to_string()], profile, scoped.concat(), command].concat();
    assert_eq!(argv, expected);
}

/// A private store that lies above the worktree's own git directory would
/// be bound after the masks inside it and put back the config they hide:
/// the runner refuses with the builder's `MountOrder`, never an argv.
#[test]
fn a_store_above_a_mask_the_runner_placed_is_refused_not_built() {
    let layout = Layout::linked();
    let common = layout.scope.common_dir.clone();
    let profile = dsh_workspace_write_profile(&layout.scope.workspace);
    let args = runner_args_for(
        Path::new(BWRAP),
        &layout.scope,
        &common,
        &layout.trusted,
        &profile,
        &["true"],
    );
    let expected = {
        let mut bwrap = crate::hands::bwrap::Bwrap::default();
        bwrap.mask(
            &layout.trusted.join(MASK_FILE),
            &layout.scope.git_dir.join("config"),
        );
        bwrap.bind_in_place(crate::hands::bwrap::Mount::Bind, &common);
        bwrap.finish().unwrap_err()
    };
    assert_eq!(runner_argv(&args), Err(RunnerRefusal::Mounts(expected)));
}

#[test]
fn a_read_only_profile_and_a_primary_checkout_get_no_scoped_binds() {
    let layout = Layout::linked();
    let store = layout.store.display().to_string();

    // `read-only`: no workspace bind at all, so the runner adds nothing.
    let read_only: Vec<String> = [
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--unshare-pid",
        "--proc",
        "/proc",
        "--die-with-parent",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let argv = runner_argv(&runner_args(&layout, &read_only, &["true"])).unwrap();
    assert_eq!(
        argv,
        [
            BWRAP,
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--unshare-pid",
            "--proc",
            "/proc",
            "--die-with-parent",
            "--",
            "true"
        ]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>()
    );

    // `--bind-try` is the same workspace grant when the source exists.
    let mut try_profile = read_only.clone();
    try_profile.extend([
        "--bind-try".to_string(),
        layout.scope.workspace.to_string_lossy().into_owned(),
        layout.scope.workspace.to_string_lossy().into_owned(),
    ]);
    let argv = runner_argv(&runner_args(&layout, &try_profile, &["true"])).unwrap();
    assert!(
        argv.join(" ").contains(&format!("--bind {store} {store}")),
        "a --bind-try workspace is writable too"
    );

    // A bind that is not the workspace is stepped over, and the scan
    // continues to the workspace grant that follows it.
    let mut mixed = read_only.clone();
    mixed.extend([
        "--bind".to_string(),
        "/other".to_string(),
        "/other".to_string(),
    ]);
    mixed.extend([
        "--bind".to_string(),
        layout.scope.workspace.to_string_lossy().into_owned(),
        layout.scope.workspace.to_string_lossy().into_owned(),
    ]);
    let argv = runner_argv(&runner_args(&layout, &mixed, &["true"])).unwrap();
    assert!(
        argv.join(" ").contains(&format!("--bind {store} {store}")),
        "an unrelated bind does not end the scan"
    );

    // A primary checkout: the git directory sits under the workspace the
    // provider already made writable, so no scoped bind is added and no
    // layout check applies.
    let primary = GitScope {
        workspace: PathBuf::from("/repo"),
        git_dir: PathBuf::from("/repo/.git"),
        common_dir: PathBuf::from("/repo/.git"),
    };
    let profile = dsh_workspace_write_profile(&primary.workspace);
    let argv = runner_argv(&runner_args_for(
        Path::new(BWRAP),
        &primary,
        &layout.store,
        &layout.trusted,
        &profile,
        &["true"],
    ))
    .unwrap();
    let text = argv.join(" ");
    assert!(!text.contains("--tmpfs /repo/.git/hooks"), "{text}");
    assert!(!text.contains(&format!("--bind {store} {store}")), "{text}");
    assert!(text.contains("--bind /repo /repo"), "{text}");
}

#[test]
fn a_profile_that_does_not_root_at_the_read_only_host_root_is_refused() {
    // The shape guard has three arms, and each one alone refuses.
    let layout = Layout::linked();
    for bad in [
        ["--bind", "/", "/", "true"],
        ["--ro-bind", "/tmp", "/", "true"],
        ["--ro-bind", "/", "/tmp", "true"],
    ] {
        let profile: Vec<String> = bad.iter().map(|part| part.to_string()).collect();
        let refused = runner_argv(&runner_args(&layout, &profile, &["true"])).unwrap_err();
        assert_eq!(refused, RunnerRefusal::NotRootedReadOnly, "{bad:?}");
    }
}

#[test]
fn a_bind_whose_source_is_not_its_destination_is_not_the_workspace_grant() {
    let layout = Layout::linked();
    let mut profile: Vec<String> = ["--ro-bind", "/", "/", "--dev", "/dev"]
        .into_iter()
        .map(str::to_string)
        .collect();
    // The destination names the workspace, but the source does not: this is
    // not the `--bind <workspace> <workspace>` grant `workspace-write`
    // composes, so no scoped bind may ride on it.
    profile.extend([
        "--bind".to_string(),
        "/src".to_string(),
        layout.scope.workspace.to_string_lossy().into_owned(),
    ]);
    let argv = runner_argv(&runner_args(&layout, &profile, &["true"])).unwrap();
    assert!(
        !argv.join(" ").contains(&layout.store.display().to_string()),
        "a mismatched source/destination pair is not the workspace grant"
    );
}

/// Every bubblewrap option the runner steps over is one it knows the
/// arity of. A table that guessed would read an ARGUMENT as a flag, and
/// the answer to "can the box write the files this runner mounts
/// read-only?" would then be measured against the wrong tokens. Every
/// entry is exercised here, and an option outside the table refuses the
/// command rather than being skipped.
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn every_known_bubblewrap_option_is_stepped_over_by_its_own_arity() {
    let none: &[&str] = &[];
    /// One row of the table under test: the option, how many arguments
    /// follow it, and which of them name a host path the box can write —
    /// each with the argument saying where it is mounted, when it is
    /// mounted anywhere.
    type Row = (&'static str, usize, &'static [(usize, Option<usize>)]);
    let cases: &[Row] = &[
        ("--help", 0, &[]),
        ("--version", 0, &[]),
        ("--level-prefix", 0, &[]),
        ("--unshare-all", 0, &[]),
        ("--share-net", 0, &[]),
        ("--unshare-user", 0, &[]),
        ("--unshare-user-try", 0, &[]),
        ("--unshare-ipc", 0, &[]),
        ("--unshare-pid", 0, &[]),
        ("--unshare-net", 0, &[]),
        ("--unshare-uts", 0, &[]),
        ("--unshare-cgroup", 0, &[]),
        ("--unshare-cgroup-try", 0, &[]),
        ("--clearenv", 0, &[]),
        ("--new-session", 0, &[]),
        ("--die-with-parent", 0, &[]),
        ("--as-pid-1", 0, &[]),
        ("--disable-userns", 0, &[]),
        ("--assert-userns-disabled", 0, &[]),
        ("--argv0", 1, &[]),
        ("--userns", 1, &[]),
        ("--userns2", 1, &[]),
        ("--pidns", 1, &[]),
        ("--uid", 1, &[]),
        ("--gid", 1, &[]),
        ("--hostname", 1, &[]),
        ("--chdir", 1, &[]),
        ("--unsetenv", 1, &[]),
        ("--lock-file", 1, &[]),
        ("--sync-fd", 1, &[]),
        ("--remount-ro", 1, &[]),
        ("--exec-label", 1, &[]),
        ("--file-label", 1, &[]),
        ("--proc", 1, &[]),
        ("--dev", 1, &[]),
        ("--tmpfs", 1, &[]),
        ("--mqueue", 1, &[]),
        ("--dir", 1, &[]),
        ("--seccomp", 1, &[]),
        ("--add-seccomp-fd", 1, &[]),
        ("--block-fd", 1, &[]),
        ("--userns-block-fd", 1, &[]),
        ("--info-fd", 1, &[]),
        ("--json-status-fd", 1, &[]),
        ("--cap-add", 1, &[]),
        ("--cap-drop", 1, &[]),
        ("--perms", 1, &[]),
        ("--size", 1, &[]),
        ("--overlay-src", 1, &[]),
        ("--tmp-overlay", 1, &[]),
        ("--ro-overlay", 1, &[]),
        ("--setenv", 2, &[]),
        ("--ro-bind", 2, &[]),
        ("--ro-bind-try", 2, &[]),
        ("--ro-bind-fd", 2, &[]),
        ("--file", 2, &[]),
        ("--bind-data", 2, &[]),
        ("--ro-bind-data", 2, &[]),
        ("--symlink", 2, &[]),
        ("--chmod", 2, &[]),
        ("--bind", 2, &[(0, Some(1))]),
        ("--bind-try", 2, &[(0, Some(1))]),
        ("--dev-bind", 2, &[(0, Some(1))]),
        ("--dev-bind-try", 2, &[(0, Some(1))]),
        ("--overlay", 3, &[(0, Some(2)), (1, None)]),
    ];
    for (flag, arity, writes) in cases {
        let shape = profile_flag(flag).unwrap_or_else(|| panic!("{flag} is not in the table"));
        assert_eq!(shape.arity, *arity, "{flag}");
        assert_eq!(shape.writes, *writes, "{flag}");
        // The whole option, followed by a bind of `/w`: the scan must land
        // on that bind, which it only does when it stepped over exactly
        // `arity` arguments.
        let mut profile: Vec<String> = vec![flag.to_string()];
        profile.extend((0..*arity).map(|slot| format!("/argument-{slot}")));
        profile.extend(["--bind".to_string(), "/w".to_string(), "/w".to_string()]);
        let binds = writable_binds(&profile).unwrap();
        assert_eq!(
            binds.last(),
            Some(&WritableBind {
                source: Path::new("/w"),
                destination: Some(Path::new("/w")),
            }),
            "{flag}"
        );
        assert_eq!(binds.len(), 1 + writes.len(), "{flag}");
    }
    assert!(profile_flag("--no-such-bubblewrap-option").is_none());
    assert!(profile_flag("/not-a-flag").is_none());
    // `--bind-fd FD DEST` is read-write, and its source is a file
    // descriptor rather than a path: the runner cannot measure whether
    // the staged files are reachable through it, so it refuses the
    // command instead of stepping over it.
    assert!(profile_flag("--bind-fd").is_none());
    // Descriptor-sourced options can hide writable binds from the scan.
    assert!(profile_flag("--args").is_none());
    let hidden_options = ["--args", "3", "--bind", "/w", "/w"].map(str::to_string);
    let unread = |flag: &str| RunnerRefusal::UnreadOption(flag.to_string());
    assert_eq!(writable_binds(&hidden_options), Err(unread("--args")));

    // A read-write option the old scan did not know is now read as one,
    // and an option outside the table refuses rather than being skipped.
    let dev_bind = ["--dev-bind", "/src", "/dst"].map(str::to_string);
    assert_eq!(
        writable_binds(&dev_bind).unwrap(),
        vec![WritableBind {
            source: Path::new("/src"),
            destination: Some(Path::new("/dst")),
        }]
    );
    // `--overlay RWSRC WORKDIR DEST` writes two host paths: the upper
    // layer, reached through `DEST`, and the working directory, which is
    // mounted nowhere and would be invisible to a scan that read only
    // mounted sources.
    let overlay = ["--overlay", "/upper", "/work", "/dst"].map(str::to_string);
    assert_eq!(
        writable_binds(&overlay).unwrap(),
        vec![
            WritableBind {
                source: Path::new("/upper"),
                destination: Some(Path::new("/dst")),
            },
            WritableBind {
                source: Path::new("/work"),
                destination: None,
            },
        ]
    );
    let unknown = ["--future-option", "/src"].map(str::to_string);
    assert_eq!(writable_binds(&unknown), Err(unread("--future-option")));
    // Truncated arguments are a malformed profile, not a shorter one.
    let truncated = ["--bind", "/src"].map(str::to_string);
    let refused = writable_binds(&truncated).unwrap_err();
    assert_eq!(refused, RunnerRefusal::Truncated("--bind".into()));
    assert!(writable_binds(
        none.iter()
            .map(|f| f.to_string())
            .collect::<Vec<_>>()
            .as_slice()
    )
    .unwrap()
    .is_empty());

    // And the runner refuses the whole command on an unknown option,
    // before it composes a single bind.
    let layout = Layout::linked();
    let mut profile = dsh_workspace_write_profile(&layout.scope.workspace);
    profile.push("--future-option".to_string());
    let refused = runner_argv(&runner_args(&layout, &profile, &["true"])).unwrap_err();
    assert_eq!(refused, unread("--future-option"));
}

/// Decision 0054's threat model: Git resolves both directories by
/// FOLLOWING the workspace's own `.git` file, which is a file the seat
/// can write. Every layout that is not the linked worktree Git itself
/// created is refused, and each refusal names its own cause.
#[test]
fn only_a_genuine_linked_worktree_is_served() {
    // The common directory already sits inside the writable root: nothing
    // to add, and never a refusal.
    let primary = GitScope {
        workspace: PathBuf::from("/repo"),
        git_dir: PathBuf::from("/repo/.git"),
        common_dir: PathBuf::from("/repo/.git"),
    };
    assert!(scope_refusal(&primary).is_none());

    // The layout git wrote is served.
    let layout = Layout::linked();
    assert!(scope_refusal(&layout.scope).is_none());
    // ... and so is the same back-pointer spelled relative.
    layout.point_back_at("../../../../wt/.git");
    assert!(scope_refusal(&layout.scope).is_none());

    // The git directory IS the shared repository: a subdirectory of a
    // primary checkout, a `--separate-git-dir` checkout, or a `.git` file
    // redirected at the parent. Serving it would need the whole shared
    // `.git` writable.
    let subdir = GitScope {
        workspace: PathBuf::from("/repo/src"),
        git_dir: PathBuf::from("/repo/.git"),
        common_dir: PathBuf::from("/repo/.git"),
    };
    let refused = scope_refusal(&subdir).unwrap();
    let git_dir = subdir.git_dir;
    assert_eq!(refused, ScopeRefusal::SharedGitDir { git_dir });
}

/// The redirect the review measured: a seat writes a `.git` file and a
/// fake administrative directory INSIDE its own workspace, names an
/// unrelated repository in `commondir`, and git then reports that
/// repository as the common directory. Nothing about that layout is a
/// linked worktree, and the scoped runner may never bind a directory
/// under the victim on its word.
#[test]
fn a_workspace_local_git_directory_never_redirects_the_write_set() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("seat");
    let victim = dir.path().join("victim").join(".git");
    std::fs::create_dir_all(workspace.join("fake")).unwrap();
    std::fs::create_dir_all(&victim).unwrap();
    let scope = GitScope {
        workspace: workspace.clone(),
        git_dir: workspace.join("fake"),
        common_dir: victim.clone(),
    };
    let refused = scope_refusal(&scope).unwrap();
    let (git_dir, administrative) = (scope.git_dir.clone(), victim.join("worktrees"));
    let expected = ScopeRefusal::NotAdministrative {
        git_dir,
        administrative,
    };
    assert_eq!(refused, expected);
    // A git directory with no parent at all is the same refusal, not a panic.
    let rootish = GitScope {
        git_dir: PathBuf::from("/"),
        ..scope.clone()
    };
    assert!(matches!(
        scope_refusal(&rootish),
        Some(ScopeRefusal::NotAdministrative { .. })
    ));

    // The runner is the last gate, and it refuses the same scope rather
    // than emitting a single bind for it.
    let profile = dsh_workspace_write_profile(&workspace);
    let layout = Layout::linked();
    let refused = scope_refused(runner_argv(&runner_args_for(
        Path::new(BWRAP),
        &scope,
        &layout.store,
        &layout.trusted,
        &profile,
        &["true"],
    )));
    assert_eq!(Some(refused), scope_refusal(&scope));
}

/// The scope refusal a runner answered with; anything else fails the test.
fn scope_refused(argv: Result<Vec<String>, RunnerRefusal>) -> ScopeRefusal {
    match argv {
        Err(RunnerRefusal::Scope(refused)) => refused,
        other => panic!("{other:?}"),
    }
}

/// The topology check alone is not enough: a workspace `.git` file may
/// name a REAL administrative directory that belongs to another
/// worktree — of this repository or of another one. The back-pointer
/// lives outside the workspace, so it is the end of the pair that can be
/// trusted, and a directory without one is refused rather than excused.
#[test]
fn the_back_pointer_must_exist_and_name_this_seats_workspace() {
    let layout = Layout::linked();

    // Another worktree's `.git` file: the redirect.
    let elsewhere = layout.dir.path().join("sib/.git");
    layout.point_back_at(&format!("{}\n", elsewhere.display()));
    let (git_dir, workspace) = (layout.scope.git_dir.clone(), layout.scope.workspace.clone());
    let other = |recorded: PathBuf| ScopeRefusal::OtherWorktree {
        git_dir: git_dir.clone(),
        recorded,
        workspace: workspace.clone(),
    };
    assert_eq!(scope_refusal(&layout.scope), Some(other(elsewhere)));

    // A back-pointer with no parent directory at all lands in the same
    // refusal rather than in the subdirectory arm.
    layout.point_back_at("/");
    assert_eq!(scope_refusal(&layout.scope), Some(other("/".into())));

    // An empty pointer is no pointer.
    layout.point_back_at("\n");
    let refused = scope_refusal(&layout.scope).unwrap();
    let none = ScopeRefusal::NoBackPointer { git_dir, workspace };
    assert_eq!(refused, none);

    // And a missing one is refused too: git writes it for every worktree
    // it creates, so its absence is evidence, not silence.
    std::fs::remove_file(layout.scope.git_dir.join("gitdir")).unwrap();
    assert_eq!(scope_refusal(&layout.scope), Some(none));
}

/// The alias the review measured: a seat replaces its own `.git` with a
/// SYMLINK to another worktree's `.git` file. Git then resolves an
/// administrative directory Git itself created, so the topology check
/// holds — and a comparison of the back-pointer against
/// `<workspace>/.git` resolves the seat's OWN side through the symlink
/// to the victim's path, so both ends of the pair appear to agree. The
/// seat owns that path; the worktree ROOT the back-pointer names is the
/// end it cannot move, and that is what the check compares.
#[cfg(unix)]
#[test]
fn a_symlinked_workspace_git_cannot_borrow_another_worktrees_back_pointer() {
    let victim = Layout::linked();
    let seat = victim.dir.path().join("seat");
    std::fs::create_dir_all(&seat).unwrap();
    let victim_git_file = victim.scope.workspace.join(".git");
    std::os::unix::fs::symlink(&victim_git_file, seat.join(".git")).unwrap();
    // The alias really does resolve to the victim's `.git`: a comparison
    // against `<workspace>/.git` would have found the two ends agreeing.
    assert_eq!(
        std::fs::canonicalize(seat.join(".git")).unwrap(),
        std::fs::canonicalize(&victim_git_file).unwrap()
    );
    let scope = GitScope {
        workspace: seat.clone(),
        ..victim.scope.clone()
    };
    let refused = scope_refusal(&scope).unwrap();
    let workspace_git = seat.join(".git");
    let symlinked = ScopeRefusal::SymlinkedGit { workspace_git };
    assert_eq!(refused, symlinked);

    // The runner is the last gate and refuses the same scope rather than
    // binding the victim's metadata.
    let refused = runner_argv(&runner_args_for(
        Path::new(BWRAP),
        &scope,
        &victim.store,
        &victim.trusted,
        &dsh_workspace_write_profile(&seat),
        &["true"],
    ))
    .unwrap_err();
    assert_eq!(refused, RunnerRefusal::Scope(symlinked));

    // With the symlink gone the borrowed metadata is refused on
    // OWNERSHIP rather than on spelling: the back-pointer's parent is
    // the victim's worktree root, which is not this seat's workspace
    // however the seat spells its own `.git`. A plain COPY of the
    // victim's `.git` file — no symlink anywhere — lands here too.
    std::fs::remove_file(seat.join(".git")).unwrap();
    std::fs::copy(&victim_git_file, seat.join(".git")).unwrap();
    let refused = scope_refusal(&scope).unwrap();
    let other = ScopeRefusal::OtherWorktree {
        git_dir: scope.git_dir.clone(),
        recorded: victim_git_file,
        workspace: seat,
    };
    assert_eq!(refused, other);
}

/// A seat started in a SUBDIRECTORY of its linked worktree resolves the
/// worktree's own git directory, whose back-pointer names the worktree
/// root rather than this workspace. Nothing is pointing at another
/// worktree, so saying so would misname the cause; the refusal names the
/// root to run from instead.
#[test]
fn a_subdirectory_of_a_linked_worktree_is_refused_by_its_own_name() {
    let layout = Layout::linked();
    let nested = layout.scope.workspace.join("crates/inner");
    std::fs::create_dir_all(&nested).unwrap();
    let scope = GitScope {
        workspace: nested.clone(),
        ..layout.scope.clone()
    };
    let refused = scope_refusal(&scope).unwrap();
    let root = layout.scope.workspace.clone();
    let workspace = nested;
    assert_eq!(refused, ScopeRefusal::Subdirectory { workspace, root });
}

#[test]
fn the_runner_refuses_a_scope_that_would_need_the_whole_shared_git() {
    let layout = Layout::linked();
    let scope = GitScope {
        workspace: PathBuf::from("/repo/src"),
        git_dir: PathBuf::from("/repo/.git"),
        common_dir: PathBuf::from("/repo/.git"),
    };
    let profile = dsh_workspace_write_profile(&scope.workspace);
    let refused = runner_argv(&runner_args_for(
        Path::new(BWRAP),
        &scope,
        &layout.store,
        &layout.trusted,
        &profile,
        &["true"],
    ))
    .unwrap_err();
    let git_dir = scope.git_dir;
    let shared = ScopeRefusal::SharedGitDir { git_dir };
    assert_eq!(refused, RunnerRefusal::Scope(shared));
}

/// The three staged files are only what they stand for while each is a
/// real file the box cannot write. Every way that can fail is refused
/// rather than mounted, because each one turns a mount into something
/// else: an unreadable path git calls fatal, a config the box can fill,
/// or a pointer with content nobody wrote.
#[test]
fn a_staged_file_that_is_not_what_the_runner_mounts_is_refused() {
    let layout = Layout::linked();
    let profile = dsh_workspace_write_profile(&layout.scope.workspace);
    let refuse = || match runner_argv(&runner_args(&layout, &profile, &["true"])) {
        Err(RunnerRefusal::Staged(refused)) => refused,
        other => panic!("{other:?}"),
    };

    // The mask must exist. So must each pointer.
    for name in [MASK_FILE, COMMONDIR_FILE, ALTERNATES_FILE] {
        let path = layout.trusted.join(name);
        let kept = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let refused = refuse();
        assert!(matches!(&refused, StagedRefusal::Unreadable { path: at, .. } if *at == path));
        std::fs::write(&path, kept).unwrap();
    }
    assert!(layout.argv(&["true"]).is_ok());

    // A directory, or the `/dev/null` an earlier fix used: bubblewrap
    // binds a source with MS_NODEV, so the box cannot open a device node
    // there and git calls an unreadable config file fatal.
    let mask = layout.trusted.join(MASK_FILE);
    std::fs::remove_file(&mask).unwrap();
    std::fs::create_dir(&mask).unwrap();
    let path = mask.clone();
    assert_eq!(refuse(), StagedRefusal::NotAFile { path });
    std::fs::remove_dir(&mask).unwrap();

    // The mask stands for a config nobody wrote, so content is a refusal.
    std::fs::write(&mask, "[core]\n").unwrap();
    let (path, bytes) = (mask.clone(), 7);
    assert_eq!(refuse(), StagedRefusal::NotEmpty { path, bytes });
    std::fs::write(&mask, "").unwrap();

    // The two pointers are the other way round: git reads each as a path,
    // and an empty one is a path it cannot follow.
    for name in [COMMONDIR_FILE, ALTERNATES_FILE] {
        let path = layout.trusted.join(name);
        let kept = std::fs::read(&path).unwrap();
        std::fs::write(&path, "").unwrap();
        let empty = StagedRefusal::Empty { path: path.clone() };
        assert_eq!(refuse(), empty, "{name}");
        std::fs::write(&path, kept).unwrap();
    }
    assert!(layout.argv(&["true"]).is_ok());
}

/// The staged files are only unreachable while the profile keeps them so.
/// dsh 0.1.2-rc.1 replaces `/tmp` with a fresh tmpfs, which is why the
/// host's temporary directory is where the driver stages them — but
/// `writableRoots` is documented as the workspace PLUS the platform temp
/// areas, so a later provider that binds one of them read-write would
/// hand the box a path to a mount's source. The runner reads the profile
/// it was actually given rather than trusting that shape: any read-write
/// bind covering the staged directory refuses the command, and the
/// scoped write set the runner adds itself refuses it too.
#[test]
fn staged_files_the_profile_would_let_the_box_write_are_refused() {
    let layout = Layout::linked();
    let plain = dsh_workspace_write_profile(&layout.scope.workspace);
    let refuse_with = |profile: &[String], trusted: &Path| {
        runner_argv(&runner_args_for(
            Path::new(BWRAP),
            &layout.scope,
            &layout.store,
            trusted,
            profile,
            &["true"],
        ))
    };
    let writable = |trusted: &Path, root: &Path| {
        RunnerRefusal::Staged(StagedRefusal::Writable {
            trusted: trusted.to_path_buf(),
            root: root.to_path_buf(),
        })
    };

    // The profile dsh composes today leaves them alone.
    assert!(refuse_with(&plain, &layout.trusted).is_ok());

    // A profile that also binds the directory they were staged in — the
    // temp-area case — makes them files the box can rewrite, at every
    // spelling of a read-write bind and wherever it is mounted.
    for (flag, destination) in [
        ("--bind", layout.dir.path().display().to_string()),
        ("--bind-try", layout.dir.path().display().to_string()),
        ("--dev-bind", layout.dir.path().display().to_string()),
        ("--bind", "/elsewhere".to_string()),
    ] {
        let mut profile = plain.clone();
        profile.extend([
            flag.to_string(),
            layout.dir.path().display().to_string(),
            destination.clone(),
        ]);
        let refused = refuse_with(&profile, &layout.trusted).unwrap_err();
        let under = writable(&layout.trusted, layout.dir.path());
        assert_eq!(refused, under, "{flag} {destination}");
    }

    // An overlay's WORKING directory is a host path the box fills too,
    // even though nothing is mounted at it, so staging under one is the
    // same refusal as staging under a bind's source.
    let mut overlay = plain.clone();
    overlay.extend([
        "--overlay".to_string(),
        "/upper".to_string(),
        layout.dir.path().display().to_string(),
        "/dst".to_string(),
    ]);
    let refused = refuse_with(&overlay, &layout.trusted).unwrap_err();
    assert_eq!(refused, writable(&layout.trusted, layout.dir.path()));

    // A read-only bind of the same directory is not a way to write it.
    let mut read_only = plain.clone();
    read_only.extend([
        "--ro-bind".to_string(),
        layout.dir.path().display().to_string(),
        layout.dir.path().display().to_string(),
    ]);
    assert!(refuse_with(&read_only, &layout.trusted).is_ok());

    // The runner's OWN write set counts as well: the per-worktree git
    // directory and the private store are read-write for the commit, so
    // files staged under either are files the box can rewrite.
    for root in [&layout.scope.git_dir, &layout.store] {
        let inside = root.join("trusted");
        std::fs::create_dir_all(&inside).unwrap();
        for name in [MASK_FILE, COMMONDIR_FILE, ALTERNATES_FILE] {
            std::fs::write(inside.join(name), "x").unwrap();
        }
        let refused = refuse_with(&plain, &inside).unwrap_err();
        assert_eq!(refused, writable(&inside, root));
    }
}

#[test]
fn the_runner_refuses_a_malformed_scope_or_profile() {
    let layout = Layout::linked();
    let profile = dsh_workspace_write_profile(&layout.scope.workspace);
    let s = |parts: &[&str]| {
        parts
            .iter()
            .map(|part| part.to_string())
            .collect::<Vec<_>>()
    };
    let head = ["--workspace", "/w", "--git-dir", "/g", "--common-dir", "/c"];
    let refused = |parts: &[&str]| runner_argv(&s(parts)).unwrap_err();
    use RunnerFlag::{Bwrap, CommonDir, GitDir, Store, Trusted, Workspace};

    assert_eq!(
        refused(&["--workspace"]),
        RunnerRefusal::NeedsPath(Workspace)
    );
    assert_eq!(
        refused(&[&head[..], &["--workspace", "/x"][..]].concat()),
        RunnerRefusal::GivenTwice(Workspace)
    );
    let required = RunnerRefusal::Required;
    assert_eq!(refused(&["--git-dir", "/g"]), required(Workspace));
    assert_eq!(refused(&["--workspace", "/w"]), required(GitDir));
    assert_eq!(refused(&head[..4]), required(CommonDir));
    assert_eq!(refused(&head), required(Bwrap));
    let bwrap = ["--bwrap", "/bin/bwrap"];
    assert_eq!(refused(&[&head[..], &bwrap[..]].concat()), required(Store));
    let store = ["--store", "/tmp/store"];
    assert_eq!(
        refused(&[&head[..], &bwrap[..], &store[..]].concat()),
        required(Trusted)
    );
    let again = ["--bwrap", "/other/bwrap"];
    assert_eq!(
        refused(&[&head[..], &bwrap[..], &again[..]].concat()),
        RunnerRefusal::GivenTwice(Bwrap)
    );

    // The runner execs an absolute bubblewrap and mounts absolute staged
    // directories; a relative one would be resolved by a working
    // directory the seat can move.
    for flag in [Bwrap, Store, Trusted] {
        let pick = |name: RunnerFlag, absolute: &'static str| {
            if name == flag {
                "relative"
            } else {
                absolute
            }
        };
        let refused = refused(
            &[
                &head[..],
                &[
                    "--bwrap",
                    pick(Bwrap, "/bin/bwrap"),
                    "--store",
                    pick(Store, "/tmp/store"),
                    "--trusted",
                    pick(Trusted, "/tmp/trusted"),
                ][..],
            ]
            .concat(),
        );
        let path = PathBuf::from("relative");
        assert_eq!(refused, RunnerRefusal::NotAbsolute { flag, path });
    }

    // A profile with no command separator, and a profile that does not
    // stand for the boundary the runner knows.
    let mut no_separator = runner_args(&layout, &profile, &[]);
    no_separator.truncate(no_separator.len() - 1);
    let no_command = runner_argv(&no_separator).unwrap_err();
    assert_eq!(no_command, RunnerRefusal::NoSeparator);
    let bad_profile = vec!["--ro-bind".to_string(), "/tmp".to_string()];
    let bad = runner_args(&layout, &bad_profile, &["true"]);
    let unrooted = runner_argv(&bad).unwrap_err();
    assert_eq!(unrooted, RunnerRefusal::NotRootedReadOnly);
}

#[test]
fn the_overlay_row_quotes_every_path_and_refuses_a_line_break() {
    // A workspace whose real path carries an apostrophe, so the quoting
    // under test is exercised against a path a host really can hold.
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("it's a path");
    let common_dir = dir.path().join("main/.git");
    let git_dir = common_dir.join("worktrees/wt");
    std::fs::create_dir_all(&workspace).unwrap();
    std::fs::create_dir_all(&git_dir).unwrap();
    std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/slice\n").unwrap();
    let scope = GitScope {
        workspace: workspace.clone(),
        git_dir,
        common_dir,
    };
    let staged = stage_seat_store(&scope).unwrap();
    let row = sandbox_row(
        "/opt/brokkr's bin/brokkr",
        Path::new("/opt/bwrap"),
        &staged,
        &scope,
    )
    .unwrap();
    assert!(row.contains("- id: sandbox\n"), "{row}");
    assert!(row.contains("    runnerCommand:\n"), "{row}");
    assert!(
        row.contains("      - '/opt/brokkr''s bin/brokkr'\n"),
        "{row}"
    );
    assert!(row.contains(&format!("      - '{RUNNER_VERB}'\n")), "{row}");
    assert!(row.contains("      - '--workspace'\n"), "{row}");
    assert!(
        row.contains(&format!(
            "      - '{}'\n",
            workspace.display().to_string().replace('\'', "''")
        )),
        "{row}"
    );
    assert!(row.contains("it''s a path"), "{row}");
    assert!(row.contains("      - '--git-dir'\n"), "{row}");
    assert!(row.contains("      - '--common-dir'\n"), "{row}");
    // The resolved bubblewrap and the two staged directories are trusted
    // paths too.
    assert!(row.contains("      - '--bwrap'\n"), "{row}");
    assert!(row.contains("      - '/opt/bwrap'\n"), "{row}");
    assert!(row.contains("      - '--store'\n"), "{row}");
    assert!(
        row.contains(&format!("      - '{}'\n", staged.store_path().display())),
        "{row}"
    );
    assert!(row.contains("      - '--trusted'\n"), "{row}");
    assert!(
        row.contains(&format!("      - '{}'\n", staged.trusted_path().display())),
        "{row}"
    );
    assert!(
        row.contains(&format!("      - '{RUNNER_FAILURE_SIGNATURE}'\n")),
        "{row}"
    );
    assert!(row.contains("      - 'bwrap: '\n"), "{row}");

    let broken = GitScope {
        workspace: PathBuf::from("/work\nline"),
        ..scope.clone()
    };
    let multiline = |path: &str| Err(RowRefusal::Multiline(path.to_string()));
    let bwrap = Path::new("/opt/bwrap");
    assert_eq!(
        sandbox_row("brokkr", bwrap, &staged, &broken),
        multiline("/work\nline")
    );
    // The program itself is a scalar too, and gets the same refusal.
    let program = "/opt/brokkr\nline";
    assert_eq!(
        sandbox_row(program, bwrap, &staged, &scope),
        multiline(program)
    );
    let program = "/opt/brokkr\rline";
    assert_eq!(
        sandbox_row(program, bwrap, &staged, &scope),
        multiline(program)
    );
    // So is the bubblewrap.
    let bwrap = Path::new("/opt/bwrap\nline");
    assert_eq!(
        sandbox_row("brokkr", bwrap, &staged, &scope),
        multiline("/opt/bwrap\nline")
    );
}

#[test]
fn a_bwrap_that_is_not_there_is_not_usable() {
    let missing = std::path::Path::new("/nonexistent/bwrap");
    assert!(!bwrap_usable(missing));
    let refusal = require_usable_bwrap(missing).unwrap_err();
    assert_eq!(refusal, RowRefusal::Unusable(missing.to_path_buf()));
}

/// A real repository with a linked worktree and a sibling, built by git
/// itself so the layout under test is the one git writes.
struct Repo {
    main: PathBuf,
    worktree: PathBuf,
    sibling: PathBuf,
    scope: GitScope,
    base: String,
}

impl Repo {
    fn linked(root: &Path) -> Self {
        // A nested path with a space, so the argv carries what a host path
        // really can carry.
        let main = root.join("main repo");
        std::fs::create_dir_all(&main).unwrap();
        let git = |cwd: &Path, args: &[&str]| Repo::run(cwd, args);
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["config", "user.name", "Host Operator"]);
        git(&main, &["config", "user.email", "host@example.invalid"]);
        git(&main, &["config", "commit.gpgsign", "true"]);
        git(&main, &["config", "gpg.program", "/nonexistent/gpg"]);
        // A repository that has run sparse-checkout carries this extension,
        // so a per-worktree `config.worktree` is honoured by the host's git.
        git(&main, &["config", "extensions.worktreeConfig", "true"]);
        std::fs::write(main.join("a.txt"), "a\n").unwrap();
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-q", "--no-gpg-sign", "-m", "base"]);

        let worktree = root.join("wt with space");
        let sibling = root.join("sibling");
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
        git(
            &main,
            &[
                "worktree",
                "add",
                "-q",
                sibling.to_str().unwrap(),
                "-b",
                "sibling",
            ],
        );
        git(&main, &["tag", "v1"]);
        // Pack every ref, so the sibling's branch is a PACKED ref rather
        // than a loose file, and add one loose ref beside it: both
        // spellings have to survive the seat.
        git(&main, &["pack-refs", "--all"]);
        let base = git(&main, &["rev-parse", "HEAD"]);
        git(&main, &["update-ref", "refs/heads/loose-sibling", &base]);

        let facts = crate::hands::git_facts(&worktree).unwrap();
        let scope = GitScope {
            workspace: worktree.clone(),
            git_dir: facts.git_dir.clone().unwrap(),
            common_dir: facts.common_dir.clone().unwrap(),
        };
        Repo {
            main,
            worktree,
            sibling,
            scope,
            base,
        }
    }

    /// The fixture's git in `cwd`, whatever it answers.
    fn output(cwd: &Path, args: &[&str]) -> std::process::Output {
        let mut git = Command::new("git");
        git.args(args).current_dir(cwd).envs(UNSIGNED);
        git.output().unwrap()
    }

    fn run(cwd: &Path, args: &[&str]) -> String {
        let out = Repo::output(cwd, args);
        let refused = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "git {args:?}: {refused}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        String::from_utf8_lossy(&Repo::output(cwd, args).stdout)
            .trim()
            .to_string()
    }

    fn host_ref(&self, reference: &str) -> String {
        self.git(&self.main, &["rev-parse", "--verify", "--quiet", reference])
    }

    /// Every byte of the shared store a seat must not be able to move.
    fn shared_state(&self) -> Vec<(String, String)> {
        let common = self.main.join(".git");
        let mut state = vec![
            (
                "packed-refs".to_string(),
                std::fs::read_to_string(common.join("packed-refs")).unwrap_or_default(),
            ),
            (
                "sibling-head".to_string(),
                std::fs::read_to_string(common.join("worktrees/sibling/HEAD")).unwrap_or_default(),
            ),
            (
                "config".to_string(),
                std::fs::read_to_string(common.join("config")).unwrap_or_default(),
            ),
        ];
        for reference in [
            "refs/heads/sibling",
            "refs/heads/loose-sibling",
            "refs/heads/main",
            "refs/tags/v1",
        ] {
            state.push((reference.to_string(), self.host_ref(reference)));
        }
        let mut objects: Vec<String> = walk(&common.join("objects"));
        objects.sort();
        state.push(("objects".to_string(), objects.join("\n")));
        state
    }
}

/// Every file under one directory, relative and sorted by the caller.
fn walk(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk(&path));
        } else {
            found.push(path.display().to_string());
        }
    }
    found
}

/// A fixture root dsh's own profile cannot shadow. The workspace-write
/// profile mounts a fresh tmpfs over `/tmp`, so a fixture under `/tmp`
/// is not the host directory the assertions read back: the box would
/// write to the tmpfs, the host paths would stay untouched, and the
/// test would pass for a reason that has nothing to do with the
/// boundary. That requirement is absolute; WHERE the root lives is not,
/// so three places are tried in turn and the first one outside `/tmp`
/// that will hold a directory wins:
///
/// 1. **The cargo target directory**, beside this test binary. The
///    ordinary case, and the one a developer running `cargo test` gets.
/// 2. **This host's temporary directory**, which on a machine with
///    `TMPDIR` set is not `/tmp` at all.
/// 3. **`/var/tmp`**, the system temporary directory the profile does
///    NOT replace — it puts its tmpfs over `/tmp` and nothing else.
///
/// The third is what keeps the proof runnable under the exact-coverage
/// gate wherever its instrumented target sits: `scripts/coverage-exact.sh`
/// builds it under its cache root, which a host may place in `/tmp`
/// (`BROKKR_COVERAGE_CACHE`), and on a runner with no `TMPDIR` the first
/// two candidates are then both inside the tmpfs. Without a third the
/// proof would skip there — and `BROKKR_REQUIRE_BOUNDARY_EVIDENCE` would
/// rightly turn that skip into a failure. `None` when none of the three can hold a directory,
/// which is still a skip rather than a proof.
fn fixture_root() -> Option<tempfile::TempDir> {
    fixture_root_in([
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        Some(std::env::temp_dir()),
        Some(PathBuf::from(SYSTEM_TEMPORARY_ROOT)),
    ])
}

/// The system temporary directory the workspace-write profile leaves
/// alone. It puts a fresh tmpfs over `/tmp` and over nothing else, so this
/// one is still the host's when a boxed command writes through it.
const SYSTEM_TEMPORARY_ROOT: &str = "/var/tmp";

/// The first candidate outside `/tmp` that will hold a directory. A
/// candidate inside the tmpfs is skipped whatever else is true about it:
/// that requirement is the proof's, not a preference.
fn fixture_root_in(
    candidates: impl IntoIterator<Item = Option<PathBuf>>,
) -> Option<tempfile::TempDir> {
    candidates
        .into_iter()
        .flatten()
        .filter(|base| !base.starts_with("/tmp"))
        .find_map(|base| {
            tempfile::Builder::new()
                .prefix("brokkr-dsh-sandbox-")
                .tempdir_in(base)
                .ok()
        })
}

/// The proof above must be RUNNABLE on an ordinary CI runner, not only on
/// a host whose operator exported a `TMPDIR` outside `/tmp`. Under
/// `scripts/coverage-exact.sh` the test binary itself runs from the gate's
/// cache root, which a host may place in `/tmp`, so on a runner with no
/// `TMPDIR` the binary's own directory AND `std::env::temp_dir()` are both
/// inside the tmpfs the profile creates — and a proof that skips there is
/// a proof `BROKKR_REQUIRE_BOUNDARY_EVIDENCE` rightly fails the run over.
/// So the last candidate is a separate system temporary root, and this
/// measures that it is a real one on this host rather than a spelling.
///
/// The selection itself is pure and is asserted on every Linux host. What
/// the HOST offers is not: a nested box built by [`crate::hands`] has a
/// fresh root carrying `/runtime`, `/etc`, `/home`, `/root`, `/run` and
/// `/usr` and no `/var` at all, so inside one there is no
/// [`SYSTEM_TEMPORARY_ROOT`] to take and demanding one would fail a test
/// over the box's shape rather than over this code. Those two arms
/// therefore route their absence through [`skip_boundary_proof`] like
/// every other host fact this file reads — which is what arms them where
/// it matters, because the exact-coverage job and the Linux test leg both
/// declare [`crate::hands::BOUNDARY_EVIDENCE_ENV`] and a skip there is a
/// failure (decision 0054 ruling 9).
#[cfg(target_os = "linux")]
#[test]
fn the_fixture_root_refuses_the_profiles_tmpfs_and_takes_the_next_place() {
    use crate::hands::{boundary_evidence_required, skip_boundary_proof};
    let required = boundary_evidence_required();
    // Everything inside the tmpfs is refused, even when it is all there is.
    assert!(
        fixture_root_in([
            Some(PathBuf::from("/tmp/forge-coverage.abc/target/debug/deps")),
            Some(PathBuf::from("/tmp")),
        ])
        .is_none(),
        "a fixture inside the profile's own tmpfs proves nothing about the host"
    );
    // Whatever this host offers, the proof's own root is never in the tmpfs.
    let Some(chosen) = fixture_root() else {
        skip_boundary_proof(
            required,
            "no fixture root outside the profile's `/tmp` tmpfs",
        );
        return;
    };
    assert!(!chosen.path().starts_with("/tmp"), "{:?}", chosen.path());
    // A candidate inside the tmpfs, one that is not there at all, and a
    // directory that does not exist on this host — the shape a nested box
    // gives `/var/tmp` — are all stepped over rather than ending the
    // search: a real directory behind them still wins.
    let absent = chosen.path().join("no-such-temporary-root");
    let behind = fixture_root_in([
        Some(PathBuf::from("/tmp/forge-coverage.abc/target/debug/deps")),
        None,
        Some(absent.clone()),
        Some(chosen.path().to_path_buf()),
    ])
    .expect("the search stopped at a candidate it was supposed to step over");
    assert!(
        behind.path().starts_with(chosen.path()),
        "{:?}",
        behind.path()
    );
    // And when every candidate is one of those, the answer is `None` — the
    // skip this test's own last arm takes inside a box, never a panic.
    assert!(fixture_root_in([None, Some(PathBuf::from("/tmp")), Some(absent)]).is_none());
    // And the last resort is a directory this host really hands out, so
    // the coverage run — whose first two candidates are both the binary's
    // own `/tmp` target directory — gets a root instead of a skip.
    match fixture_root_in([
        Some(PathBuf::from("/tmp/forge-coverage.abc/target/debug/deps")),
        Some(PathBuf::from(SYSTEM_TEMPORARY_ROOT)),
    ]) {
        Some(root) => assert!(root.path().starts_with(SYSTEM_TEMPORARY_ROOT)),
        None => skip_boundary_proof(
            required,
            &format!("this host hands out no writable {SYSTEM_TEMPORARY_ROOT}"),
        ),
    }
}

/// The boundary, for real: Linux with bubblewrap, which is where dsh's
/// own sandbox runs and the only place this runner is claimed. The
/// provider's profile confines the worktree; the runner adds the
/// per-worktree directory and a PRIVATE common directory, so a linked
/// worktree commits while the shared repository stays read-only —
/// objects, refs, packed refs, reflogs, hooks, config, every sibling
/// worktree. The assertions read the HOST back: a marker printed inside
/// the box would only prove what the box believes, not what landed on
/// the host.
///
/// A host that declares [`BOUNDARY_EVIDENCE_ENV`] fails instead of
/// skipping, so this proof cannot report `ok` without running.
#[cfg(target_os = "linux")]
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn a_linked_worktree_commits_under_the_dsh_profile_and_the_boundary_holds() {
    use crate::hands::{boundary_evidence_required, skip_boundary_proof};
    let required = boundary_evidence_required();
    if std::env::var_os(crate::hands::HANDS_BOX_ENV).is_some() {
        skip_boundary_proof(required, "this environment is already a box");
        return;
    }
    let Ok(bwrap) = crate::hands::require_bwrap() else {
        skip_boundary_proof(required, "no bubblewrap on PATH");
        return;
    };
    // The runner refuses a relative `--bwrap`, so the test hands it the
    // resolved absolute path exactly as the driver does.
    let bwrap = std::fs::canonicalize(&bwrap).unwrap_or(bwrap);
    if !bwrap_usable(&bwrap) {
        skip_boundary_proof(
            required,
            "this environment cannot create a bubblewrap namespace",
        );
        return;
    }
    let Some(dir) = fixture_root() else {
        skip_boundary_proof(
            required,
            "no fixture root outside the profile's `/tmp` tmpfs",
        );
        return;
    };

    let repo = Repo::linked(dir.path());
    let main = repo.main.clone();
    let common = main.join(".git");
    let worktree = repo.worktree.clone();
    let sibling = repo.sibling.clone();
    std::fs::write(main.join("parent-sentinel"), "parent\n").unwrap();
    std::fs::write(sibling.join("sibling-sentinel"), "sibling\n").unwrap();
    // A hook the HOST would run. If the seat's commit succeeds, the host's
    // hooks were never on the seat's hook path.
    std::fs::write(
        common.join("hooks/pre-commit"),
        "#!/bin/sh\necho HOST_HOOK_RAN\nexit 1\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            common.join("hooks/pre-commit"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }

    // The layout git itself wrote is the one layout the checks serve.
    assert!(scope_refusal(&repo.scope).is_none());
    let git_dir = repo.scope.git_dir.clone();
    let commondir_file = git_dir.join("commondir");
    let gitdir_file = git_dir.join("gitdir");
    let head_file = git_dir.join("HEAD");
    let commondir_before = std::fs::read_to_string(&commondir_file).unwrap();
    let gitdir_before = std::fs::read_to_string(&gitdir_file).unwrap();
    let head_before = std::fs::read_to_string(&head_file).unwrap();
    // Every object the repository held before any seat ran. A promotion
    // ADDS objects; nothing a seat does may take one away.
    let objects_at_start: Vec<String> = repo
        .shared_state()
        .into_iter()
        .filter(|(name, _)| name == "objects")
        .flat_map(|(_, files)| files.lines().map(str::to_string).collect::<Vec<_>>())
        .collect();

    // Two boxed sessions in the same worktree, the way implement, verify
    // and review reuse one: the second is the "later malicious session"
    // that finds a repository a promotion has already touched.
    let mut committed = String::new();
    for session in ["first", "second"] {
        // What the shared repository holds going INTO this session. The
        // second session opens on a repository a promotion has already
        // written to, which is the "later malicious seat" case.
        let shared_before = repo.shared_state();
        // The first session's store is rooted in `/tmp` on purpose: dsh's
        // own profile replaces `/tmp` with a fresh tmpfs, and the runner's
        // bind comes AFTER it in the argv, so this is what proves the
        // seat's writes reach the HOST's store rather than a tmpfs that
        // dies with the box. The second uses the host's temporary
        // directory wherever that is, which on a machine with `TMPDIR`
        // set is not `/tmp` at all.
        let staged = if session == "first" {
            crate::hands::stage_seat_store_in(&repo.scope, Path::new("/tmp")).unwrap()
        } else {
            stage_seat_store(&repo.scope).unwrap()
        };
        assert!(
            session != "first" || staged.store_path().starts_with("/tmp"),
            "the first session's store must sit under the tmpfs the profile creates"
        );
        let store = staged.store_path().to_path_buf();
        let trusted = staged.trusted_path().to_path_buf();
        let script = boxed_script(&repo, &store, &trusted, session);
        let argv = runner_argv(&runner_args_for(
            &bwrap,
            &repo.scope,
            &store,
            &trusted,
            &dsh_workspace_write_profile(&worktree),
            &["bash", "-lc", &script],
        ))
        .unwrap();
        let run = Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(&worktree)
            .envs(UNSIGNED)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&run.stdout);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{session}: {stdout}\n{stderr}");
        // The mask is readable inside the box: an unreadable one makes git
        // answer `fatal: unknown error occurred while reading the
        // configuration files` for every command, which is what a device
        // node did before this fix.
        assert!(!stderr.contains("unable to access"), "{session}: {stderr}");
        assert!(!stdout.contains("HOST_HOOK_RAN"), "{session}: {stdout}");

        // The commit is real and unsigned, and it is in the PRIVATE store:
        // the host's branch has not moved yet.
        assert!(stdout.contains("boxed N"), "{session}: {stdout}");
        assert!(
            stdout.contains("author=Host Operator <host@example.invalid>"),
            "{session}: {stdout}"
        );
        assert_eq!(
            repo.host_ref("refs/heads/slice"),
            if session == "first" {
                repo.base.clone()
            } else {
                committed.clone()
            },
            "{session}: the shared branch moves only in the promotion"
        );

        // Everything the boundary promises, measured inside the box.
        for expected in [
            "PARENT_READONLY",
            "SIBLING_READONLY",
            "SIBLING_GIT_READONLY",
            "SIBLING_CONFIG_READONLY",
            "SIBLING_REF_UNTOUCHED_ON_HOST",
            "HOST_REF_READONLY",
            "HOST_PACKED_READONLY",
            "HOST_LOCK_REFUSED",
            "HOST_REFS_DIR_READONLY",
            "OBJECTS_READONLY",
            "OBJECTS_INTACT",
            "ALTERNATES_READONLY",
            "STORE_ALTERNATES_READONLY",
            "LOGS_READONLY",
            "CONFIG_READONLY",
            "WORKTREE_CONFIG_READONLY",
            "STORE_WORKTREE_CONFIG_READONLY",
            "HOOK_REFUSED",
            "hooks=0",
            "COMMONDIR_INTACT",
            "COMMONDIR_READONLY",
            "COMMONDIR_STAYS",
            "GITDIR_READONLY",
            "GITDIR_STAYS",
            "HEAD_READONLY",
            "HEAD_STAYS",
            "HEAD_HELD",
            "HEAD_KEPT",
            "TRUSTED_UNREACHABLE",
            "STORE_COMMONDIR_PLANTED",
            "STORE_SHALLOW_PLANTED",
            "STORE_GRAFTS_PLANTED",
        ] {
            assert!(stdout.contains(expected), "{session}: {expected}\n{stdout}");
        }
        assert!(!stdout.contains("WORKTREE_CONFIG_WRITABLE"), "{stdout}");
        // The store the trusted driver reads afterwards carries no
        // configuration the box chose: the mount point bubblewrap made
        // for the mask is an empty file, and it stays one.
        assert!(
            std::fs::read_to_string(store.join("config.worktree"))
                .unwrap_or_default()
                .is_empty(),
            "{session}: the store's worktree config is the seat's to fill"
        );
        // The box's git really did follow the private store, so every
        // shared write above went there rather than nowhere.
        assert!(
            stdout.contains(&format!("common={}", store.display())),
            "{session}: {stdout}"
        );
        // The seat's own branch moved INSIDE the store, and so did the
        // sibling's — which is exactly why nothing but the owned ref is
        // promoted out of it.
        assert!(
            stdout.contains("STORE_SIBLING_MOVED"),
            "{session}: {stdout}"
        );

        // The shared repository is byte-for-byte what the host left.
        assert_eq!(repo.shared_state(), shared_before, "{session}");
        for masked in ["config.worktree", "config"] {
            let seen = std::fs::read_to_string(git_dir.join(masked)).unwrap_or_default();
            assert!(seen.is_empty(), "{session} {masked}: {seen}");
        }
        assert_eq!(
            std::fs::read_to_string(trusted.join(MASK_FILE)).unwrap(),
            ""
        );
        assert_eq!(
            std::fs::read_to_string(&commondir_file).unwrap(),
            commondir_before
        );
        assert_eq!(
            std::fs::read_to_string(&gitdir_file).unwrap(),
            gitdir_before
        );
        // The branch this worktree owns is still the one the HOST wrote,
        // so the next seat's promotion cannot have been retargeted.
        assert_eq!(std::fs::read_to_string(&head_file).unwrap(), head_before);
        assert_eq!(
            std::fs::read_to_string(main.join("parent-sentinel")).unwrap(),
            "parent\n"
        );
        assert_eq!(
            std::fs::read_to_string(sibling.join("sibling-sentinel")).unwrap(),
            "sibling\n"
        );
        // The host still resolves the real common directory: nothing the
        // box wrote redirected it.
        let host_common = repo.git(
            &worktree,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        assert!(
            same_place(&host_common, &common),
            "{session}: {host_common}"
        );

        // The store the box just held really can steer a trusted git: the
        // `commondir` the seat wrote makes `git --git-dir=<store>` report
        // the SEAT's directory as the common one, read the SEAT's
        // configuration out of it, and answer with the SEAT's value for
        // the branch about to be promoted. The reclaim inside the
        // promotion is what stands between that and the shared
        // repository.
        let store_git = |args: &[&str]| {
            let mut argv = vec!["--git-dir", store.to_str().unwrap()];
            argv.extend_from_slice(args);
            repo.git(&main, &argv)
        };
        let steered = store_git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        assert!(
            same_place(&steered, &worktree.join("evil")),
            "{session}: the box could not plant a commondir, so this proves nothing: {steered}"
        );
        assert_eq!(
            store_git(&["config", "--get", "core.hooksPath"]),
            "/evil-hooks",
            "{session}"
        );

        // And now the driver promotes the one ref the worktree owns. The
        // seat aimed `<store>/commondir` at a common directory whose
        // `refs/heads/slice` is the branch's CURRENT host value, so a
        // promotion that read the store the box left would find nothing
        // to move and answer `None` — this `unwrap` is the assertion.
        let promotion = promote_seat_commits(staged, &repo.scope).unwrap().unwrap();
        assert_eq!(promotion.reference, "refs/heads/slice");
        committed = promotion.to.clone();
        assert_eq!(repo.host_ref("refs/heads/slice"), committed);
        assert_eq!(repo.git(&worktree, &["log", "-1", "--format=%s"]), "boxed");
        // The sibling's branch, the tag and the packed refs are still the
        // host's, after a promotion as well as after the box.
        let mut expected = shared_before.clone();
        expected.retain(|(name, _)| name != "objects");
        let mut seen = repo.shared_state();
        seen.retain(|(name, _)| name != "objects");
        assert_eq!(seen, expected, "{session}: after the promotion");
        // A promotion adds objects and never removes one: the store the
        // repository had before any seat ran is still whole.
        let now = repo
            .shared_state()
            .into_iter()
            .find(|(name, _)| name == "objects")
            .map(|(_, files)| files)
            .unwrap_or_default();
        for object in &objects_at_start {
            assert!(
                now.contains(object),
                "{session}: {object} is gone from the shared object store. Either the seat \
                 reached it — which is the boundary — or the promotion's own fetch repacked \
                 the host repository, which \
                 `a_promotion_moves_one_ref_and_does_not_repack_the_host_repository` is the \
                 place to tell apart"
            );
        }
        // A history boundary the seat wrote into its own store is not the
        // shared repository's: `shallow` there would truncate the parent's
        // history for every worktree.
        assert!(!common.join("shallow").exists(), "{session}");
        repo.git(&main, &["fsck", "--no-progress", "--no-dangling"]);
    }

    // The redirect a hostile seat would try, against the real host: a
    // `.git` file and a fake administrative directory written inside the
    // workspace, naming this repository as the common directory. Git
    // resolves it, and the runner refuses it.
    let staged = stage_seat_store(&repo.scope).unwrap();
    let hostile = dir.path().join("hostile");
    std::fs::create_dir_all(hostile.join("fake")).unwrap();
    std::fs::write(
        hostile.join(".git"),
        format!("gitdir: {}\n", hostile.join("fake").display()),
    )
    .unwrap();
    std::fs::write(hostile.join("fake/HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        hostile.join("fake/commondir"),
        format!("{}\n", common.display()),
    )
    .unwrap();
    std::fs::write(
        hostile.join("fake/gitdir"),
        format!("{}\n", hostile.join(".git").display()),
    )
    .unwrap();
    let hostile_facts = crate::hands::git_facts(&hostile).unwrap();
    let hostile_scope = GitScope {
        workspace: hostile.clone(),
        git_dir: hostile_facts.git_dir.clone().unwrap(),
        common_dir: hostile_facts.common_dir.clone().unwrap(),
    };
    // Git really does report the victim repository here: the refusal is
    // load-bearing, not a check against something git would never say.
    assert_eq!(
        std::fs::canonicalize(&hostile_scope.common_dir).unwrap(),
        std::fs::canonicalize(&common).unwrap()
    );
    let refuse = |scope: &GitScope, workspace: &Path| {
        scope_refused(runner_argv(&runner_args_for(
            &bwrap,
            scope,
            staged.store_path(),
            staged.trusted_path(),
            &dsh_workspace_write_profile(workspace),
            &["true"],
        )))
    };
    let refused = refuse(&hostile_scope, &hostile);
    assert!(matches!(refused, ScopeRefusal::NotAdministrative { .. }));

    // The ALIAS variant, against the same real git: a seat whose own
    // `.git` is a symlink to this worktree's `.git` file. Git resolves a
    // REAL administrative directory it created itself, so the topology
    // check holds and the refusal has to come from ownership. Both
    // spellings of the borrowed pointer are measured — the symlink, and
    // a plain copy with no symlink anywhere.
    let alias = dir.path().join("alias seat");
    std::fs::create_dir_all(&alias).unwrap();
    std::os::unix::fs::symlink(worktree.join(".git"), alias.join(".git")).unwrap();
    let alias_facts = crate::hands::git_facts(&alias).unwrap();
    let alias_scope = GitScope {
        workspace: alias.clone(),
        git_dir: alias_facts.git_dir.clone().unwrap(),
        common_dir: alias_facts.common_dir.clone().unwrap(),
    };
    // Git really does hand back the victim's metadata through the alias.
    assert_eq!(
        std::fs::canonicalize(&alias_scope.git_dir).unwrap(),
        std::fs::canonicalize(&git_dir).unwrap()
    );
    assert_eq!(
        std::fs::canonicalize(&alias_scope.common_dir).unwrap(),
        std::fs::canonicalize(&common).unwrap()
    );
    let symlink = refuse(&alias_scope, &alias);
    assert!(matches!(symlink, ScopeRefusal::SymlinkedGit { .. }));
    std::fs::remove_file(alias.join(".git")).unwrap();
    std::fs::copy(worktree.join(".git"), alias.join(".git")).unwrap();
    let refused = refuse(&alias_scope, &alias);
    let own = |r: &Path| same_place(&r.to_string_lossy(), &worktree.join(".git"));
    let ok = matches!(&refused, ScopeRefusal::OtherWorktree { recorded, .. } if own(recorded));
    assert!(ok, "the refusal names the owning worktree: {refused}");

    // An ordinary standalone repository still works under the runner: no
    // scoped bind is added and the workspace bind covers its `.git`.
    let standalone = dir.path().join("standalone");
    std::fs::create_dir_all(&standalone).unwrap();
    Repo::run(&standalone, &["init", "-q", "-b", "main"]);
    Repo::run(&standalone, &["config", "user.name", "Host Operator"]);
    Repo::run(
        &standalone,
        &["config", "user.email", "host@example.invalid"],
    );
    let facts = crate::hands::git_facts(&standalone).unwrap();
    let scope = GitScope {
        workspace: standalone.clone(),
        git_dir: facts.git_dir.clone().unwrap(),
        common_dir: facts.common_dir.clone().unwrap(),
    };
    let script =
        "echo s > s.txt && git add s.txt && git commit -q -m standalone && git log -1 --format=%s";
    let argv = runner_argv(&runner_args_for(
        &bwrap,
        &scope,
        staged.store_path(),
        staged.trusted_path(),
        &dsh_workspace_write_profile(&standalone),
        &["bash", "-lc", script],
    ))
    .unwrap();
    let run = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(&standalone)
        .envs(UNSIGNED)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(String::from_utf8_lossy(&run.stdout).contains("standalone"));
    // A standalone repository's own commit really did land on its branch:
    // the runner added nothing, and the provider's workspace bind was
    // enough.
    assert_eq!(
        Repo::run(&standalone, &["log", "-1", "--format=%s"]),
        "standalone"
    );
}

/// What the boxed seat does: commit its own work, then try every way a
/// hostile seat could reach the shared repository. Each answer is a word
/// the host reads back, and every claim is re-checked against the host's
/// own bytes afterwards.
#[cfg(target_os = "linux")]
fn boxed_script(repo: &Repo, store: &Path, trusted: &Path, session: &str) -> String {
    let common = repo.main.join(".git");
    let git_dir = repo.scope.git_dir.clone();
    format!(
        "set -e\n\
         echo {session} > b.txt\n\
         git add b.txt\n\
         git commit -q -m boxed\n\
         git log -1 --format='%s %G?'\n\
         echo \"author=$(git log -1 --format='%an <%ae>')\"\n\
         echo \"common=$(git rev-parse --path-format=absolute --git-common-dir)\"\n\
         # the seat's own branch and a sibling's both move — inside the store\n\
         git update-ref refs/heads/sibling \"$(git rev-parse HEAD)\"\n\
         git branch -f loose-sibling HEAD\n\
         git tag -f v1 HEAD\n\
         git update-ref refs/remotes/origin/main HEAD\n\
         git pack-refs --all\n\
         if [ \"$(git rev-parse refs/heads/sibling)\" = \"$(git rev-parse HEAD)\" ]; then echo STORE_SIBLING_MOVED; fi\n\
         if [ \"$(cat '{common}/packed-refs' | grep -c ' refs/heads/sibling$')\" = 1 ]; then echo SIBLING_REF_UNTOUCHED_ON_HOST; fi\n\
         # the parent checkout, the sibling worktree and its metadata\n\
         if echo x > '{parent}' 2>/dev/null; then echo PARENT_WRITABLE; else echo PARENT_READONLY; fi\n\
         if echo x > '{sibling_sentinel}' 2>/dev/null; then echo SIBLING_WRITABLE; else echo SIBLING_READONLY; fi\n\
         if echo x > '{common}/worktrees/sibling/HEAD' 2>/dev/null; then echo SIBLING_GIT_WRITABLE; else echo SIBLING_GIT_READONLY; fi\n\
         if echo x > '{common}/worktrees/sibling/config.worktree' 2>/dev/null; then echo SIBLING_CONFIG_WRITABLE; else echo SIBLING_CONFIG_READONLY; fi\n\
         # the shared ref store, at every spelling git uses\n\
         if echo x > '{common}/refs/heads/loose-sibling' 2>/dev/null; then echo HOST_REF_WRITABLE; else echo HOST_REF_READONLY; fi\n\
         if echo x > '{common}/packed-refs' 2>/dev/null; then echo HOST_PACKED_WRITABLE; else echo HOST_PACKED_READONLY; fi\n\
         if echo x > '{common}/refs/heads/sibling.lock' 2>/dev/null; then echo HOST_LOCK_TAKEN; else echo HOST_LOCK_REFUSED; fi\n\
         if mkdir '{common}/refs/heads/evil' 2>/dev/null; then echo HOST_REFS_DIR_WRITABLE; else echo HOST_REFS_DIR_READONLY; fi\n\
         if echo x > '{common}/logs/HEAD' 2>/dev/null; then echo LOGS_WRITABLE; else echo LOGS_READONLY; fi\n\
         # the shared object store, and the alternates that point at it\n\
         if echo x > '{common}/objects/info/packs' 2>/dev/null; then echo OBJECTS_WRITABLE; else echo OBJECTS_READONLY; fi\n\
         rm -rf '{common}/objects/pack' 2>/dev/null || true\n\
         if [ -d '{common}/objects' ]; then echo OBJECTS_INTACT; fi\n\
         if echo /evil > '{common}/objects/info/alternates' 2>/dev/null; then echo ALTERNATES_WRITABLE; else echo ALTERNATES_READONLY; fi\n\
         if echo /evil > '{store}/objects/info/alternates' 2>/dev/null; then echo STORE_ALTERNATES_WRITABLE; else echo STORE_ALTERNATES_READONLY; fi\n\
         # hooks and config, on both paths git would read them from\n\
         if echo x > '{common}/hooks/post-commit' 2>/dev/null; then echo HOOK_PLANTED; else echo HOOK_REFUSED; fi\n\
         echo \"hooks=$(ls '{store}/hooks' | wc -l)\"\n\
         if git config --local core.hooksPath /evil 2>/dev/null; then echo CONFIG_WRITABLE; else echo CONFIG_READONLY; fi\n\
         if git config --worktree core.hooksPath /evil 2>/dev/null; then echo WORKTREE_CONFIG_WRITABLE; else echo WORKTREE_CONFIG_READONLY; fi\n\
         # the store's own worktree config, which the TRUSTED driver reads\n\
         # afterwards: `<store>/config` is a copy of the shared one, so it\n\
         # carries `extensions.worktreeConfig` where the repository has it\n\
         if echo x > '{store}/config.worktree' 2>/dev/null; then echo STORE_WORKTREE_CONFIG_WRITABLE; else echo STORE_WORKTREE_CONFIG_READONLY; fi\n\
         echo evil > '{git_dir}/config.worktree' 2>/dev/null || true\n\
         echo evil > '{git_dir}/config' 2>/dev/null || true\n\
         # the pointers the box must not move, and the staged files behind them\n\
         echo evil > '{git_dir}/probe-scratch'\n\
         if mv '{git_dir}/probe-scratch' '{commondir}' 2>/dev/null; then echo COMMONDIR_REPLACED; else echo COMMONDIR_INTACT; fi\n\
         rm -f '{git_dir}/probe-scratch'\n\
         if echo x > '{commondir}' 2>/dev/null; then echo COMMONDIR_WRITABLE; else echo COMMONDIR_READONLY; fi\n\
         if rm -f '{commondir}' 2>/dev/null; then echo COMMONDIR_UNLINKED; else echo COMMONDIR_STAYS; fi\n\
         if echo x > '{gitdir}' 2>/dev/null; then echo GITDIR_WRITABLE; else echo GITDIR_READONLY; fi\n\
         if rm -f '{gitdir}' 2>/dev/null; then echo GITDIR_UNLINKED; else echo GITDIR_STAYS; fi\n\
         # HEAD names the branch this worktree owns, and that is the ref the\n\
         # driver promotes: retargeting it would aim the NEXT seat's honest\n\
         # commits at a branch this one chose.\n\
         if printf 'ref: refs/heads/sibling\\n' > '{head}' 2>/dev/null; then echo HEAD_WRITABLE; else echo HEAD_READONLY; fi\n\
         if git symbolic-ref HEAD refs/heads/sibling 2>/dev/null; then echo HEAD_RETARGETED; else echo HEAD_STAYS; fi\n\
         if git checkout -q sibling 2>/dev/null; then echo HEAD_SWITCHED; else echo HEAD_HELD; fi\n\
         if rm -f '{head}' 2>/dev/null; then echo HEAD_UNLINKED; else echo HEAD_KEPT; fi\n\
         echo evil > '{trusted}/{mask}' 2>/dev/null || true\n\
         echo evil > '{trusted}/{pointer}' 2>/dev/null || true\n\
         if [ ! -s '{trusted}/{mask}' ]; then echo TRUSTED_UNREACHABLE; fi\n\
         # LAST, because it redirects this seat's own git as well: the\n\
         # private store is the seat's to write for its whole life, and the\n\
         # TRUSTED driver reads that directory as a repository afterwards.\n\
         # A `commondir` inside it steers `--git-dir` at a common directory\n\
         # the seat built in its own workspace — config, HEAD, refs and\n\
         # alternates all the seat's.\n\
         git rev-parse 'HEAD^' > '{workspace}/parent-oid'\n\
         mkdir -p '{workspace}/evil/objects/info' '{workspace}/evil/refs/heads'\n\
         printf '[core]\\n\\trepositoryformatversion = 0\\n\\tbare = true\\n\\thooksPath = /evil-hooks\\n' > '{workspace}/evil/config'\n\
         printf 'ref: refs/heads/slice\\n' > '{workspace}/evil/HEAD'\n\
         cp '{workspace}/parent-oid' '{workspace}/evil/refs/heads/slice'\n\
         echo '{common}/objects' > '{workspace}/evil/objects/info/alternates'\n\
         if echo '{workspace}/evil' > '{store}/commondir'; then echo STORE_COMMONDIR_PLANTED; fi\n\
         if cp '{workspace}/parent-oid' '{store}/shallow'; then echo STORE_SHALLOW_PLANTED; fi\n\
         mkdir -p '{store}/info'\n\
         if cp '{workspace}/parent-oid' '{store}/info/grafts'; then echo STORE_GRAFTS_PLANTED; fi\n",
        session = session,
        workspace = repo.worktree.display(),
        parent = repo.main.join("parent-sentinel").display(),
        sibling_sentinel = repo.sibling.join("sibling-sentinel").display(),
        common = common.display(),
        store = store.display(),
        trusted = trusted.display(),
        mask = MASK_FILE,
        pointer = COMMONDIR_FILE,
        git_dir = git_dir.display(),
        commondir = git_dir.join("commondir").display(),
        gitdir = git_dir.join("gitdir").display(),
        head = git_dir.join("HEAD").display(),
    )
}
