use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::launch::Plan;
use super::models::{self, Pin};
use super::session::{self, Identity};
use super::stage::{self, Credential};
use super::VibeDriver;
use crate::adapter_data::AdapterKind;
use crate::adapters::tests::binding;
use crate::adapters::vibe::oidc_tests::TestCoordinator;
use crate::drivers::secret_mask::{AttemptSecrets, StagedRead};
use crate::drivers::tests::helpers::{kept_session_input, launch_ctx, strings};
use crate::drivers::{DriverError, HarnessDriver, SeatArgv};
use crate::env_guard::EnvGuard;
use crate::native_controls::{
    SealedAssessment, SealedBoundary, SealedServers, SealedServing, SERVING_INPUTS,
};

fn scratch_input(root: &Path) -> serde_json::Value {
    let scratch = root.join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    let work = root.join("work");
    fs::create_dir_all(&work).unwrap();
    json!({
        "scratch_dir": scratch,
        "workdir": work,
        "result_path": work.join("result.json"),
    })
}

fn unboxed_input(root: &Path) -> serde_json::Value {
    let mut input = scratch_input(root);
    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed
        .isolation
        .resume
        .insert("vibe-work-site".into(), SealedAssessment::Measured);
    input[SERVING_INPUTS] = sealed.value();
    input
}

fn plan(root: &Path, args: &[&str], input: &serde_json::Value) -> Result<Plan, DriverError> {
    let seat = SeatArgv::parse_for(AdapterKind::Vibe, &strings(args));
    let work = root.join("work");
    let workdir = work.to_str().unwrap();
    let mut ctx = launch_ctx("vibe", &seat, workdir, input);
    ctx.services.vibe = Some(std::rc::Rc::new(TestCoordinator::default()));
    VibeDriver.plan_launch(&ctx, false)
}

const PIN_ARGS: [&str; 4] = ["--model", "mistral-large-4-0", "--thinking", "low"];

fn seat() -> SeatArgv {
    SeatArgv::parse_for(AdapterKind::Vibe, &strings(&PIN_ARGS))
}

fn default_plan(fixture: &EnvFixture) -> Result<Plan, DriverError> {
    plan(&fixture.root, &PIN_ARGS, &fixture.input)
}

struct EnvFixture {
    env: EnvGuard,
    _dir: tempfile::TempDir,
    root: PathBuf,
    operator: PathBuf,
    input: serde_json::Value,
}

fn env_fixture(key: Option<&str>, boxed: bool) -> EnvFixture {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let operator = dir.path().join("operator");
    fs::create_dir(&operator).unwrap();
    env.set("HOME", operator.to_str().unwrap());
    match key {
        Some(key) => env.set("MISTRAL_API_KEY", key),
        None => env.remove("MISTRAL_API_KEY"),
    }
    let root = dir.path().join("seat");
    fs::create_dir(&root).unwrap();
    let input = if boxed {
        boxed_input(&root)
    } else {
        unboxed_input(&root)
    };
    EnvFixture {
        env,
        _dir: dir,
        root,
        operator,
        input,
    }
}

fn incidental_oidc(body: impl AsRef<[u8]>) -> (EnvFixture, PathBuf) {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    let vibe = fixture.operator.join(".vibe");
    fs::create_dir_all(&vibe).unwrap();
    let oidc = vibe.join("oidc_tokens.json");
    fs::write(&oidc, body.as_ref()).unwrap();
    (fixture, oidc)
}

fn credential_error(key: Option<std::ffi::OsString>, home: Option<PathBuf>, boxed: bool) -> String {
    stage::resolve_credential_with(key, home, boxed)
        .err()
        .unwrap()
        .to_string()
}

fn oidc_apply_home(dir: &tempfile::TempDir) -> (PathBuf, PathBuf) {
    let source = dir.path().join("vibe");
    fs::create_dir(&source).unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    (source, home)
}

fn apply(
    home: &Path,
    source: &Path,
    masks: &AttemptSecrets,
) -> Result<(Vec<u8>, std::collections::HashSet<String>), stage::Error> {
    stage::apply(home, None, || {
        stage::read_credentials(source, home, &|key, bytes| masks.add_mask_only(key, bytes))
    })
}

fn apply_error(home: &Path, source: PathBuf) -> String {
    apply(home, &source, &AttemptSecrets::new(Vec::new()))
        .unwrap_err()
        .to_string()
}

#[test]
fn models_cover_aliases_ids_and_per_model_efforts() {
    for (model, effort, served) in [
        ("vibe-mistral-large-4", "low", "mistral-large-4-0"),
        ("mistral-large-4-0", "medium", "mistral-large-4-0"),
        ("vibe-mistral-5-flash", "off", "mistral-5-0-flash"),
        ("mistral-5-0-flash", "high", "mistral-5-0-flash"),
        ("vibe-mistral-5-nano", "low", "mistral-5-0-nano"),
        ("mistral-5-0-nano", "max", "mistral-5-0-nano"),
    ] {
        let pin = Pin::read(Some(model), Some(effort)).unwrap();
        assert_eq!((pin.served, pin.effort.as_str()), (served, effort));
    }
    let missing = Pin::read(None, Some("low")).unwrap_err();
    assert!(matches!(missing, models::Error::MissingPin));
    assert_eq!(
        missing.to_string(),
        "vibe seat needs a model pin (--model) and a thinking level pin (--thinking)"
    );
    assert!(matches!(
        Pin::read(Some("mistral-large-4-0"), None).unwrap_err(),
        models::Error::MissingPin
    ));
    let plain_model = Pin::read(Some("-bad"), Some("low")).unwrap_err();
    assert!(matches!(plain_model, models::Error::NonePlain));
    assert_eq!(
        plain_model.to_string(),
        "vibe seat requires a plain model id and thinking level"
    );
    assert!(matches!(
        Pin::read(Some("mistral-large-4-0"), Some("bad effort")).unwrap_err(),
        models::Error::NonePlain
    ));
    let unknown = Pin::read(Some("no-such-model"), Some("low")).unwrap_err();
    assert!(matches!(
        unknown,
        models::Error::Model { measured: "3.2.9" }
    ));
    assert_eq!(
        unknown.to_string(),
        "vibe model is outside the measured 3.2.9 catalogue"
    );
    let models::Error::Effort { model, allowed } =
        Pin::read(Some("mistral-large-4-0"), Some("max")).unwrap_err()
    else {
        panic!("expected a typed effort refusal");
    };
    assert_eq!(
        (model, allowed.as_str()),
        ("mistral-large-4-0", "low, medium, high")
    );
    assert_eq!(
        Pin::read(Some("mistral-5-0-flash"), Some("max"))
            .unwrap_err()
            .to_string(),
        "vibe model 'mistral-5-0-flash' does not offer the requested thinking level; choose off, low, medium, high"
    );
}

#[test]
fn mistral_5_nano_refuses_medium_and_admits_max() {
    let pin = Pin::read(Some("mistral-5-0-nano"), Some("max")).unwrap();
    assert_eq!(
        (pin.served, pin.effort.as_str()),
        ("mistral-5-0-nano", "max")
    );
    let error = Pin::read(Some("vibe-mistral-5-nano"), Some("medium")).unwrap_err();
    assert_eq!(
        error.to_string(),
        "vibe model 'mistral-5-0-nano' does not offer the requested thinking level; choose off, low, high, max"
    );
    let models::Error::Effort { model, allowed } = error else {
        panic!("expected a typed effort refusal, got {error:?}");
    };
    assert_eq!(model, "mistral-5-0-nano");
    assert_eq!(allowed, "off, low, high, max");
}

#[test]
fn credentials_resolve_fail_closed_and_refuse_oidc_unboxed() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let missing =
        "vibe sign-in is unavailable: set MISTRAL_API_KEY or sign in to ~/.vibe/oidc_tokens.json";
    let file = "vibe credential file 'oidc_tokens.json' is not a regular file";
    assert!(matches!(
        stage::resolve_credential_with(Some("key".into()), None, false).unwrap(),
        Credential::ApiKey { .. }
    ));
    assert_eq!(credential_error(Some("".into()), None, false), missing);
    assert_eq!(credential_error(None, None, false), missing);
    let vibe = home.join(".vibe");
    fs::create_dir(&vibe).unwrap();
    assert_eq!(credential_error(None, Some(home.clone()), false), missing);
    let target = dir.path().join("outside");
    fs::write(&target, "{}").unwrap();
    let oidc = vibe.join("oidc_tokens.json");
    std::os::unix::fs::symlink(&target, &oidc).unwrap();
    assert_eq!(credential_error(None, Some(home.clone()), true), file);
    fs::remove_file(&oidc).unwrap();
    fs::create_dir(&oidc).unwrap();
    assert_eq!(credential_error(None, Some(home.clone()), true), file);
    fs::remove_dir(&oidc).unwrap();
    fs::write(&oidc, r#"{"refresh_token":"r","access_token":"a"}"#).unwrap();
    assert_eq!(
        credential_error(None, Some(home.clone()), false),
        "vibe OIDC credential requires boxed hands: an unboxed seat can read VIBE_HOME/oidc_tokens.json"
    );
    assert!(matches!(
        stage::resolve_credential_with(None, Some(home), true).unwrap(),
        Credential::Oidc { .. }
    ));
}

#[test]
fn staging_copies_only_the_measured_files_and_writes_strict_config() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("vibe");
    fs::create_dir(&source).unwrap();
    for (name, body) in [
        ("auth_mechanism.json", r#"{"mechanism":"oidc"}"#),
        (
            "oidc_tokens.json",
            r#"{"refresh_token":"REFRESH-SECRET","access_token":"ACCESS-SECRET","empty":"","array":["A",5,null],"nested":{"x":"B"},"flag":true}"#,
        ),
        ("model_catalog_cache.json", r#"{"models":[]}"#),
        ("config.toml", "enable_telemetry = true\n"),
    ] {
        fs::write(source.join(name), body).unwrap();
        fs::set_permissions(source.join(name), fs::Permissions::from_mode(0o644)).unwrap();
    }
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    let masks = AttemptSecrets::new(Vec::new());
    let (host, refresh) = apply(&home, &source, &masks).unwrap();
    let mut names: Vec<String> = fs::read_dir(&home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "auth_mechanism.json",
            "config.toml",
            "model_catalog_cache.json",
        ]
    );
    for name in names {
        let meta = fs::symlink_metadata(home.join(&name)).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{name}");
    }
    assert_eq!(
        fs::read_to_string(home.join("config.toml")).unwrap(),
        stage::config_toml(None)
    );
    let config = stage::config_toml(None);
    for line in [
        "enable_telemetry = false",
        "enable_auto_update = false",
        "enable_update_checks = false",
        "enable_otel = false",
        "enable_subagents = false",
        "enable_connectors = false",
        "enable_background_processes = false",
    ] {
        assert!(config.lines().any(|row| row == line), "{line}");
    }
    assert_eq!(host, fs::read(source.join(stage::OIDC_FILE)).unwrap());
    assert_eq!(
        refresh,
        std::collections::HashSet::from(["REFRESH-SECRET".to_owned()])
    );
    for token in ["REFRESH-SECRET", "ACCESS-SECRET", "A", "B"] {
        assert_eq!(
            crate::secret::mask_projected(token, &masks.current()),
            "[secret:VIBE_OIDC_TOKEN]"
        );
    }
    assert!(matches!(
        stage::read_oidc_secrets(b"{not json"),
        StagedRead::Unparseable
    ));
    assert!(matches!(
        stage::read_oidc_secrets(br#"{"access_token":"abc"}"#),
        StagedRead::Valid(_)
    ));
}

#[test]
fn oidc_staging_refuses_empty_and_duplicate_members_and_masks_both() {
    assert!(matches!(
        stage::checked_seat(
            vec![0; stage::CREDENTIAL_LIMIT as usize + 1],
            &std::collections::HashSet::new()
        ),
        Err(stage::Error::CredentialTooLarge {
            file: stage::OIDC_FILE,
            limit: stage::CREDENTIAL_LIMIT
        })
    ));

    let dir = tempfile::tempdir().unwrap();
    let (source, home) = oidc_apply_home(&dir);
    let oidc = source.join("oidc_tokens.json");
    let apply = |body: &str| {
        fs::write(&oidc, body).unwrap();
        apply_error(&home, source.clone())
    };
    assert_eq!(
        apply("{}"),
        "vibe credential file 'oidc_tokens.json' carries no credential entry"
    );
    assert_eq!(
        apply(r#"{"access_token":"A","access_token":"B"}"#),
        "vibe credential file 'oidc_tokens.json' contains a duplicate JSON member"
    );
    assert_eq!(
        stage::Error::CredentialEmpty("x").to_string(),
        "vibe credential file 'x' carries no credential entry"
    );
    assert_eq!(
        stage::Error::CredentialDuplicate("x").to_string(),
        "vibe credential file 'x' contains a duplicate JSON member"
    );
    assert!(matches!(
        stage::read_oidc_secrets(b"{}"),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));
    let StagedRead::Invalid { secrets } =
        stage::read_oidc_secrets(br#"{"access_token":"A","access_token":"B"}"#)
    else {
        panic!("a duplicate member must invalidate the refresh");
    };
    assert_eq!(
        secrets,
        vec![
            ("VIBE_OIDC_TOKEN", b"A".to_vec()),
            ("VIBE_OIDC_TOKEN", b"B".to_vec()),
        ]
    );
    let nested = stage::read_oidc_secrets(br#"{"a":{"x":"A"},"a":{"x":"B"}}"#);
    assert!(matches!(nested, StagedRead::Invalid { secrets } if secrets.len() == 2));
    assert!(matches!(
        stage::read_oidc_secrets(br#"{"a":{"x":"A","x":"B"}}"#),
        StagedRead::Invalid { secrets } if secrets.len() == 2
    ));
    assert!(matches!(
        stage::read_oidc_secrets(br#"{"x":1}"#),
        StagedRead::Invalid { secrets } if secrets.is_empty()
    ));
    let missing = dir.path().join("absent-source");
    assert_eq!(
        stage::preview_oidc(&missing).error.unwrap().to_string(),
        "vibe sign-in is unavailable: set MISTRAL_API_KEY or sign in to ~/.vibe/oidc_tokens.json"
    );
    let non_file = source_with(&dir, r#"{"token":"ok"}"#);
    fs::remove_file(non_file.join("oidc_tokens.json")).unwrap();
    fs::create_dir(non_file.join("oidc_tokens.json")).unwrap();
    assert_eq!(
        stage::preview_oidc(&non_file).error.unwrap().to_string(),
        "vibe credential file 'oidc_tokens.json' is not a regular file"
    );
    assert_eq!(
        stage::preview_oidc(&source_with(&dir, "{}"))
            .error
            .unwrap()
            .to_string(),
        "vibe credential file 'oidc_tokens.json' carries no credential entry"
    );
    let big_source = dir.path().join("big-source");
    fs::create_dir(&big_source).unwrap();
    fs::write(
        big_source.join("oidc_tokens.json"),
        vec![b'x'; 1024 * 1024 + 1],
    )
    .unwrap();
    assert!(stage::preview_oidc(&big_source)
        .error
        .unwrap()
        .to_string()
        .contains("exceeds the 1048576-byte staging bound"));
}

fn watch_oidc_file(dir: &tempfile::TempDir, file: &Path, body: &str) -> AttemptSecrets {
    fs::write(file, body).unwrap();
    let secrets = AttemptSecrets::new(Vec::new());
    let preview = stage::preview_oidc(&source_with(dir, body));
    assert!(preview.error.is_none());
    secrets.watch_staged(
        file.to_path_buf(),
        crate::drivers::secret_mask::sha256(body.as_bytes()),
        preview.secrets,
        stage::read_oidc_secrets,
    );
    secrets
}

fn assert_oidc_empty(home: &Path, source: &Path, oidc: &Path, body: &str) {
    fs::write(oidc, body).unwrap();
    assert_eq!(
        apply_error(home, source.to_path_buf()),
        "vibe credential file 'oidc_tokens.json' carries no credential entry",
        "{body}"
    );
}

#[test]
fn oidc_credential_shapes_require_a_nonempty_token_entry() {
    let dir = tempfile::tempdir().unwrap();
    let (source, home) = oidc_apply_home(&dir);
    let oidc = source.join("oidc_tokens.json");
    for body in [
        r#"{"access_token":"","token_type":"Bearer"}"#,
        r#"{"note":"signed out"}"#,
        r#"{"refresh_token":"only-refresh"}"#,
        r#"["A",{"x":"B"}]"#,
    ] {
        assert_oidc_empty(&home, &source, &oidc, body);
        assert!(
            matches!(
                stage::read_oidc_secrets(body.as_bytes()),
                StagedRead::Invalid { secrets } if !secrets.is_empty() || body.starts_with('[')
            ),
            "{body}"
        );
    }
    let duplicate_preview = stage::preview_oidc(&source_with(
        &dir,
        r#"{"access_token":"A","access_token":"B"}"#,
    ));
    assert_eq!(
        duplicate_preview.error.unwrap().to_string(),
        "vibe credential file 'oidc_tokens.json' contains a duplicate JSON member"
    );
    assert_eq!(duplicate_preview.secrets.len(), 2);
}

#[test]
fn oidc_watched_refresh_masks_both_duplicate_values_and_latches() {
    let dir = tempfile::tempdir().unwrap();
    // A watched refresh with duplicate new members teaches the mask BOTH
    // values and latches the violation before any warning can print either.
    let watched = dir.path().join("watched.json");
    let secrets = watch_oidc_file(&dir, &watched, r#"{"access_token":"OLD"}"#);
    fs::write(&watched, br#"{"access_token":"A","access_token":"B"}"#).unwrap();
    secrets.refresh();
    assert!(matches!(
        secrets.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { .. })
    ));
    {
        let bindings = secrets.current();
        let masked = crate::secret::mask_projected("warn A and B", &bindings);
        assert_eq!(
            masked,
            "warn [secret:VIBE_OIDC_TOKEN] and [secret:VIBE_OIDC_TOKEN]"
        );
    }
    assert!(matches!(
        secrets.verify_staged(),
        Err(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { .. })
    ));
    // An entry-less replacement is a staging violation too, with no stale prefix.
    let empty = dir.path().join("empty.json");
    for body in [
        "{}",
        r#"{"access_token":"","token_type":"Bearer"}"#,
        r#"{"note":"signed out"}"#,
        r#"{"refresh_token":"only-refresh"}"#,
        r#"{"access_token":"a","tenant":[{"refresh_token":"nested"}]}"#,
    ] {
        let fresh = watch_oidc_file(&dir, &empty, r#"{"access_token":"OLD"}"#);
        fs::write(&empty, body).unwrap();
        assert!(
            matches!(
                fresh.verify_staged(),
                Err(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { .. })
            ),
            "{body}"
        );
    }
}

fn source_with(dir: &tempfile::TempDir, body: &str) -> PathBuf {
    let source = dir.path().join(format!("source-{}", body.len()));
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("oidc_tokens.json"), body).unwrap();
    source
}

#[test]
fn config_renders_boxed_mcp_and_escapes_strings() {
    let boxed = stage::config_toml(Some(&(
        "brokkr".into(),
        vec!["hands".into(), "serve".into(), "a\"b".into()],
    )));
    assert!(boxed.contains("enable_mcp = true"), "{boxed}");
    assert!(boxed.contains("enabled_tools = [\"brokkr*\"]"), "{boxed}");
    assert!(boxed.contains("[[mcp_servers]]"), "{boxed}");
    assert!(boxed.contains("name = \"brokkr\""), "{boxed}");
    assert!(boxed.contains("transport = \"stdio\""), "{boxed}");
    assert!(boxed.contains("command = \"brokkr\""), "{boxed}");
    assert!(
        boxed.contains("args = [\"hands\", \"serve\", \"a\\\"b\"]"),
        "{boxed}"
    );
    let escaped = stage::config_toml(Some(&("a\"b\\c\n\r\t\u{7}".into(), vec![])));
    assert!(
        escaped.contains("command = \"a\\\"b\\\\c\\n\\r\\t\\u0007\""),
        "{escaped}"
    );
}

#[test]
fn staging_refuses_bad_entries_and_oversized_or_malformed_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::write(&home, "not a directory").unwrap();
    assert_eq!(
        apply_error(&home, dir.path().join("x")),
        "vibe home refuses staged entry 'VIBE_HOME' that is not a regular file"
    );
    fs::remove_file(&home).unwrap();
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(home.join("config.toml")).unwrap();
    assert_eq!(
        apply_error(&home, dir.path().join("x")),
        "vibe home refuses staged entry 'config.toml' that is not a regular file"
    );
    fs::remove_dir(home.join("config.toml")).unwrap();
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    let oidc = source.join("oidc_tokens.json");
    fs::write(&oidc, b"{}").unwrap();
    fs::create_dir(source.join("auth_mechanism.json")).unwrap();
    assert_eq!(
        apply_error(&home, source.clone()),
        "vibe credential file 'auth_mechanism.json' is not a regular file"
    );
    fs::remove_dir(source.join("auth_mechanism.json")).unwrap();
    fs::write(&oidc, vec![b'x'; 1024 * 1024 + 1]).unwrap();
    assert!(apply_error(&home, source.clone()).contains("exceeds the 1048576-byte staging bound"));
    fs::write(&oidc, b"{bad").unwrap();
    assert_eq!(
        apply_error(&home, source),
        "vibe credential file 'oidc_tokens.json' is not valid JSON"
    );
    let missing = dir.path().join("no-such-home");
    assert!(
        apply_error(&missing, dir.path().join("x")).starts_with("could not stage the vibe home:")
    );
    let not_dir = dir.path().join("not-dir");
    fs::write(&not_dir, "x").unwrap();
    assert!(apply_error(&home, not_dir).starts_with("could not stage the vibe home:"));
    let empty = dir.path().join("empty");
    fs::create_dir(&empty).unwrap();
    assert_eq!(
        apply_error(&home, empty),
        "vibe sign-in is unavailable: set MISTRAL_API_KEY or sign in to ~/.vibe/oidc_tokens.json"
    );
    assert_eq!(
        stage::Error::CredentialTooLarge {
            file: "x",
            limit: 1
        }
        .to_string(),
        "vibe credential file 'x' exceeds the 1-byte staging bound"
    );
    assert_eq!(
        stage::Error::CredentialMalformed("x").to_string(),
        "vibe credential file 'x' is not valid JSON"
    );
}

#[test]
fn staging_metadata_helper_reports_absence_and_lookup_errors() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("present");
    fs::write(&file, "x").unwrap();
    assert!(stage::existing(&file).unwrap().is_some());
    assert!(stage::existing(&dir.path().join("absent"))
        .unwrap()
        .is_none());
    let invalid = Path::new("bad\0path");
    assert!(matches!(stage::existing(invalid), Err(stage::Error::Io(_))));
}

#[test]
fn staging_refuses_symlinks_and_clears_stale_files() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("elsewhere"), &link).unwrap();
    assert!(stage::write_private(&link, b"x").is_err());
    fs::write(home.join("model_catalog_cache.json"), b"old").unwrap();
    let source = dir.path().join("valid");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("oidc_tokens.json"), br#"{"access_token":"t"}"#).unwrap();
    apply(&home, &source, &AttemptSecrets::new(Vec::new())).unwrap();
    assert!(!home.join("model_catalog_cache.json").exists());
}

#[test]
fn teardown_makes_readonly_vibe_files_writable_and_skips_non_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vh");
    let nested = root.join("logs/session/plugins/packages");
    fs::create_dir_all(&nested).unwrap();
    let file = nested.join("readonly.txt");
    fs::write(&file, "x").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&nested, fs::Permissions::from_mode(0o555)).unwrap();
    fs::set_permissions(root.join("logs"), fs::Permissions::from_mode(0o555)).unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    stage::make_writable_tree(&root);
    assert_ne!(fs::metadata(&file).unwrap().permissions().mode() & 0o200, 0);
    assert_ne!(
        fs::metadata(&nested).unwrap().permissions().mode() & 0o200,
        0
    );
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o644
    );
    stage::make_writable_tree(&dir.path().join("absent"));
    fs::remove_dir_all(&root).unwrap();
    assert!(!root.exists());
    let single = dir.path().join("single");
    fs::write(&single, "x").unwrap();
    fs::set_permissions(&single, fs::Permissions::from_mode(0o444)).unwrap();
    stage::make_writable_tree(&single);
    assert_ne!(
        fs::metadata(&single).unwrap().permissions().mode() & 0o200,
        0
    );
}

#[test]
fn launch_plan_stages_private_env_argv_and_cleans_readonly_home_on_drop() {
    let mut fixture = env_fixture(Some("vibe-api-key-secret"), false);
    fixture.env.remove("LANG");
    fixture.env.remove("LC_ALL");
    let plan = plan(
        &fixture.root,
        &["--model", "mistral-large-4-0", "--thinking", "low"],
        &fixture.input,
    )
    .unwrap();
    assert_eq!(plan.pin.served, "mistral-large-4-0");
    assert_eq!(plan.pin.effort, "low");
    assert!(plan.offered.is_none());
    assert!(plan.decline.is_none());
    assert!(!plan.transcript);
    assert!(!plan.boxed);
    let workdir = fixture.root.join("work").canonicalize().unwrap();
    let work_text = workdir.to_str().unwrap();
    assert_eq!(plan.directory, workdir);
    let argv = &plan.argv;
    assert!(argv.windows(2).any(|pair| pair == ["--workdir", work_text]));
    assert!(!argv.iter().any(|part| part == "--trust"));
    assert!(argv
        .windows(2)
        .any(|pair| pair == ["--model", "mistral-large-4-0"]));
    assert!(argv.windows(2).any(|pair| pair == ["--thinking", "low"]));
    assert!(argv
        .windows(2)
        .any(|pair| pair == ["--output", "streaming"]));
    assert!(argv
        .windows(2)
        .any(|pair| pair == ["--session-id", &plan.session_id]));
    assert!(argv.iter().any(|part| part == "--auto-approve"));
    assert!(!argv.iter().any(|part| part == "--enabled-tools"));
    assert!(argv.windows(2).any(|pair| pair[0] == "--prompt-file"));
    assert!(argv.windows(2).any(|pair| pair[0] == "--output-dir"));
    let prompt = argv
        .windows(2)
        .find(|pair| pair[0] == "--prompt-file")
        .map(|pair| pair[1].clone())
        .unwrap();
    assert_eq!(fs::read_to_string(prompt).unwrap(), "hi");
    let env_home = plan.env["HOME"].to_str().unwrap().to_owned();
    let turn = plan
        .vibe_home
        .parent()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(env_home.starts_with(&turn));
    assert_ne!(env_home, fixture.operator.to_str().unwrap());
    assert_eq!(plan.env["VIBE_TOKEN_STORE"], "file");
    assert_eq!(
        plan.env["VIBE_HOME"].to_str().unwrap(),
        plan.vibe_home.to_str().unwrap()
    );
    assert_eq!(plan.env["MISTRAL_API_KEY"], "vibe-api-key-secret");
    assert_eq!(plan.env["LANG"], "C.UTF-8");
    assert!(!plan.env.contains_key("LC_ALL"));
    assert_eq!(
        fs::read_to_string(plan.vibe_home.join("config.toml")).unwrap(),
        stage::config_toml(None)
    );
    let readonly = plan.vibe_home.join("logs/session/plugins/packages");
    fs::create_dir_all(&readonly).unwrap();
    fs::write(readonly.join("file"), "x").unwrap();
    fs::set_permissions(readonly.join("file"), fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&readonly, fs::Permissions::from_mode(0o555)).unwrap();
    let turn_dir = plan.vibe_home.parent().unwrap().to_path_buf();
    drop(plan);
    assert!(
        !turn_dir.exists(),
        "turn root was not removed: {}",
        turn_dir.display()
    );
}

#[test]
fn launch_plan_refuses_bad_flags_models_efforts_and_authored_options() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    for (args, expected) in [
        (
            &["--model", "mistral-large-4-0"][..],
            "vibe seat needs a model pin",
        ),
        (&[][..], "vibe seat needs a model pin"),
        (
            &["--model", "no-such", "--thinking", "low"][..],
            "outside the measured 3.2.9 catalogue",
        ),
        (
            &["--model", "mistral-large-4-0", "--thinking", "max"][..],
            "does not offer the requested thinking level",
        ),
        (
            &["--model", "mistral-large-4-0", "--thinking", "low", "--foo"][..],
            "vibe does not admit these seat arguments",
        ),
    ] {
        let Err(DriverError::MaskedVibe(words)) = plan(&fixture.root, args, &fixture.input) else {
            panic!("expected masked refusal for {args:?}");
        };
        assert!(words.contains(expected), "{args:?}: {words}");
    }
}

#[test]
fn pin_refusal_masks_the_operator_key_before_validating_arguments() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    for (args, expected) in [
        (
            &["--model", "vibe-api-key-secret", "--thinking", "low"][..],
            "vibe model is outside the measured 3.2.9 catalogue",
        ),
        (
            &[
                "--model",
                "mistral-large-4-0",
                "--thinking",
                "vibe-api-key-secret",
            ][..],
            "vibe model 'mistral-large-4-0' does not offer the requested thinking level; \
             choose low, medium, high",
        ),
    ] {
        let Err(DriverError::MaskedVibe(words)) = plan(&fixture.root, args, &fixture.input) else {
            panic!("expected masked pin refusal for {args:?}");
        };
        assert_eq!(words, expected);
        assert!(!words.contains("vibe-api-key-secret"));
    }
}

#[test]
fn pin_refusal_masks_oidc_tokens_before_validating_arguments() {
    let fixture = env_fixture(None, true);
    let vibe = fixture.operator.join(".vibe");
    fs::create_dir_all(&vibe).unwrap();
    const TOKEN: &str = "oidc-access-token-sentinel";
    fs::write(
        vibe.join("oidc_tokens.json"),
        format!(r#"{{"access_token":"{TOKEN}"}}"#),
    )
    .unwrap();
    for (args, expected) in [
        (
            &["--model", TOKEN, "--thinking", "low"][..],
            "vibe model is outside the measured 3.2.9 catalogue",
        ),
        (
            &["--model", "mistral-large-4-0", "--thinking", TOKEN][..],
            "vibe model 'mistral-large-4-0' does not offer the requested thinking level; \
             choose low, medium, high",
        ),
    ] {
        let Err(DriverError::MaskedVibe(words)) = plan(&fixture.root, args, &fixture.input) else {
            panic!("expected masked OIDC pin refusal for {args:?}");
        };
        assert_eq!(words, expected);
        assert!(!words.contains(TOKEN), "{words}");
    }
}

#[test]
fn api_key_launch_masks_incidental_oidc_and_selected_oidc_preview_refuses() {
    const TOKEN: &str = "incidental-oidc-token";
    let (fixture, oidc) = incidental_oidc(format!(r#"{{"access_token":"{TOKEN}"}}"#));
    let Err(DriverError::MaskedVibe(words)) = plan(
        &fixture.root,
        &["--model", "mistral-large-4-0", "--thinking", TOKEN],
        &fixture.input,
    ) else {
        panic!("the incidental OIDC token must be masked before pin validation");
    };
    assert_eq!(
        words,
        "vibe model 'mistral-large-4-0' does not offer the requested thinking level; \
         choose low, medium, high"
    );
    assert!(default_plan(&fixture).is_ok());
    fs::remove_file(&oidc).unwrap();
    fs::create_dir(&oidc).unwrap();
    let Err(DriverError::MaskedVibe(words)) = default_plan(&fixture) else {
        panic!("a non-regular incidental OIDC must fail closed");
    };
    assert_eq!(
        words,
        "vibe credential file 'oidc_tokens.json' is not a regular file"
    );
    drop(fixture);
    for (body, expected) in [
        ("{bad", "is not valid JSON"),
        ("{}", "carries no credential entry"),
        (
            r#"{"access_token":"A","access_token":"B"}"#,
            "contains a duplicate JSON member",
        ),
    ] {
        let boxed = env_fixture(None, true);
        let vibe = boxed.operator.join(".vibe");
        fs::create_dir_all(&vibe).unwrap();
        fs::write(vibe.join("oidc_tokens.json"), body).unwrap();
        let Err(DriverError::MaskedVibe(words)) = default_plan(&boxed) else {
            panic!("selected OIDC must fail before pin validation");
        };
        assert!(words.contains(expected), "{expected}: {words}");
    }
}

#[test]
fn api_key_launch_fails_closed_on_duplicate_incidental_oidc_values() {
    let (fixture, _) = incidental_oidc(
        r#"{"access_token":"first-duplicate-token","access_token":"second-duplicate-token"}"#,
    );
    let Err(DriverError::MaskedVibe(words)) = plan(
        &fixture.root,
        &[
            "--model",
            "mistral-large-4-0",
            "--thinking",
            "second-duplicate-token",
        ],
        &fixture.input,
    ) else {
        panic!("duplicate incidental OIDC must fail closed before pin validation");
    };
    assert_eq!(
        words,
        "vibe credential file 'oidc_tokens.json' contains a duplicate JSON member"
    );
    assert!(!words.contains("first-duplicate-token"), "{words}");
    assert!(!words.contains("second-duplicate-token"), "{words}");
}

#[test]
fn api_key_launch_fails_closed_on_an_oversized_incidental_oidc_file() {
    let (fixture, _) = incidental_oidc(vec![b'x'; 1024 * 1024 + 1]);
    let Err(DriverError::MaskedVibe(words)) = default_plan(&fixture) else {
        panic!("an oversized incidental OIDC file must fail closed");
    };
    assert_eq!(
        words,
        "vibe credential file 'oidc_tokens.json' exceeds the 1048576-byte staging bound"
    );
}

#[test]
fn api_key_launch_fails_closed_on_a_truncated_incidental_oidc_file() {
    const SENTINEL: &str = "truncated-thinking-sentinel";
    let (fixture, _) = incidental_oidc(format!(r#"{{"access_token":"{SENTINEL}"#));
    let Err(DriverError::MaskedVibe(words)) = plan(
        &fixture.root,
        &["--model", "mistral-large-4-0", "--thinking", SENTINEL],
        &fixture.input,
    ) else {
        panic!("a malformed incidental OIDC file must fail closed");
    };
    assert_eq!(
        words,
        "vibe credential file 'oidc_tokens.json' is not valid JSON"
    );
    assert!(!words.contains(SENTINEL), "{words}");
}

#[test]
fn launch_plan_refuses_missing_or_unboxed_credentials_before_staging() {
    let fixture = env_fixture(None, false);
    let Err(DriverError::MaskedVibe(words)) = plan(
        &fixture.root,
        &["--model", "mistral-large-4-0", "--thinking", "low"],
        &fixture.input,
    ) else {
        panic!("expected credential refusal");
    };
    assert!(words.contains("vibe sign-in is unavailable"), "{words}");
    assert!(!fixture
        .root
        .join("scratch")
        .read_dir()
        .unwrap()
        .any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("brokkr-vibe-turn-")
        }));
    let vibe = fixture.operator.join(".vibe");
    fs::create_dir(&vibe).unwrap();
    fs::write(vibe.join("oidc_tokens.json"), r#"{"token":"secret"}"#).unwrap();
    let Err(DriverError::MaskedVibe(words)) = plan(
        &fixture.root,
        &["--model", "mistral-large-4-0", "--thinking", "low"],
        &fixture.input,
    ) else {
        panic!("expected OIDC boxing refusal");
    };
    assert!(
        words.contains("vibe OIDC credential requires boxed hands"),
        "{words}"
    );
    assert!(!words.contains("secret"), "{words}");
}

pub(crate) fn boxed_input(root: &Path) -> serde_json::Value {
    let mut input = scratch_input(root);
    let sealed = SealedServing {
        dialect: crate::native_controls::SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..Default::default()
        },
        spec: Some(brokkr_protocol::hands_data::HandsSpec::default()),
        isolation: crate::native_controls::SealedIsolation {
            cold: SealedAssessment::Measured,
            replacement: SealedAssessment::Measured,
            servers: SealedServers::Hands,
            resume: [("vibe-work-site-boxed".into(), SealedAssessment::Measured)].into(),
            ..Default::default()
        },
        ..Default::default()
    };
    input["artifact_root"] = json!(root.join("artifacts"));
    input["boundary"] = json!("namespace");
    input["hands"] = json!("boxed");
    input[SERVING_INPUTS] = sealed.value();
    input
}

#[test]
fn boxed_plan_generates_workspace_mcp_config_and_declines_undeclared_rejoin() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), true);
    let plan = plan(
        &fixture.root,
        &["--model", "vibe-mistral-5-flash", "--thinking", "off"],
        &fixture.input,
    )
    .unwrap();
    assert!(plan.boxed);
    assert_eq!(plan.pin.served, "mistral-5-0-flash");
    assert!(plan.argv.iter().any(|part| part == "--enabled-tools"));
    assert!(plan
        .argv
        .windows(2)
        .any(|pair| pair == ["--enabled-tools", "brokkr*"]));
    let config = fs::read_to_string(plan.vibe_home.join("config.toml")).unwrap();
    assert!(config.contains("enable_mcp = true"), "{config}");
    assert!(config.contains("[[mcp_servers]]"), "{config}");
    assert!(config.contains("args = [\"hands\", \"serve\""), "{config}");
    let seat = SeatArgv::parse_for(
        AdapterKind::Vibe,
        &strings(&["--model", "vibe-mistral-5-flash", "--thinking", "off"]),
    );
    let work = fixture.root.join("work");
    let mut ctx = launch_ctx("vibe", &seat, work.to_str().unwrap(), &fixture.input);
    ctx.session = Some("32786eb8-d649-4c35-9110-c8c87a1cdb7d");
    let replacement = VibeDriver.plan_launch(&ctx, false).unwrap();
    assert!(replacement.boxed);
    assert!(matches!(
        replacement.decline,
        Some(crate::drivers::kept_rejoin::Decline::Unsupported)
    ));
}

#[test]
fn pre_spawn_refuses_seat_bindings_that_displace_vibe_configuration() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    let plan = default_plan(&fixture).unwrap();
    let seat = seat();
    let work = fixture.root.join("work");
    let base = launch_ctx("vibe", &seat, work.to_str().unwrap(), &fixture.input);
    for name in [
        "VIBE_HOME",
        "VIBE_CWD",
        "VIBE_TOKEN_STORE",
        "HOME",
        "XDG_CONFIG_HOME",
        "MISTRAL_API_KEY",
        "XAI_API_KEY",
        "META_API_KEY",
        "OPENAI_API_KEY",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
    ] {
        let bad = crate::drivers::LaunchContext {
            secrets: AttemptSecrets::new(vec![binding(name, "bound-value")]),
            ..base.clone()
        };
        assert!(
            matches!(
                VibeDriver.pre_spawn_check(&plan, &bad),
                Err(DriverError::MaskedVibe(words))
                    if words == format!("vibe cannot bind the configuration variable {name}")
            ),
            "{name}"
        );
    }
    let allowed = crate::drivers::LaunchContext {
        secrets: AttemptSecrets::new(vec![binding("SEAT_TURN_SECRET", "seat-value")]),
        ..base
    };
    VibeDriver.pre_spawn_check(&plan, &allowed).unwrap();
    assert_eq!(VibeDriver.driver_name(), "vibe-cli");
    assert_eq!(VibeDriver.provider_name(), "vibe");
    assert!(VibeDriver.supports_resume());
    assert_eq!(super::VERSION, "3.2.9");
}

#[test]
fn session_identity_round_trips_and_refuses_unreadable_markers() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let identity = Identity {
        session_id: "32786eb8-d649-4c35-9110-c8c87a1cdb7d".into(),
        workdir: "/work".into(),
        model: PIN_ARGS[1].into(),
        thinking: PIN_ARGS[3].into(),
        boxed: false,
        turn_ids: vec!["turn-1".into()],
    };
    session::write(home, &identity).unwrap();
    assert_eq!(session::read(home).unwrap(), identity);
    assert_eq!(
        fs::metadata(home.join(session::IDENTITY_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    fs::write(home.join(session::IDENTITY_FILE), "not json").unwrap();
    assert!(session::read(home).is_err());
    for turns in [vec![], vec!["".into()], vec!["turn-1".into(), "".into()]] {
        session::write(
            home,
            &Identity {
                turn_ids: turns,
                ..identity.clone()
            },
        )
        .unwrap();
        assert_eq!(
            session::read(home).unwrap_err().to_string(),
            "vibe identity records no turn"
        );
    }
    fs::write(home.join(session::IDENTITY_FILE), vec![b'x'; 64 * 1024 + 1]).unwrap();
    assert!(session::read(home).is_err());
    session::write(
        home,
        &Identity {
            turn_ids: vec!["turn-1".into()],
            ..identity.clone()
        },
    )
    .unwrap();
    let oversized = Identity {
        turn_ids: vec!["t".repeat(64 * 1024)],
        ..identity.clone()
    };
    assert_eq!(
        session::write(home, &oversized).unwrap_err().to_string(),
        "vibe identity exceeds the bound"
    );
    assert_eq!(
        session::read(home).unwrap(),
        Identity {
            turn_ids: vec!["turn-1".into()],
            ..identity.clone()
        }
    );
    fs::remove_file(home.join(session::IDENTITY_FILE)).unwrap();
    fs::create_dir(home.join(session::IDENTITY_FILE)).unwrap();
    assert!(session::read(home).is_err());
    fs::remove_dir(home.join(session::IDENTITY_FILE)).unwrap();
    std::os::unix::fs::symlink(dir.path().join("other"), home.join(session::IDENTITY_FILE))
        .unwrap();
    assert!(session::read(home).is_err());
    assert!(session::write(&dir.path().join("absent"), &identity).is_err());
}

#[test]
fn environment_falls_back_and_carries_only_the_selected_credential() {
    if !crate::process::in_its_own_engine(
        "drivers::vibe::tests::environment_falls_back_and_carries_only_the_selected_credential",
    ) {
        return;
    }
    let mut env = EnvGuard::lock();
    env.remove("PATH");
    env.remove("LANG");
    env.remove("LC_ALL");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let home = dir.path().join("vh");
    fs::create_dir(&home).unwrap();
    let api = stage::environment(&root, &home, &Credential::ApiKey { key: "key".into() });
    assert_eq!(api["PATH"], "/usr/bin:/bin");
    assert_eq!(api["LANG"], "C.UTF-8");
    assert_eq!(api["MISTRAL_API_KEY"], "key");
    assert!(!api.contains_key("LC_ALL"));
    env.set("PATH", "");
    env.set("LANG", "");
    env.set("LC_ALL", "");
    let empty = stage::environment(&root, &home, &Credential::ApiKey { key: "key".into() });
    assert_eq!(empty["PATH"], "/usr/bin:/bin");
    assert_eq!(empty["LANG"], "C.UTF-8");
    assert!(!empty.contains_key("LC_ALL"));
    env.set("PATH", "/custom/bin");
    env.set("LANG", "C");
    env.set("LC_ALL", "C.UTF-8");
    let oidc = stage::environment(
        &root,
        &home,
        &Credential::Oidc {
            source: dir.path().to_path_buf(),
        },
    );
    assert_eq!(oidc["PATH"], "/custom/bin");
    assert_eq!(oidc["LANG"], "C");
    assert_eq!(oidc["LC_ALL"], "C.UTF-8");
    assert!(!oidc.contains_key("MISTRAL_API_KEY"));
    env.set("SOME_OPERATOR_VARIABLE", "must-not-pass");
    let api = stage::environment(&root, &home, &Credential::ApiKey { key: "key".into() });
    assert!(!api.contains_key("SOME_OPERATOR_VARIABLE"));
}

#[test]
fn api_key_launch_fails_closed_on_an_unsearchable_vibe_directory() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    let vibe = fixture.operator.join(".vibe");
    fs::create_dir(&vibe).unwrap();
    fs::set_permissions(&vibe, fs::Permissions::from_mode(0o400)).unwrap();
    let result = default_plan(&fixture);
    fs::set_permissions(&vibe, fs::Permissions::from_mode(0o700)).unwrap();
    let Err(DriverError::MaskedVibe(words)) = result else {
        panic!("an unsearchable .vibe directory must fail closed with the API key");
    };
    assert_eq!(words, "could not stage the vibe home: permission denied");
}

fn kept_input(root: &Path, home: &Path) -> serde_json::Value {
    kept_session_input(unboxed_input(root), home, root)
}

fn kept_fixture_input() -> (EnvFixture, serde_json::Value) {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    let home = crate::drivers::tests::helpers::keyed_seat_home(&fixture.root, "kept-vibe-test");
    let input = kept_input(&fixture.root, &home);
    (fixture, input)
}

fn kept_vibe_plan() -> (EnvFixture, Plan) {
    let (fixture, input) = kept_fixture_input();
    let plan = plan(&fixture.root, &PIN_ARGS, &input).unwrap();
    assert!(plan.transcript);
    (fixture, plan)
}

#[test]
fn launch_plan_refuses_a_non_string_stage_root() {
    let mut fixture = env_fixture(Some("vibe-api-key-secret"), false);
    fixture.input[brokkr_protocol::adapter_data::VIBE_STAGE_ROOT] = json!(false);
    let seat = seat();
    let work = fixture.root.join("work");
    let ctx = launch_ctx("vibe", &seat, work.to_str().unwrap(), &fixture.input);
    assert!(matches!(
        Plan::build(&ctx, false),
        Err(super::launch::Error::Stage(error)) if error.kind() == std::io::ErrorKind::InvalidInput
    ));
}

#[test]
fn launch_plan_accepts_an_empty_operator_home_with_the_api_key() {
    let mut env = EnvGuard::lock();
    env.set("HOME", "");
    env.set("MISTRAL_API_KEY", "vibe-api-key-secret");
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("seat");
    fs::create_dir(&root).unwrap();
    let input = unboxed_input(&root);
    let plan = plan(
        &root,
        &["--model", "mistral-large-4-0", "--thinking", "low"],
        &input,
    )
    .unwrap();
    assert!(plan.env["HOME"]
        .to_str()
        .unwrap()
        .contains("brokkr-vibe-turn-"));
}

#[test]
fn kept_probe_and_malformed_declaration_are_refused_or_unretained() {
    let (fixture, input) = kept_fixture_input();
    let seat = seat();
    let work = fixture.root.join("work");
    let ctx = launch_ctx("vibe", &seat, work.to_str().unwrap(), &input);
    let probe = VibeDriver.plan_launch(&ctx, true).unwrap();
    assert!(!probe.transcript);
    let mut bad_kind = input.clone();
    bad_kind["resume_context"]["declared_transcript_kind"] = json!(4);
    let ctx = launch_ctx("vibe", &seat, work.to_str().unwrap(), &bad_kind);
    assert!(matches!(
        VibeDriver.plan_launch(&ctx, false),
        Err(DriverError::MaskedVibe(ref words)) if words == "vibe could not read its declared transcript or root kind"
    ));
    let mut bad_home = input;
    bad_home[crate::adapter_data::KEPT_SESSION_HOME] = json!(7);
    let ctx = launch_ctx("vibe", &seat, work.to_str().unwrap(), &bad_home);
    assert!(matches!(
        VibeDriver.plan_launch(&ctx, false),
        Err(DriverError::MaskedVibe(ref words)) if words == "vibe cannot use the supplied kept session address"
    ));
}

struct RejoinSetup {
    fixture: EnvFixture,
    session: String,
    store: PathBuf,
    rejoin: serde_json::Value,
    seat: SeatArgv,
}

fn rejoin_setup() -> RejoinSetup {
    let (fixture, input) = kept_fixture_input();
    let mut cold = plan(&fixture.root, &PIN_ARGS, &input).unwrap();
    let session = cold.session_id.clone();
    let store = cold.vibe_home.clone();
    assert!(cold.transcript);
    cold.record_turn_id("turn-1").unwrap();
    drop(cold);
    let mut rejoin = input.clone();
    rejoin["resume_context"]["owned_target"] = json!({
        "provider_id": session,
        "persistence_locator": session,
        "persistence_home": store,
    });
    rejoin["resume_context"]["originating_harness_version"] = json!("3.2.9");
    RejoinSetup {
        fixture,
        session,
        store,
        rejoin,
        seat: seat(),
    }
}

impl RejoinSetup {
    fn attempt(
        &self,
        session: Option<&str>,
        input: &serde_json::Value,
    ) -> Result<Plan, DriverError> {
        let work = self.fixture.root.join("work");
        let mut ctx = launch_ctx("vibe", &self.seat, work.to_str().unwrap(), input);
        ctx.session = session;
        VibeDriver.plan_launch(&ctx, false)
    }
}

fn assert_rejoin_offered(setup: &RejoinSetup) {
    let valid = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert_eq!(valid.offered.as_deref(), Some(setup.session.as_str()));
    assert!(valid.decline.is_none());
}

#[test]
fn rejoin_plan_declines_cover_target_and_version_failures() {
    let setup = rejoin_setup();
    assert_rejoin_offered(&setup);
    type Mutation = (
        &'static str,
        &'static str,
        Box<dyn Fn(&mut serde_json::Value)>,
    );
    let mutations: Vec<Mutation> = vec![
        (
            "provider",
            "instance-changed",
            Box::new(|input| {
                input["resume_context"]["owned_target"]["provider_id"] =
                    json!("11111111-1111-4111-8111-111111111111");
            }),
        ),
        (
            "locator",
            "instance-changed",
            Box::new(|input| {
                input["resume_context"]["owned_target"]["persistence_locator"] =
                    json!("11111111-1111-4111-8111-111111111111");
            }),
        ),
        (
            "target-parse",
            "instance-changed",
            Box::new(|input| {
                input["resume_context"]["owned_target"] = json!({"bad": 1});
            }),
        ),
        (
            "target-missing",
            "instance-changed",
            Box::new(|input| {
                input["resume_context"]
                    .as_object_mut()
                    .unwrap()
                    .remove("owned_target");
            }),
        ),
        (
            "originating-missing",
            "unverified-harness",
            Box::new(|input| {
                input["resume_context"]
                    .as_object_mut()
                    .unwrap()
                    .remove("originating_harness_version");
            }),
        ),
        (
            "home-outside",
            "instance-changed",
            Box::new(|input| {
                input["resume_context"]["owned_target"]["persistence_home"] =
                    json!("/tmp/not-a-store");
            }),
        ),
    ];
    for (name, token, mutate) in mutations {
        let mut changed = setup.rejoin.clone();
        mutate(&mut changed);
        let planned = setup.attempt(Some(&setup.session), &changed).unwrap();
        assert!(planned.offered.is_none(), "{name}");
        assert_eq!(
            planned.decline.as_ref().map(|decline| decline.token()),
            Some(token),
            "{name}"
        );
    }
    let mut missing = setup.rejoin.clone();
    missing["resume_context"]["owned_target"]["persistence_home"] =
        json!(setup.store.parent().unwrap().join("vibe-home-missing"));
    let planned = setup.attempt(Some(&setup.session), &missing).unwrap();
    assert_eq!(
        planned.decline.as_ref().map(|decline| decline.token()),
        Some("instance-changed")
    );
    let invalid_uuid = setup.attempt(Some("not-a-uuid"), &setup.rejoin).unwrap();
    assert_eq!(
        invalid_uuid.decline.as_ref().map(|decline| decline.token()),
        Some("instance-changed")
    );
    let mut drifted = setup.rejoin.clone();
    drifted["resume_context"]["originating_harness_version"] = json!("3.2.6");
    let version = setup.attempt(Some(&setup.session), &drifted).unwrap();
    assert_eq!(
        version.decline.as_ref().map(|decline| decline.token()),
        Some("unverified-harness")
    );
}

#[test]
fn rejoin_plan_declines_on_malformed_identity_markers() {
    let setup = rejoin_setup();
    let identity = setup.store.join(super::session::IDENTITY_FILE);
    let saved = fs::read(&identity).unwrap();
    let saved_identity: Identity = serde_json::from_slice(&saved).unwrap();
    fs::remove_file(&identity).unwrap();
    let unreadable = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert_eq!(
        unreadable.decline.as_ref().map(|decline| decline.token()),
        Some("instance-changed")
    );
    let mut missing = json!(saved_identity);
    missing.as_object_mut().unwrap().remove("turn_ids");
    fs::write(&identity, missing.to_string()).unwrap();
    let missing_turns = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert_eq!(
        missing_turns
            .decline
            .as_ref()
            .map(|decline| decline.token()),
        Some("instance-changed")
    );
    let write_identity = |session: &str, workdir: &str, turns: Vec<String>| {
        let marker = Identity {
            session_id: session.into(),
            workdir: workdir.into(),
            turn_ids: turns,
            ..saved_identity.clone()
        };
        session::write(&setup.store, &marker).unwrap();
    };
    fs::write(&identity, &saved).unwrap();
    assert_rejoin_offered(&setup);
    write_identity(
        &saved_identity.session_id,
        &saved_identity.workdir,
        vec![String::new()],
    );
    let empty_turn = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert_eq!(
        empty_turn.decline.as_ref().map(|decline| decline.token()),
        Some("instance-changed")
    );
    write_identity(
        "11111111-1111-4111-8111-111111111111",
        &saved_identity.workdir,
        saved_identity.turn_ids.clone(),
    );
    let wrong_identity = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert_eq!(
        wrong_identity
            .decline
            .as_ref()
            .map(|decline| decline.token()),
        Some("instance-changed")
    );
    write_identity(
        &saved_identity.session_id,
        "/other",
        saved_identity.turn_ids.clone(),
    );
    let wrong_workdir = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert_eq!(
        wrong_workdir
            .decline
            .as_ref()
            .map(|decline| decline.token()),
        Some("instance-changed")
    );
    fs::write(&identity, saved).unwrap();
}

#[test]
fn rejoin_invalidates_a_compact_marker_at_the_exact_bound_then_plans_cold() {
    let setup = rejoin_setup();
    let identity_path = setup.store.join(session::IDENTITY_FILE);
    let stored = session::read(&setup.store).unwrap();
    let base = Identity {
        turn_ids: vec![String::new()],
        ..stored.clone()
    };
    let base_len = serde_json::to_vec(&base).unwrap().len();
    let identity = Identity {
        turn_ids: vec!["t".repeat(64 * 1024 - base_len)],
        ..stored
    };
    let bytes = serde_json::to_vec(&identity).unwrap();
    assert_eq!(bytes.len(), 64 * 1024);
    fs::write(&identity_path, bytes).unwrap();

    let Err(error) = setup.attempt(Some(&setup.session), &setup.rejoin) else {
        panic!("the unrewritable marker must fail planning once");
    };
    assert!(
        matches!(&error, DriverError::MaskedVibe(words)
            if words.contains("vibe could not read or write its kept session identity")),
        "{error:?}"
    );
    assert!(
        !identity_path.exists(),
        "the unrewritable marker must be invalidated"
    );
    let next = setup.attempt(Some(&setup.session), &setup.rejoin).unwrap();
    assert!(next.offered.is_none());
    assert_eq!(
        next.decline.as_ref().map(|decline| decline.token()),
        Some("instance-changed")
    );
}

#[test]
fn boxed_oidc_plan_stages_and_watches_the_credential() {
    let mut fixture = env_fixture(None, true);
    let vibe = fixture.operator.join(".vibe");
    fs::create_dir_all(&vibe).unwrap();
    fs::write(
        vibe.join("oidc_tokens.json"),
        r#"{"access_token":"token-value"}"#,
    )
    .unwrap();
    fixture.input[SERVING_INPUTS]["isolation"]["measured_versions"] = json!([super::VERSION]);
    let marker = fixture.root.join("probed");
    let bin = crate::drivers::tests::helpers::executable(
        &fixture.root,
        "fake-vibe",
        &format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && : > '{}'\n",
            marker.display()
        ),
    );
    let seat = seat();
    let work = fixture.root.join("work");
    let mut ctx = launch_ctx(&bin, &seat, work.to_str().unwrap(), &fixture.input);
    assert!(matches!(
        Plan::build(&ctx, false),
        Err(super::launch::Error::Credential(
            stage::Error::MissingService
        ))
    ));
    assert_eq!(
        stage::Error::MissingService.to_string(),
        "vibe OIDC turn coordinator is unavailable"
    );
    ctx.services.vibe = Some(std::rc::Rc::new(TestCoordinator::default()));
    let plan = VibeDriver.plan_launch(&ctx, false).unwrap();
    assert!(plan.boxed);
    assert!(plan.env.contains_key("VIBE_HOME"));
    assert!(!plan.env.contains_key("MISTRAL_API_KEY"));
    let path = plan.vibe_home.join("oidc_tokens.json");
    assert!(path.is_file());
    fs::remove_file(&path).unwrap();

    let result = crate::drivers::tests::helpers::run_with(false, |run| {
        crate::drivers::invoke_planned(&VibeDriver, plan, &ctx, run)
    });
    assert!(!marker.exists(), "Vibe probed without its staged OIDC file");
    let error = crate::drivers::secret_mask::StagedRefreshError::Unreadable {
        path,
        kind: std::io::ErrorKind::NotFound,
    };
    assert!(matches!(result, Err(DriverError::MaskedVibe(text))
        if text == super::TurnError::Staged(error).to_string()));
}

#[test]
fn decline_rejoin_without_an_offer_is_a_no_op() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    let mut plan = default_plan(&fixture).unwrap();
    let seat = seat();
    let work = fixture.root.join("work");
    let ctx = launch_ctx("vibe", &seat, work.to_str().unwrap(), &fixture.input);
    assert!(plan.offered.is_none());
    plan.decline_rejoin("vibe", &ctx, crate::drivers::kept_rejoin::Decline::Version)
        .unwrap();
    assert!(plan.decline.is_none());
}

#[test]
fn record_turn_id_persists_once_and_invalidates_the_marker_on_oversized_write() {
    let (_fixture, mut plan) = kept_vibe_plan();
    plan.record_turn_id("turn-1").unwrap();
    plan.record_turn_id("turn-1").unwrap();
    assert_eq!(plan.seen_turns, ["turn-1"]);
    let stored = session::read(&plan.vibe_home).unwrap();
    assert_eq!(stored.turn_ids, ["turn-1"]);
    assert!(plan.record_turn_id(&"x".repeat(64 * 1024)).is_err());
    assert_eq!(plan.seen_turns, ["turn-1"]);
    assert!(
        session::read(&plan.vibe_home).is_err(),
        "a marker that cannot record a turn must not remain eligible"
    );
    assert!(!plan.vibe_home.join(session::IDENTITY_FILE).exists());
}

#[test]
fn record_turn_id_invalidates_a_near_cap_marker_on_the_next_observed_turn() {
    let (_fixture, mut plan) = kept_vibe_plan();
    plan.record_turn_id("turn-0").unwrap();
    let stored = session::read(&plan.vibe_home).unwrap();
    let filler = "t".repeat(24);
    let base = serde_json::to_vec(&Identity {
        turn_ids: vec![filler.clone()],
        ..stored.clone()
    })
    .unwrap()
    .len();
    let per = serde_json::to_string(&filler).unwrap().len() + 1;
    let count = (64 * 1024 - 1 - base) / per + 1;
    plan.seen_turns = (0..count).map(|_| filler.clone()).collect();
    session::write(
        &plan.vibe_home,
        &Identity {
            turn_ids: plan.seen_turns.clone(),
            ..stored
        },
    )
    .unwrap();
    assert!(plan
        .record_turn_id("turn-next-observed-identifier")
        .is_err());
    assert!(session::read(&plan.vibe_home).is_err());
    assert!(!plan.vibe_home.join(session::IDENTITY_FILE).exists());
}

#[test]
fn record_turn_id_fails_closed_and_plan_drop_removes_the_stale_marker() {
    let (_fixture, mut plan) = kept_vibe_plan();
    plan.record_turn_id("turn-1").unwrap();
    let marker = plan.vibe_home.join(session::IDENTITY_FILE);
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o400)).unwrap();
    fs::set_permissions(&plan.vibe_home, fs::Permissions::from_mode(0o500)).unwrap();
    let error = plan.record_turn_id(&"x".repeat(64 * 1024)).unwrap_err();
    let super::launch::Error::Identity(error) = error else {
        panic!("expected the identity error to carry the failed unlink");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(
        marker.is_file(),
        "the stale T1 marker remains when its unlink fails"
    );
    assert_eq!(session::read(&plan.vibe_home).unwrap().turn_ids, ["turn-1"]);
    drop(plan);
    assert!(
        !marker.exists(),
        "Plan::drop must remove the stale T1 marker after restoring write access"
    );
}

#[test]
fn failed_identity_cleanup_preserves_the_write_error_when_the_marker_is_absent() {
    let (_fixture, mut plan) = kept_vibe_plan();
    let marker = plan.vibe_home.join(session::IDENTITY_FILE);
    fs::remove_file(&marker).unwrap();
    let error = plan.record_turn_id(&"x".repeat(64 * 1024)).unwrap_err();
    let super::launch::Error::Identity(error) = error else {
        panic!("expected the original write failure, not the absent marker");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::Other);
    assert_eq!(error.to_string(), "vibe identity exceeds the bound");
    assert!(!marker.exists());
}

#[test]
fn session_invalidation_unlinks_marker_then_syncs_and_propagates_sync_errors() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join(session::IDENTITY_FILE);
    fs::write(&marker, b"{}").unwrap();
    let mut synced = None;
    session::invalidate_with(dir.path(), |path| {
        synced = Some(path.to_path_buf());
        assert!(!marker.exists(), "the marker is unlinked before syncing");
        Ok(())
    })
    .unwrap();
    assert_eq!(synced.as_deref(), Some(dir.path()));
    assert!(!marker.exists());

    fs::write(&marker, b"{}").unwrap();
    let error = session::invalidate_with(dir.path(), |_| {
        Err(std::io::Error::from(std::io::ErrorKind::InvalidInput))
    })
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(!marker.exists(), "the marker is unlinked before syncing");
}

#[test]
fn session_sync_dir_holds_directory_fsync_result_semantics() {
    let dir = tempfile::tempdir().unwrap();
    session::sync_dir(dir.path()).unwrap();
    let invalid = std::io::Error::from(std::io::ErrorKind::InvalidInput);
    assert_eq!(
        session::sync_dir_result(Err(invalid)).is_ok(),
        cfg!(target_os = "macos")
    );
    assert!(session::sync_dir_result(Err(std::io::Error::other("sync failed"))).is_err());
    assert!(session::sync_dir(Path::new("/dev/null")).is_err());
}

#[test]
fn launch_plan_refuses_managed_native_controls_and_keeps_working_directory_rules() {
    let fixture = env_fixture(Some("vibe-api-key-secret"), false);
    let seat = seat();
    let work = fixture.root.join("work");
    let workdir = work.to_str().unwrap();
    let mut input = fixture.input.clone();
    let pin = strings(&["--model", "mistral-large-4-0", "--thinking", "low"]);
    input["native_controls"] = json!({
        "inventory": "known", "provider": "vibe", "harness": "vibe",
        "on": [], "off": [], "argv": ["--approve"], "guards": [],
    });
    input["launch_arguments"] = json!({"authored": pin, "managed": []});
    let ctx = launch_ctx("vibe", &seat, workdir, &input);
    assert!(matches!(
        VibeDriver.plan_launch(&ctx, false),
        Err(DriverError::MaskedVibe(ref words)) if words == "vibe does not admit these seat arguments"
    ));
    assert_eq!(
        super::launch::working_directory("").unwrap(),
        std::env::current_dir().unwrap().canonicalize().unwrap()
    );
    VibeDriver.binary_override();
}

#[test]
fn build_argv_refuses_non_utf8_paths() {
    use std::os::unix::ffi::OsStringExt;
    let pin = Pin::read(Some("mistral-large-4-0"), Some("low")).unwrap();
    let invalid = PathBuf::from(std::ffi::OsString::from_vec(vec![0xff]));
    let valid = Path::new("/valid");
    fn argv_spec<'a>(
        directory: &'a Path,
        prompt: &'a Path,
        out_dir: &'a Path,
        pin: &'a Pin,
    ) -> super::launch::ArgvSpec<'a> {
        super::launch::ArgvSpec {
            bin: "vibe",
            directory,
            pin,
            prompt,
            out_dir,
            session_id: "sid",
            offered: None,
            boxed: false,
        }
    }
    assert!(matches!(
        super::launch::build_argv(&argv_spec(&invalid, valid, valid, &pin)),
        Err(super::launch::Error::WorkdirText)
    ));
    assert!(matches!(
        super::launch::build_argv(&argv_spec(valid, &invalid, valid, &pin)),
        Err(super::launch::Error::Target)
    ));
    assert!(matches!(
        super::launch::build_argv(&argv_spec(valid, valid, &invalid, &pin)),
        Err(super::launch::Error::Target)
    ));
}

#[test]
fn mask_only_ignores_empty_and_duplicate_values_and_vibe_transcript_has_no_home() {
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.add_mask_only("EMPTY", Vec::new());
    assert!(secrets.current().is_empty());
    secrets.add_mask_only("TOKEN", b"value".to_vec());
    let count = secrets.current().len();
    secrets.add_mask_only("TOKEN", b"value".to_vec());
    assert_eq!(secrets.current().len(), count);
    secrets.add_mask_only("TOKEN", b"other".to_vec());
    assert_eq!(secrets.current().len(), count + 1);
    assert!(matches!(
        crate::transcript::Transcript::resolve(crate::adapter_data::TranscriptKind::VibeSession),
        Err(crate::transcript::TranscriptRefusal::NoHome { .. })
    ));
}

fn vibe_envelope(inner: &str) -> String {
    serde_json::json!({
        "version": 1,
        "entries": {
            "cli-oidc:v1:tokens": inner
        }
    })
    .to_string()
}

fn preview_in(dir: &tempfile::TempDir, name: &str, body: &str) -> stage::OidcPreview {
    let source = dir.path().join(name);
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("oidc_tokens.json"), body).unwrap();
    stage::preview_oidc(&source)
}

#[test]
fn vibe_envelope_oidc_stages_watches_and_masks_inner_and_outer_leaves() {
    let inner = r#"{"version":1,"issuer":"https://auth.example","client_id":"cid-tok","audience":"aud-tok","subject":"sub-tok","access_token":"acc-tok","refresh_token":"ref-tok","id_token":"id-tok","expires_at":123.0,"nonce":null,"id_token_expires_at":123.0,"tenant":{"id":"ten-tok","tags":["tag-tok"]},"session_id":"sess-tok"}"#;
    let body = vibe_envelope(inner);
    let fixture = env_fixture(None, true);
    let vibe = fixture.operator.join(".vibe");
    fs::create_dir_all(&vibe).unwrap();
    fs::write(vibe.join("oidc_tokens.json"), &body).unwrap();
    let staged = plan(
        &fixture.root,
        &["--model", "mistral-large-4-0", "--thinking", "low"],
        &fixture.input,
    )
    .unwrap();
    assert!(staged.boxed);
    assert!(!staged.env.contains_key("MISTRAL_API_KEY"));
    assert!(staged.vibe_home.join("oidc_tokens.json").is_file());

    let projected = vibe_envelope(&inner.replace(r#""refresh_token":"ref-tok","#, ""));
    assert!(matches!(
        stage::read_oidc_secrets(projected.as_bytes()),
        StagedRead::Valid(_)
    ));
    let StagedRead::Invalid { secrets: found } = stage::read_oidc_secrets(body.as_bytes()) else {
        panic!("host refresh tokens must be refused in a child file");
    };
    assert!(found.iter().any(|(_, bytes)| bytes == inner.as_bytes()));
    let secrets = AttemptSecrets::new(Vec::new());
    for (name, bytes) in found {
        secrets.add_mask_only(name, bytes);
    }
    let bindings = secrets.current();
    for secret in [
        "acc-tok", "ref-tok", "id-tok", "sub-tok", "sess-tok", "ten-tok", "tag-tok", inner,
    ] {
        assert_eq!(
            crate::secret::mask_projected(secret, &bindings),
            "[secret:VIBE_OIDC_TOKEN]",
            "{secret}"
        );
    }
    assert_eq!(
        crate::secret::mask_projected(&body, &bindings),
        r#"{"entries":{"cli-oidc:v1:tokens":"[secret:VIBE_OIDC_TOKEN]"},"version":1}"#
    );

    let dir = tempfile::tempdir().unwrap();
    let watched = dir.path().join("watched.json");
    let live = watch_oidc_file(&dir, &watched, &projected);
    let rotated = vibe_envelope(r#"{"refresh_token":"rot-ref","tenant":{"id":"rot-ten"}}"#);
    fs::write(&watched, &rotated).unwrap();
    live.refresh();
    assert!(matches!(
        live.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { .. })
    ));
    let live_bindings = live.current();
    assert_eq!(
        crate::secret::mask_projected("rot-ref rot-ten", &live_bindings),
        "[secret:VIBE_OIDC_TOKEN] [secret:VIBE_OIDC_TOKEN]"
    );
}

#[test]
fn vibe_envelope_oidc_rejects_inner_duplicates_and_keeps_masks() {
    let dir = tempfile::tempdir().unwrap();
    let (source, home) = oidc_apply_home(&dir);
    let oidc = source.join("oidc_tokens.json");
    let inner_dup =
        vibe_envelope(r#"{"access_token":"DUP1","access_token":"DUP2","tenant":{"id":"DUPORG"}}"#);
    let nested_dup = vibe_envelope(r#"{"access_token":"NACC","tenant":{"id":"NT1","id":"NT2"}}"#);
    let outer_dup_entries = r#"{"entries":{"k":"{\"access_token\":\"EA\"}"},"entries":{"k":"{\"access_token\":\"EB\"}"}}"#;
    let malformed_first = r#"{"entries":null,"entries":{"cli-oidc:v1:tokens":"{\"access_token\":\"later-access\",\"refresh_token\":\"later-refresh\"}"}}"#;
    let dup_map_key = r#"{"version":1,"entries":{"cli-oidc:v1:tokens":"{\"access_token\":\"MA\"}","cli-oidc:v1:tokens":"{\"access_token\":\"MB\"}"}}"#;
    for (idx, (body, expected)) in [
        (inner_dup.as_str(), vec!["DUP1", "DUP2", "DUPORG"]),
        (nested_dup.as_str(), vec!["NACC", "NT1", "NT2"]),
        (outer_dup_entries, vec!["EA", "EB"]),
        (malformed_first, vec!["later-access", "later-refresh"]),
        (dup_map_key, vec!["MA", "MB"]),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(&oidc, body).unwrap();
        assert_eq!(
            apply_error(&home, source.clone()),
            "vibe credential file 'oidc_tokens.json' contains a duplicate JSON member",
            "{idx}"
        );
        let preview = preview_in(&dir, &format!("dup-{idx}"), body);
        assert!(matches!(
            preview.error,
            Some(stage::Error::CredentialDuplicate(stage::OIDC_FILE))
        ));
        let StagedRead::Invalid { secrets } = stage::read_oidc_secrets(body.as_bytes()) else {
            panic!("duplicate envelope member must invalidate ({idx})");
        };
        let tracker = AttemptSecrets::new(Vec::new());
        for (name, bytes) in &secrets {
            tracker.add_mask_only(name, bytes.clone());
        }
        let bindings = tracker.current();
        for needle in expected {
            assert_eq!(
                crate::secret::mask_projected(needle, &bindings),
                "[secret:VIBE_OIDC_TOKEN]",
                "case {idx} leaked {needle}"
            );
        }
        assert_eq!(preview.secrets, secrets);
    }
    let (_, refresh) = stage::inspect_oidc(malformed_first.as_bytes());
    assert_eq!(
        refresh,
        std::collections::HashSet::from(["later-refresh".into()])
    );

    let watched = dir.path().join("watched-dup.json");
    let valid = vibe_envelope(r#"{"access_token":"OLDTOK"}"#);
    let live = watch_oidc_file(&dir, &watched, &valid);
    fs::write(&watched, &inner_dup).unwrap();
    live.refresh();
    assert!(matches!(
        live.violation(),
        Some(crate::drivers::secret_mask::StagedRefreshError::InvalidContent { .. })
    ));
    let bindings = live.current();
    assert_eq!(
        crate::secret::mask_projected("DUP1 DUP2 DUPORG", &bindings),
        "[secret:VIBE_OIDC_TOKEN] [secret:VIBE_OIDC_TOKEN] [secret:VIBE_OIDC_TOKEN]"
    );
}

#[test]
fn vibe_envelope_oidc_fails_closed_on_invalid_or_empty_entries() {
    let dir = tempfile::tempdir().unwrap();
    let (source, home) = oidc_apply_home(&dir);
    let oidc = source.join("oidc_tokens.json");
    let cases = [
        r#"{"version":1,"entries":{}}"#.to_string(),
        vibe_envelope("not-json"),
        vibe_envelope(r#"{"issuer":"https://auth.example"}"#),
        vibe_envelope(r#"{"access_token":""}"#),
        vibe_envelope(r#"{"access_token":"   "}"#),
        vibe_envelope(r#"[{"access_token":"arr"}]"#),
        r#"{"version":1,"entries":[]}"#.to_string(),
        r#"{"version":1,"entries":{"cli-oidc:v1:tokens":42}}"#.to_string(),
        vibe_envelope(&vibe_envelope(r#"{"access_token":"nested"}"#)),
        r#"{"access_token":"   "}"#.to_string(),
    ];
    for body in &cases {
        assert_oidc_empty(&home, &source, &oidc, body);
        assert!(
            matches!(
                stage::read_oidc_secrets(body.as_bytes()),
                StagedRead::Invalid { .. }
            ),
            "{body}"
        );
    }
}

#[test]
fn api_key_preview_needs_no_writable_oidc_lock() {
    let (fixture, oidc) = incidental_oidc(r#"{"access_token":"incidental"}"#);
    let lock = oidc.with_file_name(".oidc_tokens.json.refresh.lock");
    assert!(default_plan(&fixture).is_ok());
    assert!(!lock.exists());
    std::os::unix::fs::symlink(&oidc, &lock).unwrap();
    assert!(default_plan(&fixture).is_ok());
}
