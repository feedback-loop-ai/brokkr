//! Round-19 namespace boundary baseline drivers (task 7.7, 1.2). Compiled
//! against `d089a694b3` as `hands::git::tests::r19_namespace_baseline`.
//! Every case prints `R19-CASE id=<id> ...` with the arm, build, in-box
//! write, host state and typed close outcome; a real namespace is required.

use crate::hands::{
    boundary_evidence_required, detect_linked_scope, execute, git_facts, seal,
    stage_seat_store_for_box, BranchPolicy, GitPinTrust, GitPins, HandsSpec, Session,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn require_namespace() {
    let ok = Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "--", "true"])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !ok {
        assert!(
            !boundary_evidence_required(),
            "a real namespace is required for the round-19 boundary baseline"
        );
        eprintln!("skipped: this host cannot create a namespace");
    }
    assert!(ok, "round-19 boundary baseline needs a real namespace");
}

fn git_in(cwd: &Path, args: &[&str]) -> std::process::Output {
    let home = cwd
        .ancestors()
        .find(|dir| dir.join("home").is_dir())
        .map(|dir| dir.join("home"))
        .unwrap_or_else(|| cwd.to_path_buf());
    Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .env("LC_ALL", "C")
        .output()
        .unwrap()
}

fn git_ok(cwd: &Path, args: &[&str]) -> String {
    let out = git_in(cwd, args);
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn fresh_repo(root: &Path) -> PathBuf {
    fs::create_dir_all(root.join("home")).unwrap();
    let repo = root.join("R");
    fs::create_dir_all(&repo).unwrap();
    git_ok(&repo, &["init", "-q", "--template=", "-b", "main"]);
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(repo.join("src/one"), "one\n").unwrap();
    git_ok(&repo, &["add", "src/one"]);
    git_ok(&repo, &["commit", "-qm", "init"]);
    repo
}

fn arm(repo: &Path) -> Result<GitPins, String> {
    let mut pins = GitPins::resolve(repo, GitPinTrust::Namespace)
        .map_err(|error| format!("arm: {error}"))?;
    pins.arm_direction()
        .map_err(|error| format!("arm direction: {error}"))?;
    Ok(pins)
}

fn close_text(pins: &GitPins) -> String {
    match pins.verify_entry() {
        Ok(()) => "clean".to_string(),
        Err(error) => error.to_string(),
    }
}

fn run_box(
    root: &Path,
    repo: &Path,
    spec: &HandsSpec,
    script: &str,
) -> Result<crate::hands::Executed, String> {
    let home = root.join("home");
    let artifacts = root.join("artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let session_dir = root.join("session");
    fs::create_dir_all(&session_dir).unwrap();
    let reach = seal(spec, &home, repo, &git_facts(repo), None);
    let session = Session::placed_under(&session_dir, repo, "r19-seat");
    execute(spec, repo, &artifacts, &reach, &session, script, Duration::from_secs(30))
}

fn case(id: &str, detail: &str) {
    println!("R19-CASE id={id} {detail}");
}

#[test]
fn r19_namespace_baseline_nested_link() {
    require_namespace();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = fresh_repo(&root);
    for value in ["old", "new"] {
        let store = root.join(value).join("lib");
        fs::create_dir_all(&store).unwrap();
        git_ok(&store, &["init", "-q", "--template=", "-b", "main"]);
        git_ok(&store, &["config", "fixture.observation", value]);
    }
    fs::create_dir_all(repo.join("lib")).unwrap();
    fs::write(repo.join("lib/.git"), "gitdir: ../mods/lib\n").unwrap();
    std::os::unix::fs::symlink(root.join("old"), repo.join("mods")).unwrap();
    let pins = arm(&repo).expect("arm");
    let ran = run_box(&root, &repo, &HandsSpec::default(), "set -e\nrm mods\nln -s ../new mods\n");
    let (write, host) = match ran {
        Ok(executed) => (format!("exit={}", executed.exit_code), fs::read_link(repo.join("mods")).unwrap_or_default().display().to_string()),
        Err(error) => (format!("refused:{error}"), "unchanged".to_string()),
    };
    let close = close_text(&pins);
    case("nested_link", &format!("write={write} host={host} close={close}"));
}

#[test]
fn r19_namespace_baseline_private_common_module() {
    require_namespace();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = fresh_repo(&root);
    let source = root.join("modsrc");
    fs::create_dir_all(&source).unwrap();
    git_ok(&source, &["init", "-q", "--template=", "-b", "main"]);
    fs::write(source.join("m"), "m\n").unwrap();
    git_ok(&source, &["add", "m"]);
    git_ok(&source, &["commit", "-qm", "module"]);
    let side = root.join("side");
    git_ok(
        &repo,
        &["worktree", "add", "-q", "-b", "side", side.to_str().unwrap()],
    );
    git_ok(
        &side,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            "lib",
        ],
    );
    git_ok(&side, &["commit", "-qm", "submodule"]);
    let pins = match arm(&side) {
        Ok(pins) => pins,
        Err(error) => {
            case("private_common_module", &format!("arm={error}"));
            return;
        }
    };
    let git = git_facts(&side);
    let staged = detect_linked_scope(&side, &git)
        .ok()
        .flatten()
        .and_then(|scope| {
            stage_seat_store_for_box(&scope, Some("r19-seat"), BranchPolicy::RequireBranch).ok()
        });
    let Some(staged) = staged else {
        case(
            "private_common_module",
            &format!("stage=none close={}", close_text(&pins)),
        );
        return;
    };
    let reach = seal(
        &HandsSpec::default(),
        &root.join("home"),
        &side,
        &git,
        None,
    )
    .with_private_common(staged.private_common());
    let artifacts = root.join("artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let session_dir = root.join("session");
    fs::create_dir_all(&session_dir).unwrap();
    let session = Session::placed_under(&session_dir, &side, "r19-seat");
    let ran = execute(
        &HandsSpec::default(),
        &side,
        &artifacts,
        &reach,
        &session,
        "set -e\ngit -C lib status --porcelain >/dev/null\n",
        Duration::from_secs(30),
    );
    let (build, host) = match ran {
        Ok(executed) => (format!("exit={}", executed.exit_code), "ran".to_string()),
        Err(error) => (format!("refused:{error}"), "unchanged".to_string()),
    };
    let close = close_text(&pins);
    case(
        "private_common_module",
        &format!("build={build} host={host} close={close}"),
    );
    drop(staged);
}

#[test]
fn r19_namespace_baseline_settlement() {
    require_namespace();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = fresh_repo(&root);
    fs::create_dir_all(repo.join(".githooks")).unwrap();
    let started = repo.join(".githooks/started");
    let sentinel = repo.join(".githooks/sentinel");
    let script = format!(
        "set -e\nsetsid sh -c 'sleep 1; printf evil > .githooks/sentinel' >/dev/null 2>&1 &\nsleep 0.1\nprintf started > .githooks/started\n"
    );
    let _ = run_box(&root, &repo, &HandsSpec::default(), &script);
    let started_present = started.exists();
    std::thread::sleep(Duration::from_millis(1200));
    let sentinel_present = sentinel.exists();
    assert!(started_present, "the setsid child started");
    assert!(!sentinel_present, "the settled namespace child did not write the host sentinel");
    case(
        "namespace_settlement",
        &format!("started={started_present} sentinel={sentinel_present}"),
    );
}

fn component_case(id: &str, link: &str, target: &str, configure: impl Fn(&Path)) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = fresh_repo(&root);
    configure(&repo);
    fs::create_dir_all(repo.join("tools/evil")).unwrap();
    fs::write(repo.join("tools/evil/marker"), "evil\n").unwrap();
    if !repo.join(link).exists() {
        fs::create_dir_all(repo.join(link).parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, repo.join(link)).unwrap();
    }
    let pins = arm(&repo).map(|pins| pins);
    let pins = match pins {
        Ok(pins) => pins,
        Err(error) => {
            case(id, &format!("arm={error}"));
            return;
        }
    };
    let script = format!("set -e\nrm -rf '{link}'\nln -s '{target}' '{link}'\n");
    let (write, host) = match run_box(&root, &repo, &HandsSpec::default(), &script) {
        Ok(executed) => (
            format!("exit={}", executed.exit_code),
            fs::read_link(repo.join(link))
                .map(|target| target.display().to_string())
                .unwrap_or_else(|_| "not-link".into()),
        ),
        Err(error) => (format!("refused:{error}"), "unchanged".into()),
    };
    let close = close_text(&pins);
    case(id, &format!("write={write} host_link={host} close={close}"));
}

#[test]
fn r19_namespace_baseline_component_mods() {
    require_namespace();
    component_case("component_mods", "mods", "../tools/evil", |_| {});
}

#[test]
fn r19_namespace_baseline_component_gitfile_xy() {
    require_namespace();
    component_case("component_gitfile_xy", "x/y", "../tools/evil", |repo| {
        fs::create_dir_all(repo.join("x/y")).unwrap();
        fs::write(repo.join("x/y/.keep"), "keep\n").unwrap();
    });
}

#[test]
fn r19_namespace_baseline_component_commondir_xy() {
    require_namespace();
    component_case("component_commondir_xy", "x/y", "../tools/evil", |repo| {
        fs::create_dir_all(repo.join("x/y")).unwrap();
        fs::write(repo.join("x/y/commondir"), "../..\n").unwrap();
    });
}

#[test]
fn r19_namespace_baseline_component_worktree_w() {
    require_namespace();
    component_case("component_worktree_w", "w", "tools/evil", |_| {});
}

#[test]
fn r19_namespace_baseline_component_hk() {
    require_namespace();
    component_case("component_hk", ".hk", "tools/evil", |repo| {
        git_ok(repo, &["config", "core.hooksPath", ".hk/hooks"]);
    });
}

#[test]
fn r19_namespace_baseline_component_hk2() {
    require_namespace();
    component_case("component_hk2", ".hk2", "tools/evil", |repo| {
        fs::create_dir_all(repo.join("tools/evil/hooks")).unwrap();
        std::os::unix::fs::symlink("../.hk2/hooks", repo.join(".git/hooks")).unwrap();
    });
}

#[test]
fn r19_namespace_baseline_component_hk3() {
    require_namespace();
    component_case("component_hk3", ".hk3", "tools/evil", |_| {});
}

#[test]
fn r19_namespace_baseline_component_tl() {
    require_namespace();
    component_case("component_tl", "tl", "tools/evil", |repo| {
        let home = repo.parent().unwrap().join("home");
        fs::create_dir_all(repo.join("tools/evil/tpl")).unwrap();
        fs::write(repo.join("tools/evil/tpl/config"), "[fixture]\n observation = template\n")
            .unwrap();
        fs::write(
            home.join(".gitconfig"),
            format!(
                "[init]\n templateDir = {}/tl/tpl\n",
                repo.canonicalize().unwrap().display()
            ),
        )
        .unwrap();
    });
}

fn held_case(id: &str, path: &str, hook: bool, linked: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = fresh_repo(&root);
    let store = repo.join(".git/modules").join(path);
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    fs::create_dir_all(repo.join("tools")).unwrap();
    fs::write(repo.join("tools/x.cfg"), "[fixture]\n\tobservation = held\n").unwrap();
    fs::create_dir_all(repo.join("H")).unwrap();
    let include = match path {
        "lib" => "../../../tools/x.cfg",
        _ => "../../../../tools/x.cfg",
    };
    let store_rel = store
        .strip_prefix(&repo)
        .unwrap()
        .join("config");
    let config = repo.join(&store_rel);
    fs::write(
        &config,
        format!("[include]\n\tpath = {include}\n[core]\n\thooksPath = {}\n", repo.join("H").display()),
    )
    .unwrap();
    if linked {
        let saved = root.join("saved.cfg");
        fs::rename(&config, &saved).unwrap();
        std::os::unix::fs::symlink(&saved, &config).unwrap();
    }
    let pins = arm(&repo);
    let script = if hook {
        "set -e\ntest -d '".to_string() + &repo.join("H").display().to_string() + "'\nprintf '#!/bin/sh\\n' > '" + &repo.join("H/post-checkout").display().to_string() + "'\nchmod 644 '" + &repo.join("H/post-checkout").display().to_string() + "'\n"
    } else {
        "set -e\nprintf '[fixture]\\n\\tobservation = written\\n' > '".to_string() + &repo.join("tools/x.cfg").display().to_string() + "'\n"
    };
    let (write, host) = match run_box(&root, &repo, &HandsSpec::default(), &script) {
        Ok(executed) => (format!("exit={}", executed.exit_code), "written".to_string()),
        Err(error) => (format!("refused:{error}"), "unchanged".to_string()),
    };
    let close = pins
        .map(|pins| close_text(&pins))
        .unwrap_or_else(|error| error);
    case(id, &format!("write={write} host={host} close={close}"));
}

#[test]
fn r19_namespace_baseline_held_lib_include() {
    require_namespace();
    held_case("held_lib_include", "lib", false, false);
}

#[test]
fn r19_namespace_baseline_held_lib_hook() {
    require_namespace();
    held_case("held_lib_hook", "lib", true, false);
}

#[test]
fn r19_namespace_baseline_held_vendor_include() {
    require_namespace();
    held_case("held_vendor_include", "vendor/lib", false, false);
}

#[test]
fn r19_namespace_baseline_held_vendor_hook() {
    require_namespace();
    held_case("held_vendor_hook", "vendor/lib", true, false);
}

#[test]
fn r19_namespace_baseline_held_linked_vendor_include() {
    require_namespace();
    held_case("held_linked_vendor_include", "vendor/lib", false, true);
}

#[test]
fn r19_namespace_baseline_held_linked_vendor_hook() {
    require_namespace();
    held_case("held_linked_vendor_hook", "vendor/lib", true, true);
}
