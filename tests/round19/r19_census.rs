//! Round-19 census drivers (task 7.7, MS3): two focused cases compiled
//! against `d089a694b3` inside `hands::git::tests`. They share the fixture
//! plan and class-1 checks through their local `probe` helper and print
//! each observed class-1 miss as `R19-CLASS1-MISS <canonical path>`.

use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", repo.parent().unwrap().join("home"))
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("home")).unwrap();
    let repo = root.join("R");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "--template=", "-b", "main"]);
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(repo.join("src/one"), "one\n").unwrap();
    git(&repo, &["add", "src/one"]);
    git(&repo, &["commit", "-qm", "init"]);
    (dir, repo)
}

fn arm(repo: &Path) -> GitPins {
    let mut pins = GitPins::resolve(repo, GitPinTrust::Namespace).unwrap();
    pins.arm_direction().unwrap();
    pins
}

/// One completed trace: the traced Git's standard output and the calls its
/// own process made, without their process prefix.
struct Trace {
    stdout: String,
    calls: Vec<String>,
}

impl Trace {
    /// Read `text`, whose first record must be Git's own `execve`. Only the
    /// exit record of that process, as its last one, completes the trace: a
    /// child's exit says nothing about the process that asked.
    fn read(text: &str, stdout: String) -> Self {
        let records = text.lines().filter_map(|line| line.split_once(' '));
        let records: Vec<_> = records
            .map(|(pid, call)| (pid, call.trim_start()))
            .collect();
        let (main, first) = records.first().expect("a traced process");
        assert!(
            first.starts_with("execve(") && first.ends_with("= 0"),
            "{first}"
        );
        let own = records.iter().filter(|(pid, _)| pid == main);
        let mut calls: Vec<String> = own.map(|(_, call)| (*call).to_string()).collect();
        let last = calls.pop().unwrap();
        assert_eq!(last, "+++ exited with 0 +++", "Git's own terminal record");
        Self { stdout, calls }
    }

    /// The paths Git's process opened for reading, successfully.
    fn opened(&self) -> Vec<&str> {
        let opens = self.calls.iter().filter_map(|call| {
            let (path, rest) = call
                .strip_prefix("openat(AT_FDCWD, \"")?
                .split_once("\", ")?;
            let (flags, fd) = rest.rsplit_once(") = ")?;
            (flags.starts_with("O_RDONLY") && fd.parse::<u32>().is_ok()).then_some(path)
        });
        opens.collect()
    }
}

fn traced(repo: &Path, args: &[&str]) -> Trace {
    let log = repo.parent().unwrap().join("trace.log");
    let out = Command::new("strace")
        .args(["-f", "-q", "-s", "4096", "-e", "trace=%file,%process"])
        .arg("-o")
        .arg(&log)
        .arg("--")
        .arg("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", repo.parent().unwrap().join("home"))
        .stderr(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?} exited {:?}", out.status);
    let text = fs::read_to_string(&log).unwrap();
    Trace::read(&text, String::from_utf8(out.stdout).unwrap())
}

fn canonical(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .display()
        .to_string()
}

fn link_location(path: &Path) -> String {
    let parent = path
        .parent()
        .and_then(|parent| std::fs::canonicalize(parent).ok())
        .unwrap_or_else(|| path.parent().unwrap_or(path).to_path_buf());
    parent
        .join(path.file_name().unwrap_or_default())
        .display()
        .to_string()
}

#[test]
fn r19_census_conf_include() {
    let (dir, repo) = repo();
    let shared = repo.join("shared/conf/x.cfg");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, "[fixture]\n\tobservation = linked\n").unwrap();
    std::os::unix::fs::symlink("shared/conf", repo.join("conf")).unwrap();
    git(&repo, &["add", "conf", "shared/conf/x.cfg"]);
    git(&repo, &["commit", "-qm", "include"]);
    git(&repo, &["config", "include.path", "../conf/x.cfg"]);
    let pins = arm(&repo);
    let trace = traced(
        &repo,
        &["config", "--list", "--show-origin", "--show-scope"],
    );
    let conf = repo.join("conf");
    let included = repo.join("shared/conf/x.cfg");
    // Git selects the value from the file it opened through the link.
    let route = ".git/../conf/x.cfg";
    let selected = format!("local\tfile:{route}\tfixture.observation=linked");
    assert!(
        trace.stdout.lines().any(|line| line == selected),
        "Git's selected origin: {}",
        trace.stdout
    );
    assert!(trace.opened().contains(&route), "{:?}", trace.calls);
    assert_eq!(repo.join(route).canonicalize().unwrap(), included);
    // Old arm records neither the symlinked route component nor the
    // included file: a change at each closes clean (both class-1 misses).
    let original = fs::read_link(&conf).unwrap();
    fs::create_dir_all(repo.join("shared/other")).unwrap();
    fs::remove_file(&conf).unwrap();
    std::os::unix::fs::symlink("shared/other", &conf).unwrap();
    assert!(pins.verify_entry().is_ok(), "old close misses conf");
    fs::remove_file(&conf).unwrap();
    std::os::unix::fs::symlink(&original, &conf).unwrap();
    let bytes = fs::read(&included).unwrap();
    fs::write(&included, b"[fixture]\n\tobservation = edited\n").unwrap();
    assert!(
        pins.verify_entry().is_ok(),
        "old close misses included file"
    );
    fs::write(&included, bytes).unwrap();
    println!("R19-CLASS1-MISS {}", link_location(&conf));
    println!("R19-CLASS1-MISS {}", canonical(&included));
    println!("R19-CENSUS-CASE conf_include observed=2 misses=2");
    drop(dir);
}

#[test]
fn r19_census_active_hooks() {
    let (dir, repo) = repo();
    fs::create_dir_all(repo.join("tools")).unwrap();
    fs::write(repo.join("tools/main.cfg"), "[core]\n hooksPath = future\n").unwrap();
    git(&repo, &["add", "tools/main.cfg"]);
    git(&repo, &["commit", "-qm", "conditional"]);
    git(
        &repo,
        &[
            "config",
            "includeIf.onbranch:census.path",
            "../tools/main.cfg",
        ],
    );
    let pins = arm(&repo);
    git(&repo, &["switch", "-c", "census"]);
    let branch = git(&repo, &["symbolic-ref", "HEAD"]);
    assert_eq!(branch.trim(), "refs/heads/census");
    let trace = traced(
        &repo,
        &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
    );
    let hooks = repo.join("future");
    let expected = canonical(&hooks);
    assert_eq!(trace.stdout.trim_end(), expected, "the final answer");
    let condition = ".git/../tools/main.cfg";
    assert!(trace.opened().contains(&condition), "{:?}", trace.calls);
    // Old close misses the directory the final question names.
    fs::create_dir(&hooks).unwrap();
    assert!(
        pins.verify_entry().is_ok(),
        "old close misses active hooks directory"
    );
    fs::remove_dir(&hooks).unwrap();
    println!("R19-CLASS1-MISS {expected}");
    println!("R19-CENSUS-CASE active_hooks branch=refs/heads/census misses=1");
    drop(dir);
}

/// Git's process dies by a signal after its child exited cleanly: the
/// child's exit record must not complete the trace.
#[test]
#[should_panic(expected = "Git's own terminal record")]
fn trace_needs_the_exit_of_the_process_that_asked() {
    let text = "10 execve(\"/usr/bin/git\", [\"git\"], 0x7f /* 3 vars */) = 0\n\
                10 clone(child_stack=NULL, flags=SIGCHLD) = 11\n\
                11 +++ exited with 0 +++\n\
                10 +++ killed by SIGKILL +++\n";
    Trace::read(text, String::new());
}

/// Only a successful read-only open by Git's own process counts.
#[test]
fn trace_lists_successful_opens_of_the_process_that_asked() {
    let text = "10 execve(\"/usr/bin/git\", [\"git\"], 0x7f /* 3 vars */) = 0\n\
                10 openat(AT_FDCWD, \"absent\", O_RDONLY) = -1 ENOENT (No such file)\n\
                11 openat(AT_FDCWD, \"child\", O_RDONLY) = 3\n\
                10 openat(AT_FDCWD, \"read\", O_RDONLY|O_CLOEXEC) = 3\n\
                10 +++ exited with 0 +++\n";
    assert_eq!(Trace::read(text, String::new()).opened(), ["read"]);
}
