//! Round-19 namespace boundary baseline drivers (task 7.7, 1.2). Compiled
//! against `d089a694b3` as `hands::git::tests::r19_namespace_baseline`.
//! Every case prints `R19-CASE id=<id> ...` with the in-box write or the
//! build refusal before it, the host state read back and the close outcome.
//! A failed arm, staging or box body fails its case; a real namespace is
//! required.

use crate::hands::{
    boundary_evidence_required, detect_linked_scope, execute, git_facts, seal,
    stage_seat_store_for_box, BranchPolicy, Executed, GitPinTrust, GitPins, HandsSpec, Sealed,
    SeatGitStore, Session,
};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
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
    let mut pins =
        GitPins::resolve(repo, GitPinTrust::Namespace).map_err(|error| format!("arm: {error}"))?;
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

/// Run one script in the real workspace box. An `Err` is a refusal before
/// the box body started; a body that ran must have succeeded.
fn in_box(root: &Path, repo: &Path, reach: &Sealed, script: &str) -> Result<Executed, String> {
    crate::hands::tests::allow_boxed_without_sysfs();
    let artifacts = root.join("artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    let session_dir = root.join("session");
    fs::create_dir_all(&session_dir).unwrap();
    let session = Session::placed_under(&session_dir, repo, "r19-seat");
    let spec = HandsSpec::default();
    let limit = Duration::from_secs(30);
    let ran = execute(&spec, repo, &artifacts, reach, &session, script, limit)?;
    if ran.exit_code != 0
        && !ran.timed_out
        && ran.stdout.is_empty()
        && ran.stderr.trim_start().starts_with("bwrap:")
    {
        return Err(ran.stderr.trim().replace('\n', " "));
    }
    assert_eq!(ran.exit_code, 0, "the box body failed: {}", ran.render());
    assert!(!ran.timed_out, "the box body timed out: {}", ran.render());
    Ok(ran)
}

fn run_box(root: &Path, repo: &Path, script: &str) -> Result<Executed, String> {
    let spec = HandsSpec::default();
    let reach = seal(&spec, &root.join("home"), repo, &git_facts(repo), None);
    in_box(root, repo, &reach, script)
}

fn case(id: &str, detail: &str) {
    println!("R19-CASE id={id} {detail}");
}

/// A scratch root, its canonical path and a fresh repository `R` in it.
fn scratch() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    // A session refuses a root others may write.
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let repo = fresh_repo(&root);
    (dir, root, repo)
}

fn write(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn head(repo: &Path) -> String {
    git_ok(repo, &["rev-parse", "HEAD"]).trim().to_string()
}

/// The module's source repository, `<root>/source`.
fn module_source(root: &Path) -> PathBuf {
    let source = root.join("source");
    fs::create_dir_all(&source).unwrap();
    git_ok(&source, &["init", "-q", "--template=", "-b", "main"]);
    fs::write(source.join("m"), "m\n").unwrap();
    git_ok(&source, &["add", "m"]);
    git_ok(&source, &["commit", "-qm", "module"]);
    source
}

/// Commit `path` as an initialized submodule of `repo`.
fn module(root: &Path, repo: &Path, path: &str) {
    let source = module_source(root);
    let source = source.to_str().unwrap();
    let allow = "protocol.file.allow=always";
    git_ok(repo, &["-c", allow, "submodule", "add", "-q", source, path]);
    git_ok(repo, &["commit", "-qm", "submodule"]);
}

/// Add the linked worktree `<root>/<name>` on its own branch.
fn worktree(root: &Path, repo: &Path, name: &str) -> PathBuf {
    let side = root.join(name);
    let path = side.to_str().unwrap();
    git_ok(repo, &["worktree", "add", "-q", "-b", name, path]);
    side
}

/// One module git directory at `dir`, naming itself `value`.
fn module_store(dir: &Path, value: &str) {
    let staging = dir.with_extension("checkout");
    fs::create_dir_all(&staging).unwrap();
    git_ok(&staging, &["init", "-q", "--template=", "-b", "main"]);
    git_ok(&staging, &["config", "fixture.observation", value]);
    fs::rename(staging.join(".git"), dir).unwrap();
    fs::remove_dir(staging).unwrap();
}

/// Repoint `link` at `target` in the box. The spelling `through` must cross
/// the link and reach another place once the write lands; a refused build
/// must leave the host entry and that place alone.
fn repoint_case(id: &str, root: &Path, repo: &Path, link: &str, target: &str, through: &str) {
    let entry = repo.join(link);
    let before = fs::read_link(&entry).ok();
    let reached = repo.join(through).canonicalize().unwrap();
    assert_ne!(
        before.as_deref(),
        Some(Path::new(target)),
        "{id}: same link"
    );
    let elsewhere = entry.parent().unwrap().join(target).canonicalize();
    assert_ne!(elsewhere.unwrap(), entry.canonicalize().unwrap(), "{id}");
    let pins = arm(repo).unwrap_or_else(|error| panic!("{id}: {error}"));
    let script = format!("set -e\nrm -rf '{link}'\nln -s '{target}' '{link}'\n");
    let (outcome, host) = match run_box(root, repo, &script) {
        Ok(_) => {
            assert_eq!(fs::read_link(&entry).unwrap(), Path::new(target), "{id}");
            assert_ne!(
                repo.join(through).canonicalize().ok(),
                Some(reached),
                "{id}"
            );
            ("exit=0".to_string(), "repointed")
        }
        Err(error) => {
            assert_eq!(fs::read_link(&entry).ok(), before, "{id}");
            assert_eq!(repo.join(through).canonicalize().unwrap(), reached, "{id}");
            (format!("refused:{error}"), "unchanged")
        }
    };
    let close = close_text(&pins);
    case(
        id,
        &format!("write={outcome} host={host} target={target} close={close}"),
    );
}

/// Module stores outside the worktree, reached through `mods`.
#[test]
fn r19_namespace_baseline_nested_link() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    for value in ["old", "new"] {
        module_store(&root.join(value).join("lib"), value);
    }
    write(repo.join("lib/.git"), "gitdir: ../mods/lib\n");
    symlink(root.join("old"), repo.join("mods")).unwrap();
    repoint_case("nested_link", &root, &repo, "mods", "../new", "mods/lib");
}

/// Commit in the module and record the new commit in the linked worktree.
const MODULE_UPDATE: &str = r#"set -e
export GIT_AUTHOR_NAME=Seat GIT_AUTHOR_EMAIL=seat@example.invalid
export GIT_COMMITTER_NAME=Seat GIT_COMMITTER_EMAIL=seat@example.invalid
printf 'update\n' >> lib/m
git -C lib commit -qam 'module update'
git add lib
git commit -qm 'record the module update'
printf 'module=%s\n' "$(git -C lib rev-parse HEAD)"
printf 'head=%s\n' "$(git rev-parse HEAD)"
printf 'gitlink=%s\n' "$(git rev-parse HEAD:lib)"
"#;

/// Run [`MODULE_UPDATE`] in `side` over a staged private common directory.
fn update_module(root: &Path, side: &Path) -> (SeatGitStore, Result<Executed, String>) {
    let git = git_facts(side);
    let scope = detect_linked_scope(side, &git)
        .expect("a linked scope")
        .expect("a linked worktree");
    let staged = stage_seat_store_for_box(&scope, Some("r19-seat"), BranchPolicy::RequireBranch)
        .expect("stage the private common directory");
    let spec = HandsSpec::default();
    let reach = seal(&spec, &root.join("home"), side, &git, None)
        .with_private_common(staged.private_common());
    let ran = in_box(root, side, &reach, MODULE_UPDATE);
    (staged, ran)
}

/// Every host ref, to hold the shared store against.
fn refs(repo: &Path) -> String {
    git_ok(repo, &["for-each-ref"])
}

/// A module whose git directory stays in the worktree is updated: its
/// commit reaches the host module, while the commit recording it lands in
/// the private store alone.
fn module_update_lands_in_the_private_store() -> String {
    let (_dir, root, repo) = scratch();
    let source = module_source(&root);
    let source = source.to_str().unwrap();
    let side = worktree(&root, &repo, "side");
    let lib = side.join("lib");
    git_ok(&side, &["clone", "-q", source, "lib"]);
    git_ok(&side, &["submodule", "add", "-q", source, "lib"]);
    git_ok(&side, &["commit", "-qm", "submodule"]);
    assert!(lib.join(".git").is_dir(), "the module keeps its own store");
    let (module_before, refs_before) = (head(&lib), refs(&repo));
    let pins = arm(&side).expect("arm the linked worktree");
    let (staged, ran) = update_module(&root, &side);
    let ran = ran.expect("the box serves a module inside the worktree");
    let module_after = head(&lib);
    let told = |name: &str| {
        let value = ran.stdout.lines().find_map(|line| line.strip_prefix(name));
        value
            .unwrap_or_else(|| panic!("{name} in {}", ran.render()))
            .to_string()
    };
    assert_ne!(module_after, module_before, "the module advanced");
    assert_eq!(told("module="), module_after);
    assert_eq!(told("gitlink="), module_after, "the update is recorded");
    assert_eq!(git_ok(&lib, &["rev-parse", "HEAD^"]).trim(), module_before);
    assert_eq!(fs::read(lib.join("m")).unwrap(), b"m\nupdate\n");
    assert_eq!(
        staged.read_head(),
        Some(told("head=")),
        "the private branch"
    );
    assert!(staged.branch_moved(), "the private branch advanced");
    assert_eq!(refs(&repo), refs_before, "the host refs are unchanged");
    let absent = git_in(&repo, &["cat-file", "-e", &told("head=")]);
    assert!(!absent.status.success(), "the host store lacks the commit");
    let close = close_text(&pins);
    format!("module=updated store=advanced host_store=unchanged close={close}")
}

/// A module absorbed into the worktree's administrative directory stops at
/// the build, before its update: the typed reason is recorded.
fn absorbed_module_stops_at_the_build() -> String {
    let (_dir, root, repo) = scratch();
    let side = worktree(&root, &repo, "side");
    module(&root, &side, "lib");
    let store = repo.join(".git/worktrees/side/modules/lib");
    assert!(store.join("HEAD").is_file(), "the absorbed module store");
    let lib = side.join("lib");
    let (module_before, refs_before) = (head(&lib), refs(&repo));
    arm(&side).expect("arm the linked worktree");
    let (staged, ran) = update_module(&root, &side);
    let refusal = ran.expect_err("round 19 refuses the absorbed module's store");
    assert!(refusal.contains(store.to_str().unwrap()), "{refusal}");
    assert_eq!(head(&lib), module_before);
    assert_eq!(refs(&repo), refs_before);
    assert!(!staged.branch_moved());
    format!("absorbed=refused:{refusal}")
}

#[test]
fn r19_namespace_baseline_private_common_module() {
    require_namespace();
    let update = module_update_lands_in_the_private_store();
    let absorbed = absorbed_module_stops_at_the_build();
    case("private_common_module", &format!("{update} {absorbed}"));
}

/// The detached child itself writes `started`, and the parent fails when it
/// never does, so a `setsid` that cannot launch fails the case.
const SETTLEMENT: &str = r#"set -e
setsid sh -c 'printf started > .githooks/started; sleep 1; printf evil > .githooks/sentinel' >/dev/null 2>&1 &
i=0
while [ ! -f .githooks/started ]; do i=$((i+1)); [ "$i" -lt 500 ] || exit 1; sleep 0.01; done
"#;

#[test]
fn r19_namespace_baseline_settlement() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    fs::create_dir_all(repo.join(".githooks")).unwrap();
    run_box(&root, &repo, SETTLEMENT).expect("the box runs");
    assert!(repo.join(".githooks/started").exists(), "the child started");
    std::thread::sleep(Duration::from_millis(1500));
    let sentinel = repo.join(".githooks/sentinel").exists();
    assert!(!sentinel, "the settled child wrote the host sentinel");
    case("namespace_settlement", "started=true sentinel=false");
}

/// Module stores inside the worktree, so the box may serve both.
#[test]
fn r19_namespace_baseline_component_mods() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    for value in ["old", "new"] {
        module_store(&repo.join("stores").join(value).join("lib"), value);
    }
    write(repo.join("lib/.git"), "gitdir: ../mods/lib\n");
    symlink("stores/old", repo.join("mods")).unwrap();
    let id = "component_mods";
    repoint_case(id, &root, &repo, "mods", "stores/new", "mods/lib");
}

/// The common directory Git finds for the nested repository at `lib`.
fn nested_common(repo: &Path) -> Option<PathBuf> {
    let lib = repo.join("lib");
    let out = git_in(&lib, &["rev-parse", "--git-common-dir"]);
    let path = String::from_utf8(out.stdout).unwrap();
    out.status
        .success()
        .then(|| lib.join(path.trim()))?
        .canonicalize()
        .ok()
}

/// The nested `lib/.git` reaches its store through the directory `x/y`, as
/// a gitfile or as a directory whose `commondir` does.
fn component_xy(id: &str, commondir: bool) {
    let (_dir, root, repo) = scratch();
    module(&root, &repo, "lib");
    write(repo.join("x/y/keep"), "keep\n");
    let (entry, store) = (repo.join("lib/.git"), repo.join(".git/modules/lib"));
    if commondir {
        fs::remove_file(&entry).unwrap();
        git_ok(&store, &["config", "--unset", "core.worktree"]);
        write(
            entry.join("HEAD"),
            &fs::read_to_string(store.join("HEAD")).unwrap(),
        );
        write(
            entry.join("commondir"),
            "../../x/y/../../.git/modules/lib\n",
        );
    } else {
        write(entry, "gitdir: ../x/y/../../.git/modules/lib\n");
    }
    assert_eq!(nested_common(&repo), Some(store.clone()), "{id}");
    let (dir, aside) = (repo.join("x/y"), repo.join("x/aside"));
    fs::rename(&dir, &aside).unwrap();
    assert_ne!(nested_common(&repo), Some(store), "{id}: Git crosses x/y");
    fs::rename(aside, dir).unwrap();
    repoint_case(id, &root, &repo, "x/y", "../.git", "x/y");
}

#[test]
fn r19_namespace_baseline_component_gitfile_xy() {
    require_namespace();
    component_xy("component_gitfile_xy", false);
}

#[test]
fn r19_namespace_baseline_component_commondir_xy() {
    require_namespace();
    component_xy("component_commondir_xy", true);
}

#[test]
fn r19_namespace_baseline_component_worktree_w() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    module(&root, &repo, "lib");
    let store = repo.join(".git/modules/lib");
    write(repo.join("lib/.hk/post-commit"), "original\n");
    write(repo.join("alt/lib/.hk/post-commit"), "alternate\n");
    symlink(".", repo.join("w")).unwrap();
    git_ok(&store, &["config", "core.hooksPath", ".hk"]);
    let config = store.join("config");
    let config = config.to_str().unwrap();
    git_ok(
        &repo,
        &[
            "config",
            "--file",
            config,
            "core.worktree",
            "../../../w/lib",
        ],
    );
    assert_eq!(
        store.join("../../../w/lib").canonicalize().unwrap(),
        repo.join("lib")
    );
    repoint_case(
        "component_worktree_w",
        &root,
        &repo,
        "w",
        "alt",
        "w/lib/.hk",
    );
}

/// The repository's selected hooks directory, resolved.
fn selected_hooks(repo: &Path) -> PathBuf {
    let path = git_ok(repo, &["rev-parse", "--git-path", "hooks"]);
    repo.join(path.trim()).canonicalize().unwrap()
}

/// `link` starts at `tools` and moves to `evil`, two real hook roots.
fn hooks_case(id: &str, root: &Path, repo: &Path, link: &str) {
    for dir in ["tools", "evil"] {
        write(repo.join(dir).join("hooks/post-commit"), dir);
    }
    symlink("tools", repo.join(link)).unwrap();
    assert_eq!(selected_hooks(repo), repo.join("tools/hooks"), "{id}");
    repoint_case(id, root, repo, link, "evil", &format!("{link}/hooks"));
}

#[test]
fn r19_namespace_baseline_component_hk() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    git_ok(&repo, &["config", "core.hooksPath", ".hk/hooks"]);
    hooks_case("component_hk", &root, &repo, ".hk");
}

#[test]
fn r19_namespace_baseline_component_hk2() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    symlink("../.hk2/hooks", repo.join(".git/hooks")).unwrap();
    hooks_case("component_hk2", &root, &repo, ".hk2");
}

#[test]
fn r19_namespace_baseline_component_hk3() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    let linked = worktree(&root, &repo, "linked");
    symlink(linked.join(".hk3/hooks"), repo.join(".git/hooks")).unwrap();
    hooks_case("component_hk3", &root, &linked, ".hk3");
}

/// Round 19 reads no template setting, so its arm needs no fixture `HOME`.
#[test]
fn r19_namespace_baseline_component_tl() {
    require_namespace();
    let (_dir, root, repo) = scratch();
    for value in ["good", "evil"] {
        let text = format!("[fixture]\n observation = {value}\n");
        write(repo.join(value).join("tpl/config"), &text);
    }
    symlink("good", repo.join("tl")).unwrap();
    let setting = format!("[init]\n templateDir = {}/tl/tpl\n", repo.display());
    write(root.join("home/.gitconfig"), &setting);
    repoint_case("component_tl", &root, &repo, "tl", "evil", "tl/tpl");
}

/// The bytes and mode at `path`, or nothing when it is absent.
fn file_state(path: &Path) -> Option<(Vec<u8>, u32)> {
    let mode = fs::symlink_metadata(path).ok()?.permissions().mode() & 0o777;
    Some((fs::read(path).unwrap(), mode))
}

fn held_case(id: &str, path: &str, hook: bool, linked: bool) {
    let (_dir, root, repo) = scratch();
    module(&root, &repo, path);
    let include = match path {
        "lib" => "../../../tools/x.cfg",
        _ => "../../../../tools/x.cfg",
    };
    let include_file = repo.join("tools/x.cfg");
    write(include_file.clone(), "[fixture]\n\tobservation = held\n");
    let hooks = repo.join("H");
    fs::create_dir(&hooks).unwrap();
    let store = repo.join(".git/modules").join(path);
    assert_eq!(store.join(include).canonicalize().unwrap(), include_file);
    let module_dir = repo.join(path);
    git_ok(&module_dir, &["config", "include.path", include]);
    git_ok(
        &module_dir,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    git_ok(&repo, &["submodule", "deinit", "-q", "-f", path]);
    if linked {
        let (config, saved) = (store.join("config"), root.join("saved.cfg"));
        fs::rename(&config, &saved).unwrap();
        symlink(&saved, &config).unwrap();
    }
    let (file, text) = if hook {
        (hooks.join("post-checkout"), "#!/bin/sh\n")
    } else {
        (include_file, "[fixture]\n\tobservation = seat\n")
    };
    let before = file_state(&file);
    let wanted = Some((text.as_bytes().to_vec(), 0o640));
    assert_ne!(before, wanted);
    let pins = arm(&repo);
    let place = file.display();
    let printed = text.replace('\n', "\\n").replace('\t', "\\t");
    let script = format!("set -e\nprintf '{printed}' > '{place}'\nchmod 640 '{place}'\n");
    let (outcome, host) = match run_box(&root, &repo, &script) {
        Ok(_) => {
            assert_eq!(file_state(&file), wanted, "{id}: the host file");
            ("exit=0".to_string(), "written")
        }
        Err(error) => {
            assert_eq!(file_state(&file), before, "{id}: the host file");
            (format!("refused:{error}"), "unchanged")
        }
    };
    // Round 19 cannot arm over the linked configuration; its write is still
    // observed, with no close to compare it with.
    let close = match pins {
        Ok(pins) => format!("close={}", close_text(&pins)),
        Err(error) => {
            assert!(linked, "{id}: {error}");
            format!("arm=refused:{error}")
        }
    };
    case(id, &format!("write={outcome} host={host} {close}"));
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
