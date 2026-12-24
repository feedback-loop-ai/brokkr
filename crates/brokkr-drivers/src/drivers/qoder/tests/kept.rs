//! The Qoder driver's kept-session execution: version qualification, the
//! cold replacement on drift, the kept argv, and staged-auth masking.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use serde_json::Value;

use super::*;
use crate::adapters::qoder::tests::kept::{base, supported_input};
use crate::adapters::tests::executable;
use crate::drivers::tests::helpers::{invoke_kind, launch_ctx};

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    work: PathBuf,
    home: PathBuf,
    bin: String,
    argv_log: PathBuf,
    template: PathBuf,
    _env: crate::env_guard::EnvGuard,
}

impl Fixture {
    fn new(version: &str, rows: &str) -> Self {
        let (dir, root, work, home) = base("qoder-driver");
        let operator_home = root.join("operator-home");
        fs::create_dir_all(operator_home.join(".qoder")).unwrap();
        fs::write(
            operator_home.join(".qoder/auth.json"),
            "{\"access_token\":\"auth-secret-1234\"}",
        )
        .unwrap();
        let template = root.join("template.ndjson");
        fs::write(&template, rows).unwrap();
        let argv_log = root.join("argv.log");
        let version_file = root.join("version.txt");
        fs::write(&version_file, format!("{version}\n")).unwrap();
        let version_file_q =
            crate::drivers::tests::helpers::shell_quote(&version_file.to_string_lossy());
        let template_q = crate::drivers::tests::helpers::shell_quote(&template.to_string_lossy());
        let argv_q = crate::drivers::tests::helpers::shell_quote(&argv_log.to_string_lossy());
        let bin = executable(
            &root,
            "qodercli",
            &format!(
                "#!/bin/sh\nset -eu\nif [ \"$1\" = --version ]; then cat {version_file_q}; exit 0; fi\nprintf '%s\\n' \"$@\" > {argv_q}\nid=; prev=; for a in \"$@\"; do if [ \"$prev\" = --session-id ] || [ \"$prev\" = --resume ]; then id=\"$a\"; fi; prev=\"$a\"; done\ncat >/dev/null\necho 'staged token auth-secret-1234' >&2\nsed \"s/SESSIONID/$id/g\" {template_q}\n"
            ),
        )
        .to_string_lossy()
        .into_owned();
        let mut env = crate::env_guard::EnvGuard::lock();
        env.set("HOME", &operator_home);
        Fixture {
            _dir: dir,
            root,
            work,
            home,
            bin,
            argv_log,
            template,
            _env: env,
        }
    }

    fn input(&self, offered_version: Option<&str>) -> Value {
        supported_input(
            &self.root,
            &self.work,
            &self.home,
            "print-work-site",
            "not applicable",
            "none",
            offered_version,
        )
    }

    fn rows(&mut self, rows: &str) {
        fs::write(&self.template, rows).unwrap();
    }
}

fn tool_rows() -> String {
    let rows = crate::adapters::qoder::tests::tool_less_rows();
    rows.replace("1deb813e-831f-4e0d-ba7b-07564008f1a8", "SESSIONID")
}

fn harness_row(rows: &[(crate::adapters::step::Step, Value)]) -> &Value {
    &rows
        .iter()
        .find(|(_, row)| row["step"] == "harness-started")
        .unwrap()
        .1
}

type Invoked = Result<(Invocation, Vec<(crate::adapters::step::Step, Value)>), DriverError>;

fn invoke(fixture: &Fixture, input: &Value, session: Option<&str>) -> (Invoked, Vec<String>) {
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "Fast"]));
    let workdir = fixture.work.to_str().unwrap();
    let ctx = launch_ctx(&fixture.bin, &seat, workdir, input);
    let ctx = LaunchContext { session, ..ctx };
    let result = invoke_kind(AdapterKind::Qoder, &ctx, false);
    let argv = fs::read_to_string(&fixture.argv_log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    (result, argv)
}

fn cold_ok(
    fixture: &Fixture,
    input: &Value,
) -> (
    Invocation,
    Vec<(crate::adapters::step::Step, Value)>,
    Vec<String>,
) {
    let (result, argv) = invoke(fixture, input, None);
    let (invocation, rows) = result.unwrap();
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Cold);
    (invocation, rows, argv)
}

#[test]
fn qoder_driver_keeps_a_cold_root_and_masks_staged_auth_secrets() {
    let mut fixture = Fixture::new("1.2.1", &tool_rows());
    let input = fixture.input(None);
    let (invocation, rows, argv) = cold_ok(&fixture, &input);
    assert!(argv.contains(&"--config-dir".to_string()));
    assert!(argv.contains(&"--session-id".to_string()));
    assert!(!argv.contains(&"--no-session-persistence".to_string()));
    let started = harness_row(&rows);
    assert_eq!(started["launch"], "cold");
    assert_eq!(started["root_session"]["harness_version"], "1.2.1");
    assert_eq!(started["root_session"]["kind"], "qoder-session");
    assert_eq!(
        invocation.session_meta["transcript"]["kind"],
        "qoder-session"
    );
    assert!(invocation.stderr.contains("[secret:QODER_AUTH_CREDENTIAL]"));
    assert!(!invocation.stderr.contains("auth-secret-1234"));
    // The staged config root holds only the auth file, owner-only.
    let auth = fixture.home.join("auth.json");
    assert_eq!(
        fs::metadata(&auth).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // A cold kept turn whose installed version drifted still runs cold, but
    // records no root to offer next time.
    fixture.rows(&tool_rows());
    fs::write(fixture.root.join("version.txt"), "1.2.0\n").unwrap();
    let (_result, argv) = invoke(&fixture, &input, None);
    assert!(argv.contains(&"--session-id".to_string()));
}

/// A login that stands only in `~/.qoder/.auth` reaches the launched CLI's
/// config root, and its token is masked in what the CLI prints.
#[test]
fn qoder_driver_stages_and_masks_the_nested_login() {
    let fixture = Fixture::new("1.2.1", &tool_rows());
    let operator = fixture.root.join("operator-home/.qoder");
    fs::remove_file(operator.join("auth.json")).unwrap();
    fs::create_dir(operator.join(".auth")).unwrap();
    let user = "{\"token\":\"auth-secret-1234\"}";
    fs::write(operator.join(".auth/user"), user).unwrap();
    fs::write(operator.join(".auth/machine_id"), "machine-5678").unwrap();
    let (invocation, _rows, argv) = cold_ok(&fixture, &fixture.input(None));
    let at = argv.iter().position(|arg| arg == "--config-dir").unwrap();
    let staged = PathBuf::from(&argv[at + 1]).join(".auth");
    assert_eq!(staged, fixture.home.join(".auth"));
    assert_eq!(fs::read_to_string(staged.join("user")).unwrap(), user);
    assert_eq!(
        fs::read_to_string(staged.join("machine_id")).unwrap(),
        "machine-5678"
    );
    assert!(invocation
        .stderr
        .contains("staged token [secret:QODER_AUTH_CREDENTIAL]"));
    assert!(!invocation.stderr.contains("auth-secret-1234"));
}

#[test]
fn qoder_driver_rejoins_a_confirmed_warm_turn_and_replaces_a_drifted_one() {
    let mut fixture = Fixture::new("1.2.1", &tool_rows());
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let input = fixture.input(Some("1.2.1"));
    let (result, argv) = invoke(&fixture, &input, Some(offered));
    let (invocation, rows) = result.unwrap();
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Resumed);
    assert!(argv.contains(&"--resume".to_string()));
    assert!(!argv.contains(&"--session-id".to_string()));
    let started = harness_row(&rows);
    assert_eq!(started["launch"], "resumed");
    assert_eq!(started["root_session"]["id"], offered);

    // Version drift declines the offer and launches the cold replacement.
    fixture.rows(&tool_rows());
    fs::write(fixture.root.join("version.txt"), "1.2.0\n").unwrap();
    let (result, argv) = invoke(&fixture, &input, Some(offered));
    let (invocation, rows) = result.unwrap();
    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Cold);
    assert!(argv.contains(&"--session-id".to_string()));
    assert!(!argv.contains(&"--resume".to_string()));
    let started = harness_row(&rows);
    assert_eq!(started["launch"], "cold");
    assert_eq!(started["resume_refusal"], "unverified-harness");
    assert!(started.get("root_session").is_none());
}

/// Invoke a kept Qoder seat with an unsealed serving assessment so the
/// planned offer declines and the harness exits before emitting a row.
/// `auth` stages its content as the operator's `~/.qoder/auth.json`.
fn decline_invocation(site: &str, auth: Option<&str>) -> Invoked {
    let (_dir, root, work, home) = base(site);
    let mut input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        Some("1.2.1"),
    );
    input
        .as_object_mut()
        .unwrap()
        .remove(crate::native_controls::SERVING_INPUTS);
    let bin = executable(
        &root,
        "qodercli",
        "#!/bin/sh\nif [ \"$1\" = --version ]; then echo 1.2.1; exit 0; fi\ncat >/dev/null\nexit 1\n",
    )
    .to_string_lossy()
    .into_owned();
    let seat = SeatArgv::parse_for(AdapterKind::Qoder, &strings(&["-m", "Fast"]));
    let ctx = launch_ctx(&bin, &seat, work.to_str().unwrap(), &input);
    let ctx = LaunchContext {
        session: Some("32786eb8-d649-4c35-9110-c8c87a1cdb7d"),
        ..ctx
    };
    let Some(secret) = auth else {
        return invoke_kind(AdapterKind::Qoder, &ctx, false);
    };
    let operator_home = root.join("operator-home");
    fs::create_dir_all(operator_home.join(".qoder")).unwrap();
    fs::write(operator_home.join(".qoder/auth.json"), secret).unwrap();
    let mut env = crate::env_guard::EnvGuard::lock();
    env.set("HOME", &operator_home);
    invoke_kind(AdapterKind::Qoder, &ctx, false)
}

#[test]
fn qoder_driver_cold_decline_row_is_published_when_the_stream_never_starts() {
    let (_, rows) = decline_invocation("qoder-decline", None).unwrap();
    let row = rows
        .iter()
        .find_map(|(_, row)| (row["step"] == "harness-started").then(|| row.clone()))
        .expect("cold decline row");
    assert_eq!(row["launch"], "cold");
    assert_eq!(row["resume_refusal"], "restrictions-unavailable");
}

#[test]
fn qoder_driver_decline_row_that_a_staged_secret_masks_is_refused() {
    let err = match decline_invocation("qoder-decline-masked", Some("restrictions-unavailable")) {
        Err(err) => err,
        Ok(_) => panic!("a masked decline row must refuse"),
    };
    assert!(
        matches!(err, DriverError::MaskedQoder(ref msg) if msg.contains("decline losslessly")),
        "{err:?}"
    );
}

#[test]
fn qoder_driver_propagates_kept_turn_errors() {
    let fixture = Fixture::new("1.2.1", &tool_rows());
    let input = fixture.input(None);
    fs::create_dir(fixture.home.join(".brokkr-kept-session.json")).unwrap();
    let (result, _) = invoke(&fixture, &input, None);
    let err = result.err().expect("marker directory collision must fail");
    assert!(err.to_string().contains("marker"), "{err:?}");
}

#[test]
fn qoder_driver_keeps_no_root_when_the_standing_does_not_qualify() {
    let fixture = Fixture::new("1.2.1", &tool_rows());
    let mut input = fixture.input(None);
    input["resume_context"]["assessment"] = Value::Null;
    let (invocation, rows, argv) = cold_ok(&fixture, &input);
    assert!(argv.contains(&"--session-id".to_string()));
    let started = harness_row(&rows);
    assert!(started.get("root_session").is_none());
    assert_eq!(
        invocation.session_meta["transcript"]["kind"],
        "qoder-session"
    );
}

#[test]
fn qoder_operator_directory_reads_home() {
    let fixture = Fixture::new("1.2.1", "");
    let operator = qoder::operator_dir().unwrap();
    assert!(operator.ends_with(".qoder"));
    assert_eq!(
        operator.parent(),
        Some(fixture.root.join("operator-home").as_path())
    );
    let _ = fixture.argv_log;
}
