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

fn traced(repo: &Path, args: &[&str]) -> String {
    let log = repo.parent().unwrap().join("trace.log");
    let status = Command::new("strace")
        .args([
            "-f",
            "-q",
            "-s",
            "4096",
            "-e",
            "trace=%file,%process",
            "-o",
        ])
        .arg(&log)
        .arg("--")
        .arg("git")
        .args(args)
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", repo.parent().unwrap().join("home"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} exited {status:?}");
    let text = fs::read_to_string(&log).unwrap();
    assert!(
        text.lines().any(|line| line.contains("+++ exited with 0 +++")),
        "complete trace terminal record"
    );
    text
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
    assert!(trace.contains("conf/x.cfg"), "trace spells conf route");
    assert!(
        trace.contains(".git/../conf/x.cfg"),
        "trace reads the included file through the symlinked route"
    );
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
    assert!(pins.verify_entry().is_ok(), "old close misses included file");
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
    fs::write(
        repo.join("tools/main.cfg"),
        "[core]\n hooksPath = future\n",
    )
    .unwrap();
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
    assert!(trace.contains(&expected), "final trace spells hooks destination");
    // Old close misses the directory the final question names.
    fs::create_dir(&hooks).unwrap();
    assert!(pins.verify_entry().is_ok(), "old close misses active hooks directory");
    fs::remove_dir(&hooks).unwrap();
    println!("R19-CLASS1-MISS {expected}");
    println!("R19-CENSUS-CASE active_hooks branch=refs/heads/census misses=1");
    drop(dir);
}
