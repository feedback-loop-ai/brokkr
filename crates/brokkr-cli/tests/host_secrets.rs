//! Integration proofs for #1461 (host secrets store, `--host` CLI verbs,
//! ruling B resolution order, mode refusal, 0012 Layer 6 journal invariant
//! from the host store, and continuation refusal when the store changes).

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::json;

const FAKE_SECRET: &str = "fake-1461-value+special/chars=ok";

struct HostSecretsFixture {
    dir: tempfile::TempDir,
    xdg: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl HostSecretsFixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let xdg = dir.path().join("xdg");
        let home = dir.path().join("home");
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(repo.join(".brokkr/state")).unwrap();
        Self {
            dir,
            xdg,
            home,
            repo,
        }
    }

    fn host_store(&self) -> PathBuf {
        self.xdg.join("brokkr/secrets.env")
    }

    fn workspace_store(&self) -> PathBuf {
        self.repo.join(".brokkr/state/secrets.env")
    }

    fn run_cli(&self, args: &[&str], stdin_data: Option<&str>) -> Output {
        let mut cmd = crate::built::brokkr(args);
        cmd.current_dir(&self.repo)
            .env("XDG_CONFIG_HOME", &self.xdg)
            .env("HOME", &self.home)
            .env("TMPDIR", self.dir.path());
        if stdin_data.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        if let Some(input) = stdin_data {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
        }
        child.wait_with_output().unwrap()
    }

    fn run_ok(&self, args: &[&str], stdin_data: Option<&str>) -> (String, String) {
        let out = self.run_cli(args, stdin_data);
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            out.status.success(),
            "args={args:?} failed (code {:?})\nstdout: {stdout}\nstderr: {stderr}",
            out.status.code()
        );
        (stdout, stderr)
    }

    fn run_err(&self, args: &[&str], stdin_data: Option<&str>) -> String {
        let out = self.run_cli(args, stdin_data);
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            !out.status.success(),
            "args={args:?} unexpectedly succeeded\nstdout: {}\nstderr: {stderr}",
            String::from_utf8_lossy(&out.stdout)
        );
        stderr
    }
}

fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn init_git_repo(dir: &Path) {
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README"), "init\n").unwrap();
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "init"]);
}

fn write_exec_bundle(dir: &Path, script_body: &str, secrets: &[&str]) -> (PathBuf, PathBuf) {
    let bundle = dir.join("bundle");
    let adapters = dir.join("adapters");
    std::fs::create_dir_all(bundle.join("roles")).unwrap();
    std::fs::create_dir_all(&adapters).unwrap();
    let exec_adapter = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/exec.json");
    std::fs::copy(exec_adapter, adapters.join("exec.json")).unwrap();
    std::fs::write(bundle.join("roles/role.md"), "# role\n").unwrap();
    let policy = json!({
        "schema": "forge.phase-machine/v1",
        "phases": ["work", "review", "done"],
        "initial": "work",
        "terminal": ["done"],
        "shippable_from": ["review"],
        "rules": [
            {"id": "W-OK", "from": "work", "result": "complete", "next": "review", "reason": "built"},
            {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "clean"}
        ]
    });
    std::fs::write(
        bundle.join("policy.json"),
        serde_json::to_vec(&policy).unwrap(),
    )
    .unwrap();
    let script = dir.join("seat.sh");
    std::fs::write(&script, script_body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let review_script = dir.join("review.sh");
    std::fs::write(
        &review_script,
        "#!/bin/sh\nset -eu\nresult_path=$(grep -o '/[^[:space:]]*\\.json' \"$1\" | tail -n 1)\nmkdir -p \"$(dirname \"$result_path\")\"\nprintf '{\"result\":\"clean\"}\n' > \"$result_path\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&review_script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let work_cmd = crate::built_argv!([
        "driver",
        "exec",
        "--",
        script.to_string_lossy().as_ref(),
        "{{secret:API_TOKEN}}",
        "{prompt_file}",
    ]);
    let review_cmd = crate::built_argv!([
        "driver",
        "exec",
        "--",
        review_script.to_string_lossy().as_ref(),
        "{prompt_file}",
    ]);
    let config = json!({
        "name": "host-secrets-proof",
        "policy": "policy.json",
        "seats": {
            "work": {
                "role": "roles/role.md",
                "results": ["complete"],
                "secrets": secrets,
                "driver": {"command": work_cmd},
            },
            "review": {
                "role": "roles/role.md",
                "results": ["clean"],
                "driver": {"command": review_cmd},
            }
        }
    });
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    // Mark as a recipe library so the workspace is admitted cleanly with --bundle.
    std::fs::create_dir_all(dir.join("recipes/mark")).unwrap();
    std::fs::write(dir.join("recipes/mark/bundle.json"), "{}").unwrap();
    (bundle, dir.join("forge.db"))
}

/// `set --host` creates missing config directories 0700 and the store file
/// 0600, never changes an existing directory's mode, prints the store and
/// reason without the value, and round-trips through `list --host` and
/// `remove --host`.
#[test]
fn secrets_set_host_modes_and_round_trip() {
    let fx = HostSecretsFixture::new();
    // Pre-create XDG_CONFIG_HOME at 0755; brokkr/ is missing.
    std::fs::create_dir(&fx.xdg).unwrap();
    std::fs::set_permissions(&fx.xdg, std::fs::Permissions::from_mode(0o755)).unwrap();

    let (_, stderr) = fx.run_ok(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some(&format!("{FAKE_SECRET}\n")),
    );
    assert_eq!(
        mode_of(&fx.xdg),
        0o755,
        "existing XDG_CONFIG_HOME unchanged"
    );
    assert_eq!(
        mode_of(&fx.xdg.join("brokkr")),
        0o700,
        "created brokkr/ 0700"
    );
    assert_eq!(mode_of(&fx.host_store()), 0o600, "created store 0600");
    assert!(
        stderr.contains(&fx.host_store().display().to_string()) && stderr.contains("(host)"),
        "{stderr}"
    );
    assert!(
        !stderr.contains(FAKE_SECRET),
        "value must never be printed: {stderr}"
    );

    // Existing brokkr/ with wider mode is never altered by a subsequent set --host.
    std::fs::set_permissions(
        fx.xdg.join("brokkr"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fx.run_ok(
        &["system", "secrets", "set", "SECOND_KEY", "--host"],
        Some("fake-1461-second\n"),
    );
    assert_eq!(
        mode_of(&fx.xdg.join("brokkr")),
        0o755,
        "existing brokkr/ mode unchanged"
    );

    let (stdout, _) = fx.run_ok(&["system", "secrets", "list", "--host"], None);
    assert_eq!(stdout, "API_TOKEN\nSECOND_KEY\n");

    let (_, stderr) = fx.run_ok(
        &["system", "secrets", "remove", "SECOND_KEY", "--host"],
        None,
    );
    assert!(
        stderr.contains("removed SECOND_KEY") && stderr.contains("(host)"),
        "{stderr}"
    );

    let (stdout, _) = fx.run_ok(&["system", "secrets", "list", "--host"], None);
    assert_eq!(stdout, "API_TOKEN\n");
}

/// `--host` together with `--secrets-file` is refused on every secrets verb.
#[test]
fn secrets_host_and_secrets_file_conflict_in_cli() {
    let fx = HostSecretsFixture::new();
    for args in [
        &[
            "system",
            "secrets",
            "set",
            "NAME",
            "--host",
            "--secrets-file",
            "other.env",
        ][..],
        &[
            "system",
            "secrets",
            "list",
            "--host",
            "--secrets-file",
            "other.env",
        ][..],
        &[
            "system",
            "secrets",
            "remove",
            "NAME",
            "--host",
            "--secrets-file",
            "other.env",
        ][..],
    ] {
        let stderr = fx.run_err(args, Some("fake-1461-value\n"));
        assert!(
            stderr.contains("--host") && stderr.contains("--secrets-file"),
            "args={args:?}: {stderr}"
        );
    }
}

/// Without `--host` or `--secrets-file`, the secrets verbs use ruling B's
/// resolver and `set` prints which store it wrote to and why.
#[test]
fn secrets_verbs_follow_ruling_b_order_without_host_flag() {
    let fx = HostSecretsFixture::new();
    // Neither exists: set writes workspace default and prints (default).
    let (_, stderr) = fx.run_ok(
        &["system", "secrets", "set", "WS_KEY"],
        Some("fake-1461-ws\n"),
    );
    assert!(
        stderr.contains(&fx.workspace_store().display().to_string())
            && stderr.contains("(default)"),
        "{stderr}"
    );
    // Remove workspace store and create host store -> verbs resolve to host.
    std::fs::remove_file(fx.workspace_store()).unwrap();
    fx.run_ok(
        &["system", "secrets", "set", "HOST_KEY", "--host"],
        Some("fake-1461-host\n"),
    );
    let (stdout, _) = fx.run_ok(&["system", "secrets", "list"], None);
    assert_eq!(stdout, "HOST_KEY\n");
    let (_, stderr) = fx.run_ok(
        &["system", "secrets", "set", "HOST_KEY_2"],
        Some("fake-1461-host-2\n"),
    );
    assert!(
        stderr.contains(&fx.host_store().display().to_string()) && stderr.contains("(host)"),
        "{stderr}"
    );
    // Recreate workspace store -> workspace wins whole.
    brokkr_protocol::secret::store_set(&fx.workspace_store(), "ONLY_WS", "fake-1461-only-ws")
        .unwrap();
    let (stdout, _) = fx.run_ok(&["system", "secrets", "list"], None);
    assert_eq!(stdout, "ONLY_WS\n");
    let (_, stderr) = fx.run_ok(
        &["system", "secrets", "set", "ONLY_WS_2"],
        Some("fake-1461-only-ws-2\n"),
    );
    assert!(
        stderr.contains(&fx.workspace_store().display().to_string())
            && stderr.contains("(workspace)"),
        "{stderr}"
    );
}

/// A host store wider than 0600 is refused, naming its path.
#[test]
fn host_store_wider_than_0600_is_refused_naming_its_path() {
    let fx = HostSecretsFixture::new();
    fx.run_ok(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some("fake-1461-value\n"),
    );
    std::fs::set_permissions(fx.host_store(), std::fs::Permissions::from_mode(0o644)).unwrap();

    let expected = fx.host_store().display().to_string();
    for args in [
        &["system", "secrets", "list"][..],
        &["system", "secrets", "list", "--host"][..],
        &["system", "secrets", "remove", "API_TOKEN", "--host"][..],
    ] {
        let stderr = fx.run_err(args, None);
        assert!(
            stderr.contains("permissions 644 are broader than 0600") && stderr.contains(&expected),
            "args={args:?}: {stderr}"
        );
    }
}

/// Decision 0012 Layer 6 journal invariant with the value bound from the HOST
/// store (no workspace store, no `--secrets-file`): zero hits of the value and
/// all listed encodings in every exported journal envelope, while masking
/// visibly engages (`[secret:API_TOKEN]`).
#[test]
fn host_store_journal_invariant_masks_all_listed_encodings() {
    let fx = HostSecretsFixture::new();
    // Use a separate library directory so .brokkr/state/secrets.env does not exist.
    let lib = fx.dir.path().join("lib");
    let workdir = fx.dir.path().join("work");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(&workdir).unwrap();
    init_git_repo(&workdir);

    // Put the secret in the HOST store via `system secrets set --host`.
    fx.run_ok(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some(&format!("{FAKE_SECRET}\n")),
    );
    assert!(!workdir.join(".forge/secrets.env").exists());

    // Write every listed encoding into needles.txt for the leaky seat script.
    let mut needles = Vec::new();
    for (_, encode) in brokkr_protocol::secret::NEEDLE_ENCODINGS {
        needles.extend_from_slice(&encode(FAKE_SECRET.as_bytes()));
        needles.push(b'\n');
    }
    std::fs::write(workdir.join("needles.txt"), needles).unwrap();

    let script = r#"#!/bin/sh
set -eu
cat needles.txt
cat needles.txt 1>&2
result_path=$(grep -o '/[^[:space:]]*\.json' "$2" | tail -n 1)
mkdir -p "$(dirname "$result_path")"
printf '{"result":"complete","notes":"argv=%s env=%s leaks=%s"}\n' "$1" "$API_TOKEN" "$(tr '\n' ' ' < needles.txt)" > "$result_path"
"#;
    let (bundle, db) = write_exec_bundle(&lib, script, &["API_TOKEN"]);

    // Run WITHOUT --secrets-file so the run resolves to the host store.
    let mut cmd = crate::built::brokkr([
        "run",
        "--bundle",
        bundle.to_str().unwrap(),
        "--feature",
        "host-store-0012-proof",
        "--db",
        db.to_str().unwrap(),
        "--repo",
        workdir.to_str().unwrap(),
        "--no-view",
    ]);
    let out = cmd
        .current_dir(&lib)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("HOME", &fx.home)
        .env("TMPDIR", fx.dir.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "run failed (code {:?})\nstdout: {stdout}\nstderr: {stderr}",
        out.status.code()
    );
    let run_id = stderr
        .lines()
        .find_map(|l| l.strip_prefix("run started: "))
        .expect("run started line")
        .trim()
        .to_string();

    let export_dir = fx.dir.path().join("export");
    let mut exp = crate::built::brokkr([
        "journal",
        "export",
        "--run",
        &run_id,
        "--db",
        db.to_str().unwrap(),
        "--out",
        export_dir.to_str().unwrap(),
    ]);
    let exp_out = exp
        .current_dir(&lib)
        .env("XDG_CONFIG_HOME", &fx.xdg)
        .env("HOME", &fx.home)
        .output()
        .unwrap();
    assert!(
        exp_out.status.success(),
        "export failed: {}",
        String::from_utf8_lossy(&exp_out.stderr)
    );

    let journal = std::fs::read(export_dir.join(format!("{run_id}.ndjson"))).unwrap();
    for (label, encode) in brokkr_protocol::secret::NEEDLE_ENCODINGS {
        let needle = encode(FAKE_SECRET.as_bytes());
        assert!(
            !contains_bytes(&journal, &needle),
            "journal leaks bound host secret as {label}"
        );
    }
    let text = String::from_utf8_lossy(&journal);
    assert!(text.contains("[secret:API_TOKEN]"), "masking must engage");
    assert!(
        text.contains("argv=$API_TOKEN"),
        "argv carried the env reference, never the value"
    );
    assert!(
        text.contains(
            &fx.host_store()
                .canonicalize()
                .unwrap()
                .display()
                .to_string()
        ),
        "run/started records the host store path"
    );
}

/// End-to-end CLI proof: a run started before the host store exists parks,
/// the host store is created in between, and `brokkr resume --run` refuses
/// naming both the started store and the newly resolved host store.
#[test]
fn cli_resume_refuses_when_host_store_is_created_between_start_and_resume() {
    let fx = HostSecretsFixture::new();
    let lib = fx.dir.path().join("lib");
    let workdir = fx.dir.path().join("work");
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(&workdir).unwrap();
    init_git_repo(&workdir);

    // Seat exits non-zero so the run parks cleanly at `work`.
    let script = "#!/bin/sh\nexit 1\n";
    let (bundle, db) = write_exec_bundle(&lib, script, &[]);
    let bundle_json = bundle.join("bundle.json");
    let mut cfg: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&bundle_json).unwrap()).unwrap();
    cfg["seats"]["work"]["driver"]["command"] = json!(crate::built_argv!([
        "driver",
        "exec",
        "--",
        lib.join("seat.sh").to_string_lossy().as_ref(),
    ]));
    std::fs::write(&bundle_json, serde_json::to_vec(&cfg).unwrap()).unwrap();

    // Start run with NO host store and NO workspace store (uses workspace default).
    let out = crate::built::brokkr([
        "run",
        "--bundle",
        bundle.to_str().unwrap(),
        "--feature",
        "resume-refusal-proof",
        "--db",
        db.to_str().unwrap(),
        "--repo",
        workdir.to_str().unwrap(),
        "--no-view",
    ])
    .current_dir(&lib)
    .env("XDG_CONFIG_HOME", &fx.xdg)
    .env("HOME", &fx.home)
    .env("TMPDIR", fx.dir.path())
    .output()
    .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "expected park (2): {stderr}");
    let run_id = stderr
        .lines()
        .find_map(|l| l.strip_prefix("run started: "))
        .expect("run started line")
        .trim()
        .to_string();

    // Create the host store between start and resume.
    fx.run_ok(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some("fake-1461-value\n"),
    );

    // Resume without --secrets-file refuses naming both places.
    let resumed = crate::built::brokkr([
        "resume",
        "--run",
        &run_id,
        "--bundle",
        bundle.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
        "--repo",
        workdir.to_str().unwrap(),
        "--no-view",
    ])
    .current_dir(&lib)
    .env("XDG_CONFIG_HOME", &fx.xdg)
    .env("HOME", &fx.home)
    .env("TMPDIR", fx.dir.path())
    .output()
    .unwrap();
    assert!(!resumed.status.success(), "resume must refuse");
    let err = String::from_utf8_lossy(&resumed.stderr);
    let started = workdir.canonicalize().unwrap().join(".forge/secrets.env");
    let now = fx.host_store().canonicalize().unwrap();
    assert!(
        err.contains(&started.display().to_string()) && err.contains(&now.display().to_string()),
        "refusal must name both started and current stores: {err}"
    );
}
