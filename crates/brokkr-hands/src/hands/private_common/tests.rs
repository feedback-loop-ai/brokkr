//! Unit tests for private Git common directory validation, staging, reclaim,
//! scoped promotion, and inode-checked cleanup (decision 0054; decision 0138 ruling 7).

use std::path::{Path, PathBuf};
use std::process::Command;

use super::fs_ops::copy_tree_checked;
use super::promote::promote_seat_commits_with;
use super::store::{
    alternates_line, head_branch, stage_seat_store_with, StageOptions, PROMOTION_REF_PREFIX,
};
use super::*;

/// Build a `git` command with signing disabled so host GPG config never
/// interferes with test repositories.
pub(crate) fn run_checked(out: std::process::Output, args: &[&str]) -> String {
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

pub(crate) fn git_cmd(cwd: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new("git");
    cmd.args([
        "-c",
        "commit.gpgsign=false",
        "-c",
        "tag.gpgsign=false",
        "-c",
        "user.name=Seat",
        "-c",
        "user.email=seat@example.invalid",
    ])
    .args(args)
    .current_dir(cwd);
    cmd
}

/// Build a `GitScope` for a worktree from `git_facts`.
pub(crate) fn scope_of(worktree: &Path) -> GitScope {
    let facts = crate::hands::git_facts(worktree).unwrap();
    GitScope {
        workspace: worktree.to_path_buf(),
        git_dir: facts.git_dir.unwrap(),
        common_dir: facts.common_dir.unwrap(),
    }
}

fn same_place(answered: &str, built: &Path) -> bool {
    same_path(Path::new(answered), built)
}

fn list_files(root: &Path) -> Vec<String> {
    let mut stack = vec![root.to_path_buf()];
    let mut out = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.display().to_string());
            }
        }
    }
    out
}

struct Layout {
    dir: tempfile::TempDir,
    scope: GitScope,
}

impl Layout {
    fn linked() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let common_dir = root.join("main/.git");
        let git_dir = common_dir.join("worktrees/wt");
        let workspace = root.join("wt");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        for (file, body) in [
            (
                workspace.join(".git"),
                format!("gitdir: {}\n", git_dir.display()),
            ),
            (
                git_dir.join("gitdir"),
                format!("{}\n", workspace.join(".git").display()),
            ),
            (git_dir.join("commondir"), "../..\n".to_string()),
            (git_dir.join("HEAD"), "ref: refs/heads/slice\n".to_string()),
        ] {
            std::fs::write(file, body).unwrap();
        }
        Layout {
            dir,
            scope: GitScope {
                workspace,
                git_dir,
                common_dir,
            },
        }
    }
}

struct Repo {
    main: PathBuf,
    worktree: PathBuf,
    scope: GitScope,
    base: String,
}

impl Repo {
    fn linked(root: &Path) -> Self {
        let root = std::fs::canonicalize(root).unwrap();
        let main = root.join("main repo");
        std::fs::create_dir_all(&main).unwrap();
        Self::run(&main, &["init", "-q", "-b", "main"]);
        Self::run(&main, &["config", "user.name", "Host Operator"]);
        Self::run(&main, &["config", "user.email", "host@example.invalid"]);
        Self::run(&main, &["config", "commit.gpgsign", "false"]);
        Self::run(&main, &["config", "extensions.worktreeConfig", "true"]);
        std::fs::write(main.join("a.txt"), "a\n").unwrap();
        Self::run(&main, &["add", "-A"]);
        Self::run(&main, &["commit", "-q", "-m", "base"]);

        let worktree = root.join("wt with space");
        let sibling = root.join("sibling");
        Self::run(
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
        Self::run(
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
        Self::run(&main, &["tag", "v1"]);
        Self::run(&main, &["pack-refs", "--all"]);
        let base = Self::run(&main, &["rev-parse", "HEAD"]);
        Self::run(&main, &["update-ref", "refs/heads/loose-sibling", &base]);

        let scope = scope_of(&worktree);
        Repo {
            main,
            worktree,
            scope,
            base,
        }
    }

    fn output(cwd: &Path, args: &[&str]) -> std::process::Output {
        git_cmd(cwd, args).output().unwrap()
    }

    fn run(cwd: &Path, args: &[&str]) -> String {
        run_checked(Self::output(cwd, args), args)
    }

    fn commit_boxed(&self, staged: &SeatGitStore) -> String {
        std::fs::write(self.worktree.join("b.txt"), "b\n").unwrap();
        self.git_with_common(staged, &["add", "b.txt"]);
        self.git_with_common(staged, &["commit", "-q", "-m", "boxed"]);
        self.git_with_common(staged, &["rev-parse", "HEAD"])
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        String::from_utf8_lossy(&Self::output(cwd, args).stdout)
            .trim()
            .to_string()
    }

    fn git_with_common(&self, staged: &SeatGitStore, args: &[&str]) -> String {
        let commondir = self.scope.git_dir.join("commondir");
        let real = std::fs::read(&commondir).unwrap();
        std::fs::write(&commondir, format!("{}\n", staged.store_path().display())).unwrap();
        let out = git_cmd(&self.worktree, args).output().unwrap();
        std::fs::write(&commondir, real).unwrap();
        run_checked(out, args)
    }

    fn host_ref(&self, reference: &str) -> String {
        self.git(&self.main, &["rev-parse", "--verify", "--quiet", reference])
    }
}

/// The staged store is a real git common directory the seat can write
/// and the driver can read back, and the ways staging can fail are
/// refusals rather than panics.
#[test]
fn the_staged_store_is_a_private_common_directory() {
    let layout = Layout::linked();
    // A shared directory with something in every name the staging copies.
    let common = &layout.scope.common_dir;
    std::fs::create_dir_all(common.join("refs/heads")).unwrap();
    std::fs::create_dir_all(common.join("info")).unwrap();
    std::fs::write(common.join("refs/heads/slice"), "a".repeat(40)).unwrap();
    std::fs::write(common.join("packed-refs"), "# pack-refs with: peeled\n").unwrap();
    std::fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(common.join("config"), "[core]\n").unwrap();
    std::fs::write(common.join("info/exclude"), "target\n").unwrap();

    let staged = stage_seat_store(&layout.scope).unwrap();
    assert_eq!(staged.reference(), "refs/heads/slice");
    let store = staged.store_path();
    assert_eq!(
        std::fs::read_to_string(store.join("refs/heads/slice")).unwrap(),
        "a".repeat(40)
    );
    assert_eq!(
        std::fs::read_to_string(store.join("packed-refs")).unwrap(),
        "# pack-refs with: peeled\n"
    );
    assert_eq!(
        std::fs::read_to_string(store.join("info/exclude")).unwrap(),
        "target\n"
    );
    assert_eq!(
        std::fs::read_to_string(store.join("HEAD")).unwrap(),
        "ref: refs/heads/main\n"
    );
    assert_eq!(
        std::fs::read_to_string(store.join("config")).unwrap(),
        "[core]\n"
    );
    // A name the shared directory does not carry is not a failure.
    assert!(!store.join("shallow").exists());
    // The store reads the host's objects and writes none of them.
    let alternates = format!("{}\n", common.join("objects").display());
    assert_eq!(
        std::fs::read_to_string(store.join("objects/info/alternates")).unwrap(),
        alternates
    );
    assert!(store.join("logs").is_dir());

    // The trusted directory: the empty mask, the commondir pointing at
    // the store, and the same alternates line the runner mounts.
    let trusted = staged.trusted_path();
    assert_eq!(
        std::fs::read_to_string(trusted.join(MASK_FILE)).unwrap(),
        ""
    );
    assert_eq!(
        std::fs::read_to_string(trusted.join(COMMONDIR_FILE)).unwrap(),
        format!("{}\n", store.display())
    );
    assert_eq!(
        std::fs::read_to_string(trusted.join(ALTERNATES_FILE)).unwrap(),
        alternates
    );
    // And the staged-file checks accept every file the staging wrote.
    assert_eq!(staged_file_refusal(&trusted.join(MASK_FILE), true), None);
    assert_eq!(
        staged_file_refusal(&trusted.join(COMMONDIR_FILE), false),
        None
    );
    assert_eq!(
        staged_file_refusal(&trusted.join(ALTERNATES_FILE), false),
        None
    );
}

/// The two ways staging cannot start: a host that will not give the
/// driver a directory, and a worktree with no branch to promote to.
#[test]
fn staging_refuses_a_host_or_a_worktree_that_cannot_carry_a_seat() {
    let layout = Layout::linked();
    let full = || {
        Err(std::io::Error::new(
            std::io::ErrorKind::StorageFull,
            "no room",
        ))
    };
    let refused =
        stage_seat_store_with("git", &layout.scope, StageOptions::default(), full).unwrap_err();
    assert_eq!(refused, StoreError::Staging("no room".into()));

    // A `git` that cannot be run at all is a failure and never an answer:
    // the staging asks git which ref backend the repository uses and where
    // its branch stands, and reading "no answer" as "the ordinary one"
    // would start a seat on questions nobody answered.
    let refused = stage_seat_store_with(
        "brokkr-no-such-git",
        &layout.scope,
        StageOptions::default(),
        tempfile::tempdir,
    )
    .unwrap_err();
    assert!(
        matches!(refused, StoreError::CouldNotRun { .. }),
        "{refused}"
    );
    // The SECOND directory is staged too, and fails the same way.
    let mut made = 0;
    let refused = stage_seat_store_with("git", &layout.scope, StageOptions::default(), || {
        made += 1;
        if made == 1 {
            tempfile::tempdir()
        } else {
            full()
        }
    })
    .unwrap_err();
    assert_eq!(refused, StoreError::Staging("no room".into()));
    // And so does writing into them.
    let mut made = 0;
    let refused = stage_seat_store_with("git", &layout.scope, StageOptions::default(), || {
        made += 1;
        let dir = tempfile::tempdir()?;
        if made == 2 {
            std::fs::remove_dir_all(dir.path())?;
        }
        Ok(dir)
    })
    .unwrap_err();
    assert!(matches!(refused, StoreError::Staging(_)), "{refused}");

    // A shared directory with no `worktrees` tree at all is not a
    // conflict, and not a panic either.
    let bare = Layout::linked();
    let alone = GitScope {
        common_dir: bare.dir.path().join("elsewhere/.git"),
        ..bare.scope.clone()
    };
    std::fs::create_dir_all(&alone.common_dir).unwrap();
    assert!(stage_seat_store(&alone).is_ok());

    // A branch two checkouts claim is owned by neither. Git will not
    // create that state, but a seat CAN write `<git_dir>/HEAD` — which is
    // why the runner mounts it read-only and why the driver checks the
    // other checkouts' `HEAD`s, which lie outside every seat's write set.
    std::fs::write(
        layout.scope.common_dir.join("HEAD"),
        "ref: refs/heads/slice\n",
    )
    .unwrap();
    let taken = |other: &Path| StoreError::BranchTaken {
        workspace: layout.scope.workspace.clone(),
        reference: "refs/heads/slice".into(),
        other: other.to_path_buf(),
    };
    let refused = stage_seat_store(&layout.scope).unwrap_err();
    assert_eq!(refused, taken(&layout.scope.common_dir));
    // A sibling worktree claiming it is the same refusal.
    std::fs::write(
        layout.scope.common_dir.join("HEAD"),
        "ref: refs/heads/main\n",
    )
    .unwrap();
    // Joined the way the driver reaches it — a directory entry under
    // `<common>/worktrees` — so the path the refusal names and the path
    // this test built are the same string on every host.
    let sibling = layout.scope.common_dir.join("worktrees").join("sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(sibling.join("HEAD"), "ref: refs/heads/slice\n").unwrap();
    let refused = stage_seat_store(&layout.scope).unwrap_err();
    assert_eq!(refused, taken(&sibling));
    std::fs::write(sibling.join("HEAD"), "ref: refs/heads/sibling\n").unwrap();
    assert!(stage_seat_store(&layout.scope).is_ok());

    // A detached HEAD owns no ref, so there is nothing a commit could be
    // promoted to, and the seat is told so before it starts.
    std::fs::write(layout.scope.git_dir.join("HEAD"), "a".repeat(40)).unwrap();
    let workspace = layout.scope.workspace.clone();
    let no_branch = StoreError::NoBranch { workspace };
    assert_eq!(stage_seat_store(&layout.scope).unwrap_err(), no_branch);
    // So does a HEAD naming something that is not a branch, and a missing
    // one.
    std::fs::write(layout.scope.git_dir.join("HEAD"), "ref: refs/tags/v1\n").unwrap();
    assert_eq!(stage_seat_store(&layout.scope).unwrap_err(), no_branch);
    std::fs::remove_file(layout.scope.git_dir.join("HEAD")).unwrap();
    assert_eq!(stage_seat_store(&layout.scope).unwrap_err(), no_branch);
}

/// The copy that builds the private ref store: trees, files, absent
/// names, and a destination the host will not take.
#[test]
fn the_private_store_copy_carries_trees_files_and_absences() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from");
    std::fs::create_dir_all(from.join("heads/topic")).unwrap();
    std::fs::write(from.join("heads/topic/one"), "one").unwrap();
    std::fs::write(from.join("plain"), "plain").unwrap();

    let to = dir.path().join("to");
    copy_tree_checked(&from, &to).unwrap();
    assert_eq!(
        std::fs::read_to_string(to.join("heads/topic/one")).unwrap(),
        "one"
    );
    assert_eq!(std::fs::read_to_string(to.join("plain")).unwrap(), "plain");

    // A name the source does not carry is nothing to copy, not a failure.
    copy_tree_checked(&from.join("absent"), &to.join("absent")).unwrap();
    assert!(!to.join("absent").exists());

    // A destination the host will not take (parent is a regular file) travels as Staging.
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, "file").unwrap();
    let failed = copy_tree_checked(&from.join("plain"), &blocker.join("plain")).unwrap_err();
    assert!(matches!(failed, StoreError::Staging(_)), "{failed:?}");
}

/// The store the box held is not the store the driver reads.
///
/// A seat owns its private common directory for its whole life, and the
/// promotion afterwards hands that directory to git as a repository,
/// outside every box. Git resolves a git directory's COMMON directory
/// from `<dir>/commondir` however that directory was named, `--git-dir`
/// included — measured here against a real git, because the reclaim is
/// only worth anything if git really does follow it — and reads the
/// repository configuration, the ref store and the object store from
/// wherever it lands. So the driver keeps the objects and the refs and
/// writes everything else afresh.
#[cfg(unix)]
#[test]
fn the_store_the_driver_reads_is_the_one_the_driver_authored() {
    let (dir, repo, staged, store) = staged_repo();
    let committed = repo.commit_boxed(&staged);
    let evil = seed_evil_common(dir.path(), &store, &repo.base, Some(&repo.main));
    std::fs::write(store.join("shallow"), format!("{}\n", repo.base)).unwrap();
    std::fs::create_dir_all(store.join("info")).unwrap();
    std::fs::write(store.join("info/grafts"), format!("{}\n", repo.base)).unwrap();
    std::fs::create_dir_all(store.join("hooks")).unwrap();
    std::fs::write(store.join("hooks/post-receive"), "#!/bin/sh\n").unwrap();
    std::fs::write(
        store.join("config.worktree"),
        "[core]\n\thooksPath = /evil\n",
    )
    .unwrap();
    std::fs::write(store.join("surprise"), "a name nobody enumerated\n").unwrap();
    std::fs::write(store.join("objects/info/grafts"), "").unwrap();
    // A symlink at a KEPT name: a second name for a directory this store
    // does not own. Following one is how a reclaim would come to delete
    // the shared repository's own files.
    let shared_packed = repo.main.join(".git/packed-refs");
    let packed_before = std::fs::read_to_string(&shared_packed).unwrap();
    std::fs::remove_file(store.join("packed-refs")).unwrap();
    std::os::unix::fs::symlink(&shared_packed, store.join("packed-refs")).unwrap();

    // The hole is real, against a real git: with the `commondir` the box
    // wrote, a trusted `git --git-dir=<store>` reads the seat's common
    // directory, the seat's configuration and the seat's value for the
    // branch the driver is about to promote.
    let store_git = |args: &[&str]| run_store_git(&repo, &store, args);
    let steered = store_git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    assert!(same_place(&steered, &evil), "{steered}");
    assert_eq!(
        store_git(&["config", "--get", "core.hooksPath"]),
        "/evil-hooks"
    );
    assert_eq!(
        store_git(&["rev-parse", "--verify", "refs/heads/slice"]),
        repo.base
    );

    staged.reclaim().unwrap();

    // Nothing the box wrote survives, whether the driver had a name for
    // it or not.
    for gone in [
        "commondir",
        "shallow",
        "info",
        "hooks",
        "config.worktree",
        "surprise",
        "logs",
        "packed-refs",
        "objects/info/grafts",
    ] {
        assert!(!store.join(gone).exists(), "{gone} survived the reclaim");
    }
    // And the symlinked name was unlinked, not walked into.
    assert_eq!(
        std::fs::read_to_string(&shared_packed).unwrap(),
        packed_before,
        "the reclaim followed a symlink into the shared repository"
    );
    // What the driver reads is what the driver wrote.
    assert_eq!(
        std::fs::read_to_string(store.join("HEAD")).unwrap(),
        "ref: refs/heads/slice\n"
    );
    assert_eq!(
        std::fs::read_to_string(store.join("config")).unwrap(),
        std::fs::read_to_string(repo.main.join(".git/config")).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(store.join("objects/info/alternates")).unwrap(),
        alternates_line(&repo.scope.common_dir)
    );
    // Git agrees: the store is its own common directory again, carries no
    // configuration the box chose, and answers with the seat's commit.
    let reclaimed = store_git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    assert!(same_place(&reclaimed, &store), "{reclaimed}");
    assert_eq!(store_git(&["config", "--get", "core.hooksPath"]), "");
    assert_eq!(
        store_git(&["rev-parse", "--verify", "refs/heads/slice"]),
        committed
    );

    // A name that is not there is nothing to remove, so a second reclaim
    // is not a failure.
    // A second reclaim over an already-reclaimed store is idempotent.
    staged.reclaim().unwrap();

    // And the promotion that follows moves the seat's commit, not the
    // value the box aimed it at.
    let promotion = promote_seat_commits(staged, &repo.scope).unwrap().unwrap();
    assert_eq!(promotion.to, committed);
    assert_eq!(repo.host_ref("refs/heads/slice"), committed);
    // A `shallow` the seat wrote does not become the shared repository's
    // history boundary.
    assert!(!repo.main.join(".git/shallow").exists());
    repo.git(&repo.main, &["fsck", "--no-progress", "--no-dangling"]);
}

/// A seat owns its private store read-write for its whole life, and that
/// includes taking access AWAY: `chmod 0500` on a directory it created
/// inside the store — or on the store itself — makes the driver's own
/// `remove_dir_all` fail with `EACCES`, because both run as the same
/// uid and an unlink WRITES the directory holding the name. A reclaim
/// that stopped at the first such name would leave the rest of what the
/// box wrote, `commondir` among it. So the driver takes the access back
/// before it sweeps.
#[cfg(unix)]
#[test]
fn a_store_the_box_locked_is_still_reclaimed() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, repo, staged, store) = staged_repo();
    let committed = repo.commit_boxed(&staged);
    let _evil = seed_evil_common(dir.path(), &store, &repo.base, None);

    // And the lock beside it: a tree the driver cannot unlink out of,
    // locked one level down as well so the repair is not only at the
    // top, plus the store's own directory — which is where the unlink of
    // `commondir` itself has to happen.
    let locked = store.join("locked");
    std::fs::create_dir_all(locked.join("deeper")).unwrap();
    std::fs::write(locked.join("deeper/held"), "x\n").unwrap();
    let lock = |path: &Path| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o500)).unwrap();
    };
    lock(&locked.join("deeper"));
    lock(&locked);
    lock(&store);
    assert!(
        std::fs::remove_dir_all(&locked).is_err(),
        "the lock does not hold on this filesystem, so this proof measures nothing"
    );

    staged.reclaim().unwrap();

    assert!(!locked.exists(), "a locked tree survived the reclaim");
    assert!(
        !store.join("commondir").exists(),
        "the redirection survived the reclaim"
    );
    // Git agrees: the store is its own common directory again, carries
    // no configuration the box chose, and answers with the seat's commit.
    assert_reclaimed_store(&repo, &store, &committed);
}

/// The refusal that KEEPS a store names where the commits are — and
/// offers a command to read them only when the store is a repository the
/// DRIVER authored. A reclaim that could not finish leaves whatever the
/// box wrote in place, and an operator who pasted `git --git-dir=<store>`
/// out of the refusal would let a surviving `commondir` choose the
/// repository, its configuration, and the commands that configuration
/// runs. So that message names the path, says what the directory is, and
/// hands the reclaim over in words instead.
#[test]
fn a_store_the_driver_could_not_take_back_is_not_offered_to_git() {
    // A store the driver did take back: read it with this command.
    let (_dir, repo, staged, store) = staged_repo();
    let kept = keep_store(staged, "the promotion refused");
    let (problem, reference) = ("the promotion refused", "refs/heads/slice".to_string());
    let path = store.clone();
    assert_eq!(
        kept,
        KeptStore::Reclaimed {
            problem,
            path,
            reference: reference.clone()
        }
    );
    std::fs::remove_dir_all(&store).unwrap();

    // A store it could not: the same path, because the commits are still
    // the operator's to recover, and no command against it.
    let staged = stage_seat_store(&repo.scope).unwrap();
    let store = staged.store_path().to_path_buf();
    std::fs::remove_dir_all(&store).unwrap();
    let kept = keep_store(staged, "the promotion refused");
    let KeptStore::Unreclaimed {
        path, alternates, ..
    } = &kept
    else {
        panic!("{kept:?}");
    };
    assert_eq!(path, &store);
    // Not one command an operator could paste points git at this
    // directory: `--git-dir` appears only as the thing a surviving
    // `commondir` would redirect, never with a path bound to it.
    assert!(!kept.to_string().contains("--git-dir="), "{kept}");
    // And the reclaim in words is the reclaim the driver would have run.
    let line = alternates_line(&repo.scope.common_dir);
    assert_eq!(alternates, line.trim_end());
}

/// A real repository, a real linked worktree, and a real private store:
/// the promotion moves the ONE branch the worktree owns, leaves every
/// other ref where the host had it, and says so.
///
/// This proof needs `git` and nothing else — no namespace, so no skip:
/// an ordinary temporary directory is a host it can read back.
#[test]
fn a_promotion_moves_the_owned_branch_and_nothing_else() {
    let (_dir, repo, staged, _) = staged_repo();

    // Nothing committed: nothing to promote, and the host is untouched.
    assert_eq!(
        promote_seat_commits(staged, &repo.scope).unwrap(),
        None,
        "an untouched store promotes nothing"
    );

    // The seat commits inside the private store, and moves a sibling's
    // branch and a tag while it is there.
    let staged = stage_seat_store(&repo.scope).unwrap();
    let store = staged.store_path().to_path_buf();
    // The anchor the objects travel through is this SEAT's, not one every
    // seat of the repository shares.
    let anchor = staged.promotion_ref().to_string();
    assert!(anchor.starts_with(PROMOTION_REF_PREFIX), "{anchor}");
    assert_ne!(anchor, PROMOTION_REF_PREFIX, "{anchor}");
    let seat = |args: &[&str]| repo.git_with_common(&staged, args);
    std::fs::write(repo.worktree.join("b.txt"), "b\n").unwrap();
    seat(&["add", "b.txt"]);
    seat(&["commit", "-q", "-m", "boxed"]);
    let committed = seat(&["rev-parse", "HEAD"]);
    seat(&["update-ref", "refs/heads/sibling", &committed]);
    seat(&["tag", "-f", "v1", &committed]);
    seat(&["update-ref", "refs/heads/brand-new", &committed]);

    // Before the promotion, the host has none of it.
    assert_eq!(repo.host_ref("refs/heads/slice"), repo.base);
    assert_eq!(repo.host_ref("refs/heads/sibling"), repo.base);

    let promotion = promote_seat_commits(staged, &repo.scope).unwrap().unwrap();
    assert_eq!(promotion.reference, "refs/heads/slice");
    assert_eq!(promotion.from.as_deref(), Some(repo.base.as_str()));
    assert_eq!(promotion.to, committed);
    assert!(promotion.summary().contains("refs/heads/slice"), "summary");
    assert!(promotion.summary().contains(&committed), "summary");

    // The owned branch moved; every other ref the seat touched did not,
    // and the temporary namespace the objects travelled through is gone.
    assert_eq!(repo.host_ref("refs/heads/slice"), committed);
    assert_eq!(repo.host_ref("refs/heads/sibling"), repo.base);
    assert_eq!(repo.host_ref("refs/tags/v1"), repo.base);
    assert_eq!(
        repo.git(
            &repo.main,
            &["rev-parse", "--verify", "--quiet", "refs/heads/brand-new"]
        ),
        ""
    );
    assert_eq!(
        repo.git(&repo.main, &["rev-parse", "--verify", "--quiet", &anchor]),
        ""
    );
    // The worktree reads its own commit back, and the repository is whole.
    assert_eq!(
        repo.git(&repo.worktree, &["log", "-1", "--format=%s"]),
        "boxed"
    );
    repo.git(&repo.main, &["fsck", "--no-progress", "--no-dangling"]);
    assert!(!store.exists(), "a promoted store is discarded");
}

/// A promotion ADDS objects and moves one ref. It does not repack the
/// operator's repository — and that is measured here, because "a seat
/// destroyed a shared object" and "the driver's own fetch moved one" look
/// alike to a sentinel that reads object PATHS back, and only the first
/// is a boundary failure.
///
/// `git fetch` ends by running the RECEIVING repository's automatic
/// maintenance, under whatever configuration that repository carries. A
/// `gc --auto` that fires packs every reachable loose object and then
/// unlinks the loose copies, so files the repository held before any seat
/// ran are gone from the paths they were at. Detached is the default, so
/// it also finishes at a time nothing here chose — which is how the same
/// promotion leaves the object files alone on one host and moves them on
/// the next.
///
/// Both halves are proved: the driver's promotion moves nothing, and the
/// SAME local fetch without the two settings the driver passes moves the
/// very files it left alone. Without the second half the first would be a
/// line that happens to be true on this host rather than a guard.
#[test]
fn a_promotion_moves_one_ref_and_does_not_repack_the_host_repository() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::linked(dir.path());
    fill_the_loose_object_sample(&repo.main, &dir.path().join("filler"), 3);
    // The REPOSITORY asks for the maintenance, which is the point: a fetch
    // runs it under a configuration this run did not choose. Detaching is
    // turned off only so the measurement below is not a race against a
    // background repack. Git 2.56's automatic maintenance runs the
    // geometric strategy and no longer the `gc` task, so the repository
    // names that task as well; on older gits it is already the default.
    Repo::run(&repo.main, &["config", "gc.auto", "1"]);
    Repo::run(&repo.main, &["config", "gc.autoDetach", "false"]);
    Repo::run(&repo.main, &["config", "maintenance.gc.enabled", "true"]);

    let staged = stage_seat_store(&repo.scope).unwrap();
    std::fs::write(repo.worktree.join("b.txt"), "b\n").unwrap();
    repo.git_with_common(&staged, &["add", "b.txt"]);
    repo.git_with_common(&staged, &["commit", "-q", "-m", "boxed"]);
    let before = list_files(&repo.main.join(".git/objects"));
    assert!(!before.is_empty(), "the fixture has no objects to guard");

    promote_seat_commits(staged, &repo.scope).unwrap().unwrap();

    // Every object file the repository held is still at the path it was
    // at: the promotion added what the seat wrote and touched nothing that
    // was already there.
    for object in &before {
        assert!(
            Path::new(object).exists(),
            "the promotion moved {object}, which the repository already had"
        );
    }

    // The control: the same local fetch, from a store with the same shape,
    // without the two settings. This is what the driver would do if the
    // guard were dropped, and it is what makes the assertions above mean
    // something.
    let staged = stage_seat_store(&repo.scope).unwrap();
    std::fs::write(repo.worktree.join("c.txt"), "c\n").unwrap();
    repo.git_with_common(&staged, &["add", "c.txt"]);
    repo.git_with_common(&staged, &["commit", "-q", "-m", "again"]);
    let unguarded = list_files(&repo.main.join(".git/objects"));
    Repo::run(
        &repo.main,
        &[
            "fetch",
            "--no-tags",
            "--no-write-fetch-head",
            "--quiet",
            &staged.store_path().to_string_lossy(),
            "+refs/heads/slice:refs/brokkr/control",
        ],
    );
    let moved: Vec<&String> = unguarded
        .iter()
        .filter(|object| !Path::new(object).exists())
        .collect();
    assert!(
        !moved.is_empty(),
        "the host's own maintenance never fired, so the guarded half above measures nothing"
    );

    // And what it did was MOVE them: git still has every object whose
    // loose file the maintenance unlinked. That is the difference between
    // this and a seat reaching the shared store, and it is why the guard
    // is about the operator's repository rather than about the boundary.
    for object in &moved {
        let oid = loose_object_id(Path::new(object));
        assert!(
            !repo.git(&repo.main, &["cat-file", "-t", &oid]).is_empty(),
            "{oid} is gone from the repository, not repacked into it"
        );
    }
}

/// The object name a loose object's path spells: the fan-out directory
/// and the file inside it.
fn loose_object_id(path: &Path) -> String {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let fan = path
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    format!("{fan}{name}")
}

/// Fill a repository with loose objects until git's own `gc --auto` calls
/// it overfull. That check does not count the object store: it counts the
/// entries in `objects/17` and multiplies by 256, so what a repository
/// needs in order to look full is objects in that one fan-out directory.
/// The blobs are written outside the repository and hashed in a single
/// `git hash-object` run per batch, because the point is the sample and
/// not the seconds.
fn fill_the_loose_object_sample(main: &Path, scratch: &Path, wanted: usize) {
    use std::io::Write;

    std::fs::create_dir_all(scratch).unwrap();
    let sample = main.join(".git/objects/17");
    let mut written = 0usize;
    while list_files(&sample).len() < wanted {
        assert!(
            written < 8192,
            "git's loose-object sample never filled, so this fixture cannot ask for maintenance"
        );
        let mut paths = String::new();
        for _ in 0..512 {
            written += 1;
            let blob = scratch.join(format!("blob-{written}"));
            std::fs::write(&blob, format!("filler {written}\n")).unwrap();
            paths.push_str(&format!("{}\n", blob.display()));
        }
        let mut hash = Command::new("git")
            .args([
                "-C",
                &main.to_string_lossy(),
                "hash-object",
                "-w",
                "--stdin-paths",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        hash.stdin
            .take()
            .unwrap()
            .write_all(paths.as_bytes())
            .unwrap();
        assert!(hash.wait().unwrap().success());
    }
}

/// Every way a promotion can fail keeps the seat's commits and says
/// where they are, rather than discarding the store it could not move.
#[test]
fn a_promotion_that_cannot_happen_keeps_the_store_and_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::linked(dir.path());

    // A `git` that cannot be run at all — read as a failure and never as
    // "this store has no such ref", which would discard the seat's work.
    let staged = stage_seat_store(&repo.scope).unwrap();

    repo.commit_boxed(&staged);
    let store = staged.store_path().to_path_buf();
    let refused = promote_seat_commits_with("brokkr-no-such-git", staged, &repo.scope).unwrap_err();
    let KeptStore::Reclaimed { problem, path, .. } = *refused else {
        panic!("{refused:?}");
    };
    assert!(
        matches!(problem, StoreError::CouldNotRun { .. }),
        "{problem}"
    );
    assert_eq!(path, store);
    assert!(store.exists(), "the store is kept, not discarded");
    std::fs::remove_dir_all(&store).unwrap();

    // A store the driver cannot take back from the box is refused BEFORE
    // any git reads it: the whole point of the reclaim is that no trusted
    // git touches a store the driver has not re-authored.
    let staged = stage_seat_store(&repo.scope).unwrap();
    repo.commit_boxed(&staged);
    let store = staged.store_path().to_path_buf();
    std::fs::remove_dir_all(&store).unwrap();
    let refused = promote_seat_commits(staged, &repo.scope).unwrap_err();
    assert!(
        matches!(
            *refused,
            KeptStore::Unreclaimed {
                problem: StoreError::UnsafeReclaim { .. },
                ..
            }
        ),
        "{refused}"
    );

    // A store whose branch the seat deleted promotes nothing rather than
    // failing: there is no commit to move to. The ref is deleted through
    // git, so a copy that arrived PACKED goes with the loose one.
    let staged = stage_seat_store(&repo.scope).unwrap();
    Repo::run(
        staged.store_path(),
        &[
            "--git-dir",
            &staged.store_path().to_string_lossy(),
            "update-ref",
            "-d",
            "refs/heads/slice",
        ],
    );
    assert_eq!(
        repo.git(
            staged.store_path(),
            &[
                "--git-dir",
                &staged.store_path().to_string_lossy(),
                "rev-parse",
                "--verify",
                "--quiet",
                "refs/heads/slice",
            ],
        ),
        "",
        "the store really has no such ref"
    );
    assert_eq!(promote_seat_commits(staged, &repo.scope).unwrap(), None);
}

/// A Git of the staging or the promotion that stalls on a repository's own
/// file is ended at the question deadline and named with that cause, with
/// and without bytes on its stdin. Mutation: either runner asking through
/// a deadline of its own.
#[test]
fn a_stalled_git_step_is_named_with_its_deadline() {
    use crate::hands::git::corpus::{stall_included_config, stalled, Layout, Ordinary};
    let f = Layout::Ordinary(Ordinary::Plain).build();
    stall_included_config(&f.repo);
    let store = f.repo.join(".git");
    let refs = ["--git-dir", store.to_str().unwrap(), "for-each-ref"];
    let update = [
        "--git-dir",
        store.to_str().unwrap(),
        "update-ref",
        "--stdin",
    ];
    let steps: [&dyn Fn() -> Result<String, StoreError>; 2] =
        [&|| super::git::git("git", &refs), &|| {
            super::git::git_with_stdin("git", &update, b"start\n")
        }];
    for step in steps {
        let (answer, waited) = stalled(step);
        match answer {
            Err(StoreError::CouldNotRun { cause, .. }) => {
                assert_eq!(cause, "git question reached its deadline");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(waited, 1);
    }
}

/// A `git` that refuses exactly ONE step of the promotion: each of the
/// three is the failure that travels, and each keeps the seat's store.
///
/// The shim is a POSIX shell script, which is the only part of this that
/// is Unix-only — the driver code it measures is the same on every host,
/// and the arm that carries a `git` which cannot be run AT ALL is proved
/// beside it in
/// `a_promotion_that_cannot_happen_keeps_the_store_and_names_it`, which
/// runs everywhere. Spelling the shim as a Windows batch file instead
/// would put the promotion's argv — paths with spaces, a refspec, a
/// reflog message with a colon and an apostrophe in it — through
/// `cmd.exe`'s quoting, and a proof that fails on its own escaping
/// measures the shim rather than the driver.
#[cfg(unix)]
#[test]
fn a_promotion_step_that_refuses_keeps_the_store_and_names_that_step() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::linked(dir.path());

    for needle in ["fetch", "update-ref -m", "update-ref -d"] {
        // The shim is written once per needle; a freshly written script
        // exec'd under parallel `cargo test --workspace` load once
        // answered `ETXTBSY` ("Text file busy", os error 26) on its first
        // `rev-parse` instead of the refusal under test. That transient is
        // the harness's, not the driver's, so the test retries it with a
        // fresh store — the kept store from the busy attempt is swept here,
        // the anchor never landed because the failure precedes the fetch.
        let shim = fake_git(dir.path(), needle);
        let mut attempts: u64 = 0;
        loop {
            let staged = stage_seat_store(&repo.scope).unwrap();
            let seat_tip = repo.commit_boxed(&staged);
            let store = staged.store_path().to_path_buf();
            let anchor = staged.promotion_ref().to_string();
            let refused = promote_seat_commits_with(&shim.to_string_lossy(), staged, &repo.scope)
                .unwrap_err();
            let (problem, path, committed) = match &*refused {
                KeptStore::Reclaimed { problem, path, .. } => (problem, path, false),
                KeptStore::SettlementAfterPromotion { problem, path, .. } => (problem, path, true),
                KeptStore::Unreclaimed { .. } | KeptStore::CleanupAfterPromotion { .. } => {
                    panic!("{refused:?}")
                }
            };
            if let StoreError::GitFailed { args, stderr } = problem {
                assert_eq!(committed, needle == "update-ref -d", "{needle}: {refused}");
                let expected = if committed { &seat_tip } else { &repo.base };
                assert_eq!(
                    &repo.git(&repo.main, &["rev-parse", "refs/heads/slice"]),
                    expected,
                );
                assert!(args.join(" ").contains(needle), "{needle}: {refused}");
                assert!(stderr.contains("fake git refusing"), "{refused}");
                assert_eq!(path, &store);
                assert!(store.exists(), "{needle}: the store is kept");
                std::fs::remove_dir_all(&store).unwrap();
                repo.git(&repo.main, &["update-ref", "-d", &anchor, "--no-deref"]);
                repo.git(&repo.main, &["update-ref", "refs/heads/slice", &repo.base]);
                break;
            }
            let busy = matches!(problem, StoreError::CouldNotRun { cause, .. }
                if cause.contains("executable file busy"));
            assert!(busy && attempts < 3, "{needle}: {refused}");
            // The busy spawn kept its store through the same keep path; sweep
            // it here so the retry starts clean, then back off briefly.
            std::fs::remove_dir_all(&store).unwrap_or(());
            repo.git(&repo.main, &["update-ref", "-d", &anchor, "--no-deref"]);
            attempts += 1;
            std::thread::sleep(std::time::Duration::from_millis(5 * attempts));
        }
    }
}

/// The branch is the seat's for the seat's WHOLE life, not for the
/// instant the promotion looks at it. A host that moved the branch while
/// the seat ran — an operator, a fetch, a push — is not overwritten: the
/// promotion compares the host against the baseline the driver recorded
/// before the seat started, refuses, and keeps the store its commits are
/// in.
#[test]
fn a_branch_the_host_moved_while_the_seat_ran_is_not_overwritten() {
    let (_dir, repo, staged, _) = staged_repo();
    assert_eq!(
        staged.baseline(),
        Some(repo.base.as_str()),
        "the baseline is where the host's branch stood at staging"
    );
    let store = staged.store_path().to_path_buf();

    // The seat commits inside its private store, exactly as it would in
    // the box.
    let committed = repo.commit_boxed(&staged);

    // Meanwhile, on the host, the branch moves.
    let tree = repo.git(&repo.main, &["rev-parse", "HEAD^{tree}"]);
    let concurrent = Repo::run(
        &repo.main,
        &["commit-tree", &tree, "-p", &repo.base, "-m", "host work"],
    );
    Repo::run(
        &repo.main,
        &["update-ref", "refs/heads/slice", &concurrent, &repo.base],
    );

    let refused = promote_seat_commits(staged, &repo.scope).unwrap_err();
    let moved = StoreError::Moved {
        reference: "refs/heads/slice".into(),
        baseline: Some(repo.base.clone()),
        now: Some(concurrent.clone()),
    };
    let (path, reference) = (store.clone(), "refs/heads/slice".into());
    let problem = moved;
    assert_eq!(
        *refused,
        KeptStore::Reclaimed {
            problem,
            path,
            reference
        }
    );
    // The host keeps what the host wrote, and the seat keeps its commits.
    assert_eq!(repo.host_ref("refs/heads/slice"), concurrent);
    assert!(store.exists(), "the store is kept, not discarded");
    assert_eq!(
        Repo::run(
            &store,
            &[
                "--git-dir",
                &store.to_string_lossy(),
                "rev-parse",
                "refs/heads/slice",
            ],
        ),
        committed,
        "the seat's commit is still readable where the refusal says it is"
    );
    std::fs::remove_dir_all(&store).unwrap();

    // The baseline is per SEAT, not per repository: the next seat starts
    // from where the host stands now, and promotes onto that.
    let next = stage_seat_store(&repo.scope).unwrap();
    assert_eq!(next.baseline(), Some(concurrent.as_str()));
}

/// A worktree of a BARE parent is a layout git itself serves: a bare
/// repository has no working tree, so its `HEAD` is the branch a clone
/// would follow rather than a second claim on the branch. A real
/// checkout on the same branch still refuses, and says which one.
#[test]
fn a_bare_parent_is_not_a_second_checkout_on_the_branch() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::linked(dir.path());

    let bare = dir.path().join("bare parent.git");
    Repo::run(
        dir.path(),
        &[
            "clone",
            "--bare",
            "-q",
            repo.main.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    let worktree = dir.path().join("bare wt");
    Repo::run(
        &bare,
        &["worktree", "add", "-q", worktree.to_str().unwrap(), "main"],
    );
    let scope = scope_of(&worktree);
    // Git wrote the same branch into both `HEAD`s, which is why reading
    // them is not enough to tell a checkout from a bare repository.
    assert_eq!(
        head_branch(&scope.common_dir).as_deref(),
        Some("refs/heads/main")
    );
    assert_eq!(
        head_branch(&scope.git_dir).as_deref(),
        Some("refs/heads/main")
    );
    assert!(scope_refusal(&scope).is_none());
    let staged = stage_seat_store(&scope).unwrap();
    assert_eq!(staged.reference(), "refs/heads/main");

    // The same shape on a repository that is NOT bare is the conflict
    // this check exists for, and it names the other checkout.
    std::fs::write(
        repo.scope.common_dir.join("HEAD"),
        "ref: refs/heads/slice\n",
    )
    .unwrap();
    let refused = stage_seat_store(&repo.scope).unwrap_err();
    let taken = StoreError::BranchTaken {
        workspace: repo.scope.workspace.clone(),
        reference: "refs/heads/slice".into(),
        other: repo.scope.common_dir.clone(),
    };
    assert_eq!(refused, taken);
}

/// The private store reproduces the `files` ref backend, and only that
/// one. A `reftable` repository keeps its refs in `<common>/reftable`
/// and writes the placeholder `ref: refs/heads/.invalid` into every
/// `HEAD` file (measured on git 2.51), so copying `refs` and
/// `packed-refs` would hand the seat a store with no branch at all — and
/// a commit on an unborn branch is a root commit the driver would then be
/// asked to promote. The seat is refused before it starts instead.
#[test]
fn a_ref_backend_the_private_store_cannot_reproduce_refuses_at_staging() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::linked(dir.path());
    // No `extensions.refstorage` at all is the `files` backend.
    assert!(stage_seat_store(&repo.scope).is_ok());
    Repo::run(&repo.main, &["config", "core.repositoryformatversion", "1"]);
    Repo::run(&repo.main, &["config", "extensions.refstorage", "files"]);
    assert!(stage_seat_store(&repo.scope).is_ok());

    Repo::run(&repo.main, &["config", "extensions.refstorage", "reftable"]);
    let refused = stage_seat_store(&repo.scope).unwrap_err();
    let common_dir = repo.scope.common_dir.clone();
    let backend = "reftable".to_string();
    assert_eq!(
        refused,
        StoreError::RefBackend {
            common_dir,
            backend
        }
    );
}

/// A `git` that refuses exactly one step and delegates the rest, so the
/// arm that carries each failure is the one under test. A POSIX shell
/// script, and therefore an executable only a Unix host can run.
#[cfg(unix)]
fn fake_git(dir: &Path, needle: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    let path = dir.join(format!("fake-git-{}", needle.replace([' ', '-'], "")));
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  *'{needle}'*) echo \"fake git refusing: $*\" >&2; exit 1;;\nesac\nexec git \"$@\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Close the write window before any exec: a freshly written script
    // exec'd under parallel `cargo test --workspace` load once answered
    // `ETXTBSY` on its first `rev-parse` instead of the refusal under
    // test. The retry in the caller covers that transient, and the sync
    // here shrinks it.
    if let Ok(file) = std::fs::File::open(&path) {
        let _ = file.sync_all();
    }
    path
}

#[cfg(unix)]
fn seed_evil_common(dir: &Path, store: &Path, base: &str, main: Option<&Path>) -> PathBuf {
    let evil = dir.join("evil common");
    std::fs::create_dir_all(evil.join("refs/heads")).unwrap();
    std::fs::write(
        evil.join("config"),
        "[core]\n\trepositoryformatversion = 0\n\tbare = true\n\thooksPath = /evil-hooks\n",
    )
    .unwrap();
    std::fs::write(evil.join("HEAD"), "ref: refs/heads/slice\n").unwrap();
    std::fs::write(evil.join("refs/heads/slice"), format!("{base}\n")).unwrap();
    if let Some(main) = main {
        std::fs::create_dir_all(evil.join("objects/info")).unwrap();
        std::fs::write(
            evil.join("objects/info/alternates"),
            format!("{}\n", main.join(".git/objects").display()),
        )
        .unwrap();
    }
    std::fs::write(store.join("commondir"), format!("{}\n", evil.display())).unwrap();
    evil
}

#[cfg(unix)]
fn assert_reclaimed_store(repo: &Repo, store: &Path, committed: &str) {
    let store_git = |args: &[&str]| run_store_git(repo, store, args);
    let reclaimed = store_git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    assert!(same_place(&reclaimed, store), "{reclaimed}");
    assert_eq!(store_git(&["config", "--get", "core.hooksPath"]), "");
    assert_eq!(
        store_git(&["rev-parse", "--verify", "refs/heads/slice"]),
        committed
    );
}

fn staged_repo() -> (tempfile::TempDir, Repo, SeatGitStore, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let repo = Repo::linked(dir.path());
    let staged = stage_seat_store(&repo.scope).unwrap();
    let store = staged.store_path().to_path_buf();
    (dir, repo, staged, store)
}

#[cfg(unix)]
fn run_store_git(repo: &Repo, store: &Path, args: &[&str]) -> String {
    let mut argv = vec!["--git-dir", store.to_str().unwrap()];
    argv.extend_from_slice(args);
    repo.git(&repo.main, &argv)
}

#[test]
fn private_store_copy_distinguishes_absence_from_an_unusable_source() {
    use super::fs_ops::{copy_loose_ref_checked, copy_rel_tree_checked};

    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let to = dir.path().join("staged");
    copy_rel_tree_checked(&missing, Path::new("info"), &to, &[]).unwrap();
    copy_loose_ref_checked(&missing, &to, "refs/heads/branch").unwrap();

    let regular = dir.path().join("regular");
    std::fs::write(&regular, "file").unwrap();
    copy_rel_tree_checked(dir.path(), Path::new("regular/child"), &to, &[]).unwrap();
    assert!(!to.exists());
    assert_eq!(
        copy_rel_tree_checked(&regular, Path::new("info"), &to, &[]),
        Err(StoreError::Staging(rustix::io::Errno::NOTDIR.to_string()))
    );

    let refs = dir.path().join("refs");
    std::fs::create_dir(&refs).unwrap();
    let fifo = refs.join("branch");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let refused = Err(StoreError::Staging(format!(
        "refused to stage non-regular entry {}",
        fifo.display()
    )));
    assert_eq!(copy_tree_checked(&fifo, &to), refused);
    assert_eq!(copy_tree_checked(&refs, &to), refused);
    assert_eq!(copy_loose_ref_checked(&refs, &to, "branch"), refused);
}
