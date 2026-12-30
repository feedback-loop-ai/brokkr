use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brokkr_protocol::hands_data::{
    EnvAllowlist, HandsSpec, HARNESS_HOME_ENV_NAMES, PROXY_ENV_NAMES,
};

use super::*;
use crate::hands::git::{safe_directory_arg, safe_directory_value, scoped_git_command};
use crate::secret::{DENYLIST, DENYLIST_PREFIXES};

/// A container's child leads a group of its own and may leave a session of
/// its own behind, so a Git question another test asks in this process would
/// reap the one and doubt the other: a test that runs one runs it alone.
macro_rules! own_engine {
    ($test:literal) => {
        if !brokkr_protocol::process::in_its_own_engine(concat!("hands::container::tests::", $test))
        {
            return;
        }
    };
}

fn sample_engine_env() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("USER".into(), "runner".into()),
        ("HOME".into(), "/home/host-user".into()),
        ("HTTP_PROXY".into(), "http://proxy.internal:8080".into()),
        ("HTTPS_PROXY".into(), "https://proxy.internal:8443".into()),
        ("NO_PROXY".into(), "localhost,127.0.0.1".into()),
        ("http_proxy".into(), "http://lower.internal:8080".into()),
        ("https_proxy".into(), "https://lower.internal:8443".into()),
        ("no_proxy".into(), ".local".into()),
        ("CODEX_HOME".into(), "/opt/codex-home".into()),
        ("CLAUDE_CONFIG_DIR".into(), "/opt/claude-cfg".into()),
        ("GH_TOKEN".into(), "ghp_host_secret_value".into()),
        ("OPENAI_API_KEY".into(), "sk-host-secret".into()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-host-secret".into()),
        ("AWS_SECRET_ACCESS_KEY".into(), "aws-host-secret".into()),
        ("LD_PRELOAD".into(), "/tmp/evil.so".into()),
        ("BROKKR_CODEX_BIN".into(), "/tmp/spoof".into()),
    ])
}

fn build_env(
    dir: &Path,
    engine_env: &std::collections::BTreeMap<String, String>,
    allowlist: &EnvAllowlist,
    bound_secret_names: &[String],
) -> std::collections::BTreeMap<String, String> {
    container_environment(&ContainerEnvInput {
        engine_env,
        home: Path::new("/home/host-user"),
        spec: &HandsSpec::default(),
        identity: &[],
        workdir: dir,
        private_home: &dir.join("home"),
        private_tmp: &dir.join("tmp"),
        allowlist,
        bound_secret_names,
    })
}

fn work_and_session(dir: &Path) -> (PathBuf, PathBuf) {
    let work = dir.join("work");
    let session = dir.join("session");
    std::fs::create_dir_all(&work).unwrap();
    (work, session)
}

fn sealed_for_store(root: &Path, store_path: PathBuf) -> Sealed {
    let worktree = brokkr_protocol::hands_data::Source::new(root.to_path_buf(), None);
    let store = brokkr_protocol::hands_data::Store::new(store_path.clone(), store_path);
    Sealed::new(root.to_path_buf(), worktree, None, Vec::new(), Some(store))
}

#[test]
fn container_environment_scrubs_proxy_harness_homes_and_host_secrets_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let engine_env = sample_engine_env();
    let allowlist = EnvAllowlist::default();
    let env = build_env(dir.path(), &engine_env, &allowlist, &[]);
    for scrubbed in PROXY_ENV_NAMES
        .iter()
        .chain(HARNESS_HOME_ENV_NAMES.iter())
        .chain(
            [
                "GH_TOKEN",
                "OPENAI_API_KEY",
                "ANTHROPIC_API_KEY",
                "AWS_SECRET_ACCESS_KEY",
                "LD_PRELOAD",
                "BROKKR_CODEX_BIN",
            ]
            .iter(),
        )
    {
        assert!(
            !env.contains_key(*scrubbed),
            "{scrubbed} must be scrubbed by default"
        );
    }
    let git_params = env.get("GIT_CONFIG_PARAMETERS").unwrap();
    let expected_worktree = safe_directory_value(dir.path()).unwrap();
    assert!(
        git_params.contains(&format!(
            "'safe.directory'='{}'",
            expected_worktree.display()
        )),
        "{git_params}"
    );
    assert!(!git_params.contains("'safe.directory'='*'"), "{git_params}");
}

#[test]
fn container_environment_forwards_only_explicitly_opted_in_proxy_and_harness_homes() {
    let dir = tempfile::tempdir().unwrap();
    let engine_env = sample_engine_env();
    let allowlist = EnvAllowlist {
        proxy: vec!["HTTPS_PROXY".into(), "no_proxy".into()],
        harness_homes: vec!["CODEX_HOME".into()],
    };
    let env = build_env(dir.path(), &engine_env, &allowlist, &[]);
    assert_eq!(
        env.get("HTTPS_PROXY").map(String::as_str),
        Some("https://proxy.internal:8443")
    );
    assert_eq!(env.get("no_proxy").map(String::as_str), Some(".local"));
    assert_eq!(
        env.get("CODEX_HOME").map(String::as_str),
        Some("/opt/codex-home")
    );
    assert!(!env.contains_key("HTTP_PROXY"));
    assert!(!env.contains_key("CLAUDE_CONFIG_DIR"));
    assert!(!env.contains_key("GH_TOKEN"));
    assert!(!env.contains_key("OPENAI_API_KEY"));
    assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"));
}

#[test]
fn container_environment_harmonizes_with_1461_denylist_and_bound_secrets_and_value_guards() {
    for name in PROXY_ENV_NAMES.iter().chain(HARNESS_HOME_ENV_NAMES.iter()) {
        assert!(!DENYLIST.contains(name));
        assert!(!DENYLIST_PREFIXES.iter().any(|p| name.starts_with(p)));
    }
    let dir = tempfile::tempdir().unwrap();
    let mut engine_env = sample_engine_env();
    engine_env.insert("HTTP_PROXY".into(), "http://bad\nX-Inject: 1".into());
    engine_env.insert("CODEX_HOME".into(), "../escape".into());
    let allowlist = EnvAllowlist {
        proxy: vec!["HTTP_PROXY".into(), "HTTPS_PROXY".into()],
        harness_homes: vec!["CODEX_HOME".into(), "CLAUDE_CONFIG_DIR".into()],
    };
    let bound = vec!["HTTPS_PROXY".to_string()];
    let env = build_env(dir.path(), &engine_env, &allowlist, &bound);
    // Control-char proxy value refused; bound secret not forwarded from host env;
    // traversing CODEX_HOME refused; clean CLAUDE_CONFIG_DIR forwarded.
    assert!(!env.contains_key("HTTP_PROXY"));
    assert!(!env.contains_key("HTTPS_PROXY"));
    assert!(!env.contains_key("CODEX_HOME"));
    assert_eq!(
        env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
        Some("/opt/claude-cfg")
    );
}

#[test]
fn scoped_git_command_uses_exact_worktree_path_and_never_wildcard() {
    let dir = tempfile::tempdir().unwrap();
    let exact = safe_directory_value(dir.path()).unwrap();
    let arg = safe_directory_arg(dir.path()).unwrap();
    assert_eq!(arg, format!("safe.directory={}", exact.display()).as_str());
    assert_ne!(arg, "safe.directory=*");

    let cmd = scoped_git_command(dir.path());
    let args: Vec<_> = cmd.get_args().collect();
    assert_eq!(&args[args.len() - 2..], ["-c", arg.to_str().unwrap()]);

    // `seat_git_environment_for` quotes `'`, and omits `safe.directory` on NUL or non-UTF-8 paths.
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let quoted = dir.path().join("it's");
    std::fs::create_dir_all(&quoted).unwrap();
    let (k, v) = crate::hands::environment::seat_git_environment_for(&quoted);
    assert_eq!(k, "GIT_CONFIG_PARAMETERS");
    assert!(v.contains("it'\\''s"), "{v}");
    assert_eq!(
        crate::hands::environment::seat_git_environment_for(Path::new("/tmp/has\0nul")).1,
        "'commit.gpgsign'='false'"
    );
    assert_eq!(
        crate::hands::environment::seat_git_environment_for(Path::new(OsStr::from_bytes(
            b"/tmp/nonutf8-\xff"
        )))
        .1,
        "'commit.gpgsign'='false'"
    );
}

fn run_default_container(work: &Path, session: &Path, cmd: &str, timeout: Duration) -> Executed {
    execute_container(
        &HandsSpec::default(),
        work,
        session,
        &EnvAllowlist::default(),
        cmd,
        timeout,
    )
    .unwrap()
}

#[test]
fn execute_and_run_container_work_without_bwrap_under_isolated_home() {
    own_engine!("execute_and_run_container_work_without_bwrap_under_isolated_home");
    let dir = tempfile::tempdir().unwrap();
    let (work, session) = work_and_session(dir.path());
    let executed = run_default_container(
        &work,
        &session,
        "printf 'home=%s git=%s' \"$HOME\" \"$GIT_CONFIG_PARAMETERS\"",
        Duration::from_secs(10),
    );
    assert_eq!(executed.exit_code, 0);
    assert!(!executed.timed_out);
    assert!(executed.stdout.contains(&session.display().to_string()));
    assert!(executed.stdout.contains("'safe.directory'='"));
    assert!(!executed.stdout.contains("'safe.directory'='*'"));

    let code = run_container(
        &HandsSpec::default(),
        &work,
        &session,
        &EnvAllowlist::default(),
        &["/bin/sh".into(), "-c".into(), "exit 7".into()],
    )
    .unwrap();
    assert_eq!(code, 7);
}

#[test]
fn container_timeout_kills_entire_process_group_including_grandchildren() {
    own_engine!("container_timeout_kills_entire_process_group_including_grandchildren");
    let dir = tempfile::tempdir().unwrap();
    let (work, session) = work_and_session(dir.path());
    let started = std::time::Instant::now();
    // Spawn a background grandchild holding stdout/stderr open indefinitely.
    let executed = run_default_container(
        &work,
        &session,
        "sleep 60 & sleep 60",
        Duration::from_millis(200),
    );
    let elapsed = started.elapsed();
    assert!(executed.timed_out, "command must report timed_out");
    assert_eq!(executed.exit_code, 124);
    assert!(
        elapsed < Duration::from_secs(5),
        "process-group kill must reap grandchildren without hanging pipe drain (took {elapsed:?})"
    );
}

const SAFE_DIR_CHILD_REPO: &str = "BROKKR_TEST_SAFE_DIR_REPO";
const SAFE_DIR_CHILD_SIBLING: &str = "BROKKR_TEST_SAFE_DIR_SIBLING";

fn assert_foreign_owner_scoping(repo: &Path, sibling: &Path) {
    use crate::hands::{GitPinTrust, GitPins};

    let pins = GitPins::resolve(repo, GitPinTrust::Namespace).unwrap();
    assert!(
        !pins.is_repository(),
        "namespace discovery must not bypass dubious ownership"
    );
    let ns_out = crate::hands::git_command_for(&pins, GitPinTrust::Namespace)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .unwrap();
    assert!(
        !ns_out.status.success(),
        "namespace git command must refuse dubious ownership"
    );
    let ns_err = String::from_utf8_lossy(&ns_out.stderr);
    assert!(
        ns_err.contains("dubious ownership"),
        "expected dubious ownership refusal, got: {ns_err}"
    );

    let pins = GitPins::resolve(repo, GitPinTrust::Container).unwrap();
    assert!(pins.is_repository());
    let ct_out = crate::hands::git_command_for(&pins, GitPinTrust::Container)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .unwrap();
    assert!(
        ct_out.status.success(),
        "container git command must trust exact worktree: {}",
        String::from_utf8_lossy(&ct_out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&ct_out.stdout).trim(),
        repo.canonicalize().unwrap().display().to_string()
    );

    // A command pinned to `repo` never reads the sibling repository even
    // with `-C sibling`: either it refuses or it reads the pinned repo's
    // own git dir, never the sibling's.
    let sib_out = crate::hands::git_command_for(&pins, GitPinTrust::Container)
        .args([
            "-C",
            sibling.to_str().unwrap(),
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
        ])
        .output()
        .unwrap();
    if sib_out.status.success() {
        let reported = String::from_utf8_lossy(&sib_out.stdout).trim().to_string();
        assert_ne!(
            reported,
            sibling
                .join(".git")
                .canonicalize()
                .unwrap()
                .display()
                .to_string(),
            "scoped container command must NOT read sibling repository metadata"
        );
    }
}

fn spawn_foreign_owner_child(repo: &Path, sibling: &Path) {
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;

    // A wrapper `git` injects GIT_TEST_ASSUME_DIFFERENT_OWNER=1 into every
    // git process (including the pin resolver) without interpolating a path
    // into shell source; the real binary comes from a non-GIT_ variable that
    // the scrubbed environment keeps.
    let real_git = String::from_utf8(
        Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let bin_dir = tempfile::tempdir().unwrap();
    let wrapper = bin_dir.path().join("git");
    std::fs::write(
        &wrapper,
        "#!/bin/sh\nexport GIT_TEST_ASSUME_DIFFERENT_OWNER=1\nexec \"$REAL_GIT\" \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = OsString::from(bin_dir.path());
    if let Some(existing) = std::env::var_os("PATH") {
        path.push(":");
        path.push(existing);
    }
    let test_name = concat!(
        module_path!(),
        "::git_safe_directory_is_scoped_strictly_to_container_mode_under_different_owner"
    )
    .strip_prefix("brokkr_hands::")
    .unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name])
        .env("PATH", path)
        .env("REAL_GIT", real_git.trim())
        .env(SAFE_DIR_CHILD_REPO, repo)
        .env(SAFE_DIR_CHILD_SIBLING, sibling)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "foreign-owner child failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn git_safe_directory_is_scoped_strictly_to_container_mode_under_different_owner() {
    if let (Some(repo), Some(sibling)) = (
        std::env::var_os(SAFE_DIR_CHILD_REPO),
        std::env::var_os(SAFE_DIR_CHILD_SIBLING),
    ) {
        assert_foreign_owner_scoping(&PathBuf::from(repo), &PathBuf::from(sibling));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let sibling = dir.path().join("sibling");
    for path in [&repo, &sibling] {
        std::fs::create_dir_all(path).unwrap();
        let status = Command::new("git")
            .args(["init", "-q"])
            .current_dir(path)
            .status()
            .unwrap();
        assert!(status.success());
    }
    spawn_foreign_owner_child(&repo, &sibling);
}

#[test]
fn detect_outer_container_recognizes_standard_markers_and_returns_none_on_bare_metal() {
    assert_eq!(
        detect_outer_container_in(true, false, None, None, None),
        Some("docker (/.dockerenv)")
    );
    assert_eq!(
        detect_outer_container_in(false, true, None, None, None),
        Some("container (/run/.containerenv)")
    );
    assert_eq!(
        detect_outer_container_in(false, false, Some("0::/kubepods/burstable"), None, None),
        Some("container cgroup (/proc/1/cgroup)")
    );
    assert_eq!(
        detect_outer_container_in(false, false, Some("0::/"), Some("oci"), None),
        Some("container environment marker")
    );
    assert_eq!(
        detect_outer_container_in(false, false, Some("0::/"), None, Some("10.0.0.1")),
        Some("kubernetes environment marker")
    );
    assert_eq!(
        detect_outer_container_in(false, false, Some("0::/"), Some("  "), Some("")),
        None
    );
}

#[test]
fn validate_container_hands_fails_closed_for_unverified_host_binds_and_exposed_store() {
    let dir = tempfile::tempdir().unwrap();
    let empty_store_path = dir.path().join("empty.env");
    std::fs::write(&empty_store_path, "").unwrap();
    let populated_store_path = dir.path().join("populated.env");
    std::fs::write(&populated_store_path, "API_KEY=secret\n").unwrap();

    let empty_sealed = sealed_for_store(dir.path(), empty_store_path);
    let populated_sealed = sealed_for_store(dir.path(), populated_store_path.clone());
    let plain_spec = HandsSpec::default();
    let bound_spec = HandsSpec {
        network: false,
        binds: vec![brokkr_protocol::hands_data::Bind {
            path: "~/.cargo".into(),
            mode: brokkr_protocol::hands_data::BindMode::Overlay,
            mask: vec!["credentials.toml".into()],
        }],
        max_cpus: None,
        egress: None,
    };

    let net_ok_policy = ContainerHandsPolicy {
        network: NetworkIsolation::Isolated,
        ..ContainerHandsPolicy::default()
    };

    // 1. Bare metal without attestation refuses; detected container or explicit attestation admits.
    assert_eq!(
        validate_container_hands_in(
            &plain_spec,
            &empty_sealed,
            ContainerHandsPolicy::default(),
            false,
        ),
        Err(ContainerHandsError::UnverifiedHost)
    );
    validate_container_hands_in(&plain_spec, &empty_sealed, net_ok_policy, true).unwrap();
    validate_container_hands_in(
        &plain_spec,
        &empty_sealed,
        ContainerHandsPolicy {
            attest_outer_container: true,
            network: NetworkIsolation::Isolated,
            ..ContainerHandsPolicy::default()
        },
        false,
    )
    .unwrap();

    // 3. Extra binds refuse unless allow_unisolated_binds is set.
    assert_eq!(
        validate_container_hands_in(&bound_spec, &empty_sealed, net_ok_policy, true),
        Err(ContainerHandsError::UnisolatedBinds { count: 1 })
    );
    validate_container_hands_in(
        &bound_spec,
        &empty_sealed,
        ContainerHandsPolicy {
            allow_unisolated_binds: true,
            network: NetworkIsolation::Isolated,
            ..ContainerHandsPolicy::default()
        },
        true,
    )
    .unwrap();

    // 4. Populated secrets store refuses unless allow_shared_store_reach is set.
    assert_eq!(
        validate_container_hands_in(&plain_spec, &populated_sealed, net_ok_policy, true),
        Err(ContainerHandsError::ExposedSecretsStore {
            path: populated_store_path,
        })
    );
    validate_container_hands_in(
        &plain_spec,
        &populated_sealed,
        ContainerHandsPolicy {
            network: NetworkIsolation::Isolated,
            allow_shared_store_reach: true,
            ..ContainerHandsPolicy::default()
        },
        true,
    )
    .unwrap();
}

#[test]
fn execute_container_kills_backgrounded_grandchildren_on_shell_exit() {
    own_engine!("execute_container_kills_backgrounded_grandchildren_on_shell_exit");
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("session");
    let started = std::time::Instant::now();
    let out = execute_container(
        &HandsSpec::default(),
        dir.path(),
        &session,
        &EnvAllowlist::default(),
        "sleep 12 & echo started",
        Duration::from_millis(500),
    )
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "backgrounded grandchild must be killed on shell exit, elapsed={:?}",
        started.elapsed()
    );
    assert!(!out.timed_out);
    assert_eq!(out.exit_code, 0);
    assert!(out.stdout.contains("started"), "stdout={:?}", out.stdout);
}

#[test]
fn validate_container_hands_requires_explicit_network_isolated_for_offline_seats() {
    let dir = tempfile::tempdir().unwrap();
    let empty_store_path = dir.path().join("empty.env");
    std::fs::write(&empty_store_path, "").unwrap();
    let empty_sealed = sealed_for_store(dir.path(), empty_store_path);
    let offline = HandsSpec::default();
    let online = HandsSpec {
        network: true,
        binds: Vec::new(),
        max_cpus: None,
        egress: None,
    };

    let proxied = HandsSpec::parse(&serde_json::json!({
        "kind":"workspace", "egress":{"rules":[]}
    }))
    .unwrap();
    assert_eq!(
        validate_container_hands_in(
            &proxied,
            &empty_sealed,
            ContainerHandsPolicy::default(),
            true
        ),
        Err(ContainerHandsError::Egress)
    );
    // Detecting an outer container does NOT prove network isolation for network: false.
    assert_eq!(
        validate_container_hands_in(
            &offline,
            &empty_sealed,
            ContainerHandsPolicy::default(),
            true
        ),
        Err(ContainerHandsError::UnisolatedNetwork)
    );
    // Network-open seat (network: true) does not require network_isolated attestation.
    validate_container_hands_in(
        &online,
        &empty_sealed,
        ContainerHandsPolicy::default(),
        true,
    )
    .unwrap();
    // Explicit network_isolated attestation admits network: false.
    validate_container_hands_in(
        &offline,
        &empty_sealed,
        ContainerHandsPolicy {
            network: NetworkIsolation::Isolated,
            ..ContainerHandsPolicy::default()
        },
        true,
    )
    .unwrap();
}

#[test]
fn safe_directory_value_is_always_absolute_and_never_wildcard() {
    let dir = tempfile::tempdir().unwrap();
    let resolved = crate::hands::git::safe_directory_value(dir.path()).unwrap();
    assert!(resolved.is_absolute());
    assert!(!resolved.as_os_str().is_empty());
    assert_ne!(resolved.as_os_str().as_encoded_bytes(), b"*");

    for edge in [Path::new("*"), Path::new(""), Path::new("relative/repo")] {
        if let Some(val) = crate::hands::git::safe_directory_value(edge) {
            assert!(val.is_absolute(), "{edge:?} resolved non-absolute: {val:?}");
            assert!(!val.as_os_str().is_empty(), "{edge:?} resolved empty");
            assert_ne!(val.as_os_str().as_encoded_bytes(), b"*");
        }
    }
    assert_eq!(crate::hands::git::safe_directory_value(Path::new("")), None);

    let literal_star = dir.path().join("*");
    std::fs::create_dir(&literal_star).unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&literal_star, &alias).unwrap();
    for path in [&literal_star, &alias] {
        assert_eq!(safe_directory_value(path), None);
        assert!(!scoped_git_command(path)
            .get_args()
            .any(|arg| arg.as_encoded_bytes().starts_with(b"safe.directory=")));
    }

    let with_nul = Path::new("/tmp/brokkr\0bad");
    assert_eq!(crate::hands::git::safe_directory_value(with_nul), None);
    let cmd = crate::hands::git::scoped_git_command(with_nul);
    assert!(!cmd
        .get_args()
        .any(|arg| arg.as_encoded_bytes().starts_with(b"safe.directory=")));
}

#[test]
fn container_helpers_cover_absent_store_forbidden_forwards_and_empty_command() {
    assert_eq!(
        detect_outer_container_in(false, false, None, None, None),
        None
    );
    let _ = detect_outer_container();

    assert!(is_forbidden_forward("BASH_ENV", &[]));
    assert!(is_forbidden_forward("LD_PRELOAD", &[]));
    assert!(is_forbidden_forward("BROKKR_CODEX_BIN", &[]));
    assert!(is_forbidden_forward(
        "HTTPS_PROXY",
        &["HTTPS_PROXY".to_string()]
    ));
    assert!(!is_forbidden_forward("HTTPS_PROXY", &[]));

    let dir = tempfile::tempdir().unwrap();
    let worktree = brokkr_protocol::hands_data::Source::new(dir.path().to_path_buf(), None);
    let no_store = Sealed::new(
        dir.path().to_path_buf(),
        worktree.clone(),
        None,
        Vec::new(),
        None,
    );
    let policy = ContainerHandsPolicy {
        attest_outer_container: true,
        network: NetworkIsolation::Isolated,
        ..ContainerHandsPolicy::default()
    };
    validate_container_hands(&HandsSpec::default(), &no_store, policy).unwrap();

    let absent = dir.path().join("absent.env");
    assert!(!store_exposes_secrets(&absent));
    assert!(store_exposes_secrets(dir.path()));
    let reg = dir.path().join("reg.txt");
    std::fs::write(&reg, "x").unwrap();
    assert!(store_exposes_secrets(&reg.join("child")));

    let mut engine_env = BTreeMap::new();
    engine_env.insert("HTTPS_PROXY".into(), "http://proxy:8080".into());
    engine_env.insert("CODEX_HOME".into(), "/opt/codex".into());
    engine_env.insert("GH_TOKEN".into(), "secret".into());
    let allowlist = EnvAllowlist {
        proxy: vec!["GH_TOKEN".into(), "HTTPS_PROXY".into()],
        harness_homes: vec!["GH_TOKEN".into(), "CODEX_HOME".into()],
    };
    let bound = vec!["HTTPS_PROXY".into(), "CODEX_HOME".into()];
    let env = container_environment(&ContainerEnvInput {
        engine_env: &engine_env,
        home: dir.path(),
        spec: &HandsSpec::default(),
        identity: &[],
        workdir: dir.path(),
        private_home: dir.path(),
        private_tmp: dir.path(),
        allowlist: &allowlist,
        bound_secret_names: &bound,
    });
    assert!(!env.contains_key("GH_TOKEN"));
    assert!(!env.contains_key("HTTPS_PROXY"));
    assert!(!env.contains_key("CODEX_HOME"));

    let err = run_container(
        &HandsSpec::default(),
        dir.path(),
        dir.path(),
        &EnvAllowlist::default(),
        &[],
    )
    .unwrap_err();
    assert!(err.contains("requires a command"), "{err}");
}

#[test]
fn execute_container_enforces_deadline_even_when_setsid_grandchild_holds_pipes_open() {
    own_engine!("execute_container_enforces_deadline_even_when_setsid_grandchild_holds_pipes_open");
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("repo");
    let session = dir.path().join("session");
    let pid_file = dir.path().join("grandchild.pid");
    std::fs::create_dir_all(&workdir).unwrap();
    let spec = HandsSpec::default();
    // Synchronize on `pid_file` created atomically AFTER `setsid` succeeds so
    // the parent shell never exits (triggering process-group reap) before the
    // grandchild has moved to its own session; grandchild closes stdout so
    // stdout drains cleanly while stderr stays open past the deadline.
    let cmd = format!(
        r#"(if command -v setsid >/dev/null 2>&1; then exec setsid sh -c 'echo $$ > "$1.tmp" && mv "$1.tmp" "$1"; exec sleep 12' _ '{pid}' >/dev/null; else exec perl -MPOSIX -e 'POSIX::setsid(); open my $f, ">", "$ARGV[0].tmp"; print $f $$; close $f; rename("$ARGV[0].tmp", $ARGV[0]); sleep 12' '{pid}' >/dev/null; fi) & while [ ! -f '{pid}' ]; do sleep 0.01; done; echo started"#,
        pid = pid_file.display()
    );
    let started = std::time::Instant::now();
    let executed = execute_container(
        &spec,
        &workdir,
        &session,
        &EnvAllowlist::default(),
        &cmd,
        Duration::from_millis(500),
    )
    .unwrap();
    let elapsed = started.elapsed();

    let pid_raw = std::fs::read_to_string(&pid_file)
        .expect("synchronized setsid grandchild must have written pid_file before parent exited");
    if let Ok(pid_num) = pid_raw.trim().parse::<i32>() {
        if let Some(pid) = rustix::process::Pid::from_raw(pid_num) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
        }
    }

    assert!(
        executed.timed_out,
        "escaped setsid grandchild holding stderr open must report timed_out"
    );
    assert_eq!(executed.exit_code, 124);
    assert!(
        executed.stdout.contains("started"),
        "stdout must drain before stderr deadline expires, got: {:?}",
        executed.stdout
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "pipe draining must honor timeout deadline instead of blocking for 12s (took {elapsed:?})"
    );
}

#[test]
fn recv_before_clamps_strictly_to_deadline_without_extra_grace_floor() {
    let (_tx, rx) = std::sync::mpsc::channel::<(Vec<u8>, bool)>();
    let expired = std::time::Instant::now()
        .checked_sub(Duration::from_millis(5))
        .unwrap_or_else(std::time::Instant::now);
    let started = std::time::Instant::now();
    let (output, timed_out) = crate::hands::call::recv_before(rx, expired);
    let elapsed = started.elapsed();
    assert_eq!(output, (Vec::new(), false));
    assert!(timed_out);
    assert!(
        elapsed < Duration::from_millis(25),
        "recv_before must not add a 50ms floor past an expired deadline (took {elapsed:?})"
    );
}

#[test]
fn container_timeout_kill_preserves_partial_stdout_and_stderr() {
    own_engine!("container_timeout_kill_preserves_partial_stdout_and_stderr");
    // Deterministic binding proof: expired deadline grants a bounded 100ms
    // flush grace ONLY on the timeout-kill path (`timed_out == true`) and keeps
    // strict clamping on the non-killed path (`timed_out == false`).
    let now = std::time::Instant::now();
    let expired = now.checked_sub(Duration::from_millis(5)).unwrap_or(now);
    assert_eq!(
        crate::hands::call::drain_deadline_for(false, expired, now),
        expired
    );
    let grace_deadline = crate::hands::call::drain_deadline_for(true, expired, now);
    assert_eq!(grace_deadline, now + Duration::from_millis(100));
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(0);
    let (tx, rx) = std::sync::mpsc::channel::<(Vec<u8>, bool)>();
    std::thread::spawn(move || {
        let _ = ready_rx.recv();
        let _ = tx.send((b"delayed-flush".to_vec(), false));
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    ready_tx.send(()).unwrap();
    let ((flushed, cut), timed_out) = crate::hands::call::recv_before(rx, deadline);
    assert!(!timed_out && !cut && flushed == b"delayed-flush");

    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let session = dir.path().join("session");
    std::fs::create_dir_all(&work).unwrap();
    let started = std::time::Instant::now();
    let executed = execute_container(
        &HandsSpec::default(),
        &work,
        &session,
        &EnvAllowlist::default(),
        "echo partial-out; echo partial-err >&2; sleep 5",
        Duration::from_millis(250),
    )
    .unwrap();
    let elapsed = started.elapsed();
    assert!(executed.timed_out, "timed-out command must set timed_out");
    assert_eq!(executed.exit_code, 124);
    assert!(
        executed.stdout.contains("partial-out"),
        "timeout-kill path must flush buffered stdout, got: {:?}",
        executed.stdout
    );
    assert!(
        executed.stderr.contains("partial-err"),
        "timeout-kill path must flush buffered stderr, got: {:?}",
        executed.stderr
    );
    assert!(
        elapsed < Duration::from_secs(3),
        "timeout-kill flush grace must remain tightly bounded (took {elapsed:?})"
    );
}

#[test]
fn safe_directory_value_skips_empty_subdir_dot_git_and_anchors_enclosing_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("checkout");
    let sub = repo.join("packages/app");
    std::fs::create_dir_all(&sub).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(&repo)
        .status()
        .unwrap();
    assert!(init.success());

    // An empty `sub/.git/` does not bound Git discovery and must not anchor
    // `safe.directory` to the subdirectory instead of the enclosing checkout.
    std::fs::create_dir_all(sub.join(".git")).unwrap();
    assert_eq!(
        safe_directory_value(&sub),
        Some(std::fs::canonicalize(&repo).unwrap())
    );

    // Once `sub/.git/` is non-empty, it bounds discovery and anchors to `sub`.
    std::fs::write(sub.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(
        safe_directory_value(&sub),
        Some(std::fs::canonicalize(&sub).unwrap())
    );
}

#[test]
fn safe_directory_value_anchors_a_direct_subdirectory_alias() {
    use std::{fs, process::Command};
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("checkout");
    let sub = repo.join("packages/app");
    fs::create_dir_all(&sub).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(init.success());
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&sub, &alias).unwrap();

    let empty_config = dir.path().join("empty.gitconfig");
    fs::write(&empty_config, "").unwrap();
    let pins = crate::hands::GitPins::resolve(&alias, crate::hands::GitPinTrust::Container)
        .expect("container checkout resolves");
    let out = crate::hands::git_command_for(&pins, crate::hands::GitPinTrust::Container)
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", empty_config)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        out.stdout,
        format!("{}\n", fs::canonicalize(repo).unwrap().display()).into_bytes()
    );
}
