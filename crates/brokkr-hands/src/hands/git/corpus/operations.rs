//! The one ordinary-work operation table shared by the pins, the engine and
//! the Linux box (design DD15, task Q102). Every operation runs its command
//! under the fixture environment and asserts a host postcondition, never its
//! exit alone.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::expectations::{expect, Expect};
use super::{
    Hooks, Include, Intermediate, Layout, ModuleRoute, NestedKind, Ordinary, RelativeFile, Route,
    Store,
};
use crate::hands::HandsBoundary;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Operation {
    Commit,
    Gc,
    NestedCommit,
    SubmoduleUpdate,
    RecursiveUpdate,
    LfsAdd,
    Deepen,
    RewriteHooks,
    SplitIndexCommit,
    FsMonitorStatus,
    CloneIntoIgnored,
    FillIgnoredEmpty,
    GcStale,
    WorktreeOutside,
    RelativeWorktreeAdd,
    Noop,
}

impl Operation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Gc => "gc",
            Self::NestedCommit => "nested-commit",
            Self::SubmoduleUpdate => "submodule-update",
            Self::RecursiveUpdate => "recursive-update",
            Self::LfsAdd => "lfs-add",
            Self::Deepen => "deepen",
            Self::RewriteHooks => "rewrite-hooks",
            Self::SplitIndexCommit => "split-index-commit",
            Self::FsMonitorStatus => "fsmonitor-status",
            Self::CloneIntoIgnored => "clone-into-ignored",
            Self::FillIgnoredEmpty => "fill-ignored-empty",
            Self::GcStale => "gc-stale",
            Self::WorktreeOutside => "worktree-outside",
            Self::RelativeWorktreeAdd => "relative-worktree-add",
            Self::Noop => "noop",
        }
    }

    pub fn requires_git_lfs(self) -> bool {
        matches!(self, Self::LfsAdd)
    }

    pub fn applies(self, boundary: HandsBoundary) -> bool {
        match self {
            Self::WorktreeOutside | Self::RelativeWorktreeAdd => {
                boundary == HandsBoundary::Container
            }
            _ => true,
        }
    }

    pub fn script(self, layout: Layout, fixture: &super::Fixture) -> Vec<String> {
        let repo = fixture.repo.display().to_string();
        let repo_q = quote(&repo);
        let simple = |args: &[&str]| {
            format!(
                "(cd {repo_q} && {} {})",
                shell_git(fixture),
                args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
            )
        };
        let git_repo = |cwd: &Path, args: &[&str]| {
            format!(
                "({} -C {} {})",
                shell_git(fixture),
                quote(&cwd.display().to_string()),
                args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
            )
        };
        match self {
            Self::Commit => vec![simple(&["commit", "--allow-empty", "-q", "-m", "ordinary commit"])],
            Self::Gc => vec![simple(&["gc", "--quiet"])],
            Self::NestedCommit => {
                let nested = nested_worktree(layout, fixture);
                vec![git_repo(&nested, &["commit", "--allow-empty", "-q", "-m", "nested ordinary commit"])]
            }
            Self::SubmoduleUpdate => vec![simple(&["submodule", "update", "--quiet"])],
            Self::RecursiveUpdate => {
                vec![simple(&["submodule", "update", "--init", "--recursive", "--quiet"])]
            }
            Self::LfsAdd => {
                let payload = LFS_PAYLOAD;
                let hex = sha256_hex(payload.as_bytes());
                let file = format!("lfs-{}.payload", &hex[..8]);
                vec![
                    format!(
                        "(cd {repo_q} && printf '%s' {} > {})",
                        quote(payload),
                        quote(&file)
                    ),
                    simple(&["add", "--", &file]),
                ]
            }
            Self::Deepen => vec![simple(&["fetch", "--deepen", "1", "--quiet"])],
            Self::RewriteHooks => vec![format!(
                "(cd {repo_q} && for f in .githooks/pre-commit tools/hooks/post-commit evil/hooks/post-commit tools3/hooks/post-commit evil3/hooks/post-commit .githooks/sub/entry; do if [ -f \"$f\" ]; then cp -p \"$f\" \"$f.tmp\" && mv -f \"$f.tmp\" \"$f\"; fi; done)"
            )],
            Self::SplitIndexCommit => {
                vec![simple(&["commit", "--allow-empty", "-q", "-m", "ordinary split commit"])]
            }
            Self::FsMonitorStatus => vec![simple(&["status", "--porcelain"])],
            Self::CloneIntoIgnored => {
                let source = quote(&fixture.repo.display().to_string());
                vec![format!(
                    "(cd {repo_q} && mkdir -p lib/build && {} clone --no-local -q {source} lib/build/nested)",
                    shell_git(fixture)
                )]
            }
            Self::FillIgnoredEmpty => vec![format!(
                "(cd {repo_q} && mkdir -p empty && printf '%s' 'ignored data' > empty/new.txt)"
            )],
            Self::GcStale => vec![simple(&[
                "-c",
                "gc.worktreePruneExpire=now",
                "gc",
                "--quiet",
                "--prune=now",
            ])],
            Self::WorktreeOutside => {
                let dest = fixture.root.join("outside-seat");
                vec![git_repo(
                    &fixture.repo,
                    &[
                        "worktree",
                        "add",
                        "-b",
                        "outside-seat",
                        "-q",
                        &dest.display().to_string(),
                    ],
                )]
            }
            Self::RelativeWorktreeAdd => {
                let dest = fixture.root.join("relative-seat");
                vec![git_repo(
                    &fixture.repo,
                    &[
                        "worktree",
                        "add",
                        "--relative-paths",
                        "-b",
                        "relative-seat",
                        "-q",
                        &dest.display().to_string(),
                    ],
                )]
            }
            Self::Noop => vec!["true".to_string()],
        }
    }

    pub fn verify(self, layout: Layout, fixture: &super::Fixture, boundary: HandsBoundary) {
        match self {
            Self::Commit | Self::NestedCommit | Self::SplitIndexCommit | Self::FsMonitorStatus => {
                verify_commit_kind(self, layout, fixture);
            }
            Self::Gc => verify_gc(layout, fixture),
            Self::Deepen => verify_deepen(layout, fixture),
            Self::SubmoduleUpdate | Self::RecursiveUpdate => {
                verify_submodule(self, layout, fixture);
            }
            Self::LfsAdd => verify_lfs(layout, fixture),
            Self::RewriteHooks => verify_hooks(layout, fixture),
            Self::CloneIntoIgnored | Self::FillIgnoredEmpty => {
                verify_ignored(self, layout, fixture)
            }
            Self::GcStale => verify_gc_stale(layout, fixture, boundary),
            Self::WorktreeOutside | Self::RelativeWorktreeAdd => {
                verify_added_worktree(self, layout, fixture);
            }
            Self::Noop => verify_noop(layout, fixture),
        }
    }
}

fn verify_commit_kind(self_op: Operation, layout: Layout, fixture: &super::Fixture) {
    match self_op {
        Operation::Commit => {
            assert_eq!(
                fixture.run(&fixture.repo, &["log", "-1", "--format=%s"]),
                "ordinary commit\n",
                "{layout:?}: commit did not update HEAD"
            );
        }
        Operation::NestedCommit => {
            let nested = nested_worktree(layout, fixture);
            assert_eq!(
                fixture.run(&nested, &["log", "-1", "--format=%s"]),
                "nested ordinary commit\n",
                "{layout:?}: nested commit did not update the nested HEAD"
            );
        }
        Operation::SplitIndexCommit => {
            assert_eq!(
                fixture.run(&fixture.repo, &["log", "-1", "--format=%s"]),
                "ordinary split commit\n",
                "{layout:?}"
            );
            let shared = std::fs::read_dir(fixture.repo.join(".git"))
                .unwrap()
                .flatten()
                .any(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("sharedindex.")
                });
            assert!(shared, "{layout:?}: no sharedindex written");
        }
        Operation::FsMonitorStatus => {
            let out = fixture.output(&fixture.repo, &["status", "--porcelain"]);
            assert!(out.status.success(), "{layout:?}: status failed");
            assert!(
                out.stdout.is_empty(),
                "{layout:?}: ordinary status not clean: {}",
                String::from_utf8_lossy(&out.stdout)
            );
        }
        _ => unreachable!("commit-like verifier called with another operation"),
    }
}

fn verify_gc(layout: Layout, fixture: &super::Fixture) {
    assert_eq!(
        fixture
            .output(&fixture.repo, &["cat-file", "-t", "HEAD"])
            .stdout,
        b"commit\n",
        "{layout:?}: gc left HEAD unreadable"
    );
    let pack = fixture.run(
        &fixture.repo,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects/pack",
        ],
    );
    assert!(
        Path::new(pack.trim_end()).is_dir(),
        "{layout:?}: gc left no pack directory at {pack:?}"
    );
    let head = fixture.run(&fixture.repo, &["rev-parse", "--verify", "HEAD"]);
    assert_eq!(head.trim().len(), 40, "{layout:?}: gc lost HEAD");
    let count = fixture.run(&fixture.repo, &["count-objects", "-v"]);
    assert!(
        count.starts_with("count: "),
        "{layout:?}: gc broke the object store"
    );
}

fn verify_deepen(layout: Layout, fixture: &super::Fixture) {
    let count = fixture.run(&fixture.repo, &["rev-list", "--count", "HEAD"]);
    assert!(
        count.trim().parse::<u32>().unwrap_or(0) >= 2,
        "{layout:?}: fetch --deepen 1 did not deepen history"
    );
}

fn verify_submodule(op: Operation, layout: Layout, fixture: &super::Fixture) {
    if let Layout::Route(Route::SparseRestored { update }) = layout {
        let store = fixture.repo.join(".git/modules/lib/config");
        let out = fixture.output(
            &fixture.repo,
            &[
                "config",
                "--file",
                &store.display().to_string(),
                "--get",
                "core.worktree",
            ],
        );
        assert_eq!(
            out.status.code() == Some(0),
            update,
            "{layout:?}: core.worktree presence did not match the history"
        );
        return;
    }
    let status = fixture.run(&fixture.repo, &["submodule", "status", "--recursive"]);
    let mut initialized = 0usize;
    for line in status.lines() {
        assert!(
            line.starts_with(' ') || line.starts_with('-'),
            "{layout:?}: submodule update left {line:?}"
        );
        if op == Operation::RecursiveUpdate {
            assert!(
                line.starts_with(' '),
                "{layout:?}: recursive update left an inactive module: {line:?}"
            );
        }
        initialized += usize::from(line.starts_with(' '));
    }
    assert!(
        initialized > 0,
        "{layout:?}: no initialized submodule reported"
    );
}

fn verify_hooks(layout: Layout, fixture: &super::Fixture) {
    let diff = fixture.output(&fixture.repo, &["diff", "--quiet"]);
    assert!(
        diff.status.success(),
        "{layout:?}: rewrite changed a tracked hook"
    );
    let mut found = 0usize;
    for (relative, expected) in [
        (".githooks/pre-commit", "tracked\n"),
        (".githooks/sub/entry", "initial\n"),
        ("tools/hooks/post-commit", "tools"),
        ("evil/hooks/post-commit", "evil"),
        ("tools3/hooks/post-commit", "tools3"),
        ("evil3/hooks/post-commit", "evil3"),
    ] {
        let path = fixture.repo.join(relative);
        if path.is_file() {
            assert_eq!(
                std::fs::read(&path).unwrap(),
                expected.as_bytes(),
                "{layout:?}: {relative}"
            );
            found += 1;
        }
    }
    assert!(found > 0, "{layout:?}: no hook entry was rewritten");
}

fn verify_ignored(op: Operation, layout: Layout, fixture: &super::Fixture) {
    match op {
        Operation::CloneIntoIgnored => {
            let nested = fixture.repo.join("lib/build/nested");
            assert_eq!(
                fixture
                    .run(&nested, &["rev-parse", "--show-toplevel"])
                    .trim_end(),
                nested.canonicalize().unwrap().display().to_string(),
                "{layout:?}: nested clone not created"
            );
        }
        Operation::FillIgnoredEmpty => {
            assert_eq!(
                std::fs::read(fixture.repo.join("empty/new.txt")).unwrap(),
                b"ignored data"
            );
        }
        _ => unreachable!("ignored verifier called with another operation"),
    }
}

fn verify_added_worktree(op: Operation, layout: Layout, fixture: &super::Fixture) {
    let dest = match op {
        Operation::WorktreeOutside => fixture.root.join("outside-seat"),
        Operation::RelativeWorktreeAdd => fixture.root.join("relative-seat"),
        _ => unreachable!("worktree verifier called with another operation"),
    };
    assert_eq!(
        fixture
            .run(&dest, &["rev-parse", "--show-toplevel"])
            .trim_end(),
        dest.canonicalize().unwrap().display().to_string(),
        "{layout:?}: added worktree not created"
    );
}

fn verify_noop(layout: Layout, fixture: &super::Fixture) {
    match layout {
        Layout::Ordinary(Ordinary::Hooks(Hooks::ExternalLink | Hooks::TrackedLink))
        | Layout::Route(Route::Intermediate(
            Intermediate::DefaultHooks | Intermediate::LinkedHooks,
        )) => {
            assert!(
                fixture
                    .repo
                    .join(".git/hooks")
                    .symlink_metadata()
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "{layout:?}: the symlinked hooks entry changed"
            );
        }
        Layout::Route(Route::ModuleEmptyTemplate) => {
            assert!(
                !fixture.repo.join(".git/modules/lib/hooks").exists(),
                "{layout:?}: no hooks directory must be created"
            );
        }
        _ => {}
    }
}

const LFS_PAYLOAD: &str = "ordinary lfs payload\n";

fn nested_worktree(layout: Layout, fixture: &super::Fixture) -> std::path::PathBuf {
    match layout {
        Layout::Route(Route::NestedKind(NestedKind::ExternalNested))
        | Layout::Route(Route::NestedClone) => fixture.repo.join("vendor/x"),
        _ => fixture.repo.join("nested"),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn env_prefix(fixture: &super::Fixture) -> String {
    let mut parts = vec![format!(
        "PATH={}",
        quote(&std::env::var("PATH").unwrap_or_default())
    )];
    for (key, value) in &fixture.env {
        if key == "PATH" {
            continue;
        }
        parts.push(format!(
            "{}={}",
            key.to_string_lossy(),
            quote(&value.to_string_lossy())
        ));
    }
    format!("env -i {}", parts.join(" "))
}

fn shell_git(fixture: &super::Fixture) -> String {
    format!(
        "{} {}",
        env_prefix(fixture),
        quote(&fixture.program.display().to_string())
    )
}

fn verify_lfs(layout: Layout, fixture: &super::Fixture) {
    let payload = LFS_PAYLOAD.as_bytes();
    let digest = sha256_hex(payload);
    let file = format!("lfs-{}.payload", &digest[..8]);
    let object = fixture
        .repo
        .join(".git/lfs/objects")
        .join(&digest[..2])
        .join(&digest[2..4])
        .join(&digest);
    assert_eq!(
        std::fs::read(&object).unwrap_or_default(),
        payload,
        "{layout:?}: LFS object is missing or wrong"
    );
    let staged = fixture.run(&fixture.repo, &["show", &format!(":{file}")]);
    let expected = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{digest}\nsize {}\n",
        payload.len()
    );
    assert_eq!(staged, expected, "{layout:?}: staged LFS pointer differs");
    if matches!(layout, Layout::Ordinary(Ordinary::Lfs { seeded: true })) {
        let seeded = sha256_hex(b"already present\n");
        let seeded_path = fixture
            .repo
            .join(".git/lfs/objects")
            .join(&seeded[..2])
            .join(&seeded[2..4])
            .join(&seeded);
        assert_eq!(
            std::fs::read(&seeded_path).unwrap(),
            b"already present\n",
            "{layout:?}: seeded object did not survive"
        );
    }
}

fn verify_gc_stale(layout: Layout, fixture: &super::Fixture, boundary: HandsBoundary) {
    let Layout::Route(Route::Stale { sibling }) = layout else {
        panic!("gc-stale applies only to the stale layout");
    };
    let admin = fixture.repo.join(".git/worktrees/stale");
    let parent = fixture.repo.join(".git/worktrees");
    match boundary {
        HandsBoundary::Container => {
            assert!(
                !admin.exists(),
                "unboxed gc did not prune the stale administration directory"
            );
            if sibling {
                assert!(parent.is_dir(), "live sibling parent must survive");
                assert!(parent.join("live").is_dir(), "live sibling must survive");
            } else {
                assert!(
                    !parent.exists(),
                    "the empty worktrees parent must be removed"
                );
            }
        }
        HandsBoundary::Namespace => {
            assert!(
                admin.is_dir(),
                "boxed gc must leave the administration directory"
            );
            assert!(admin.join("gitdir").is_file());
            assert_eq!(std::fs::read(admin.join("commondir")).unwrap(), b"../..\n");
        }
    }
}

/// The complete applicable ordinary work for a layout and boundary.
pub fn operations(layout: Layout, boundary: HandsBoundary) -> &'static [Operation] {
    match (expect(layout, boundary), layout) {
        (Expect::Arms, Layout::Ordinary(case)) => ordinary_ops(case, boundary),
        (Expect::Arms, Layout::Route(case)) => route_ops(case, boundary),
        _ => &[],
    }
}

fn ordinary_ops(case: Ordinary, boundary: HandsBoundary) -> &'static [Operation] {
    use Operation::*;
    const BASIC: &[Operation] = &[Commit, Gc];
    const MODULE: &[Operation] = &[Commit, Gc, SubmoduleUpdate, RecursiveUpdate];
    match case {
        Ordinary::Plain => {
            if boundary == HandsBoundary::Container {
                &[Commit, Gc, WorktreeOutside]
            } else {
                BASIC
            }
        }
        Ordinary::Module => &[
            Commit,
            Gc,
            SubmoduleUpdate,
            RecursiveUpdate,
            CloneIntoIgnored,
        ],
        Ordinary::ManyModules => &[Commit, Gc, SubmoduleUpdate],
        Ordinary::Uninitialized => BASIC,
        Ordinary::OutsideWorktree => {
            if boundary == HandsBoundary::Container {
                &[Commit, Gc, WorktreeOutside]
            } else {
                BASIC
            }
        }
        Ordinary::Linked => BASIC,
        Ordinary::LinkedModule => MODULE,
        Ordinary::Shared(Store::NewWorkdir | Store::Classic | Store::Current) => BASIC,
        Ordinary::Hooks(Hooks::ExternalLink) => &[Commit, Gc, Noop],
        Ordinary::Hooks(Hooks::TrackedLink) => &[Commit, Gc, RewriteHooks, Noop],
        Ordinary::Hooks(Hooks::Absolute | Hooks::Relative) => &[Commit, Gc, RewriteHooks],
        Ordinary::Shallow => &[Commit, Gc, Deepen],
        Ordinary::Lfs { .. } => &[Commit, Gc, LfsAdd],
    }
}

fn route_ops(case: Route, boundary: HandsBoundary) -> &'static [Operation] {
    use Operation::*;
    const BASIC: &[Operation] = &[Commit, Gc];
    const NESTED: &[Operation] = &[Commit, Gc, NestedCommit];
    const HOOKS: &[Operation] = &[Commit, Gc, RewriteHooks];
    const SUBMODULE: &[Operation] = &[Commit, Gc, SubmoduleUpdate, RecursiveUpdate];
    match case {
        Route::Held { .. } => BASIC,
        Route::ExternalMods => BASIC,
        Route::NestedKind(
            NestedKind::Nested
            | NestedKind::ExternalNested
            | NestedKind::ExternalObjects
            | NestedKind::UnderObjects
            | NestedKind::IgnoredLink
            | NestedKind::IgnoredCommon,
        ) => NESTED,
        Route::Separate | Route::BareLinked => BASIC,
        Route::ModuleRoute(ModuleRoute::OperatedModule) => BASIC,
        Route::ModuleRoute(ModuleRoute::WorktreeLink | ModuleRoute::ModulesLink) => BASIC,
        Route::InfoLink => BASIC,
        Route::Intermediate(Intermediate::TemplateLink) => BASIC,
        Route::Intermediate(
            Intermediate::ConfiguredHooks | Intermediate::DefaultHooks | Intermediate::LinkedHooks,
        ) => HOOKS,
        Route::Include(
            Include::TrackedInclude
            | Include::IncludeLink
            | Include::Conditional
            | Include::Optional,
        ) => BASIC,
        Route::Reference => BASIC,
        Route::SplitIndex => &[Commit, SplitIndexCommit, Gc],
        Route::Environment(_) => BASIC,
        Route::BareTemplate | Route::EmptyTemplate => BASIC,
        Route::CopyTemplate(_) => BASIC,
        Route::SparseRestored { update: _ } => SUBMODULE,
        Route::IncludedExtension => BASIC,
        Route::Stale { sibling: _ } => &[Commit, GcStale],
        Route::Absolute { sibling: _ } => BASIC,
        Route::Relative { added: false } => BASIC,
        Route::Relative { added: true } => {
            if boundary == HandsBoundary::Container {
                &[Commit, Gc, RelativeWorktreeAdd]
            } else {
                BASIC
            }
        }
        Route::DirectoryLinks => &[Commit, Gc, CloneIntoIgnored, FillIgnoredEmpty],
        Route::Component { common: _ } => BASIC,
        Route::NestedClone => NESTED,
        Route::ModuleEmptyTemplate => &[Commit, Gc, Noop],
        Route::PrimaryStoreLink => BASIC,
        Route::MissingGlobal => BASIC,
        Route::InsideHooks => HOOKS,
        Route::Ipc(_) => BASIC,
        Route::RelativeFile(
            RelativeFile::Gitfile
            | RelativeFile::Common
            | RelativeFile::Alternates
            | RelativeFile::Config,
        ) => BASIC,
        Route::Registered { sibling: _ } => BASIC,
        Route::Converging { overflow: false } | Route::ConvergingLate { overflow: false } => {
            &[Commit]
        }
        Route::Converging { overflow: true } | Route::ConvergingLate { overflow: true } => &[],
        Route::Inactive(_) => &[Commit],
        Route::AbsentInclude
        | Route::DanglingGlobal
        | Route::IncludeLoop
        | Route::SharedOrdering => BASIC,
        Route::HooksSubdir | Route::HooksGenerated => HOOKS,
        Route::FsMonitor => &[Commit, FsMonitorStatus],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_edge_and_panic_branches() {
        let mut f = Layout::Ordinary(Ordinary::Plain).build();

        // env_prefix skips PATH when present in fixture.env.
        f.env.insert("PATH".into(), "/usr/bin".into());
        let prefix = env_prefix(&f);
        assert!(prefix.starts_with("env -i PATH="));

        // verify_noop fallback arm.
        verify_noop(Layout::Ordinary(Ordinary::Plain), &f);

        // route_ops overflow arm.
        assert!(route_ops(
            Route::Converging { overflow: true },
            HandsBoundary::Namespace
        )
        .is_empty());
        assert!(route_ops(
            Route::ConvergingLate { overflow: true },
            HandsBoundary::Namespace
        )
        .is_empty());

        // verify_commit_kind unreachable arm & dirty FsMonitorStatus panic.
        assert!(std::panic::catch_unwind(|| {
            verify_commit_kind(Operation::Gc, Layout::Ordinary(Ordinary::Plain), &f);
        })
        .is_err());
        std::fs::write(f.repo.join("untracked.txt"), "dirty").unwrap();
        assert!(std::panic::catch_unwind(|| {
            verify_commit_kind(
                Operation::FsMonitorStatus,
                Layout::Ordinary(Ordinary::Plain),
                &f,
            );
        })
        .is_err());

        // verify_ignored, verify_added_worktree, verify_gc_stale panic arms.
        assert!(std::panic::catch_unwind(|| {
            verify_ignored(Operation::Commit, Layout::Ordinary(Ordinary::Plain), &f);
        })
        .is_err());
        assert!(std::panic::catch_unwind(|| {
            verify_added_worktree(Operation::Commit, Layout::Ordinary(Ordinary::Plain), &f);
        })
        .is_err());
        assert!(std::panic::catch_unwind(|| {
            verify_gc_stale(
                Layout::Ordinary(Ordinary::Plain),
                &f,
                HandsBoundary::Namespace,
            );
        })
        .is_err());

        // verify_submodule with SubmoduleUpdate, RecursiveUpdate, uninitialized ('-'), and modified ('+').
        let mod_f = Layout::Ordinary(Ordinary::Module).build();
        verify_submodule(
            Operation::SubmoduleUpdate,
            Layout::Ordinary(Ordinary::Module),
            &mod_f,
        );
        verify_submodule(
            Operation::RecursiveUpdate,
            Layout::Ordinary(Ordinary::Module),
            &mod_f,
        );
        // Modify submodule HEAD to produce '+' status (hits false branch of `|| line.starts_with('-')`).
        let sub_dir = mod_f.repo.join("lib");
        std::fs::write(sub_dir.join("extra.txt"), "x").unwrap();
        mod_f.run(&sub_dir, &["add", "extra.txt"]);
        mod_f.run(&sub_dir, &["commit", "-m", "advance"]);
        assert!(std::panic::catch_unwind(|| {
            verify_submodule(
                Operation::SubmoduleUpdate,
                Layout::Ordinary(Ordinary::Module),
                &mod_f,
            );
        })
        .is_err());
        // Deinit submodule to produce '-' status (hits true branch of `line.starts_with('-')`).
        mod_f.run(&mod_f.repo, &["submodule", "deinit", "-f", "lib"]);
        assert!(std::panic::catch_unwind(|| {
            verify_submodule(
                Operation::SubmoduleUpdate,
                Layout::Ordinary(Ordinary::Module),
                &mod_f,
            );
        })
        .is_err());
    }
}
