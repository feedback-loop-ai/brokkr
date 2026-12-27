//! #1091 ar18, L5: `toplevel` returns a typed `ToplevelError` distinguishing
//! Git invocation failure from a non-zero exit status, keeping the operator's
//! refusal words.

use std::io::ErrorKind;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Output};

use super::*;

#[path = "../../../../../tests/support/separate_git_dir.rs"]
mod separate_git_dir;

/// Serialises the direction measurement tests that arm pins and run plain
/// Git setup: the attempt tracker's process table is process-wide.
#[cfg(test)]
pub(super) static DIRECTION_PROCESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

mod arm_report;
#[cfg(target_os = "linux")]
mod census;
mod git_behaviour;
mod mounted_admin;
mod ordinary;
mod outside;
mod refusals;
mod routes;
mod stalled;
mod sweep;

fn output(code: i32, stdout: &[u8], stderr: &[u8]) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.to_vec(),
        stderr: stderr.to_vec(),
    }
}

/// #1091 ar18, L5: in a checkout, `toplevel_with` reports `Unanswered` when
/// Git cannot be run and `Answered` with status and trimmed stderr when Git exits
/// non-zero; outside a checkout both return `Ok(None)`; inside `.git`
/// (`--is-inside-work-tree` prints `false`) it returns `Ok(None)`; a working
/// checkout returns `Ok(Some(root))`. Both error variants' words are pinned
/// once. Removal control: mapping invocation failure to `Ok(None)` fails the
/// `Unanswered` assertion.
#[test]
fn toplevel_reports_typed_invoke_and_exit_errors() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside");
    let checkout = dir.path().join("checkout\n");
    std::fs::create_dir(&outside).unwrap();
    std::fs::create_dir(&checkout).unwrap();
    std::fs::write(checkout.join(".git"), "corrupt\n").unwrap();

    // Outside a checkout, both non-zero exit and invoke error yield Ok(None).
    assert_eq!(
        toplevel_with(&outside, |_| Ok(output(128, b"", b"not a repo\n"))),
        Ok(None)
    );
    assert_eq!(
        toplevel_with(&outside, |_| Err(Unanswered::NotStarted(
            ErrorKind::NotFound
        ))),
        Ok(None)
    );

    // Inside Git metadata (`--is-inside-work-tree` answers `false`).
    assert_eq!(
        toplevel_with(&checkout, |q| {
            assert_eq!(q, "--is-inside-work-tree");
            Ok(output(0, b"false\n", b""))
        }),
        Ok(None)
    );

    // Normal worktree answer.
    let expected = checkout.clone();
    assert_eq!(
        toplevel_with(&checkout, |q| match q {
            "--is-inside-work-tree" => Ok(output(0, b"true\n", b"")),
            _ => Ok(output(
                0,
                format!("{}\n", expected.display()).as_bytes(),
                b""
            )),
        }),
        Ok(Some(expected))
    );

    let malformed = toplevel_with(&checkout, |_| Ok(output(0, b"relative\n", b"")));
    assert_eq!(malformed, Err(ToplevelError::MalformedPath));
    assert_eq!(
        malformed.unwrap_err().to_string(),
        "git rev-parse --show-toplevel returned a malformed absolute path"
    );

    // In a checkout, a non-zero exit status returns `ToplevelError::Answered`.
    let status = ExitStatus::from_raw(128 << 8);
    let answered = toplevel_with(&checkout, |_| {
        Ok(output(128, b"", b"  fatal: invalid gitfile  \n"))
    });
    assert_eq!(
        answered,
        Err(ToplevelError::Answered {
            status,
            stderr: "fatal: invalid gitfile".to_string(),
        })
    );
    assert_eq!(
        answered.unwrap_err().to_string(),
        format!("git rev-parse answered {status}: fatal: invalid gitfile")
    );

    // In a checkout, an invocation failure returns `ToplevelError::Unanswered`.
    let invoke = toplevel_with(&checkout, |_| {
        Err(Unanswered::NotStarted(ErrorKind::NotFound))
    });
    assert_eq!(
        invoke,
        Err(ToplevelError::Unanswered(Unanswered::NotStarted(
            ErrorKind::NotFound
        )))
    );
    assert_eq!(
        invoke.unwrap_err().to_string(),
        "git rev-parse gave no answer: git could not start: entity not found"
    );
}

#[test]
fn has_local_git_treats_unreadable_dir_as_bounding_and_empty_dir_as_non_bounding() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join(".git")).unwrap();
    assert!(!has_local_git(&sub));
    assert!(is_non_empty_or_unreadable_dir(Err(std::io::Error::from(
        ErrorKind::PermissionDenied,
    ))));
    std::fs::write(sub.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert!(has_local_git(&sub));
}

fn ambient_git_env() -> Vec<(OsString, OsString)> {
    [
        ("PATH", "/usr/bin"),
        ("HOME", "/tmp/host-home"),
        ("XDG_CONFIG_HOME", "/tmp/host-xdg"),
        ("GIT_CONFIG", "/dev/null"),
        ("GIT_CONFIG_PARAMETERS", "'diff.relative'='true'"),
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "diff.orderFile"),
        ("GIT_CONFIG_VALUE_0", "/nonexistent"),
        ("GIT_DIFF_OPTS", "--unified=40"),
        ("GIT_EXTERNAL_DIFF", "false"),
        ("GIT_SSH", "/bin/false"),
        ("GIT_SSH_COMMAND", "/bin/false"),
        ("GIT_ASKPASS", "/bin/false"),
        ("GIT_PROXY_COMMAND", "/bin/false"),
        ("GIT_NO_LAZY_FETCH", "0"),
        ("GIT_ALLOW_PROTOCOL", "ext"),
        ("GIT_DIR", "/nonexistent"),
        ("GIT_CONFIG_GLOBAL", "/tmp/host.gitconfig"),
        ("GIT_CONFIG_SYSTEM", "/tmp/sys.gitconfig"),
        ("GIT_CONFIG_NOSYSTEM", "0"),
        ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1"),
    ]
    .into_iter()
    .map(|(key, value)| (OsString::from(key), OsString::from(value)))
    .collect()
}

#[test]
fn scrubbed_git_command_strips_ambient_git_vars_and_pins_options() {
    let inherited = ambient_git_env();

    let isolated = scrubbed_git_command_with_env("git", inherited, ConfigScope::Isolated);
    let iso_envs: Vec<_> = isolated.get_envs().collect();
    let expected_home_path = empty_git_home();
    let expected_home = expected_home_path.as_os_str();
    assert!(expected_home != OsStr::new("/tmp/host-home"));
    if expected_home_path == Path::new("/dev/null") {
        assert!(!expected_home_path.is_dir());
    } else {
        assert!(expected_home_path.is_dir());
        assert!(std::fs::read_dir(expected_home_path)
            .unwrap()
            .next()
            .is_none());
    }
    assert!(iso_envs.contains(&(OsStr::new("PATH"), Some(OsStr::new("/usr/bin")))));
    assert!(iso_envs.contains(&(OsStr::new("HOME"), Some(expected_home))));
    assert!(iso_envs.contains(&(OsStr::new("XDG_CONFIG_HOME"), Some(expected_home))));
    assert!(iso_envs.contains(&(OsStr::new("GIT_CONFIG_NOSYSTEM"), Some(OsStr::new("1")))));
    assert!(iso_envs.contains(&(
        OsStr::new("GIT_CONFIG_GLOBAL"),
        Some(OsStr::new("/dev/null"))
    )));
    assert!(iso_envs.contains(&(OsStr::new("GIT_ATTR_NOSYSTEM"), Some(OsStr::new("1")))));
    assert!(iso_envs.contains(&(OsStr::new("GIT_NO_LAZY_FETCH"), Some(OsStr::new("1")))));
    assert!(iso_envs.contains(&(OsStr::new("GIT_ALLOW_PROTOCOL"), Some(OsStr::new("")))));
    for dropped in [
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_DIFF_OPTS",
        "GIT_EXTERNAL_DIFF",
        "GIT_SSH",
        "GIT_SSH_COMMAND",
        "GIT_ASKPASS",
        "GIT_PROXY_COMMAND",
        "GIT_DIR",
        "GIT_CONFIG_SYSTEM",
        "GIT_TEST_ASSUME_DIFFERENT_OWNER",
    ] {
        assert!(
            !iso_envs.iter().any(|(k, _)| *k == OsStr::new(dropped)),
            "isolated scope must drop {dropped}: {iso_envs:?}"
        );
    }
    let args: Vec<&str> = isolated.get_args().map(|a| a.to_str().unwrap()).collect();
    for pair in SCRUBBED_GIT_CONFIG_ARGS.as_chunks::<2>().0 {
        assert!(
            args.windows(2).any(|w| w == pair),
            "missing pinned option {pair:?} in {args:?}"
        );
    }
}

#[test]
fn host_global_scope_keeps_host_config_drops_test_owner_and_disables_system_attrs() {
    let inherited = [
        (OsString::from("HOME"), OsString::from("/tmp/host-home")),
        (
            OsString::from("XDG_CONFIG_HOME"),
            OsString::from("/tmp/host-xdg"),
        ),
        (OsString::from("GIT_CONFIG"), OsString::from("/dev/null")),
        (OsString::from("GIT_DIR"), OsString::from("/nonexistent")),
        (
            OsString::from("GIT_CONFIG_GLOBAL"),
            OsString::from("/tmp/host.gitconfig"),
        ),
        (
            OsString::from("GIT_CONFIG_SYSTEM"),
            OsString::from("/tmp/sys.gitconfig"),
        ),
        (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("0")),
        (
            OsString::from("GIT_TEST_ASSUME_DIFFERENT_OWNER"),
            OsString::from("1"),
        ),
    ];
    let host = scrubbed_git_command_with_env("git", inherited, ConfigScope::HostGlobal);
    let host_envs: Vec<_> = host.get_envs().collect();
    assert!(host_envs.contains(&(OsStr::new("HOME"), Some(OsStr::new("/tmp/host-home")))));
    assert!(host_envs.contains(&(
        OsStr::new("XDG_CONFIG_HOME"),
        Some(OsStr::new("/tmp/host-xdg"))
    )));
    assert!(host_envs.contains(&(
        OsStr::new("GIT_CONFIG_GLOBAL"),
        Some(OsStr::new("/tmp/host.gitconfig"))
    )));
    assert!(host_envs.contains(&(
        OsStr::new("GIT_CONFIG_SYSTEM"),
        Some(OsStr::new("/tmp/sys.gitconfig"))
    )));
    assert!(host_envs.contains(&(OsStr::new("GIT_CONFIG_NOSYSTEM"), Some(OsStr::new("0")))));
    assert!(host_envs.contains(&(OsStr::new("GIT_ATTR_NOSYSTEM"), Some(OsStr::new("1")))));
    assert!(host_envs.contains(&(OsStr::new("GIT_NO_LAZY_FETCH"), Some(OsStr::new("1")))));
    assert!(host_envs.contains(&(OsStr::new("GIT_ALLOW_PROTOCOL"), Some(OsStr::new("")))));
    for dropped in ["GIT_CONFIG", "GIT_DIR", "GIT_TEST_ASSUME_DIFFERENT_OWNER"] {
        assert!(
            !host_envs.iter().any(|(k, _)| *k == OsStr::new(dropped)),
            "host scope must drop {dropped}: {host_envs:?}"
        );
    }

    // System attributes file is disabled by GIT_ATTR_NOSYSTEM=1 in real Git.
    let dir = tempfile::tempdir().unwrap();
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(dir.path(), trust).unwrap();
    let sys_attr = git_command_for(&pins, trust)
        .args(["var", "GIT_ATTR_SYSTEM"])
        .output()
        .unwrap();
    assert!(
        !sys_attr.status.success(),
        "GIT_ATTR_NOSYSTEM=1 must disable system gitattributes resolution"
    );
}

#[test]
fn empty_git_home_reuses_owner_only_dir_and_refuses_tampered_paths() {
    use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

    let uid = rustix::process::geteuid().as_raw();
    let root = tempfile::tempdir().unwrap();

    // Creates a 0500 empty directory on first use and reuses it without leaking extras.
    let created = empty_git_home_in(root.path(), uid);
    assert_eq!(created, root.path().join(format!("brokkr-git-home-{uid}")));
    assert_eq!(
        std::fs::symlink_metadata(&created).unwrap().mode() & 0o7777,
        0o500
    );
    assert_eq!(empty_git_home_in(root.path(), uid), created);
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);

    // Mismatched UID refuses the existing directory.
    assert_eq!(
        empty_git_home_in(root.path(), uid.wrapping_add(1)),
        PathBuf::from("/dev/null")
    );
    let _ = std::fs::remove_dir(
        root.path()
            .join(format!("brokkr-git-home-{}", uid.wrapping_add(1))),
    );
    // Verify uid mismatch directly on an existing 0500 directory owned by current uid.
    assert!(!is_usable_empty_git_home(&created, uid.wrapping_add(1)));

    // Nonexistent root cannot create the directory and falls back to /dev/null.
    assert_eq!(
        empty_git_home_in(&root.path().join("missing-parent"), uid),
        PathBuf::from("/dev/null")
    );

    // Symlink at the fixed path is rejected without following it.
    let sym_root = tempfile::tempdir().unwrap();
    let target = sym_root.path().join("target");
    std::fs::create_dir(&target).unwrap();
    symlink(
        &target,
        sym_root.path().join(format!("brokkr-git-home-{uid}")),
    )
    .unwrap();
    assert_eq!(
        empty_git_home_in(sym_root.path(), uid),
        PathBuf::from("/dev/null")
    );

    // Writable mode (0700) is rejected.
    let mode_root = tempfile::tempdir().unwrap();
    let wrong_mode = mode_root.path().join(format!("brokkr-git-home-{uid}"));
    std::fs::create_dir(&wrong_mode).unwrap();
    std::fs::set_permissions(&wrong_mode, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        empty_git_home_in(mode_root.path(), uid),
        PathBuf::from("/dev/null")
    );

    // Non-empty 0500 directory is rejected.
    let nonempty_root = tempfile::tempdir().unwrap();
    let nonempty = nonempty_root.path().join(format!("brokkr-git-home-{uid}"));
    std::fs::create_dir(&nonempty).unwrap();
    std::fs::write(nonempty.join(".gitconfig"), "[core]\n").unwrap();
    std::fs::set_permissions(&nonempty, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(
        empty_git_home_in(nonempty_root.path(), uid),
        PathBuf::from("/dev/null")
    );
    std::fs::set_permissions(&nonempty, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Unreadable ReadDir result reports non-empty (fail-closed).
    assert!(!is_empty_dir(Err(std::io::Error::from(
        ErrorKind::PermissionDenied
    ))));
}

#[test]
fn pin_git_dirs_overrides_planted_commondir_and_hardening_blocks_fsmonitor_hook() {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, SystemTime};

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "test@example.invalid"]);
    run(&["config", "user.name", "Test"]);
    std::fs::write(repo.join("tracked.txt"), "hello\n").unwrap();
    run(&["add", "tracked.txt"]);
    run(&["commit", "-q", "-m", "base"]);

    let dot_git = repo.join(".git");
    // Arm-time pins are resolved BEFORE the seat plants the poisoned metadata.
    let arm_pins = GitPins::from_dirs(&repo, Some(&repo), &dot_git, &dot_git);
    let evil = dot_git.join("evil");
    std::fs::create_dir(&evil).unwrap();
    symlink("../objects", evil.join("objects")).unwrap();
    symlink("../refs", evil.join("refs")).unwrap();
    let marker = dir.path().join("fsmonitor-pwned");
    std::fs::write(
        evil.join("config"),
        format!(
            "[core]\n\tfsmonitor = sh -c 'touch \"{}\" && exit 1'\n[custom]\n\tkey = from-evil\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::write(dot_git.join("commondir"), "evil\n").unwrap();

    // Stat-dirty tracked file so `git status` invokes fsmonitor if not blocked.
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(repo.join("tracked.txt"))
        .unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    // 1. Arm-time pins in the shared invocation pin away from planted commondir.
    let common_out = git_command_for(&arm_pins, GitPinTrust::Namespace)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .unwrap();
    assert!(common_out.status.success());
    assert_eq!(
        parse_git_directory(&common_out.stdout).unwrap(),
        dot_git.canonicalize().unwrap()
    );

    let cfg_out = git_command_for(&arm_pins, GitPinTrust::Namespace)
        .args(["config", "--show-scope", "--list"])
        .output()
        .unwrap();
    assert!(cfg_out.status.success());
    let cfg_text = String::from_utf8_lossy(&cfg_out.stdout);
    assert!(!cfg_text.contains("from-evil"), "{cfg_text}");

    let st_out = git_command_for(&arm_pins, GitPinTrust::Namespace)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(st_out.status.success());
    assert!(
        !marker.exists(),
        "pinned status must prevent evil fsmonitor"
    );

    // 2. A caller with no arm-time pin resolves the checkout itself and refuses
    //    a primary git directory carrying commondir, with the typed reason.
    let err = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap_err();
    assert_eq!(
        err,
        GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&dot_git.canonicalize().unwrap().join("commondir")).unwrap()
        }
    );
    assert!(
        !marker.exists(),
        "resolved refusal must never run evil fsmonitor"
    );
}

#[test]
fn worktree_config_enabled_classifies_booleans_scopes_and_config_files() {
    let enabled = |bytes: &[u8], scoped| {
        let listing = if scoped {
            Listing::Guard
        } else {
            Listing::OwnFile
        };
        ConfigListing::parse(bytes, listing)
            .unwrap()
            .refuses_worktree_config()
    };
    assert!(!enabled(b"", false));
    assert!(!enabled(b"core.bare\nfalse\0", false));
    assert!(enabled(b"extensions.worktreeconfig\0", false));
    assert!(enabled(b"extensions.worktreeconfig\ntrue\0", false));
    assert!(!enabled(
        b"extensions.worktreeconfig\ntrue\0extensions.worktreeconfig\nfalse\0",
        false
    ));
    for falsy in [b"".as_slice(), b"false", b"FALSE", b"no", b"off", b"0"] {
        let mut buf = b"extensions.worktreeconfig\n".to_vec();
        buf.extend_from_slice(falsy);
        buf.push(0);
        assert!(!enabled(&buf, false), "falsy={falsy:?}");
    }

    assert!(!enabled(b"local\0core.bare\nfalse\0", true));
    assert!(enabled(b"local\0extensions.worktreeconfig\ntrue\0", true));
    assert!(enabled(b"worktree\0custom.key\nval\0", true));
    assert!(!enabled(
        b"local\0extensions.worktreeconfig\ntrue\0local\0extensions.worktreeconfig\nfalse\0",
        true
    ));

    let dir = tempfile::tempdir().unwrap();
    assert!(!config_file_enables_worktree_config(&dir.path().join("missing")).unwrap());
    let plain = dir.path().join("plain");
    std::fs::write(&plain, "[core]\n\tbare = false\n").unwrap();
    assert!(!config_file_enables_worktree_config(&plain).unwrap());

    let enabled = dir.path().join("enabled");
    std::fs::write(&enabled, "[extensions]\n\tworktreeConfig\n").unwrap();
    assert!(config_file_enables_worktree_config(&enabled).unwrap());

    let included = dir.path().join("extra.cfg");
    std::fs::write(&included, "[extensions]\n\tworktreeConfig = yes\n").unwrap();
    let via_include = dir.path().join("via_include");
    std::fs::write(&via_include, "[include]\n\tpath = extra.cfg\n").unwrap();
    assert!(config_file_enables_worktree_config(&via_include).unwrap());

    let broken = dir.path().join("broken");
    std::fs::write(&broken, "[broken\n").unwrap();
    let err = config_file_enables_worktree_config(&broken).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn separate_git_dir_commondir_refuses_through_gitfile_and_arm_pins_hold() {
    let dir = tempfile::tempdir().unwrap();
    let (repo, sep) = separate_git_dir::init_separate_git_dir(dir.path(), "repo", "sep.git");

    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&repo, trust).unwrap();
    let sep_canonical = sep.canonicalize().unwrap();
    let repo_canonical = repo.canonicalize().unwrap();
    assert_eq!(pins.git_dir().unwrap(), sep_canonical);
    assert_eq!(pins.common_dir().unwrap(), sep_canonical);
    assert_eq!(pins.toplevel().unwrap(), repo_canonical);

    // An arm-time pin resolved before the seat plants `commondir` still reads
    // the pinned git dir, never the redirected one.
    let arm = GitPins::from_dirs(&repo, Some(&repo), &sep, &sep);
    let commondir = sep.join("commondir");
    std::fs::write(&commondir, "evil\n").unwrap();

    let err = GitPins::resolve(&repo, trust).unwrap_err();
    assert_eq!(
        err,
        GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&sep_canonical.join("commondir")).unwrap()
        }
    );
    assert_eq!(
        refuse_primary_commondir(&repo.join(".git")).unwrap_err(),
        GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&sep_canonical.join("commondir")).unwrap()
        }
    );
    let common = git_command_for(&arm, trust)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .unwrap();
    assert!(common.status.success());
    assert_eq!(parse_git_directory(&common.stdout).unwrap(), sep_canonical);
}

fn isolated_git_command(repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> std::process::Output {
    let mut command = Command::new("git");
    command
        .current_dir(repo)
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin".into()),
        )
        .env("HOME", "/dev/null")
        .env("XDG_CONFIG_HOME", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .args(args);
    output_with_stdin(command, stdin)
}

fn output_with_stdin(mut command: Command, stdin: Option<&[u8]>) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;
    let Some(input) = stdin else {
        return command.output().unwrap();
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

fn pin_script_marker(dir: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let marker = dir.join("pin-marker");
    let script = dir.join("pwn.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (marker, script)
}

fn set_repo_config(repo: &Path, key: &str, value: &str) {
    let out = isolated_git_command(repo, &["config", key, value], None);
    assert!(out.status.success(), "{key}={value}: {:?}", out.stderr);
}

#[test]
fn shared_invocation_pins_log_show_signature_and_gpg_program() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let signed = crate::git_signed_fixture::sign_branch(&repo);
    let (marker, script) = pin_script_marker(dir.path());
    set_repo_config(&repo, "log.showSignature", "true");
    set_repo_config(&repo, "gpg.program", script.to_str().unwrap());

    let _ = isolated_git_command(&repo, &["log", "-1", "--format=%B", &signed], None);
    assert!(
        marker.exists(),
        "control: repository showSignature/gpg.program runs the marker"
    );
    std::fs::remove_file(&marker).unwrap();

    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&repo, trust).unwrap();
    let out = git_command_for(&pins, trust)
        .args(["log", "-1", "--format=%B", &signed])
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
    assert!(
        !marker.exists(),
        "log.showSignature=false and gpg.program pins must block the marker"
    );
}

#[test]
fn shared_invocation_pins_diff_external() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let (marker, script) = pin_script_marker(dir.path());
    set_repo_config(&repo, "diff.external", script.to_str().unwrap());
    std::fs::write(repo.join("tracked.txt"), "changed\n").unwrap();

    let _ = isolated_git_command(&repo, &["diff"], None);
    assert!(marker.exists(), "control: repository diff.external runs");
    std::fs::remove_file(&marker).unwrap();

    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&repo, trust).unwrap();
    let _ = git_command_for(&pins, trust)
        .args(["diff"])
        .output()
        .unwrap();
    assert!(!marker.exists(), "diff.external= pin must block the marker");
}

#[test]
fn shared_invocation_pins_credential_helper_and_protocol_transport() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let (marker, script) = pin_script_marker(dir.path());
    set_repo_config(&repo, "credential.helper", script.to_str().unwrap());
    let ask = b"protocol=https\nhost=example.invalid\n\n";

    let _ = isolated_git_command(&repo, &["credential", "fill"], Some(ask));
    assert!(
        marker.exists(),
        "control: repository credential.helper runs"
    );
    std::fs::remove_file(&marker).unwrap();

    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&repo, trust).unwrap();
    let mut cmd = git_command_for(&pins, trust);
    cmd.args(["credential", "fill"]);
    let _ = output_with_stdin(cmd, Some(ask));
    assert!(
        !marker.exists(),
        "credential.helper= pin must block the marker"
    );

    let remote = git_command_for(&pins, trust)
        .args(["ls-remote", repo.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!remote.status.success());
    assert!(
        String::from_utf8_lossy(&remote.stderr).contains("transport 'file' not allowed"),
        "protocol.allow=never must deny the file transport: {:?}",
        remote.stderr
    );
}

#[test]
fn shared_invocation_pins_no_lazy_fetch_and_no_transport_protocol() {
    for (name, variant) in [
        ("ext", crate::git_lazy_fetch_fixture::LazyFetchVariant::Ext),
        (
            "helper",
            crate::git_lazy_fetch_fixture::LazyFetchVariant::RemoteHelperAlias,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let fx = crate::git_lazy_fetch_fixture::plant(dir.path(), name, variant);
        let trust = GitPinTrust::Namespace;
        let pins = GitPins::resolve(&fx.repo, trust).unwrap();
        let out = git_command_for(&pins, trust)
            .args(["log", "-1", "--format=%B", &fx.deleted_commit])
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "{variant:?}: a read of a missing promised object must fail"
        );
        assert!(
            !fx.marker.exists(),
            "{variant:?}: shared invocation ran the repository transport"
        );
        // Control: without the shared environment pins, the same repository
        // config runs the transport program on the same read.
        let _ = isolated_git_command(
            &fx.repo,
            &["log", "-1", "--format=%B", &fx.deleted_commit],
            None,
        );
        assert!(
            fx.marker.exists(),
            "{variant:?}: control repository config must run the marker"
        );
    }
}

/// Commission 1088b14 finding 2: a `.git` entry that `has_local_git` bounds
/// discovery but the resolver cannot classify (FIFO, dangling symlink, or
/// malformed gitfile) must refuse with a typed `GitPinError`, never fall back
/// to an unpinned command that lets Git discover upward into the enclosing
/// repository's redirected metadata.
#[test]
fn resolve_refuses_unclassifiable_git_entry_below_enclosing_checkout() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {:?}", out.stderr);
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.invalid"]);
    git(&["config", "user.name", "Test"]);
    std::fs::write(repo.join("tracked.txt"), "base\n").unwrap();
    git(&["add", "tracked.txt"]);
    git(&["commit", "-q", "-m", "base"]);

    // The enclosing repository carries a redirected commondir that an unpinned
    // upward discovery from below would follow.
    let evil = repo.join(".git/evil");
    std::fs::create_dir(&evil).unwrap();
    symlink("../objects", evil.join("objects")).unwrap();
    symlink("../refs", evil.join("refs")).unwrap();
    std::fs::write(evil.join("config"), "[user]\n\tname = from-evil\n").unwrap();
    std::fs::write(repo.join(".git/commondir"), "evil\n").unwrap();

    let fifo_dir = repo.join("fifo");
    std::fs::create_dir(&fifo_dir).unwrap();
    let mkfifo = Command::new("mkfifo")
        .arg(fifo_dir.join(".git"))
        .status()
        .unwrap();
    assert!(mkfifo.success());
    let fifo_entry = fifo_dir.canonicalize().unwrap().join(".git");
    assert_eq!(
        GitPins::resolve(&fifo_dir, GitPinTrust::Namespace),
        Err(GitPinError::UnresolvableEntry {
            path: CanonicalPath::of(&fifo_entry).unwrap(),
            cause: EntryCause::WrongKind,
        })
    );

    let dangling_dir = repo.join("dangling");
    std::fs::create_dir(&dangling_dir).unwrap();
    symlink(dir.path().join("no-such-git"), dangling_dir.join(".git")).unwrap();
    let dangling_entry = dangling_dir.canonicalize().unwrap().join(".git");
    let failed = GitPins::resolve(&dangling_dir, GitPinTrust::Namespace).unwrap_err();
    assert!(
        matches!(
            &failed,
            GitPinError::UnresolvableEntry { path, cause: EntryCause::Classify {
                kind: ErrorKind::NotFound, .. } } if path.as_path() == dangling_entry
        ),
        "expected dangling symlink refusal, got {failed:?}"
    );

    let bad_gitfile = repo.join("bad");
    std::fs::create_dir(&bad_gitfile).unwrap();
    std::fs::write(bad_gitfile.join(".git"), "not-a-gitfile\n").unwrap();
    let bad_entry = bad_gitfile.canonicalize().unwrap().join(".git");
    assert_eq!(
        GitPins::resolve(&bad_gitfile, GitPinTrust::Namespace),
        Err(GitPinError::UnresolvableEntry {
            path: CanonicalPath::of(&bad_entry).unwrap(),
            cause: EntryCause::MalformedGitfile,
        })
    );
}

/// Commission 1088b15 finding 3: a regular `.git` gitfile carrying an
/// embedded NUL is followed by Git to the bytes before the NUL, while a
/// Rust path canonicalization rejects it. The resolver must refuse it with a
/// typed `GitPinError` instead of returning an unpinned command that follows
/// a redirected `commondir`.
#[test]
fn resolve_refuses_nul_gitfile_instead_of_following_redirected_commondir() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    let sep = root.join("sep");
    let init = Command::new("git")
        .current_dir(&repo)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&sep)
        .status()
        .unwrap();
    assert!(init.success());
    let evil = sep.join("evil");
    std::fs::create_dir_all(&evil).unwrap();
    symlink("../objects", evil.join("objects")).unwrap();
    symlink("../refs", evil.join("refs")).unwrap();
    std::fs::write(evil.join("config"), "[user]\n\tname = from-evil\n").unwrap();
    std::fs::write(sep.join("commondir"), "evil\n").unwrap();

    let nuls = reporter::gitfile_with_nul(&repo, &sep);
    // Positive control: Git itself stops at the NUL and follows `sep`,
    // resolving the redirected `commondir` to `sep/evil` and its config.
    let probe = Command::new("git")
        .current_dir(&repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "control: git follows the NUL gitfile: {:?}",
        probe.stderr
    );
    assert_eq!(
        String::from_utf8_lossy(&probe.stdout).trim(),
        evil.canonicalize().unwrap().display().to_string(),
        "control: git resolves the redirected commondir"
    );
    let config = Command::new("git")
        .current_dir(&repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["config", "--show-scope", "--get", "user.name"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&config.stdout).trim(),
        "local\tfrom-evil",
        "control: git reads redirected config"
    );
    let entry = repo.canonicalize().unwrap().join(".git");
    assert_eq!(
        GitPins::resolve(&repo, GitPinTrust::Namespace),
        Err(GitPinError::UnresolvableEntry {
            path: CanonicalPath::of(&entry).unwrap(),
            cause: EntryCause::MalformedGitfile,
        }),
        "NUL gitfile must refuse with a typed GitPinError (bytes: {nuls:?})"
    );
}

/// Commission 1088b15 item 1: the arm-time `.git` entry identity refuses a
/// replaced directory (same bytes, new inode) and a gitfile whose bytes or
/// inode changed at close.
#[test]
fn verify_entry_refuses_replaced_dot_git_directory_and_gitfile() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let pins = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    pins.verify_entry().unwrap();
    let dot_git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let moved = repo.join(".git-moved");
    std::fs::rename(&dot_git, &moved).unwrap();
    assert!(Command::new("cp")
        .args(["-r"])
        .arg(&moved)
        .arg(&dot_git)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::EntryChanged {
            path: dot_git.clone()
        })
    );
    std::fs::remove_dir_all(&dot_git).unwrap();
    std::fs::rename(&moved, &dot_git).unwrap();
    pins.verify_entry().unwrap();

    let root = tempfile::tempdir().unwrap();
    let sep_work = root.path().join("repo");
    let sep = root.path().join("sep");
    std::fs::create_dir(&sep_work).unwrap();
    assert!(Command::new("git")
        .current_dir(&sep_work)
        .args(["init", "-q", "--separate-git-dir"])
        .arg(&sep)
        .status()
        .unwrap()
        .success());
    let git_pins = GitPins::resolve(&sep_work, GitPinTrust::Namespace).unwrap();
    git_pins.verify_entry().unwrap();
    let gitfile = std::fs::canonicalize(&sep_work).unwrap().join(".git");
    let original = std::fs::read(&gitfile).unwrap();
    let mut changed = original.clone();
    changed.push(b'\n');
    std::fs::write(&gitfile, &changed).unwrap();
    assert_eq!(
        git_pins.verify_entry(),
        Err(GitPinError::EntryChanged {
            path: gitfile.clone()
        })
    );
    std::fs::write(&gitfile, &original).unwrap();
    git_pins.verify_entry().unwrap();
    // Replacing the gitfile with the same bytes in a new inode refuses too.
    let old = root.path().join("gitfile-old");
    std::fs::rename(&gitfile, &old).unwrap();
    std::fs::write(&gitfile, &original).unwrap();
    assert_eq!(
        git_pins.verify_entry(),
        Err(GitPinError::EntryChanged { path: gitfile })
    );

    // Swapping the git directory the gitfile names, with the gitfile bytes
    // and inode unchanged, refuses at close too (commission 1088b16 item 3).
    let git_pins = GitPins::resolve(&sep_work, GitPinTrust::Namespace).unwrap();
    git_pins.verify_entry().unwrap();
    let sep = sep.canonicalize().unwrap();
    let sep_old = root.path().join("sep-old");
    std::fs::rename(&sep, &sep_old).unwrap();
    assert!(Command::new("cp")
        .args(["-a"])
        .arg(&sep_old)
        .arg(&sep)
        .status()
        .unwrap()
        .success());
    assert_eq!(
        git_pins.verify_entry(),
        Err(GitPinError::EntryChanged { path: sep })
    );
}

mod reporter {
    use std::path::Path;

    /// Write `.git` naming `sep` followed by an embedded NUL and junk.
    pub(super) fn gitfile_with_nul(repo: &Path, sep: &Path) -> Vec<u8> {
        let mut bytes = b"gitdir: ".to_vec();
        bytes.extend_from_slice(sep.as_os_str().as_encoded_bytes());
        bytes.extend_from_slice(b"\0junk\n");
        std::fs::write(repo.join(".git"), &bytes).unwrap();
        bytes
    }
}

#[test]
fn unresolved_git_command_fences_upward_discovery_at_cwd_parent() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let plain = root.join("plain");
    std::fs::create_dir(&plain).unwrap();
    let trust = GitPinTrust::Namespace;
    let pins = GitPins::resolve(&plain, trust).unwrap();
    assert!(!pins.is_repository());
    let mut cmd = git_command_for(&pins, trust);
    let envs: Vec<_> = cmd.get_envs().collect();
    assert!(
        envs.contains(&(
            OsStr::new("GIT_CEILING_DIRECTORIES"),
            Some(root.as_os_str())
        )),
        "unresolved command must fence discovery at the cwd's parent: {envs:?}"
    );

    // Plant an enclosing repository after resolution: the ceiling keeps the
    // unpinned command from discovering upward into it.
    let init = Command::new("git")
        .current_dir(&root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(init.success());
    let out = cmd
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "fenced unresolved command must not discover the enclosing repository: {out:?}"
    );

    // A parent path with ':' cannot be spelled in GIT_CEILING_DIRECTORIES, so
    // no truncated ceiling is set.
    let colon_dir = tempfile::tempdir().unwrap();
    let colon_parent = colon_dir.path().canonicalize().unwrap().join("has:colon");
    let nested = colon_parent.join("plain");
    std::fs::create_dir_all(&nested).unwrap();
    let pins = GitPins::resolve(&nested, trust).unwrap();
    assert!(!pins.is_repository());
    let cmd = git_command_for(&pins, trust);
    assert!(
        !cmd.get_envs()
            .any(|(key, _)| key == OsStr::new("GIT_CEILING_DIRECTORIES")),
        "a colon path must not set a truncated ceiling"
    );
}

fn armed_pins(repo: &Path) -> GitPins {
    let mut pins = GitPins::resolve(repo, GitPinTrust::Namespace).unwrap();
    pins.arm_direction().unwrap();
    pins
}

fn test_git(at: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(at)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        at.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn test_commit(at: &Path, message: &str) {
    test_git(
        at,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ],
    );
}

/// Commission 1088b17 item 1: the arm-time direction manifest closes the
/// whole class at close. Any non-volatile entry under the pinned git dir
/// added, removed, retyped, changed in bytes or retargeted as a symlink
/// refuses with a typed `DirectionChanged` naming that path; restoring it
/// closes clean again.
#[test]
fn direction_manifest_refuses_added_removed_retyped_changed_and_symlink_entries() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();

    // Added non-volatile entry.
    let hook = git.join("hooks/extra-hook");
    std::fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: hook.clone() })
    );
    std::fs::remove_file(&hook).unwrap();
    pins.verify_entry().unwrap();

    // An allow-listed basename inside `hooks/` or an unlisted file in
    // `info/` still counts; only `info/refs` itself is ordinary gc output.
    for path in [git.join("info/other"), git.join("hooks/HEAD")] {
        std::fs::write(&path, "x\n").unwrap();
        assert_eq!(
            pins.verify_entry(),
            Err(GitPinError::DirectionChanged { path: path.clone() })
        );
        std::fs::remove_file(&path).unwrap();
        pins.verify_entry().unwrap();
    }

    // Changed bytes in `config`.
    let config = git.join("config");
    let original = std::fs::read(&config).unwrap();
    let mut changed = original.clone();
    changed.extend_from_slice(b"\n[core]\n\teditor = /bin/false\n");
    std::fs::write(&config, &changed).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config.clone()
        })
    );
    std::fs::write(&config, &original).unwrap();
    pins.verify_entry().unwrap();

    // Removed entry recorded at arm.
    let attributes = git.join("info/attributes");
    std::fs::write(&attributes, "* -diff\n").unwrap();
    let pins = armed_pins(&repo);
    std::fs::remove_file(&attributes).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: attributes.clone()
        })
    );
    std::fs::write(&attributes, "* -diff\n").unwrap();
    pins.verify_entry().unwrap();

    // Retyped entry (regular file -> directory).
    let extra = git.join("info/extra");
    std::fs::write(&extra, "x\n").unwrap();
    let pins = armed_pins(&repo);
    std::fs::remove_file(&extra).unwrap();
    std::fs::create_dir(&extra).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: extra.clone()
        })
    );
    std::fs::remove_dir(&extra).unwrap();
    std::fs::write(&extra, "x\n").unwrap();
    pins.verify_entry().unwrap();

    // Symlink target retargeted.
    let link = git.join("info/link");
    symlink("target-a", &link).unwrap();
    let pins = armed_pins(&repo);
    std::fs::remove_file(&link).unwrap();
    symlink("target-b", &link).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: link.clone() })
    );
    std::fs::remove_file(&link).unwrap();
    symlink("target-a", &link).unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b17 item 1: ordinary Git worktree writes (`add`, `commit`,
/// `reset`, `stash`, `checkout`) touch only the allow-listed volatile paths
/// and leave the direction manifest clean.
#[test]
fn direction_manifest_allows_ordinary_git_worktree_writes() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    std::fs::write(repo.join(".gitignore"), "ignored/\n").unwrap();
    std::fs::create_dir_all(repo.join("ignored")).unwrap();
    std::fs::write(repo.join("ignored/file"), "build\n").unwrap();
    let pins = armed_pins(&repo);
    let run = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    std::fs::write(repo.join("tracked.txt"), "changed\n").unwrap();
    run(&["add", "tracked.txt"]);
    run(&["commit", "-qm", "next"]);
    pins.verify_entry().unwrap();
    run(&["reset", "--hard", "HEAD~1"]);
    pins.verify_entry().unwrap();
    std::fs::write(repo.join("tracked.txt"), "stash me\n").unwrap();
    run(&["stash", "push", "-q"]);
    pins.verify_entry().unwrap();
    run(&["checkout", "-q", "-b", "side"]);
    pins.verify_entry().unwrap();
    run(&["checkout", "-q", "-"]);
    pins.verify_entry().unwrap();
}

/// Commission 1088b17 item 1: a direction manifest over its stated cap
/// refuses with a typed `DirectionManifestTooLarge` naming the entry and the
/// cap, both at arm and at close.
#[test]
fn direction_manifest_refuses_an_entry_count_over_its_cap() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let pins = armed_pins(&repo);
    let flood = git.join("info/flood");
    std::fs::create_dir(&flood).unwrap();
    for index in 0..520 {
        std::fs::write(flood.join(format!("entry-{index}")), "x\n").unwrap();
    }
    assert!(matches!(
        pins.verify_entry(),
        Err(GitPinError::DirectionManifestTooLarge { limit: 512, path })
            if path.starts_with(&flood)
    ));
    // Ordinary readers resolve the pin without walking the manifest; only an
    // arm records it.
    let bystander = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    let read = git_command_for(&bystander, GitPinTrust::Namespace)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(
        read.status.success(),
        "a reader pin resolved while the manifest is over its cap still runs Git: {:?}",
        read.stderr
    );
    let mut arm = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    assert!(matches!(
        arm.arm_direction(),
        Err(GitPinError::DirectionManifestTooLarge { limit: 512, path })
            if path.starts_with(&flood)
    ));
}

/// Commission 1088b17 item 2: a `.git` entry planted between the operated
/// directory and the pinned toplevel refuses at close naming that entry, for
/// the operated directory itself and for an intermediate directory.
#[test]
fn verify_entry_refuses_nearer_dot_git_between_operated_directory_and_toplevel() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let root = std::fs::canonicalize(&repo).unwrap();
    let work = root.join("pkg/work");
    std::fs::create_dir_all(&work).unwrap();
    let pins = GitPins::resolve(&work, GitPinTrust::Namespace).unwrap();
    pins.verify_entry().unwrap();

    let nearer = work.join(".git");
    std::fs::create_dir(&nearer).unwrap();
    std::fs::write(nearer.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::NearerGit {
            path: nearer.clone()
        })
    );
    std::fs::remove_dir_all(&nearer).unwrap();
    pins.verify_entry().unwrap();

    let parent_entry = root.join("pkg/.git");
    std::fs::create_dir(&parent_entry).unwrap();
    std::fs::write(parent_entry.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::NearerGit {
            path: parent_entry.clone()
        })
    );
    std::fs::remove_dir_all(&parent_entry).unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b17 item 1 / returned verify: a directory entry that
/// vanishes between the directory listing and its metadata read — Git's
/// transient `*.lock` while another process refreshes the index — is skipped
/// instead of failing the observation; an entry whose metadata cannot be read
/// for another reason still refuses with the typed I/O error.
#[test]
fn direction_manifest_skips_a_vanished_entry_and_refuses_an_unreadable_one() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let vanished = git.join("info/vanished");
    std::fs::write(&vanished, "gone\n").unwrap();
    let read_meta = |path: &std::path::Path| -> std::io::Result<std::fs::Metadata> {
        if path == vanished {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        }
        std::fs::symlink_metadata(path)
    };
    let manifest = super::direction::DirectionManifest::observe_with(&[&git], &read_meta).unwrap();
    std::fs::remove_file(&vanished).unwrap();
    manifest.verify().unwrap();

    let unreadable = git.join("info/unreadable");
    std::fs::write(&unreadable, "denied\n").unwrap();
    let denied = |path: &std::path::Path| -> std::io::Result<std::fs::Metadata> {
        if path == unreadable {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        std::fs::symlink_metadata(path)
    };
    assert!(matches!(
        super::direction::DirectionManifest::observe_with(&[&git], &denied),
        Err(GitPinError::Io {
            path,
            kind: std::io::ErrorKind::PermissionDenied,
            ..
        }) if path.as_path() == unreadable
    ));
}

/// Commission 1088b18 item 2: a module git directory under `modules/**` is
/// found by holding `HEAD` and `config`, not by depth, so a slashed submodule
/// name (`vendor/lib`) has its own objects, refs, logs, index and HEAD
/// allow-listed like the top level. An ordinary commit inside it closes clean.
#[test]
fn direction_manifest_allows_a_slashed_submodule_name_module_dir() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("source");
    std::fs::create_dir(&source).unwrap();
    test_git(&source, &["init", "-q"]);
    std::fs::write(source.join("f1"), "sub\n").unwrap();
    test_git(&source, &["add", "f1"]);
    test_commit(&source, "base");
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    test_git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "base\n").unwrap();
    test_git(&repo, &["add", "README"]);
    test_commit(&repo, "base");
    test_git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "-q",
            "add",
            source.to_str().unwrap(),
            "vendor/lib",
        ],
    );
    test_commit(&repo, "submodule");
    let module_dir = repo.join(".git/modules/vendor/lib");
    assert!(module_dir.join("HEAD").is_file());
    assert!(module_dir.join("config").is_file());
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();

    // An ordinary commit in the slashed-name submodule writes its index, HEAD,
    // refs, logs and objects; the module's own volatile paths are allow-listed.
    let submodule = repo.join("vendor/lib");
    std::fs::write(submodule.join("f1"), "changed\n").unwrap();
    test_git(&submodule, &["add", "f1"]);
    test_commit(&submodule, "next");
    test_git(&submodule, &["status", "--porcelain"]);
    pins.verify_entry().unwrap();
}

/// Commission 1088b18 item 2: a symlinked direction entry records its
/// target's identity and digest as well as its link bytes, so a write
/// through the link (the git-new-workdir / dotfile-managed config layout) is
/// seen at close, without following for an open that could block.
#[test]
fn direction_manifest_records_a_symlink_target_identity_and_digest() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let external = dir.path().canonicalize().unwrap().join("external-config");
    std::fs::write(&external, "[core]\n\tbare = false\n").unwrap();
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    std::fs::remove_file(git.join("config")).unwrap();
    symlink(&external, git.join("config")).unwrap();
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();

    let mut changed = std::fs::read(&external).unwrap();
    changed.extend_from_slice(b"[fixture]\n\tobservation = inert\n");
    std::fs::write(&external, &changed).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: external.clone()
        })
    );
    std::fs::write(&external, b"[core]\n\tbare = false\n").unwrap();
    pins.verify_entry().unwrap();

    // Replacing the target with a new inode of the same bytes closes clean.
    let aside = dir.path().join("aside-config");
    std::fs::rename(&external, &aside).unwrap();
    std::fs::write(&external, b"[core]\n\tbare = false\n").unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b18 item 2: the executable bit of a regular direction
/// file is recorded, so making an existing hook executable is a change.
#[test]
fn direction_manifest_records_the_executable_bit_of_a_hook() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let hook = git.join("hooks/post-checkout");
    std::fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o644)).unwrap();
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: hook })
    );
}

/// Commission 1088b18 item 2: the walk bounds bytes per file and in total
/// before hashing, so a sparse huge file refuses typed instead of reading a
/// terabyte, and a FIFO at a direction path is recorded without blocking.
#[test]
fn direction_manifest_bounds_file_and_total_bytes_and_never_blocks_on_a_fifo() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let huge = git.join("info/huge");
    let file = std::fs::File::create(&huge).unwrap();
    file.set_len(super::direction::DIRECTION_FILE_BYTE_LIMIT + 1)
        .unwrap();
    drop(file);
    let mut pins = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    assert!(matches!(
        pins.arm_direction(),
        Err(GitPinError::DirectionEntryTooLarge { path, limit })
            if path == huge && limit == super::direction::DIRECTION_FILE_BYTE_LIMIT as usize
    ));
    std::fs::remove_file(&huge).unwrap();

    // Total bytes: each file fits the per-file cap, but the sum exceeds it.
    let chunk = 1024 * 1024;
    let count = (super::direction::DIRECTION_TOTAL_BYTE_LIMIT / chunk) as usize + 1;
    let total_dir = git.join("info/total");
    std::fs::create_dir(&total_dir).unwrap();
    for index in 0..count {
        let path = total_dir.join(format!("part-{index}"));
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(chunk).unwrap();
    }
    let mut pins = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    assert!(matches!(
        pins.arm_direction(),
        Err(GitPinError::DirectionManifestBytesTooLarge { limit, .. })
            if limit == super::direction::DIRECTION_TOTAL_BYTE_LIMIT as usize
    ));
    std::fs::remove_dir_all(&total_dir).unwrap();

    // A FIFO at a direction path is recorded as special, never opened.
    let fifo = git.join("info/fifo");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();
}

/// Commission 1088b18 item 4: the allow-list skips only files by the listed
/// names/prefixes/`.lock` suffix and directories explicitly named; a
/// directory called `evil.lock` or `MERGE_dir` is direction-bearing.
#[test]
fn direction_manifest_does_not_skip_directories_named_like_volatile_files() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let pins = armed_pins(&repo);
    for dirname in ["evil.lock", "MERGE_dir", "REBASE_dir"] {
        let path = git.join(dirname);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("config"), "[fixture]\n\tobservation = inert\n").unwrap();
        assert!(
            matches!(
                pins.verify_entry(),
                Err(GitPinError::DirectionChanged { path: changed }) if changed == path || changed.starts_with(&path)
            ),
            "directory {dirname} must not be skipped as a volatile file name"
        );
        std::fs::remove_dir_all(&path).unwrap();
        pins.verify_entry().unwrap();
    }
    // An allow-listed lock file and pseudoref file stay allowed.
    for name in ["index.lock", "FETCH_HEAD", "MERGE_HEAD", "REBASE_HEAD"] {
        std::fs::write(git.join(name), "x\n").unwrap();
    }
    std::fs::write(git.join("BISECT_LOG"), "x\n").unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b18 item 4: ordinary operator Git writes beyond the
/// original allow-list (`git fetch`, `git worktree add`, cherry-pick/revert/
/// squash/bisect state) do not trip the direction manifest. A new linked
/// worktree whose commondir and gitdir point back into this repository is
/// allowed; a tampered one refuses naming the changed file.
#[test]
fn direction_manifest_allows_ordinary_fetch_worktree_and_in_progress_writes() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let pins = armed_pins(&repo);
    for name in [
        "FETCH_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "SQUASH_MSG",
        "BISECT_LOG",
        "BISECT_START",
    ] {
        std::fs::write(git.join(name), "x\n").unwrap();
        pins.verify_entry().unwrap();
    }
    let linked = dir.path().join("linked");
    let added = Command::new("git")
        .current_dir(&repo)
        .args(["worktree", "add", "-q", "--detach"])
        .arg(&linked)
        .status()
        .unwrap();
    assert!(added.success());
    pins.verify_entry().unwrap();

    // A new worktree admin dir with a commondir that does not point back is
    // a direction change. The arm met no `worktrees/`, so that new parent is
    // the first addition (clarify Q147).
    let second = dir.path().join("second");
    let added = Command::new("git")
        .current_dir(&repo)
        .args(["worktree", "add", "-q", "--detach"])
        .arg(&second)
        .status()
        .unwrap();
    assert!(added.success());
    let admin = git.join("worktrees/second");
    std::fs::write(admin.join("commondir"), "evil\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: git.join("worktrees")
        })
    );
}

/// Commission 1088b18 item 1: a nested `.git` entry added, re-pointed or
/// changed in the worktree refuses at close naming its path.
#[test]
fn direction_manifest_refuses_new_and_changed_nested_git_entries() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let root = std::fs::canonicalize(&repo).unwrap();
    let pins = armed_pins(&repo);
    let nested = root.join("sub");
    std::fs::create_dir(&nested).unwrap();
    let init = Command::new("git")
        .current_dir(&nested)
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(init.success());
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: nested.join(".git")
        })
    );
    let mut pins = GitPins::resolve(&repo, GitPinTrust::Namespace).unwrap();
    pins.arm_direction().unwrap();
    pins.verify_entry().unwrap();
    std::fs::write(
        nested.join(".git/config"),
        "[fixture]\n\tobservation = inert\n",
    )
    .unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: nested.join(".git/config")
        })
    );
}

/// Commission 1088b18 item 1: an index that gains a gitlink to an existing
/// nested repository (whose `.git` entry was already recorded at arm) refuses
/// at close naming the gitlink path.
#[test]
fn direction_manifest_refuses_a_new_gitlink_in_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let root = std::fs::canonicalize(&repo).unwrap();
    let nested = root.join("sub");
    std::fs::create_dir(&nested).unwrap();
    let run = |at: &Path, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(at)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&nested, &["init", "-q"]);
    std::fs::write(nested.join("g"), "x\n").unwrap();
    run(&nested, &["add", "g"]);
    run(
        &nested,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "sub",
        ],
    );
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();
    run(&repo, &["add", "sub"]);
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: nested })
    );
}

/// Commission 1088b19 item 1: a nested `.git` that is a symlink to a
/// separate git dir inside the worktree is followed the way Git does. The
/// resolved git dir is walked as an administrative directory, so a change
/// to its `config` refuses naming that path, and re-pointing the link
/// refuses naming the link.
#[test]
fn direction_manifest_follows_a_symlinked_nested_git_and_its_config() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    test_git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "base\n").unwrap();
    test_git(&repo, &["add", "README"]);
    test_commit(&repo, "base");
    let separate = repo.join(".libgit");
    test_git(
        &repo,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            separate.to_str().unwrap(),
            "lib",
        ],
    );
    std::fs::write(repo.join("lib/f1"), "sub\n").unwrap();
    test_git(&repo.join("lib"), &["add", "f1"]);
    test_commit(&repo.join("lib"), "sub base");
    std::fs::remove_file(repo.join("lib/.git")).unwrap();
    symlink("../.libgit", repo.join("lib/.git")).unwrap();
    test_git(&repo, &["-c", "protocol.file.allow=always", "add", "lib"]);
    test_commit(&repo, "add gitlink");
    std::fs::write(repo.join(".gitignore"), ".libgit/\n").unwrap();
    test_git(&repo, &["add", ".gitignore"]);
    test_commit(&repo, "ignore separate git dir");
    let root = std::fs::canonicalize(&repo).unwrap();
    let pins = armed_pins(&root);
    pins.verify_entry().unwrap();

    let config = root.join(".libgit/config");
    let original = std::fs::read(&config).unwrap();
    let mut changed = original.clone();
    changed.extend_from_slice(b"\n[fixture]\n\tobservation = inert\n");
    std::fs::write(&config, changed).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config.clone()
        })
    );
    std::fs::write(&config, original).unwrap();
    pins.verify_entry().unwrap();

    // Re-pointing the nested `.git` symlink is a change naming the link:
    // another spelling of the same target leaves every resolved entry intact
    // and changes only the link bytes.
    std::fs::remove_file(root.join("lib/.git")).unwrap();
    symlink(".//../.libgit", root.join("lib/.git")).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: root.join("lib/.git")
        })
    );
}

/// Commission 1088b19 item 1: a nested gitfile that names an admin dir
/// whose `commondir` is an in-worktree bare repository has that common
/// directory walked as an administrative directory too. Writing its
/// `config` refuses naming the common directory's path.
#[test]
fn direction_manifest_follows_a_nested_commondir_into_a_bare_repository() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("source");
    std::fs::create_dir(&source).unwrap();
    test_git(&source, &["init", "-q"]);
    std::fs::write(source.join("f1"), "sub\n").unwrap();
    test_git(&source, &["add", "f1"]);
    test_commit(&source, "base");
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    test_git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "base\n").unwrap();
    test_git(&repo, &["add", "README"]);
    test_commit(&repo, "base");
    test_git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "-q",
            "add",
            source.to_str().unwrap(),
            "lib",
        ],
    );
    test_commit(&repo, "submodule");
    let mirror = repo.join("mirror.git");
    test_git(&repo, &["init", "-q", "--bare", mirror.to_str().unwrap()]);
    for sub in ["info", "hooks"] {
        std::fs::create_dir_all(mirror.join(sub)).unwrap();
    }
    let admin = repo.join(".git/modules/lib");
    std::fs::write(admin.join("commondir"), "../../../mirror.git\n").unwrap();
    std::fs::write(repo.join(".gitignore"), "mirror.git/\n").unwrap();
    test_git(&repo, &["add", ".gitignore"]);
    test_commit(&repo, "ignore mirror");
    let root = std::fs::canonicalize(&repo).unwrap();
    let pins = armed_pins(&root);
    pins.verify_entry().unwrap();

    let config = root.join("mirror.git/config");
    let original = std::fs::read(&config).unwrap();
    let mut changed = original.clone();
    changed.extend_from_slice(b"\n[fixture]\n\tobservation = inert\n");
    std::fs::write(&config, changed).unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config.clone()
        })
    );
    std::fs::write(&config, original).unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b19 item 1 same family: a symlinked direction entry whose
/// target is a directory is walked with its in-place scope, so a new
/// executable hook in a shared hooks directory refuses naming the path.
#[test]
fn direction_manifest_walks_a_symlinked_directory_entry_target() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let root = std::fs::canonicalize(&repo).unwrap();
    let shared = dir.path().canonicalize().unwrap().join("shared-hooks");
    std::fs::create_dir(&shared).unwrap();
    let hooks = root.join(".git/hooks");
    std::fs::remove_dir_all(&hooks).unwrap();
    symlink(&shared, &hooks).unwrap();
    let pins = armed_pins(&root);
    pins.verify_entry().unwrap();

    let hook = shared.join("post-checkout");
    std::fs::write(&hook, "#!/bin/sh\nexit 0\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: hook.clone() })
    );
    std::fs::remove_file(&hook).unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b19 item 2(b): one LFS object larger than the per-file cap
/// under `.git/lfs/objects/**` does not refuse the manifest, and
/// `.git/lfs/tmp/**` is allowed too; any other file under `lfs/` remains
/// direction-bearing.
#[test]
fn direction_manifest_allows_lfs_objects_and_tmp_but_keeps_other_lfs_files() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let lfs_object = git.join("lfs/objects/ab/cd/abcd0123");
    std::fs::create_dir_all(lfs_object.parent().unwrap()).unwrap();
    let file = std::fs::File::create(&lfs_object).unwrap();
    file.set_len(2 * 1024 * 1024).unwrap();
    drop(file);
    let tmp = git.join("lfs/tmp/upload");
    std::fs::create_dir_all(tmp.parent().unwrap()).unwrap();
    std::fs::write(&tmp, "partial").unwrap();
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();

    // A different LFS object appearing is ordinary content-addressed work.
    let later = git.join("lfs/objects/ef/01/later");
    std::fs::create_dir_all(later.parent().unwrap()).unwrap();
    std::fs::write(&later, "object").unwrap();
    pins.verify_entry().unwrap();

    // Any other file under `lfs/` is recorded and its change refuses.
    let extra = git.join("lfs/extra");
    std::fs::write(&extra, "one\n").unwrap();
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();
    std::fs::write(&extra, "two\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged { path: extra })
    );
}

/// Commission 1088b19 item 2(b): the entry and byte caps are per git
/// directory, so a repository with 24 initialized submodules (each module
/// directory carrying its own ordinary tens of entries) arms and closes
/// clean, while one module directory over its own cap still refuses naming a
/// path inside it.
#[test]
fn direction_manifest_budgets_entries_and_bytes_per_git_directory() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    for index in 0..24 {
        let module = git.join(format!("modules/m{index}"));
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(module.join("config"), "[core]\n\tbare = false\n").unwrap();
        let hooks = module.join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        for sample in 0..20 {
            std::fs::write(hooks.join(format!("sample-{sample}")), "#!/bin/sh\n").unwrap();
        }
    }
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();

    let flood = git.join("modules/m0/info/flood");
    std::fs::create_dir_all(&flood).unwrap();
    for index in 0..520 {
        std::fs::write(flood.join(format!("entry-{index}")), "x\n").unwrap();
    }
    assert!(matches!(
        pins.verify_entry(),
        Err(GitPinError::DirectionManifestTooLarge { limit: 512, path })
            if path.starts_with(&flood)
    ));
}

/// Commission 1088b19 item 4: `git gc` writes `.git/info/refs`, `gc.pid` and
/// `gc.log`; those are ordinary Git output and do not trip the direction
/// manifest, while a change under `info/` other than `refs` still does.
#[test]
fn direction_manifest_allows_gc_info_refs_and_gc_state_files() {
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let git = std::fs::canonicalize(&repo).unwrap().join(".git");
    let pins = armed_pins(&repo);
    for name in ["gc.pid", "gc.log"] {
        std::fs::write(git.join(name), "gc\n").unwrap();
    }
    std::fs::create_dir_all(git.join("info")).unwrap();
    std::fs::write(git.join("info/refs"), "refs\n").unwrap();
    pins.verify_entry().unwrap();
}

/// Commission 1088b19 item 4: a commit inside an initialized submodule is
/// ordinary work, and bumping that existing submodule's gitlink object id in
/// the superproject does not change which configuration or program Git runs,
/// so it closes clean. A new gitlink path still refuses.
#[test]
fn direction_manifest_allows_a_gitlink_bump_for_an_unchanged_submodule() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("source");
    std::fs::create_dir(&source).unwrap();
    test_git(&source, &["init", "-q"]);
    std::fs::write(source.join("f1"), "sub\n").unwrap();
    test_git(&source, &["add", "f1"]);
    test_commit(&source, "base");
    let repo = root.join("repo");
    std::fs::create_dir(&repo).unwrap();
    test_git(&repo, &["init", "-q"]);
    std::fs::write(repo.join("README"), "base\n").unwrap();
    test_git(&repo, &["add", "README"]);
    test_commit(&repo, "base");
    test_git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "-q",
            "add",
            source.to_str().unwrap(),
            "lib",
        ],
    );
    test_commit(&repo, "submodule");
    let pins = armed_pins(&repo);
    pins.verify_entry().unwrap();

    let submodule = repo.join("lib");
    std::fs::write(submodule.join("f1"), "next\n").unwrap();
    test_git(&submodule, &["add", "f1"]);
    test_commit(&submodule, "next");
    pins.verify_entry().unwrap();
    test_git(&repo, &["add", "lib"]);
    test_commit(&repo, "bump lib");
    pins.verify_entry().unwrap();
}

/// Commission 1088b19 item 1: the nested `.git` resolver and stage parser
/// handle the edge layouts Git can name: missing, empty, relative, absolute,
/// dangling, non-directory and looping `commondir` files, malformed and
/// dangling nested gitfiles, special entries, and malformed `ls-files`
/// records.
#[test]
fn nested_git_resolver_and_stage_parser_handle_edge_layouts() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = root.join("gitdir");
    std::fs::create_dir(&git).unwrap();
    assert_eq!(
        super::index::resolve_commondir(&git).unwrap(),
        git,
        "no commondir resolves to the git dir itself"
    );
    std::fs::write(git.join("commondir"), "\n").unwrap();
    assert_eq!(super::index::resolve_commondir(&git).unwrap(), git);
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(git.join("commondir"), format!("{}\r\n", target.display())).unwrap();
    assert_eq!(
        super::index::resolve_commondir(&git).unwrap(),
        target.canonicalize().unwrap()
    );
    std::fs::write(git.join("commondir"), "missing\n").unwrap();
    assert_eq!(super::index::resolve_commondir(&git).unwrap(), git);
    let plain = git.join("plain-file");
    std::fs::write(&plain, "x\n").unwrap();
    std::fs::write(git.join("commondir"), "plain-file\n").unwrap();
    assert_eq!(super::index::resolve_commondir(&git).unwrap(), git);
    std::fs::remove_file(git.join("commondir")).unwrap();
    symlink("loop", git.join("loop")).unwrap();
    std::fs::write(git.join("commondir"), "loop\n").unwrap();
    assert!(matches!(
        super::index::resolve_commondir(&git),
        Err(GitPinError::Io { .. })
    ));
    std::fs::remove_file(git.join("commondir")).unwrap();
    symlink("commondir", git.join("commondir")).unwrap();
    assert!(matches!(
        super::index::resolve_commondir(&git),
        Err(GitPinError::Io { path, .. }) if path.as_path() == git.canonicalize().unwrap().join("commondir")
    ));
    std::fs::remove_file(git.join("commondir")).unwrap();
    let fifo = git.join("commondir");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    assert_eq!(super::index::resolve_commondir(&git).unwrap(), git);

    assert_eq!(
        super::index::resolve_nested_git(&root.join("gone")).unwrap(),
        None
    );
    let dangling = root.join("dangling");
    symlink("dangling", &dangling).unwrap();
    assert!(matches!(
        super::index::resolve_nested_git(&dangling),
        Err(GitPinError::Io { .. })
    ));
    let special = root.join("fifo-entry");
    assert!(Command::new("mkfifo")
        .arg(&special)
        .status()
        .unwrap()
        .success());
    assert_eq!(super::index::resolve_nested_git(&special).unwrap(), None);
}

/// Commission 1088b19 item 1: gitfile and stage-parser edges of the nested
/// resolver: malformed, missing, non-directory, looping and oversized
/// gitfiles, the git-dir predicate, and malformed `ls-files` records.
#[test]
fn nested_git_resolver_and_stage_parser_handle_gitfile_and_stage_edges() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = root.join("gitdir");
    std::fs::create_dir(&git).unwrap();
    symlink("loop", git.join("loop")).unwrap();
    let entry = root.join("entry");
    std::fs::create_dir(&entry).unwrap();
    let gitfile = entry.join(".git");
    std::fs::write(&gitfile, "not a gitfile\n").unwrap();
    assert_eq!(super::index::resolve_nested_git(&gitfile).unwrap(), None);
    std::fs::write(&gitfile, "gitdir: ./missing\n").unwrap();
    assert_eq!(super::index::resolve_nested_git(&gitfile).unwrap(), None);
    let plain_target = root.join("plain-target");
    std::fs::write(&plain_target, "x\n").unwrap();
    std::fs::write(&gitfile, "gitdir: ../plain-target\n").unwrap();
    assert_eq!(super::index::resolve_nested_git(&gitfile).unwrap(), None);
    std::fs::write(&gitfile, "gitdir: ../gitdir/loop\n").unwrap();
    assert!(matches!(
        super::index::resolve_nested_git(&gitfile),
        Err(GitPinError::Io { .. })
    ));
    let huge = std::fs::File::create(&gitfile).unwrap();
    huge.set_len(super::direction::DIRECTION_FILE_BYTE_LIMIT + 1)
        .unwrap();
    drop(huge);
    assert_eq!(super::index::resolve_nested_git(&gitfile).unwrap(), None);
    std::fs::write(&gitfile, "gitdir: ../gitdir\n").unwrap();
    let resolved = super::index::resolve_nested_git(&gitfile).unwrap().unwrap();
    assert_eq!(resolved.git_dir, git.canonicalize().unwrap());

    for record in [
        b"no-tab\0".as_slice(),
        b"160000\tpath\0",
        b"100644 oid 0\t\0",
    ] {
        assert_eq!(
            IndexStage::parse(record),
            Err(AnswerShape::IncompleteRecord)
        );
    }
    let stage =
        IndexStage::parse(format!("100644 {} 0\tdir/file\0", "a".repeat(40)).as_bytes()).unwrap();
    assert!(stage.gitlinks.is_empty());
    assert!(stage.tracked.contains(b"dir".as_slice()));
}

/// Refuse the invalid entries by location at arm. Multiple gitfiles
/// naming a usable directory still share one observation of its config.
#[test]
fn direction_manifest_covers_nested_gitfile_and_symlink_edges() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let repo = crate::git_signed_fixture::base_repo(dir.path());
    let root = std::fs::canonicalize(&repo).unwrap();
    let malformed = root.join("malformed");
    std::fs::create_dir(&malformed).unwrap();
    std::fs::write(malformed.join(".git"), "not a gitfile\n").unwrap();
    let dangling = root.join("dangling");
    std::fs::create_dir(&dangling).unwrap();
    std::fs::write(dangling.join(".git"), "gitdir: ./missing\n").unwrap();
    let non_dir = root.join("non-dir");
    std::fs::create_dir(&non_dir).unwrap();
    std::fs::write(non_dir.join("plain"), "x\n").unwrap();
    std::fs::write(non_dir.join(".git"), "gitdir: ./plain\n").unwrap();
    let fifo = root.join("special");
    std::fs::create_dir(&fifo).unwrap();
    assert!(Command::new("mkfifo")
        .arg(fifo.join(".git"))
        .status()
        .unwrap()
        .success());
    let shared = root.join("shared-git");
    std::fs::create_dir_all(shared.join("info")).unwrap();
    std::fs::create_dir_all(shared.join("objects")).unwrap();
    std::fs::create_dir_all(shared.join("refs")).unwrap();
    std::fs::write(shared.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(
        shared.join("config"),
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n",
    )
    .unwrap();
    std::fs::write(root.join(".gitignore"), "shared-git/\n").unwrap();
    test_git(&root, &["add", ".gitignore"]);
    test_commit(&root, "ignore shared git dir");
    for name in ["a", "b"] {
        let entry = root.join(name);
        std::fs::create_dir(&entry).unwrap();
        std::fs::write(entry.join(".git"), "gitdir: ../shared-git\n").unwrap();
    }
    let to_root = root.join("to-root");
    std::fs::create_dir(&to_root).unwrap();
    symlink("..", to_root.join(".git")).unwrap();
    for parent in [&dangling, &malformed, &non_dir, &fifo, &to_root] {
        let marker = parent.join(".git");
        let mut pins = GitPins::resolve(&root, GitPinTrust::Namespace).unwrap();
        assert_eq!(
            pins.arm_direction(),
            Err(GitPinError::Arm(ArmRefusal::InvalidNestedEntry {
                path: CanonicalPath::of(&marker).unwrap(),
            }))
        );
        std::fs::remove_file(marker).unwrap();
    }
    let pins = armed_pins(&root);
    pins.verify_entry().unwrap();

    let config = shared.join("config");
    let original = std::fs::read(&config).unwrap();
    std::fs::write(&config, b"[fixture]\n\tobservation = inert\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: config.clone()
        })
    );
    std::fs::write(&config, original).unwrap();
    pins.verify_entry().unwrap();

    // A malformed gitfile created after arm is a close change.
    std::fs::write(malformed.join(".git"), "changed\n").unwrap();
    assert_eq!(
        pins.verify_entry(),
        Err(GitPinError::DirectionChanged {
            path: malformed.join(".git")
        })
    );
}

/// Commission 1088b19 item 3 coverage: the pin entry points exercised across
/// the lane's public surface bind their refusals: trust conversion, explicit
/// bare resolution, `with_cwd`, unarmed unresolved pins, `expected_git_dirs`
/// on a malformed gitfile and a FIFO `.git`, and `refuse_primary_commondir`
/// on missing, FIFO and malformed-gitfile entries.
#[test]
fn pins_public_entry_points_cover_bare_expected_dirs_and_commondir_refusals() {
    assert_eq!(
        GitPinTrust::from(crate::hands::HandsBoundary::Namespace),
        GitPinTrust::Namespace
    );
    assert_eq!(
        GitPinTrust::from(crate::hands::HandsBoundary::Container),
        GitPinTrust::Container
    );
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let root = root.as_path();

    // A bare repository resolves explicitly; a non-bare repository or a path
    // inside the bare repository does not.
    let bare = root.join("bare.git");
    std::fs::create_dir(&bare).unwrap();
    test_git(&bare, &["init", "-q", "--bare"]);
    let resolved = GitPins::resolve_explicit_bare(&bare, GitPinTrust::Namespace)
        .unwrap()
        .expect("the exact bare directory resolves");
    assert_eq!(
        resolved.git_dir(),
        Some(bare.canonicalize().unwrap().as_path())
    );
    let non_bare = crate::git_signed_fixture::base_repo(root);
    assert_eq!(
        GitPins::resolve_explicit_bare(&non_bare, GitPinTrust::Namespace).unwrap(),
        None
    );
    let inside = bare.join("objects");
    assert_eq!(
        GitPins::resolve_explicit_bare(&inside, GitPinTrust::Namespace).unwrap(),
        None
    );
    assert_eq!(
        GitPins::resolve_explicit_bare(&root.join("missing"), GitPinTrust::Namespace).unwrap(),
        None
    );

    // An unresolved pin's arm is a no-op.
    let plain = root.join("plain");
    std::fs::create_dir(&plain).unwrap();
    let mut unresolved = GitPins::resolve(&plain, GitPinTrust::Namespace).unwrap();
    assert!(!unresolved.is_repository());
    unresolved.arm_direction().unwrap();

    // `expected_git_dirs` on the checkout, a malformed gitfile, and a FIFO.
    let (git_dir, common_dir) = super::expected_git_dirs(&non_bare).unwrap();
    assert_eq!(git_dir, non_bare.canonicalize().unwrap().join(".git"));
    assert_eq!(common_dir, git_dir);
    let malformed_root = root.join("malformed-root");
    std::fs::create_dir(&malformed_root).unwrap();
    std::fs::write(malformed_root.join(".git"), "not a gitfile\n").unwrap();
    assert!(matches!(
        super::expected_git_dirs(&malformed_root),
        Err(GitPinError::UnresolvableEntry { path, cause: EntryCause::MalformedGitfile }) if path.as_path() == malformed_root.join(".git")
    ));
    let non_dir_root = root.join("non-dir-root");
    std::fs::create_dir(&non_dir_root).unwrap();
    let target = non_dir_root.join("target");
    std::fs::write(&target, "x\n").unwrap();
    std::fs::write(non_dir_root.join(".git"), "gitdir: ./target\n").unwrap();
    assert!(matches!(
        super::expected_git_dirs(&non_dir_root),
        Err(GitPinError::UnresolvableEntry { path, cause: EntryCause::TargetNotDirectory }) if path.as_path() == non_dir_root.join(".git")
    ));
    let fifo_root = root.join("fifo-root");
    std::fs::create_dir(&fifo_root).unwrap();
    assert!(Command::new("mkfifo")
        .arg(fifo_root.join(".git"))
        .status()
        .unwrap()
        .success());
    assert!(matches!(
        super::expected_git_dirs(&fifo_root),
        Err(GitPinError::UnresolvableEntry { path, cause: EntryCause::WrongKind }) if path.as_path() == fifo_root.join(".git")
    ));

    // `refuse_primary_commondir`: missing is ok, a non-file entry is ok, a
    // malformed gitfile is ok; a directory carrying commondir refuses.
    super::refuse_primary_commondir(&root.join("absent")).unwrap();
    super::refuse_primary_commondir(&fifo_root.join(".git")).unwrap();
    super::refuse_primary_commondir(&malformed_root.join(".git")).unwrap();
    let with_common = root.join("with-common");
    std::fs::create_dir(&with_common).unwrap();
    std::fs::write(with_common.join("commondir"), "../elsewhere\n").unwrap();
    assert_eq!(
        super::refuse_primary_commondir(&with_common).unwrap_err(),
        GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&with_common.join("commondir")).unwrap()
        }
    );
}

#[test]
fn git_dirs_with_returns_none_when_common_dir_question_returns_none() {
    let result = super::git_dirs_with(|question| match question {
        "--git-dir" => Ok(Some(b"/tmp/repo/.git\n".to_vec())),
        "--git-common-dir" => Ok(None),
        other => panic!("unexpected question {other}"),
    });
    assert_eq!(result, Ok((None, None)));
}
