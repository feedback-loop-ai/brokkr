//! Unboxed ordinary work through the pins for every corpus layout whose
//! expectation is `Arms` (design DD15; task 7.2). Each operation is the
//! shared table's own script and host postcondition, followed by a clean
//! pinned close.

use std::collections::BTreeSet;

use super::*;
use crate::hands::git::corpus::{
    expect, operations, Expect, Fixture, Launcher, Layout, Operation, Ordinary as Case, Route,
};
use crate::hands::{boundary_evidence_required, skip_boundary_proof, HandsBoundary};

fn git_lfs_present() -> bool {
    std::process::Command::new("git")
        .args(["lfs", "version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn every_arms_layout_runs_its_exact_operation_table_through_the_pins() {
    let lfs = git_lfs_present();
    if !lfs {
        skip_boundary_proof(boundary_evidence_required(), "git-lfs is not installed");
    }
    let mut expected = BTreeSet::new();
    let mut executed = BTreeSet::new();
    let mut skipped = Vec::new();
    for &layout in Layout::ALL {
        let boundary = HandsBoundary::Container;
        let ops = operations(layout, boundary);
        if matches!(expect(layout, boundary), Expect::RefusedAtArm(_)) {
            assert!(
                ops.is_empty(),
                "{layout:?}: refused layouts carry no operations"
            );
            continue;
        }
        assert!(
            matches!(expect(layout, boundary), Expect::Arms),
            "{layout:?}: unboxed layouts arm"
        );
        for &operation in ops {
            let key = (format!("{layout:?}"), operation.name());
            expected.insert(key.clone());
            if operation.requires_git_lfs() && !lfs {
                skipped.push(key);
                continue;
            }
            let fixture = layout.build();
            let git = GitEnvironment::from(&fixture);
            let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git)
                .unwrap_or_else(|error| panic!("{layout:?} arm: {error}"));
            let script = operation.script(layout, &fixture).join("\n");
            let status = std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .current_dir(&fixture.repo)
                .env_clear()
                .status()
                .unwrap();
            assert!(
                status.success(),
                "{layout:?} {}: script exited {status:?}\n{script}",
                operation.name()
            );
            operation.verify(layout, &fixture, boundary);
            pins.verify_entry()
                .unwrap_or_else(|error| panic!("{layout:?} {} close: {error}", operation.name()));
            executed.insert(key);
        }
    }
    let applicable: BTreeSet<_> = expected
        .iter()
        .filter(|pair| !skipped.contains(pair))
        .cloned()
        .collect();
    assert_eq!(executed, applicable, "executed pairs differ from the table");
    assert_eq!(
        skipped.len(),
        expected.len() - applicable.len(),
        "only the missing git-lfs operation may be skipped"
    );
}

fn run_script(fixture: &Fixture, script: &str) {
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .current_dir(&fixture.repo)
        .env_clear()
        .status()
        .unwrap();
    assert!(
        status.success(),
        "script exited {status:?} in {}:\n{script}",
        fixture.repo.display()
    );
}

fn run_operation(fixture: &Fixture, layout: Layout, operation: Operation) {
    let script = operation.script(layout, fixture).join("\n");
    run_script(fixture, &script);
    operation.verify(layout, fixture, HandsBoundary::Container);
}

fn data_question_starts(starts: &[crate::hands::git::corpus::LaunchStart]) -> usize {
    starts
        .iter()
        .filter(|start| {
            let argv = start.argv_strings();
            argv.iter().any(|arg| arg == "ls-files")
                && argv
                    .iter()
                    .any(|arg| arg == "--stage" || arg == "--ignored")
        })
        .count()
}

fn canonical(path: &Path) -> PathBuf {
    CanonicalPath::of(path).unwrap().into_path()
}

#[test]
fn many_modules_ask_exactly_fifty_data_questions_per_phase() {
    let mut fixture = Layout::Ordinary(Case::ManyModules).build();
    let launcher = Launcher::install(&mut fixture);
    let git = GitEnvironment::from(&fixture);
    let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
    let after_arm = launcher.decode().unwrap();
    assert_eq!(
        data_question_starts(&after_arm),
        50,
        "arm asks IndexStage and Ignored for the repository and its 24 initialized modules"
    );
    pins.verify_entry().unwrap();
    let after_close = launcher.decode().unwrap();
    assert_eq!(
        data_question_starts(&after_close),
        100,
        "close repeats the pair for the same 25 regions"
    );
}

#[test]
fn sparse_restored_histories_keep_core_worktree_and_inodes() {
    for update in [false, true] {
        for operation in [Operation::SubmoduleUpdate, Operation::RecursiveUpdate] {
            let layout = Layout::Route(Route::SparseRestored { update });
            let fixture = layout.build();
            let git = GitEnvironment::from(&fixture);
            let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
            let store = fixture.repo.join(".git/modules/lib/config");
            let record = || {
                let meta = std::fs::metadata(&store).unwrap();
                (
                    std::fs::read(&store).unwrap(),
                    meta.permissions().mode() & 0o111,
                    meta.ino(),
                )
            };
            let has_worktree = |fixture: &Fixture| {
                fixture
                    .output(
                        &fixture.repo,
                        &[
                            "config",
                            "--file",
                            store.to_str().unwrap(),
                            "--get",
                            "core.worktree",
                        ],
                    )
                    .status
                    .code()
                    == Some(0)
            };
            let before = record();
            assert_eq!(
                has_worktree(&fixture),
                update,
                "update={update} {:?}: core.worktree presence before the command",
                operation.name()
            );
            run_operation(&fixture, layout, operation);
            let after = record();
            assert_eq!(
                has_worktree(&fixture),
                update,
                "update={update} {:?}: core.worktree presence after the command",
                operation.name()
            );
            assert_eq!(
                after.1,
                before.1,
                "update={update} {:?}: executable bit stays",
                operation.name()
            );
            if update {
                assert_ne!(
                    after.2,
                    before.2,
                    "update={update} {:?}: an updated store replaces the config inode",
                    operation.name()
                );
            } else {
                assert_eq!(
                    after.2,
                    before.2,
                    "update={update} {:?}: an absent key keeps the config inode",
                    operation.name()
                );
                assert_eq!(
                    after.0,
                    before.0,
                    "update={update} {:?}: an absent key keeps the config bytes",
                    operation.name()
                );
            }
            pins.verify_entry().unwrap();
        }
    }
}

#[test]
fn prune_cases_leave_exact_administration_entries() {
    for sibling in [false, true] {
        let layout = Layout::Route(Route::Stale { sibling });
        let fixture = layout.build();
        let git = GitEnvironment::from(&fixture);
        let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
        run_operation(&fixture, layout, Operation::GcStale);
        let parent = fixture.repo.join(".git/worktrees");
        if sibling {
            assert!(parent.is_dir());
            let names: Vec<String> = std::fs::read_dir(&parent)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(names, vec!["live".to_string()]);
            assert!(parent.join("live").is_dir());
        } else {
            assert!(!parent.exists());
        }
        assert!(!fixture.repo.join(".git/worktrees/stale").exists());
        pins.verify_entry().unwrap();
    }
}

#[test]
fn lfs_filter_origin_attributes_and_host_tree_before_arm() {
    if !git_lfs_present() {
        skip_boundary_proof(boundary_evidence_required(), "git-lfs is not installed");
        return;
    }
    for seeded in [false, true] {
        let layout = Layout::Ordinary(Case::Lfs { seeded });
        let fixture = layout.build();
        let global = fixture.root.join("home/.gitconfig");
        let row = fixture.run(
            &fixture.repo,
            &[
                "config",
                "--show-origin",
                "--show-scope",
                "--get",
                "filter.lfs.clean",
            ],
        );
        assert!(
            row.starts_with(&format!(
                "global\tfile:{}\tgit-lfs clean -- %f\n",
                global.display()
            )) || row.starts_with(&format!(
                "global\tfile:{}\tgit-lfs clean -- %f\n",
                canonical(&global).display()
            )),
            "{row}"
        );
        let local = fixture.output(
            &fixture.repo,
            &["config", "--local", "--get", "filter.lfs.clean"],
        );
        assert_eq!(local.status.code(), Some(1));
        assert_eq!(
            std::fs::read_to_string(fixture.repo.join(".gitattributes")).unwrap(),
            "*.payload filter=lfs diff=lfs merge=lfs -text\n"
        );
        assert_eq!(
            fixture
                .run(&fixture.repo, &["ls-files", ".gitattributes"])
                .trim(),
            ".gitattributes"
        );
        assert_eq!(fixture.repo.join(".git/lfs").exists(), seeded);
        let seeded_hash = if seeded {
            use sha2::{Digest, Sha256};
            let digest = hex::encode(Sha256::digest(b"already present\n"));
            let object = fixture
                .repo
                .join(".git/lfs/objects")
                .join(&digest[..2])
                .join(&digest[2..4])
                .join(&digest);
            assert_eq!(std::fs::read(object).unwrap(), b"already present\n");
            Some(digest)
        } else {
            None
        };
        let git = GitEnvironment::from(&fixture);
        let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
        run_operation(&fixture, layout, Operation::LfsAdd);
        let lfs = fixture.repo.join(".git/lfs");
        let mut children: Vec<(String, bool)> = std::fs::read_dir(&lfs)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let is_dir = entry.file_type().unwrap().is_dir();
                (entry.file_name().to_string_lossy().into_owned(), is_dir)
            })
            .collect();
        children.sort();
        assert!(
            children == vec![("objects".to_string(), true)]
                || children == vec![("objects".to_string(), true), ("tmp".to_string(), true)],
            "seeded={seeded}: unexpected LFS children {children:?}"
        );
        if let Some(digest) = seeded_hash {
            let object = lfs
                .join("objects")
                .join(&digest[..2])
                .join(&digest[2..4])
                .join(digest);
            assert_eq!(std::fs::read(&object).unwrap(), b"already present\n");
        }
        pins.verify_entry().unwrap();
    }
}

#[test]
fn lfs_extra_file_refuses_for_both_starting_states() {
    for seeded in [false, true] {
        let fixture = Layout::Ordinary(Case::Lfs { seeded }).build();
        let git = GitEnvironment::from(&fixture);
        let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
        let extra = fixture.repo.join(".git/lfs/extra");
        std::fs::create_dir_all(fixture.repo.join(".git/lfs/objects/aa/bb")).unwrap();
        std::fs::write(fixture.repo.join(".git/lfs/objects/aa/bb/object"), "data\n").unwrap();
        std::fs::write(&extra, "x\n").unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged {
                path: canonical(&extra)
            }),
            "seeded={seeded}"
        );
    }
}

#[test]
fn fsmonitor_status_creates_the_daemon_ipc_socket_when_supported() {
    use std::os::unix::fs::FileTypeExt;
    let fixture = Layout::Route(Route::FsMonitor).build();
    let version = fixture.run(&fixture.root, &["version"]);
    let version = version.trim().trim_start_matches("git version ");
    let mut parts = version.split('.');
    let major: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    if (major, minor) < (2, 37) {
        eprintln!("skipped: Git {version} has no built-in FSMonitor");
        return;
    }
    let layout = Layout::Route(Route::FsMonitor);
    let git = GitEnvironment::from(&fixture);
    let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
    run_operation(&fixture, layout, Operation::FsMonitorStatus);
    let ipc = fixture.repo.join(".git/fsmonitor--daemon.ipc");
    let daemon = fixture.repo.join(".git/fsmonitor--daemon");
    if !ipc.exists() && !daemon.exists() {
        eprintln!("skipped: Git {version} started no built-in FSMonitor daemon");
        return;
    }
    assert!(
        std::fs::symlink_metadata(&ipc)
            .unwrap()
            .file_type()
            .is_socket(),
        "the IPC entry is a socket"
    );
    assert!(daemon.is_dir());
    pins.verify_entry().unwrap();
    fixture.run(&fixture.repo, &["fsmonitor--daemon", "stop"]);
}

#[test]
fn large_deadline_layout_arms_and_closes_clean_printing_durations() {
    let fixture = Layout::Ordinary(Case::Plain).build();
    let source = fixture.repo.join("src/one");
    let big = fixture.repo.join("big");
    for dir in 0..10u32 {
        let sub = big.join(format!("d{dir:02}"));
        std::fs::create_dir_all(&sub).unwrap();
        for index in 0..10_000u32 {
            std::fs::copy(&source, sub.join(format!("p{index:05}"))).unwrap();
        }
    }
    let status = std::process::Command::new("git")
        .args(["add", "big"])
        .current_dir(&fixture.repo)
        .env_clear()
        .envs(&fixture.env)
        .status()
        .unwrap();
    assert!(status.success());
    let git = GitEnvironment::from(&fixture);
    let started = std::time::Instant::now();
    let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap();
    let arm = started.elapsed();
    let staged = fixture.run(&fixture.repo, &["ls-files", "--stage"]);
    assert_eq!(
        staged.lines().count(),
        100_001,
        "the whole 100,000-path index answer was read beside the fixture path"
    );
    let started = std::time::Instant::now();
    pins.verify_entry().unwrap();
    let close = started.elapsed();
    eprintln!(
        "large deadline layout: arm {arm:?}, close {close:?} (index question and ignored listing)"
    );
}
