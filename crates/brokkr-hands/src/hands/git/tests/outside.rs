//! Tests for what lies outside the direction class (design DD13, CL7;
//! task 7.6). Each scenario checks the outside object stays unreported and
//! the independent Git control names the data it selects or rejects.

use super::*;
use crate::hands::git::corpus::{Fixture, Layout, Ordinary};
use std::fs;
use std::path::{Path, PathBuf};

fn serial() -> std::sync::MutexGuard<'static, ()> {
    crate::hands::git::tests::DIRECTION_PROCESS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn arm(fixture: &Fixture) -> GitPins {
    let git = GitEnvironment::from(fixture);
    GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git).unwrap()
}

fn canonical(path: &Path) -> PathBuf {
    CanonicalPath::of(path).unwrap().into_path()
}

fn track(fixture: &Fixture, paths: &[&str]) {
    let mut args = vec!["add", "--"];
    args.extend(paths);
    fixture.run(&fixture.repo, &args);
    fixture.run(&fixture.repo, &["commit", "-qm", "fixture"]);
}

#[test]
fn configured_command_line_program_path_is_data() {
    let _guard = serial();
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let program = fixture.repo.join("tools/fsmon");
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    track(&fixture, &["tools/fsmon"]);
    fixture.config("core.fsmonitor", "tools/fsmon");
    let pins = arm(&fixture);
    let manifest = pins.direction_manifest().unwrap();
    assert!(
        manifest
            .entries()
            .contains_key(&canonical(&fixture.repo.join(".git/config"))),
        "the configuration file naming the command is in the class"
    );
    assert!(
        !manifest.entries().contains_key(&canonical(&program)),
        "the configured program path is data, not a route"
    );
    // A seat edits the work product; the close stays clean.
    fs::write(&program, "#!/bin/sh\necho edited\n").unwrap();
    pins.verify_entry().unwrap();
    // The configuration file itself stays direction.
    fs::write(
        fixture.repo.join(".git/config"),
        b"[core]\n\tfsmonitor = tools/fsmon\n[fixture]\n\tobservation = edit\n",
    )
    .unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&fixture.repo.join(".git/config"))
        })
    );
}

#[test]
fn remapped_gitmodules_is_data_and_module_creation_refuses() {
    let _guard = serial();
    // A changed .gitmodules is data: no refusal of this class follows.
    let fixture = Layout::Ordinary(Ordinary::Module).build();
    let pins = arm(&fixture);
    let gitmodules = fixture.repo.join(".gitmodules");
    let mut bytes = fs::read(&gitmodules).unwrap();
    bytes.extend_from_slice(b"[submodule \"../escape\"]\n\tpath = escape\n\turl = ../other\n");
    fs::write(&gitmodules, bytes).unwrap();
    pins.verify_entry().unwrap();

    // A module store a later update would create beneath common/modules is
    // refused at close, naming the first new administration path.
    let fresh = Layout::Ordinary(Ordinary::Uninitialized).build();
    assert!(!fresh.repo.join(".git/modules").exists());
    let fresh_pins = arm(&fresh);
    fs::create_dir_all(fresh.repo.join(".git/modules/lib")).unwrap();
    assert_eq!(
        fresh_pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&fresh.repo.join(".git/modules"))
        })
    );

    // Independent controls: Git rejects the command form and disregards
    // the name holding `..`.
    let control = Layout::Ordinary(Ordinary::Uninitialized).build();
    let source = control.root.join("source");
    fs::write(
        control.repo.join(".gitmodules"),
        format!(
            "[submodule \"lib\"]\n\tpath = lib\n\turl = {}\n\tupdate = !nosuchcmd\n",
            source.display()
        ),
    )
    .unwrap();
    let rejected = control.output(
        &control.repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
        ],
    );
    assert_eq!(rejected.status.code(), Some(128));
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("invalid value for 'submodule.lib.update'"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    fs::write(
        control.repo.join(".gitmodules"),
        format!(
            "[submodule \"lib\"]\n\tpath = lib\n\turl = {}\n[submodule \"../escape\"]\n\tpath = escape\n\turl = {}\n",
            source.display(),
            source.display()
        ),
    )
    .unwrap();
    let status = control.output(&control.repo, &["submodule", "status", "--recursive"]);
    assert_eq!(status.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&status.stderr)
            .contains("ignoring suspicious submodule name: ../escape"),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let stdout = String::from_utf8_lossy(&status.stdout);
    assert!(stdout.contains("lib"), "{stdout}");
    assert!(!stdout.contains("escape"), "{stdout}");
}

#[test]
fn deepen_rewrites_shallow_while_grafts_refuses() {
    let _guard = serial();
    // `git fetch --deepen 1` rewrites shallow, which is data.
    let fixture = Layout::Ordinary(Ordinary::Shallow).build();
    let pins = arm(&fixture);
    fixture.run(&fixture.repo, &["fetch", "--deepen", "1", "--quiet"]);
    assert!(!fs::read(fixture.repo.join(".git/shallow"))
        .unwrap()
        .is_empty());
    pins.verify_entry().unwrap();

    // A seat's write to info/grafts refuses at close, naming it.
    let grafted = Layout::Ordinary(Ordinary::Shallow).build();
    let graft_pins = arm(&grafted);
    let grafts = grafted.repo.join(".git/info/grafts");
    fs::write(&grafts, b"# inert\n").unwrap();
    assert_eq!(
        graft_pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&grafts)
        })
    );
}

#[test]
fn sibling_worktree_gitfile_and_hooks_are_outside_while_admin_refuses() {
    let _guard = serial();
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let sibling = fixture.root.join("sibling");
    fixture.run(
        &fixture.repo,
        &[
            "worktree",
            "add",
            "-b",
            "sibling",
            sibling.to_str().unwrap(),
        ],
    );
    fixture.config("core.hooksPath", ".githooks");
    let pins = arm(&fixture);
    let sibling_gitfile = sibling.join(".git");
    let admin = fixture.repo.join(".git/worktrees/sibling");
    let rewritten = format!("gitdir: {}\n", admin.display());
    fs::write(&sibling_gitfile, &rewritten).unwrap();
    assert_eq!(fs::read_to_string(&sibling_gitfile).unwrap(), rewritten);
    let hook = sibling.join(".githooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, b"#!/bin/sh\n").unwrap();
    pins.verify_entry().unwrap();

    // Changing the sibling's administration directory is refused.
    let admin_fixture = Layout::Ordinary(Ordinary::Plain).build();
    let admin_sibling = admin_fixture.root.join("sibling");
    admin_fixture.run(
        &admin_fixture.repo,
        &[
            "worktree",
            "add",
            "-b",
            "sibling",
            admin_sibling.to_str().unwrap(),
        ],
    );
    let admin_pins = arm(&admin_fixture);
    let gitdir_file = admin_fixture.repo.join(".git/worktrees/sibling/gitdir");
    let mut bytes = fs::read(&gitdir_file).unwrap();
    bytes.extend_from_slice(b"# edit\n");
    fs::write(&gitdir_file, bytes).unwrap();
    assert_eq!(
        admin_pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&gitdir_file)
        })
    );
}

#[test]
fn repository_in_an_ignored_tree_is_outside() {
    let _guard = serial();
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    fs::write(fixture.repo.join(".gitignore"), "ignored/\n").unwrap();
    track(&fixture, &[".gitignore"]);
    let pins = arm(&fixture);
    let nested = fixture.repo.join("ignored/nested");
    fs::create_dir_all(&nested).unwrap();
    fixture.run(&nested, &["init", "-q", "--template=", "-b", "main"]);
    fixture.run(&nested, &["config", "fixture.observation", "ignored-tree"]);
    pins.verify_entry().unwrap();
    // Independent control: plain Git selects the repository the seat made.
    assert_eq!(
        fixture
            .run(
                &nested,
                &["rev-parse", "--path-format=absolute", "--git-dir"]
            )
            .trim_end(),
        canonical(&nested.join(".git")).display().to_string()
    );
    let row = fixture.run(
        &nested,
        &[
            "config",
            "--show-origin",
            "--show-scope",
            "--get",
            "fixture.observation",
        ],
    );
    assert_eq!(row, "local\tfile:.git/config\tignored-tree\n");
    assert_eq!(
        canonical(&nested.join(".git/config")),
        nested.join(".git/config")
    );
}

fn untrack_ignore_and_remove(fixture: &Fixture) {
    fixture.run(&fixture.repo, &["rm", "-r", "--cached", "-q", "src"]);
    fs::write(fixture.repo.join(".gitignore"), "src/\n").unwrap();
    fs::remove_dir_all(fixture.repo.join("src")).unwrap();
}

fn make_nested_in_src(fixture: &Fixture) {
    let src = fixture.repo.join("src");
    fs::create_dir_all(&src).unwrap();
    fixture.run(&src, &["init", "-q", "--template=", "-b", "main"]);
    fixture.run(&src, &["config", "fixture.observation", "recreated"]);
}

#[test]
fn directory_deleted_and_remade_ignored_across_spans_and_both_steps_in_one() {
    let _guard = serial();
    // Two spans: the first removal closes clean and the second recreation,
    // now ignored and outside the walk, closes clean too.
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let first = arm(&fixture);
    untrack_ignore_and_remove(&fixture);
    first.verify_entry().unwrap();

    let second = arm(&fixture);
    make_nested_in_src(&fixture);
    second.verify_entry().unwrap();
    let src = fixture.repo.join("src");
    assert_eq!(
        fixture
            .run(&src, &["rev-parse", "--path-format=absolute", "--git-dir"])
            .trim_end(),
        canonical(&src.join(".git")).display().to_string()
    );
    let row = fixture.run(
        &src,
        &[
            "config",
            "--show-origin",
            "--show-scope",
            "--get",
            "fixture.observation",
        ],
    );
    assert_eq!(row, "local\tfile:.git/config\trecreated\n");
    assert_eq!(canonical(&src.join(".git/config")), src.join(".git/config"));
    assert!(fixture
        .run(&fixture.repo, &["status", "--porcelain", "--ignored"])
        .contains("!! src/"));

    // Both steps in one span: the walked directory now stands outside the
    // scope, and the close names the directory itself.
    let combined = Layout::Ordinary(Ordinary::Plain).build();
    let pins = arm(&combined);
    untrack_ignore_and_remove(&combined);
    make_nested_in_src(&combined);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: canonical(&combined.repo.join("src"))
        })
    );
}
