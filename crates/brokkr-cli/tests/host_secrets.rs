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

    fn git_workspace(&self) -> (PathBuf, PathBuf) {
        let lib = self.dir.path().join("lib");
        let workdir = self.dir.path().join("work");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&workdir).unwrap();
        init_git_repo(&workdir);
        (lib, workdir)
    }

    fn run_feature(
        &self,
        lib: &Path,
        bundle: &Path,
        db: &Path,
        workdir: &Path,
        feature: &str,
    ) -> Output {
        self.run_in(
            lib,
            &[
                "run",
                "--bundle",
                bundle.to_str().unwrap(),
                "--feature",
                feature,
                "--db",
                db.to_str().unwrap(),
                "--repo",
                workdir.to_str().unwrap(),
                "--no-view",
            ],
        )
    }

    fn parse_run_started(stderr: &str) -> String {
        stderr
            .lines()
            .find_map(|l| l.strip_prefix("run started: "))
            .expect("run started line")
            .trim()
            .to_string()
    }

    fn run_in(&self, cwd: &Path, args: &[&str]) -> Output {
        crate::built::brokkr(args)
            .current_dir(cwd)
            .env("XDG_CONFIG_HOME", &self.xdg)
            .env("HOME", &self.home)
            .env("TMPDIR", self.dir.path())
            .output()
            .unwrap()
    }

    fn export_journal(&self, cwd: &Path, db: &Path, run_id: &str) -> Vec<u8> {
        let export_dir = self.dir.path().join("export");
        let out = self.run_in(
            cwd,
            &[
                "journal",
                "export",
                "--run",
                run_id,
                "--db",
                db.to_str().unwrap(),
                "--out",
                export_dir.to_str().unwrap(),
            ],
        );
        assert!(
            out.status.success(),
            "export failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read(export_dir.join(format!("{run_id}.ndjson"))).unwrap()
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

fn write_two_phase_policy(bundle: &Path) {
    let rule = |id, from, result, next, reason| json!({"id": id, "from": from, "result": result, "next": next, "reason": reason});
    let rules = [
        rule("W-OK", "work", "complete", "review", "built"),
        rule("R-OK", "review", "clean", "done", "clean"),
    ];
    let policy = json!({
        "schema": "forge.phase-machine/v1",
        "initial": "work",
        "terminal": ["done"],
        "shippable_from": ["review"],
        "phases": ["work", "review", "done"],
        "rules": rules,
    });
    std::fs::write(
        bundle.join("policy.json"),
        serde_json::to_vec(&policy).unwrap(),
    )
    .unwrap();
}

fn write_exec_bundle(dir: &Path, script_body: &str, secrets: &[&str]) -> (PathBuf, PathBuf) {
    let bundle = dir.join("bundle");
    let adapters = dir.join("adapters");
    std::fs::create_dir_all(bundle.join("roles")).unwrap();
    std::fs::create_dir_all(&adapters).unwrap();
    let exec_adapter = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/exec.json");
    std::fs::copy(exec_adapter, adapters.join("exec.json")).unwrap();
    write_two_phase_policy(&bundle);
    std::fs::write(bundle.join("roles/role.md"), "# role\n").unwrap();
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
    brokkr_hands::secret::store_set(&fx.workspace_store(), "ONLY_WS", "fake-1461-only-ws").unwrap();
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
    let (lib, workdir) = fx.git_workspace();

    fx.run_ok(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some(&format!("{FAKE_SECRET}\n")),
    );
    assert!(!workdir.join(".forge/secrets.env").exists());

    let mut needles = Vec::new();
    for (_, encode) in brokkr_hands::secret::NEEDLE_ENCODINGS {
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
    let out = fx.run_feature(&lib, &bundle, &db, &workdir, "host-store-0012-proof");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "run failed (code {:?})\nstdout: {}\nstderr: {stderr}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout)
    );
    let run_id = HostSecretsFixture::parse_run_started(&stderr);

    let journal = fx.export_journal(&lib, &db, &run_id);
    for (label, encode) in brokkr_hands::secret::NEEDLE_ENCODINGS {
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
    let (lib, workdir) = fx.git_workspace();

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

    let out = fx.run_feature(&lib, &bundle, &db, &workdir, "resume-refusal-proof");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "expected park (2): {stderr}");
    let run_id = HostSecretsFixture::parse_run_started(&stderr);

    fx.run_ok(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some("fake-1461-value\n"),
    );

    let resumed = fx.run_in(
        &lib,
        &[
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
        ],
    );
    assert!(!resumed.status.success(), "resume must refuse");
    let err = String::from_utf8_lossy(&resumed.stderr);
    let started = workdir.canonicalize().unwrap().join(".forge/secrets.env");
    let now = fx.host_store().canonicalize().unwrap();
    assert!(
        err.contains(&started.display().to_string()) && err.contains(&now.display().to_string()),
        "refusal must name both started and current stores: {err}"
    );
}

/// #1461r4 C3: `system secrets` and `system probe harness` both refuse through
/// the shared store-target resolver when the workspace store is not a regular
/// file (for example, a directory).
#[test]
fn secrets_and_probe_refuse_unresolvable_workspace_store() {
    let fx = HostSecretsFixture::new();
    let ws = fx.workspace_store();
    std::fs::create_dir_all(&ws).unwrap();
    let ws = ws.canonicalize().unwrap();
    let expected = format!(
        "secrets store '{}' is a directory, not a regular file",
        ws.display()
    );

    let secrets_err = fx.run_err(&["system", "secrets", "list"], None);
    assert!(
        secrets_err.contains(&expected),
        "system secrets must surface store resolution error: {secrets_err}"
    );

    let probe_err = fx.run_err(&["system", "probe", "harness", "--adapter", "claude"], None);
    assert!(
        probe_err.contains(&expected),
        "system probe harness must surface store resolution error: {probe_err}"
    );
}

/// #1461r4 C3: `system secrets set --host` refuses with context naming the host
/// store path when its host directory cannot be created (here `XDG_CONFIG_HOME`
/// points at a regular file, passed to the child process only).
#[test]
fn set_host_refuses_when_host_directory_cannot_be_created() {
    let fx = HostSecretsFixture::new();
    std::fs::write(&fx.xdg, "not a directory").unwrap();

    let stderr = fx.run_err(
        &["system", "secrets", "set", "API_TOKEN", "--host"],
        Some("fake-1461-value\n"),
    );
    let expected = format!(
        "creating host secrets directory for {}",
        fx.host_store().display()
    );
    assert!(
        stderr.contains(&expected),
        "expected {expected:?} in stderr: {stderr}"
    );
}

/// #1461 S1 (fix round 1461cr1): a `--secrets-file` spelled at the absent
/// folder a dangling `.brokkr/state` link leads to is not the run-local
/// folder's: `brokkr run` refuses it at launch, exit 1, before any journal is
/// created at the explicit `--db` outside the folder.
#[test]
fn run_refuses_a_store_in_a_dangling_run_local_link_before_any_journal() {
    let fx = HostSecretsFixture::new();
    let (lib, workdir) = fx.git_workspace();
    let (bundle, db) = write_exec_bundle(&lib, "#!/bin/sh\nexit 1\n", &["API_TOKEN"]);
    // The run-local folder is the fixture repo's `.brokkr/state`, a link to a
    // sibling of it that is absent; the folder's adapters are the bundle's.
    let state = fx.repo.join(".brokkr/state");
    let absent = fx.repo.join(".brokkr/absent");
    std::fs::remove_dir(&state).unwrap();
    std::os::unix::fs::symlink(&absent, &state).unwrap();
    std::fs::create_dir_all(fx.repo.join(".brokkr/adapters")).unwrap();
    std::fs::copy(
        lib.join("adapters/exec.json"),
        fx.repo.join(".brokkr/adapters/exec.json"),
    )
    .unwrap();
    let store = absent.join("secrets.env");

    let out = fx.run_in(
        &fx.repo,
        &[
            "run",
            "--bundle",
            bundle.to_str().unwrap(),
            "--feature",
            "dangling-run-local",
            "--db",
            db.to_str().unwrap(),
            "--repo",
            workdir.to_str().unwrap(),
            "--secrets-file",
            store.to_str().unwrap(),
            "--no-view",
        ],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "expected a refusal: {stderr}");
    assert!(
        stderr.contains(&format!(
            "secrets store '{}' cannot be resolved to its canonical place",
            store.display()
        )),
        "refusal must name the store: {stderr}"
    );
    let journal_files: Vec<_> = std::fs::read_dir(&lib)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with("forge.db"))
        .collect();
    assert!(
        journal_files.is_empty(),
        "no journal file may be made: {journal_files:?}"
    );
}
