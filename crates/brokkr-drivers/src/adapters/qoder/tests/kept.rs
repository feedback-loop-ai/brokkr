//! Kept Qoder config root, auth staging, durable marker and confirmed
//! cold/warm session streams (decision 0075 level 2).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;
use crate::adapters::qoder::kept::{
    cwd_slug, marker_path, transcript_locator, write_marker, write_marker_with, KeptRun,
    MARKER_FILE,
};
use crate::adapters::tests::executable;

pub(crate) fn base(site: &str) -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    let home = kept_home(&root, site);
    (dir, root, work, home)
}

pub(crate) fn kept_home(dir: &Path, site: &str) -> PathBuf {
    use brokkr_hands::hands::{private_dir, Existing, Keyed, SEAT_SCRATCH};
    let root = dir.canonicalize().unwrap();
    let keyed = Keyed::of(&root, &root.join("workspace/.forge"));
    let anchor = keyed.anchor().unwrap();
    let scratch = Path::new(SEAT_SCRATCH).join(uuid::Uuid::from_u128(1).to_string());
    private_dir(&anchor, &scratch, Existing::Keep).unwrap();
    let below = scratch.join(format!("kept-{site}"));
    private_dir(&anchor, &below, Existing::Keep).unwrap();
    anchor.path().join(below)
}

fn serving(shape: &str, boundary: &str, hands: &str) -> Value {
    use crate::native_controls::{SealedAssessment, SealedBoundary, SealedServers, SealedServing};
    let mut sealed = SealedServing::default();
    sealed.isolation.cold = SealedAssessment::Measured;
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed
        .isolation
        .resume
        .insert(shape.to_string(), SealedAssessment::Measured);
    if hands == "boxed" {
        sealed.dialect.stands = Some(SealedBoundary::Namespace);
        sealed.isolation.servers = SealedServers::Hands;
        sealed.spec = Some(Default::default());
    }
    let _ = boundary;
    sealed.value()
}

pub(crate) fn supported_input(
    root: &Path,
    workdir: &Path,
    home: &Path,
    shape: &str,
    boundary: &str,
    hands: &str,
    offered_version: Option<&str>,
) -> Value {
    let mut input = json!({
        "workdir": workdir,
        "role_path": "/dev/null",
        "result_path": root.join("result.json"),
        "boundary": boundary,
        "hands": hands,
        brokkr_protocol::adapter_data::KEPT_SESSION_HOME: home,
        crate::native_controls::SERVING_INPUTS: serving(shape, boundary, hands),
        "resume_context": {
            "declared_transcript_kind": "qoder-session",
            "declared_root_session_kind": "qoder-session",
            "assessment": {
                shape: crate::drivers::tests::helpers::supported_resume_shape(
                    "1.2.1", &[boundary], hands)
            }
        }
    });
    if let Some(version) = offered_version {
        input["resume_context"]["originating_harness_version"] = json!(version);
    }
    input
}

fn extra() -> Vec<String> {
    super::argv(&["-m", "Fast"])
}

fn plan(bin: &str, session: Option<&str>, input: &Value, operator: Option<&Path>) -> Planned {
    let (staged, planned) =
        plan_turn(bin, &extra(), session, false, input, operator).expect("planned");
    drop(staged);
    planned
}

fn fake_stream(root: &Path, stdout: &str) -> String {
    let file = root.join("qoder-stdout.ndjson");
    fs::write(&file, stdout).unwrap();
    executable(
        root,
        "qodercli",
        &format!("#!/bin/sh\ncat >/dev/null\ncat '{}'\n", file.display()),
    )
    .to_string_lossy()
    .into_owned()
}

fn tool_rows(id: &str) -> String {
    let rows = super::tool_less_rows();
    let recorded: Value = serde_json::from_str(rows.lines().next().unwrap()).unwrap();
    rows.replace(recorded["session_id"].as_str().unwrap(), id)
}

fn without_system_field(rows: String, field: &str) -> String {
    rows.lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if row["type"] == "system" {
                row.as_object_mut().unwrap().remove(field);
            }
            format!("{row}\n")
        })
        .collect()
}

fn invoke(
    launch: &Launch,
    mut kept: Option<KeptTurn>,
    version: Option<&str>,
    bindings: &[secret::BoundSecret],
) -> (Result<Invocation, TurnError>, Vec<Value>) {
    if let Some(kept) = kept.as_mut() {
        if let Some(version) = version {
            kept.record_version(version.to_string());
        }
    }
    let workdir = kept.as_ref().unwrap().workdir.clone();
    let mut rows = Vec::new();
    let result = invoke_kept(
        launch,
        kept.take().unwrap(),
        "prompt",
        &json!({"workdir": workdir, "result_path": "/nonexistent-qoder-result.json"}),
        bindings,
        &mut |row| rows.push(row.row.clone()),
    );
    (result, rows)
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    input: Value,
    bin: String,
}

fn fixture(site: &str, offered_version: Option<&str>) -> Fixture {
    let (dir, root, work, home) = base(site);
    let input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        offered_version,
    );
    let bin = fake_stream(&root, "");
    Fixture {
        _dir: dir,
        root,
        home,
        input,
        bin,
    }
}

fn run_planned(
    fixture: &Fixture,
    session: Option<&str>,
    stdout: &str,
    version: Option<&str>,
    bindings: &[secret::BoundSecret],
) -> (Result<Invocation, TurnError>, Vec<Value>) {
    let planned = plan(&fixture.bin, session, &fixture.input, None);
    let mut launch = planned.launch;
    launch.command[0] = fake_stream(&fixture.root, stdout);
    invoke(&launch, planned.kept, version, bindings)
}

fn row<'a>(rows: &'a [Value], step: &str) -> &'a Value {
    rows.iter().find(|row| row["step"] == step).unwrap()
}

fn run_cold(
    fixture: &Fixture,
    rows: impl FnOnce(&str) -> String,
    version: Option<&str>,
    bindings: &[secret::BoundSecret],
) -> (Result<Invocation, TurnError>, Vec<Value>) {
    let planned = plan(&fixture.bin, None, &fixture.input, None);
    let id = planned.kept.as_ref().unwrap().id.clone();
    let mut launch = planned.launch;
    launch.command[0] = fake_stream(&fixture.root, &rows(&id));
    invoke(&launch, planned.kept, version, bindings)
}

#[test]
fn kept_plan_stages_auth_and_builds_cold_and_warm_launches() {
    let setup = fixture("qoder", None);
    let Fixture {
        _dir,
        root,
        home,
        input,
        bin,
    } = setup;
    let work = root.join("work");
    let operator = root.join("operator-qoder");
    fs::create_dir(&operator).unwrap();
    let token = "qoder-auth-secret-1234";
    let auth = format!("{{\"access_token\":\"{token}\"}}");
    fs::write(operator.join("auth.json"), &auth).unwrap();
    fs::write(operator.join("settings.json"), "{\"mcpServers\":{}}").unwrap();
    fs::create_dir(operator.join("projects")).unwrap();

    let cold = plan(&bin, None, &input, Some(&operator));
    assert_eq!(cold.kept.as_ref().unwrap().mode, Mode::Cold);
    assert_eq!(cold.auth_secrets.len(), 1);
    assert_eq!(cold.auth_secrets[0].1, token.as_bytes());
    let cold_id = cold.kept.as_ref().unwrap().id.clone();
    assert!(brokkr_core::seat::is_qoder_session_id(&cold_id));
    assert_eq!(
        cold.launch.command[4..8],
        [
            "--config-dir",
            home.to_str().unwrap(),
            "--session-id",
            &cold_id
        ]
    );
    assert!(!cold
        .launch
        .command
        .contains(&"--no-session-persistence".to_string()));
    assert_eq!(
        fs::metadata(&home).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let staged_auth = home.join("auth.json");
    assert_eq!(
        fs::metadata(&staged_auth).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(&staged_auth).unwrap(), auth);
    assert_eq!(
        fs::read_to_string(operator.join("auth.json")).unwrap(),
        auth
    );
    assert!(!home.join("settings.json").exists());
    assert!(!home.join("projects").exists());

    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let warm_input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        Some("1.2.1"),
    );
    let warm = plan(&bin, Some(offered), &warm_input, None);
    assert_eq!(warm.kept.as_ref().unwrap().mode, Mode::Warm);
    assert_eq!(warm.kept.as_ref().unwrap().id, offered);
    assert_eq!(
        warm.launch.command[4..8],
        ["--config-dir", home.to_str().unwrap(), "--resume", offered]
    );
    let fallback = warm.fallback.as_ref().unwrap();
    assert!(fallback.command.contains(&"--session-id".to_string()));
    assert_ne!(fallback.command[7], offered);

    let bad = plan(&bin, Some("s-1"), &warm_input, None);
    assert_eq!(bad.kept.as_ref().unwrap().mode, Mode::Cold);
    assert_eq!(
        bad.kept.as_ref().unwrap().decline_token(),
        Some("instance-changed")
    );
    let old_input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        Some("1.2.0"),
    );
    let old = plan(&bin, Some(offered), &old_input, None);
    assert_eq!(
        old.kept.as_ref().unwrap().decline_token(),
        Some("unverified-harness")
    );
}

#[test]
fn kept_plan_refuses_an_offer_without_a_kept_root_and_keeps_l1_cold() {
    let (_dir, root, work, _home) = base("qoder-l1");
    let bin = fake_stream(&root, "");
    let plain = json!({
        "workdir": work, "role_path": "/dev/null", "result_path": root.join("r.json")
    });
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let err = plan_turn(&bin, &extra(), Some(offered), false, &plain, None)
        .err()
        .unwrap();
    assert_eq!(err, LaunchError::ResumeRoot.to_string());
    let l1 = plan(&bin, None, &plain, None);
    assert!(l1.kept.is_none());
    assert!(l1
        .launch
        .command
        .contains(&"--no-session-persistence".to_string()));
}

#[test]
fn kept_plan_refuses_bad_declarations_targets_and_probe_has_no_keeper() {
    let Fixture {
        _dir,
        root,
        input,
        bin,
        ..
    } = fixture("qoder-plan-errors", None);
    let (_, probed) = plan_turn(&bin, &extra(), None, true, &input, None).unwrap();
    assert!(probed.kept.is_none());
    assert!(probed
        .launch
        .command
        .contains(&"--no-session-persistence".to_string()));

    let mut other_kind = input.clone();
    other_kind["resume_context"]["declared_transcript_kind"] = json!("other-kind");
    let plain = plan(&bin, None, &other_kind, None);
    assert!(plain.kept.is_none());
    assert!(plain
        .launch
        .command
        .contains(&"--no-session-persistence".to_string()));

    let mut bad_kind = input.clone();
    bad_kind["resume_context"]["declared_transcript_kind"] = json!(42);
    let err = plan_turn(&bin, &extra(), None, false, &bad_kind, None)
        .err()
        .unwrap();
    assert_eq!(err, LaunchError::Declaration.to_string());

    let refused = argv(&["-m", "Fast", "--tools", "WebFetch"]);
    let err = plan_turn(&bin, &refused, None, false, &input, None)
        .err()
        .unwrap();
    assert_eq!(err, LaunchError::Unadmitted("--tools".into()).to_string());

    let mut bad_home = input.clone();
    bad_home[brokkr_protocol::adapter_data::KEPT_SESSION_HOME] = json!(true);
    let err = plan_turn(&bin, &extra(), None, false, &bad_home, None)
        .err()
        .unwrap();
    assert_eq!(err, LaunchError::Target.to_string());

    let mut outside = input.clone();
    outside[brokkr_protocol::adapter_data::KEPT_SESSION_HOME] = json!(root.join("not-keyed"));
    let err = plan_turn(&bin, &extra(), None, false, &outside, None)
        .err()
        .unwrap();
    assert_eq!(err, LaunchError::Target.to_string());

    let mut bad_root = input.clone();
    bad_root["resume_context"]["declared_root_session_kind"] = json!(42);
    let err = plan_turn(&bin, &extra(), None, false, &bad_root, None)
        .err()
        .unwrap();
    assert_eq!(err, LaunchError::Declaration.to_string());

    let operator_file = root.join("not-a-directory");
    fs::write(&operator_file, "x").unwrap();
    let err = plan_turn(&bin, &extra(), None, false, &input, Some(&operator_file))
        .err()
        .unwrap();
    assert!(err.contains("could not be staged"));
}

#[test]
fn boxed_kept_plan_carries_boxed_flags_and_declines_without_sealed_shape() {
    let Fixture {
        _dir,
        root,
        home,
        bin,
        ..
    } = fixture("qoder-boxed", None);
    let work = root.join("work");
    let input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site-boxed",
        "namespace",
        "boxed",
        None,
    );
    let boxed = plan(&bin, None, &input, None);
    assert_eq!(boxed.kept.as_ref().unwrap().mode, Mode::Cold);
    assert!(boxed.kept.as_ref().unwrap().qualify);
    assert!(boxed
        .launch
        .command
        .windows(2)
        .any(|pair| pair == ["--permission-mode", "dont_ask"]));
    assert!(boxed
        .launch
        .command
        .windows(2)
        .any(|pair| pair == ["--tools", ""]));
    assert!(boxed.launch.command.contains(&"--config-dir".to_string()));
}

#[test]
fn config_stage_auth_and_operator_directory_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = root.join("config");
    fs::create_dir(&config).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(config::operator_dir_from(None).is_none());
    assert!(config::stage_auth(&config, Some(&root.join("absent")))
        .unwrap()
        .is_empty());
    assert!(config::stage_auth(&config, None).unwrap().is_empty());
    assert_eq!(
        fs::metadata(&config).unwrap().permissions().mode() & 0o777,
        0o700
    );

    let operator = root.join("operator");
    fs::create_dir(&operator).unwrap();
    fs::write(operator.join("auth.json"), "short").unwrap();
    fs::write(operator.join("credentials.json"), "plain-auth-token").unwrap();
    fs::write(
        operator.join("token.json"),
        "{\"token\":\"12345678\",\"label\":\"auth\",\"empty\":\"\",\"other\":1}",
    )
    .unwrap();
    let blank_cfg = root.join("blank-config");
    fs::create_dir(&blank_cfg).unwrap();
    let blank_op = root.join("blank-operator");
    fs::create_dir(&blank_op).unwrap();
    fs::write(blank_op.join("auth.json"), "   \n\t").unwrap();
    assert!(config::stage_auth(&blank_cfg, Some(&blank_op))
        .unwrap()
        .is_empty());
    fs::write(operator.join("oauth.json"), "{\"a\":[\"12345678\"]}").unwrap();
    fs::write(operator.join("settings.json"), "{\"mcp\":true}").unwrap();
    fs::write(operator.join("notes.txt"), "not-an-auth-file").unwrap();
    fs::write(operator.join("login-debug.log"), "debug-login-secret-1234").unwrap();
    fs::write(operator.join("account.json"), "{\"short_tok\":\"abc1234\"}").unwrap();
    fs::set_permissions(
        operator.join("auth.json"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let secrets = config::stage_auth(&config, Some(&operator)).unwrap();
    assert!(!config.join("settings.json").exists());
    assert!(!config.join("notes.txt").exists());
    assert!(!config.join("login-debug.log").exists());
    assert_eq!(
        fs::metadata(config.join("auth.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(operator.join("auth.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    let bytes: Vec<&[u8]> = secrets.iter().map(|(_, b)| b.as_slice()).collect();
    assert!(bytes.contains(&b"plain-auth-token".as_slice()));
    assert!(bytes.contains(&b"12345678".as_slice()));
    assert!(bytes.contains(&b"short".as_slice()));
    assert!(bytes.contains(&b"abc1234".as_slice()));
    assert!(!bytes.contains(&b"debug-login-secret-1234".as_slice()));

    let linked_root = root.join("linked");
    fs::create_dir(&linked_root).unwrap();
    let target = root.join("target-auth.json");
    fs::write(&target, "token-target-1234").unwrap();
    std::os::unix::fs::symlink(&target, linked_root.join("auth.json")).unwrap();
    assert!(config::stage_auth(&config, Some(&linked_root)).is_err());
    let dirs = root.join("dirs");
    fs::create_dir_all(dirs.join("auth.json")).unwrap();
    assert!(config::stage_auth(&config, Some(&dirs)).is_err());
    assert!(config::stage_auth(&config, Some(&operator.join("auth.json"))).is_err());
    use std::os::unix::ffi::OsStringExt;
    let odd = operator.join(std::ffi::OsString::from_vec(vec![b'a', 0xff]));
    // APFS rejects non-UTF-8 filenames with EILSEQ; only stage when the filesystem allows them.
    if fs::write(&odd, "odd-name-token").is_ok() {
        config::stage_auth(&config, Some(&operator)).unwrap();
    }
    fs::remove_file(config.join("auth.json")).unwrap();
    fs::create_dir(config.join("auth.json")).unwrap();
    assert!(config::stage_auth(&config, Some(&operator)).is_err());
}

#[test]
fn qoder_kept_refusals_state_their_reasons() {
    let io = || std::io::Error::other("x");
    for (error, words) in [
        (
            LaunchError::ResumeRoot,
            "refusing to invoke the agent CLI: a qoder seat is offered a resume only under the \
             engine-owned kept config root",
        ),
        (
            LaunchError::Target,
            "refusing to invoke the agent CLI: the qoder kept session address is not valid",
        ),
        (
            LaunchError::Declaration,
            "refusing to invoke the agent CLI: the qoder seat declares an unreadable transcript \
             or root kind",
        ),
        (
            LaunchError::Auth(io()),
            "refusing to invoke the agent CLI: the qoder kept config root could not be staged: \
             other error",
        ),
        (
            LaunchError::KeptSite(io()),
            "refusing to invoke the agent CLI: qoder could not open the kept session home: x",
        ),
    ] {
        assert_eq!(error.to_string(), words);
    }
}

#[test]
fn marker_is_durable_owner_only_and_counts_turns_per_session() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path();
    let locator = "projects/slug/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl";
    assert_eq!(cwd_slug(""), cwd_slug("."));
    assert_eq!(cwd_slug("/tmp/a b"), "-tmp-a-b");
    assert_eq!(
        cwd_slug("no-such-relative-path/x y"),
        "no-such-relative-path-x-y"
    );
    assert_eq!(
        transcript_locator("/tmp/a b", "32786eb8-d649-4c35-9110-c8c87a1cdb7d"),
        locator.replace("slug", "-tmp-a-b")
    );
    write_marker(config, "id1", "Fast", Some("1.2.1"), locator).unwrap();
    let path = marker_path(config);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let first: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(first["session_id"], "id1");
    assert_eq!(first["model"], "Fast");
    assert_eq!(first["version"], "1.2.1");
    assert_eq!(first["transcript"], locator);
    assert_eq!(first["turns"], 1);
    write_marker(config, "id1", "Fast", None, locator).unwrap();
    let second: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(second["turns"], 2);
    assert_eq!(second["version"], Value::Null);
    write_marker(config, "id2", "Fast", None, locator).unwrap();
    let third: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(third["turns"], 1);
    fs::write(&path, "junk").unwrap();
    write_marker(config, "id1", "Fast", None, locator).unwrap();
    let fourth: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(fourth["turns"], 1);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(write_marker(config, "id1", "Fast", None, locator).is_err());
    assert!(write_marker(&config.join("missing"), "id1", "Fast", None, locator).is_err());
}

#[test]
fn kept_publication_is_idempotent_and_ignores_an_unrecordable_version() {
    let fixture = fixture("qoder-idempotent", None);
    let planned = plan(&fixture.bin, None, &fixture.input, None);
    let mut kept = planned.kept.unwrap();
    kept.version = Some("not a recordable version".into());
    let mut run = KeptRun::new(kept);
    let mut meta = serde_json::Map::new();
    let mut rows = Vec::new();
    let mut publish = |run: &mut KeptRun, rows: &mut Vec<Value>| {
        run.publish(
            &mut meta,
            &mut |row| rows.push(row.row.clone()),
            &[],
            "Fast",
        )
    };
    publish(&mut run, &mut rows).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .all(|row| row.get("root_session").is_none() || row["step"] == "transcript"));
    let before = rows.len();
    publish(&mut run, &mut rows).unwrap();
    assert_eq!(rows.len(), before);
}

#[test]
fn kept_locator_preserves_the_marker_and_shortens_publication_only_above_80_chars() {
    let fixture = fixture("qoder-locator", None);
    for (length, segment_len) in [(80, 27), (81, 28)] {
        let mut kept = plan(&fixture.bin, None, &fixture.input, None).kept.unwrap();
        kept.record_version("1.2.1".into());
        // Supply a fixed workdir for publication so TMPDIR cannot affect the slug.
        let segment = "w".repeat(segment_len);
        kept.workdir = format!("/{segment}");
        let filename = format!("{}.jsonl", kept.id);
        let full = format!("projects/-{segment}/{filename}");
        assert_eq!(full.len(), length);
        let expected = if length == 80 { &full } else { &filename };

        let mut meta = serde_json::Map::new();
        let mut rows = Vec::new();
        KeptRun::new(kept)
            .publish(
                &mut meta,
                &mut |row| rows.push(row.row.clone()),
                &[],
                "Fast",
            )
            .unwrap();
        let marker: Value =
            serde_json::from_slice(&fs::read(marker_path(&fixture.home)).unwrap()).unwrap();
        assert_eq!(marker["transcript"], full);
        assert_eq!(meta["transcript"]["locator"], expected.as_str());
        for step in ["transcript", "harness-started"] {
            assert_eq!(row(&rows, step)["transcript"]["locator"], expected.as_str());
        }
    }
}

#[test]
fn kept_cold_turn_publishes_confirmed_session_transcript_and_marker() {
    let fixture = fixture("qoder-cold", None);
    let (result, rows) = run_cold(&fixture, tool_rows, Some("1.2.1"), &[]);
    let invocation = result.unwrap();
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.launch, LaunchTerminal::Cold);
    let transcript = row(&rows, "transcript");
    let locator = transcript["transcript"]["locator"].as_str().unwrap();
    assert_eq!(transcript["transcript"]["kind"], "qoder-session");
    assert_eq!(
        transcript["transcript"]["home"],
        fixture.home.to_str().unwrap()
    );
    let started = row(&rows, "harness-started");
    assert_eq!(started["launch"], "cold");
    assert_eq!(started["root_session"]["kind"], "qoder-session");
    let id = started["root_session"]["id"].as_str().unwrap();
    let full = transcript_locator(fixture.input["workdir"].as_str().unwrap(), id);
    let expected = if full.len() <= 80 {
        full.as_str()
    } else {
        full.rsplit('/').next().unwrap()
    };
    assert_eq!(locator, expected);
    assert_eq!(invocation.session_meta["transcript"]["locator"], expected);
    assert_eq!(started["root_session"]["harness_version"], "1.2.1");
    assert_eq!(started["root_session"]["persistent"], true);
    let marker: Value =
        serde_json::from_slice(&fs::read(fixture.home.join(MARKER_FILE)).unwrap()).unwrap();
    assert_eq!(marker["session_id"], started["root_session"]["id"]);
    assert_eq!(marker["model"], "Fast");
    assert_eq!(marker["transcript"], full);
    assert_eq!(marker["turns"], 1);
    assert_eq!(
        invocation.session_meta["transcript"]["kind"],
        "qoder-session"
    );

    let (result, rows) = run_cold(&fixture, tool_rows, None, &[]);
    assert_eq!(result.unwrap().refusal, None);
    let started = row(&rows, "harness-started");
    assert!(started.get("root_session").is_none());
    assert!(started.get("transcript").is_none());
    assert!(rows.iter().any(|row| row["step"] == "transcript"));
}

#[test]
fn kept_cold_turn_refuses_session_mismatch_missing_id_exit_42_and_marker_failure() {
    let fixture = fixture("qoder-bad", None);
    let (result, rows) = run_cold(
        &fixture,
        |id| {
            tool_rows(id).replace(
                &format!("\"session_id\":\"{id}\""),
                "\"session_id\":\"11111111-1111-4111-8111-111111111111\"",
            )
        },
        Some("1.2.1"),
        &[],
    );
    let assert_cold_refusal =
        |result: Result<Invocation, TurnError>, rows: &[Value], expected: &str| {
            assert_eq!(
                result.unwrap().refusal.unwrap().words().split(':').next(),
                Some(expected)
            );
            assert!(!rows.iter().any(|row| row["step"] == "transcript"));
            assert!(!fixture.home.join(MARKER_FILE).exists());
        };
    assert_cold_refusal(result, &rows, "session_mismatch");

    for (missing_field, expected_refusal) in [
        ("session_id", "session_unconfirmed"),
        ("model", "model_unconfirmed"),
    ] {
        let (result, rows) = run_cold(
            &fixture,
            |id| without_system_field(tool_rows(id), missing_field),
            Some("1.2.1"),
            &[],
        );
        assert_cold_refusal(result, &rows, expected_refusal);
    }

    let (result, rows) = run_exit42(&fixture, None, "qoder-exit42");
    assert_eq!(
        result.unwrap().refusal.unwrap().words().split(':').next(),
        Some("resume_refused")
    );
    assert!(rows.is_empty());

    fs::create_dir(fixture.home.join(MARKER_FILE)).unwrap();
    let (result, rows) = run_cold(&fixture, tool_rows, Some("1.2.1"), &[]);
    assert!(matches!(result, Err(TurnError::Kept(KeptError::Marker(_)))));
    assert!(rows.iter().any(|row| row["step"] == "seat-turn"));
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
    assert!(rows.iter().all(|row| row["step"] != "transcript"));
}

fn run_exit42(
    fixture: &Fixture,
    offered: Option<&str>,
    script_name: &str,
) -> (Result<Invocation, TurnError>, Vec<Value>) {
    let planned = plan(&fixture.bin, offered, &fixture.input, None);
    let exit42 = executable(
        &fixture.root,
        script_name,
        "#!/bin/sh\ncat >/dev/null\nexit 42\n",
    )
    .to_string_lossy()
    .into_owned();
    let mut launch = planned.launch;
    launch.command[0] = exit42;
    invoke(&launch, planned.kept, Some("1.2.1"), &[])
}

fn assert_warm_unconfirmed(
    fixture: &Fixture,
    offered: &str,
    stream: &str,
    expected_refusal: &str,
    context: &str,
) -> (Invocation, Vec<Value>) {
    let (result, rows) = run_planned(fixture, Some(offered), stream, Some("1.2.1"), &[]);
    let invocation = result.unwrap();
    assert_eq!(invocation.launch, LaunchTerminal::Unconfirmed, "{context}");
    assert_eq!(
        invocation
            .refusal
            .as_ref()
            .unwrap()
            .words()
            .split(':')
            .next(),
        Some(expected_refusal),
        "{context}"
    );
    assert!(
        rows.iter().all(|row| row["step"] != "harness-started"),
        "{context}"
    );
    (invocation, rows)
}

fn assert_warm_err_unstarted(
    fixture: &Fixture,
    offered: &str,
    stream: &str,
    check: impl FnOnce(&TurnError) -> bool,
) {
    let (result, rows) = run_planned(fixture, Some(offered), stream, Some("1.2.1"), &[]);
    let err = result.err().expect("expected turn error");
    assert!(check(&err), "unexpected error: {err:?}");
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
    assert!(!fixture.home.join(MARKER_FILE).exists());
}

#[test]
fn kept_warm_turn_confirms_only_on_matching_id_pin_and_fresh_work() {
    let fixture = fixture("qoder-warm", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let planned = plan(&fixture.bin, Some(offered), &fixture.input, None);
    assert_eq!(planned.kept.as_ref().unwrap().mode, Mode::Warm);
    let (result, rows) = run_planned(
        &fixture,
        Some(offered),
        &tool_rows(offered),
        Some("1.2.1"),
        &[],
    );
    let invocation = result.unwrap();
    assert_eq!(invocation.refusal, None);
    assert_eq!(invocation.launch, LaunchTerminal::Resumed);
    let started = row(&rows, "harness-started");
    assert_eq!(started["launch"], "resumed");
    assert_eq!(started["root_session"]["id"], offered);
    let transcript = row(&rows, "transcript");
    let locator = transcript["transcript"]["locator"].as_str().unwrap();
    assert!(locator.len() <= 80, "{locator}");
    assert!(
        locator == format!("{offered}.jsonl")
            || (locator.starts_with("projects/")
                && locator.ends_with(&format!("/{offered}.jsonl"))),
        "{locator}"
    );

    let no_work = {
        let rows = tool_rows(offered);
        let lines: Vec<&str> = rows.lines().collect();
        format!("{}\n{}\n", lines[0], lines[lines.len() - 1])
    };
    assert_warm_unconfirmed(&fixture, offered, &no_work, "work_unconfirmed", "no_work");

    let substituted = tool_rows(offered).replace("\"Fast\"", "\"Auto\"");
    let (result, _) = run_planned(&fixture, Some(offered), &substituted, Some("1.2.1"), &[]);
    assert_eq!(
        result.unwrap().refusal.unwrap().words().split(':').next(),
        Some("model_substituted")
    );

    let mismatched = tool_rows(offered).replace(
        &format!("\"session_id\":\"{offered}\""),
        "\"session_id\":\"11111111-1111-4111-8111-111111111111\"",
    );
    let (result, _) = run_planned(&fixture, Some(offered), &mismatched, Some("1.2.1"), &[]);
    assert_eq!(
        result.unwrap().refusal.unwrap().words().split(':').next(),
        Some("session_mismatch")
    );
}

#[test]
fn kept_publication_masks_a_bound_address_and_declines_publish_once() {
    let secret = "private-work-name-9z";
    let Fixture {
        _dir,
        root,
        home,
        bin,
        ..
    } = fixture(secret, None);
    let work = root.join("work");
    let input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        None,
    );
    let planned = plan(&bin, None, &input, None);
    let id = planned.kept.as_ref().unwrap().id.clone();
    let mut launch = planned.launch;
    launch.command[0] = fake_stream(&root, &tool_rows(&id));
    let bindings = [crate::adapters::tests::binding("HOME_SEG", secret)];
    let (result, rows) = invoke(&launch, planned.kept, Some("1.2.1"), &bindings);
    assert!(matches!(
        result,
        Err(TurnError::Kept(KeptError::MaskedAddress))
    ));
    assert!(rows.iter().any(|row| row["step"] == "seat-turn"));
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
    assert!(rows.iter().all(|row| row["step"] != "transcript"));
    assert!(!home.join(MARKER_FILE).exists());

    let mut rows = Vec::new();
    publish_decline(None, &[], &mut |row| rows.push(row.row.clone())).unwrap();
    assert!(rows.is_empty());
    publish_decline(Some("instance-changed"), &[], &mut |row| {
        rows.push(row.row.clone())
    })
    .unwrap();
    assert_eq!(rows[0]["launch"], "cold");
    assert_eq!(rows[0]["resume_refusal"], "instance-changed");
    let masked = [crate::adapters::tests::binding("TOK", "instance-changed")];
    assert_eq!(
        publish_decline(Some("instance-changed"), &masked, &mut |_| {}),
        Err(KeptError::MaskedDecline)
    );
}

#[test]
fn kept_rule_selects_each_standing_shape_and_rejects_an_unknown_one() {
    let unboxed = json!({"boundary": "not applicable", "hands": "none"});
    let boxed = json!({"boundary": "namespace", "hands": "boxed"});
    assert_eq!(REJOIN.shape_for(&unboxed), Some("print-work-site"));
    assert_eq!(REJOIN.shape_for(&boxed), Some("print-work-site-boxed"));
    assert_eq!(REJOIN.shape_for(&json!({})), None);
    assert_eq!(
        REJOIN.shape_for(&json!({"boundary": "namespace", "hands": "none"})),
        None
    );
}

#[test]
fn a_kept_plan_with_no_sealed_resume_shape_declines_the_offer() {
    let Fixture {
        _dir,
        root,
        home,
        bin,
        ..
    } = fixture("qoder-no-resume-shape", None);
    let work = root.join("work");
    let mut input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        Some("1.2.1"),
    );
    input[crate::native_controls::SERVING_INPUTS] =
        serving("other-shape", "not applicable", "none");
    let declined = |input: &Value| {
        let planned = plan(
            &bin,
            Some("32786eb8-d649-4c35-9110-c8c87a1cdb7d"),
            input,
            None,
        );
        let kept = planned.kept.as_ref().unwrap();
        assert_eq!(kept.mode, Mode::Cold);
        assert_eq!(kept.decline_token(), Some("restrictions-unavailable"));
    };
    declined(&input);

    let unpaired = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "namespace",
        "none",
        Some("1.2.1"),
    );
    declined(&unpaired);
}

#[test]
fn kept_l1_exit_42_is_not_a_kept_resume_refusal() {
    let fixture = fixture("qoder-l1-42", None);
    let plain = json!({
        "workdir": fixture.root.join("work"),
        "result_path": fixture.root.join("result.json")
    });
    let planned = plan(&fixture.bin, None, &plain, None);
    let exit42 = executable(
        &fixture.root,
        "qoder-exit42-l1",
        "#!/bin/sh\ncat >/dev/null\nexit 42\n",
    )
    .to_string_lossy()
    .into_owned();
    let mut launch = planned.launch;
    launch.command[0] = exit42;
    let mut rows = Vec::new();
    let result = crate::adapters::qoder::invoke(&launch, "prompt", &plain, &[], &mut |row| {
        rows.push(row.row.clone())
    });
    assert_eq!(result.unwrap().refusal, None);
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
}

#[test]
fn boxed_offer_with_empty_sealed_servers_fails_closed() {
    let Fixture {
        _dir,
        root,
        home,
        bin,
        ..
    } = fixture("qoder-boxed-mismatch", Some("1.2.1"));
    let work = root.join("work");
    let mut input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site-boxed",
        "namespace",
        "boxed",
        Some("1.2.1"),
    );
    let mut empty = serving("print-work-site-boxed", "namespace", "none");
    empty["dialect"]["stands"] = json!({"kind": "namespace"});
    input[crate::native_controls::SERVING_INPUTS] = empty;
    let err = match plan_turn(
        &bin,
        &extra(),
        Some("32786eb8-d649-4c35-9110-c8c87a1cdb7d"),
        false,
        &input,
        None,
    ) {
        Err(err) => err,
        Ok(_) => panic!("boxed offer without hands server must fail closed"),
    };
    assert_eq!(
        err,
        LaunchError::Mcp(mcp::McpRefusal::Unboxed { provider: "qoder" }).to_string()
    );
}

#[test]
fn warm_bare_assistant_does_not_confirm_resume_or_emit_seat_turn() {
    let fixture = fixture("qoder-bare-assistant", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let init = format!(
        "{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{offered}\",\"model\":\"Fast\"}}\n"
    );
    let bare = format!("{init}{{\"type\":\"assistant\"}}\n");
    let (invocation, rows) =
        assert_warm_unconfirmed(&fixture, offered, &bare, "work_unconfirmed", "bare");
    assert_eq!(invocation.session_meta.get("num_turns"), None);
    assert!(rows.iter().all(|row| row["step"] != "seat-turn"));
    assert!(!fixture.home.join(MARKER_FILE).exists());

    let bare_zero = format!(
        "{bare}{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"{offered}\",\"num_turns\":0}}\n"
    );
    let (_, rows) = assert_warm_unconfirmed(
        &fixture,
        offered,
        &bare_zero,
        "work_unconfirmed",
        "bare_zero",
    );
    assert!(rows.iter().all(|row| row["step"] != "seat-turn"));
    assert!(!fixture.home.join(MARKER_FILE).exists());
}

#[test]
fn warm_result_session_id_and_model_contradictions_fail_closed() {
    let fixture = fixture("qoder-result-contradiction", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let base_rows = tool_rows(offered);
    let lines: Vec<&str> = base_rows.lines().collect();
    let result_bad_sid = format!(
        "{}\n{}\n{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"11111111-1111-4111-8111-111111111111\"}}\n",
        lines[0], lines[1]
    );
    assert_warm_err_unstarted(&fixture, offered, &result_bad_sid, |err| {
        matches!(
            err,
            TurnError::ResultSessionMismatch(words)
                if words.starts_with("session_mismatch:") && words.contains("result") && !words.contains("init")
        )
    });

    for bad_model in ["\"Auto\"", "123", "\"\""] {
        let result_bad_model = format!(
            "{}\n{}\n{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"{offered}\",\"model\":{bad_model}}}\n",
            lines[0], lines[1]
        );
        assert_warm_err_unstarted(
            &fixture,
            offered,
            &result_bad_model,
            |err| matches!(err, TurnError::ModelMismatch(words) if words.starts_with("model_substituted:")),
        );
    }

    let result_null_sid = format!(
        "{}\n{}\n{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":null}}\n",
        lines[0], lines[1]
    );
    let (result, _) = run_planned(
        &fixture,
        Some(offered),
        &result_null_sid,
        Some("1.2.1"),
        &[],
    );
    assert_eq!(result.unwrap().launch, LaunchTerminal::Resumed);
}

#[test]
fn kept_retract_skips_unrecordable_version_and_refuses_masked_id() {
    let fixture = fixture("qoder-retract-edges", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let mut kept_no_ver = plan(&fixture.bin, Some(offered), &fixture.input, None)
        .kept
        .unwrap();
    kept_no_ver.version = None;
    let mut rows = Vec::new();
    KeptRun::new(kept_no_ver)
        .retract(&mut |row| rows.push(row.row.clone()), &[])
        .unwrap();
    assert!(rows.is_empty());

    let mut kept_ver = plan(&fixture.bin, Some(offered), &fixture.input, None)
        .kept
        .unwrap();
    kept_ver.version = Some("1.2.1".to_string());
    let masked = [crate::adapters::tests::binding("SID", offered)];
    assert_eq!(
        KeptRun::new(kept_ver).retract(&mut |_| {}, &masked),
        Err(KeptError::MaskedRetraction)
    );
}

#[test]
fn warm_exit_42_retracts_root_and_leaves_no_resumed_checkpoint() {
    let fixture = fixture("qoder-warm-exit-42", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";

    let (result, rows) = run_exit42(&fixture, Some(offered), "qoder-warm-42-empty");
    let invocation = result.unwrap();
    assert_eq!(invocation.launch, LaunchTerminal::Unconfirmed);
    assert_eq!(
        invocation.refusal.unwrap().words().split(':').next(),
        Some("resume_refused")
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["step"], "root-retracted");
    assert_eq!(rows[0]["root_session"]["id"], offered);
    assert_eq!(rows[0]["root_session"]["persistent"], false);
    assert!(!fixture.home.join(MARKER_FILE).exists());

    let stream_file = fixture.root.join("warm-then-42.ndjson");
    let lines: Vec<String> = tool_rows(offered)
        .lines()
        .take(2)
        .map(str::to_string)
        .collect();
    fs::write(&stream_file, format!("{}\n", lines.join("\n"))).unwrap();
    let stream_q = crate::drivers::tests::helpers::shell_quote(&stream_file.to_string_lossy());
    let exit42_after = executable(
        &fixture.root,
        "qoder-warm-42-after",
        &format!("#!/bin/sh\ncat >/dev/null\ncat {stream_q}\nexit 42\n"),
    )
    .to_string_lossy()
    .into_owned();
    let planned = plan(&fixture.bin, Some(offered), &fixture.input, None);
    let mut launch = planned.launch;
    launch.command[0] = exit42_after;
    let (result, rows) = invoke(&launch, planned.kept, Some("1.2.1"), &[]);
    assert!(matches!(
        result,
        Err(TurnError::Exit42(ref words)) if words.starts_with("resume_refused:")
    ));
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
    assert!(rows.iter().all(|row| row["step"] != "transcript"));
    assert!(rows.iter().any(|row| row["step"] == "seat-turn"));
    let retracted = row(&rows, "root-retracted");
    assert_eq!(retracted["root_session"]["id"], offered);
    assert_eq!(retracted["root_session"]["persistent"], false);
    assert!(!fixture.home.join(MARKER_FILE).exists());
}

#[test]
fn warm_stage_auth_retains_masks_when_operator_auth_is_deleted() {
    use crate::drivers::qoder::QoderDriver;
    use crate::drivers::tests::helpers::{launch_ctx, run_with};
    use crate::drivers::{HarnessDriver, LaunchContext, SeatArgv};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let config = kept_home(&root, "qoder-warm-auth");
    let operator_home = root.join("operator-home");
    let operator = operator_home.join(".qoder");
    fs::create_dir_all(&operator).unwrap();
    fs::write(
        operator.join("auth.json"),
        "{\"access_token\":\"retained-secret-xyz\",\"pin\":\"abc1234\"}",
    )
    .unwrap();
    let mut env = crate::env_guard::EnvGuard::lock();
    env.set("HOME", &operator_home);

    let work = root.join("work");
    fs::create_dir(&work).unwrap();
    let result_path = root.join("result.json");
    let mut input = supported_input(
        &root,
        &work,
        &config,
        "print-work-site",
        "not applicable",
        "none",
        Some("1.2.1"),
    );
    input["result_path"] = json!(result_path);
    let result_q = crate::drivers::tests::helpers::shell_quote(&result_path.to_string_lossy());
    let leak = executable(
        &root,
        "qoder-warm-auth-leak",
        &format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{{\"result\":\"complete\",\"notes\":\"retained-secret-xyz abc1234\"}}' > {result_q}\necho 'Not logged in retained-secret-xyz abc1234' >&2\nexit 1\n"
        ),
    )
    .to_string_lossy()
    .into_owned();
    let seat = SeatArgv::parse_for(crate::adapter_data::AdapterKind::Qoder, &extra());
    let workdir = work.to_str().unwrap();

    // Cold launch through QoderDriver::plan_launch stages auth into config.
    let cold_ctx = launch_ctx(&leak, &seat, workdir, &input);
    let cold_plan = QoderDriver.plan_launch(&cold_ctx, false).unwrap();
    assert_eq!(cold_plan.kept.as_ref().unwrap().mode, Mode::Cold);
    drop(cold_plan);

    // Operator deletes ~/.qoder/auth.json; warm plan must still retain masks.
    fs::remove_file(operator.join("auth.json")).unwrap();
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let warm_ctx = LaunchContext {
        session: Some(offered),
        ..launch_ctx(&leak, &seat, workdir, &input)
    };
    let warm_plan = QoderDriver.plan_launch(&warm_ctx, false).unwrap();
    assert_eq!(warm_plan.kept.as_ref().unwrap().mode, Mode::Warm);
    let (invocation, _) =
        run_with(false, |run| QoderDriver.execute(warm_plan, &warm_ctx, run)).unwrap();
    assert!(!invocation.stderr.contains("retained-secret-xyz"));
    assert!(!invocation.stderr.contains("abc1234"));
    assert!(invocation.stderr.contains("[secret:QODER_AUTH_CREDENTIAL]"));
    let refusal = invocation.refusal.unwrap();
    assert!(!refusal.words().contains("retained-secret-xyz"));
    assert!(!refusal.words().contains("abc1234"));

    // Mask the real result artifact using ctx.secrets.current() populated by plan_launch.
    let mut artifact: Value = serde_json::from_slice(&fs::read(&result_path).unwrap()).unwrap();
    secret::mask_json(&mut artifact, &warm_ctx.secrets.current());
    let notes = artifact["notes"].as_str().unwrap();
    assert!(!notes.contains("retained-secret-xyz"), "{notes}");
    assert!(!notes.contains("abc1234"), "{notes}");
    assert!(notes.contains("[secret:QODER_AUTH_CREDENTIAL]"), "{notes}");
}

#[test]
fn write_marker_syncs_parent_directory_and_propagates_failure() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().canonicalize().unwrap();
    let mut synced = None;
    write_marker_with(
        &config,
        "32786eb8-d649-4c35-9110-c8c87a1cdb7d",
        "Fast",
        Some("1.2.1"),
        "projects/slug/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl",
        |parent| {
            assert!(marker_path(&config).exists());
            synced = Some(parent.to_path_buf());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(synced.as_deref(), Some(config.as_path()));

    let err = write_marker_with(
        &config,
        "32786eb8-d649-4c35-9110-c8c87a1cdb7d",
        "Fast",
        Some("1.2.1"),
        "projects/slug/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl",
        |_| Err(std::io::Error::other("dir sync failed")),
    )
    .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Other);
}

#[test]
fn kept_long_workdir_caps_qoder_transcript_locator_for_seat_record_v9() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let long_seg = "w".repeat(105);
    let work = root.join(&long_seg);
    fs::create_dir(&work).unwrap();
    let home = kept_home(&root, "qoder-long-workdir");
    let input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site",
        "not applicable",
        "none",
        None,
    );
    let bin = fake_stream(&root, "");
    let planned = plan(&bin, None, &input, None);
    let id = planned.kept.as_ref().unwrap().id.clone();
    let full = transcript_locator(work.to_str().unwrap(), &id);
    assert!(full.len() > 80);
    let expected = format!("{id}.jsonl");
    assert!(expected.len() <= 80);

    let mut launch = planned.launch;
    launch.command[0] = fake_stream(&root, &tool_rows(&id));
    let (result, rows) = invoke(&launch, planned.kept, Some("1.2.1"), &[]);
    let invocation = result.unwrap();
    assert_eq!(invocation.refusal, None);
    let transcript = row(&rows, "transcript");
    assert_eq!(transcript["transcript"]["locator"], expected);
    assert_eq!(invocation.session_meta["transcript"]["locator"], expected);
    let started = row(&rows, "harness-started");
    assert_eq!(started["transcript"]["locator"], expected);
}

#[test]
fn cold_work_then_not_logged_in_exit_1_emits_seat_turn() {
    let fixture = fixture("qoder-cold-work-exit-1", Some("1.2.1"));
    let planned = plan(&fixture.bin, None, &fixture.input, None);
    let id = planned.kept.as_ref().unwrap().id.clone();
    let stream_file = fixture.root.join("work-then-logout.ndjson");
    let stream = format!(
        "{}\n{}\n",
        json!({"type":"system","subtype":"init","session_id":id,"model":"Fast"}),
        json!({
            "type":"assistant",
            "session_id":id,
            "message":{"role":"assistant","content":[
                {"type":"tool_use","id":"call_1","name":"Write","input":{"file_path":"a.txt","content":"hi"}}
            ]}
        }),
    );
    fs::write(&stream_file, stream).unwrap();
    let stream_q = crate::drivers::tests::helpers::shell_quote(&stream_file.to_string_lossy());
    let script = executable(
        &fixture.root,
        "qoder-work-exit-1",
        &format!("#!/bin/sh\ncat >/dev/null\ncat {stream_q}\necho 'Not logged in' >&2\nexit 1\n"),
    )
    .to_string_lossy()
    .into_owned();
    let mut launch = planned.launch;
    launch.command[0] = script;
    let secrets = crate::adapters::AttemptSecrets::new(Vec::new());
    let mut checkpoints = crate::adapters::step::LiveCheckpoints::new(
        brokkr_protocol::adapter_data::AdapterKind::Qoder,
        false,
        "eff-1",
        "att-1",
        None,
    );
    let mut rows = Vec::new();
    let result = invoke_kept(
        &launch,
        planned.kept.unwrap(),
        "prompt",
        &fixture.input,
        &[],
        &mut |emitted| {
            checkpoints.live_checkpoint(emitted, &secrets, &mut |_| {});
            rows.push(emitted.row.clone());
        },
    );
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 1);
    assert_eq!(
        invocation.refusal.unwrap().words().split(':').next(),
        Some("not_logged_in")
    );
    assert!(rows.iter().any(|row| row["step"] == "seat-turn"));
    assert!(checkpoints.began_work());
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
    assert!(rows.iter().all(|row| row["step"] != "transcript"));
    assert!(!fixture.home.join(MARKER_FILE).exists());
}

#[test]
fn warm_empty_or_incomplete_tool_use_does_not_count_as_work() {
    let fixture = fixture("qoder-incomplete-tool-use", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let init = json!({"type":"system","subtype":"init","session_id":offered,"model":"Fast"});
    let result_row = json!({"type":"result","subtype":"success","session_id":offered});
    for content in [
        json!([json!({"type":"tool_use","name":" "})]),
        json!([json!({"type":"tool_use","name":"Read"})]),
        json!([json!({"type":"tool_use","id":"call_1","name":"Read"})]),
        json!([
            json!({"type":"tool_use","id":"call_1","name":" Read ","input":{"file_path":"a.rs"}})
        ]),
        json!([json!({"type":"tool_use","id":"   ","name":"Read","input":{"file_path":"a.rs"}})]),
        json!([json!({"type":"tool_use","id":"call_1","name":"Read","input":{}})]),
        json!([json!("not-an-object")]),
        json!([json!({"type":"image","source":{}})]),
        json!("   \n\t"),
        json!(42),
    ] {
        let assistant = json!({
            "type":"assistant",
            "session_id":offered,
            "message":{"role":"assistant","content":content}
        });
        let stream = format!("{init}\n{assistant}\n{result_row}\n");
        let ctx = content.to_string();
        let (_, rows) =
            assert_warm_unconfirmed(&fixture, offered, &stream, "work_unconfirmed", &ctx);
        assert!(rows.iter().all(|row| row["step"] != "seat-turn"), "{ctx}");
        assert!(!fixture.home.join(MARKER_FILE).exists(), "{ctx}");
    }
    let string_work = json!({
        "type":"assistant",
        "session_id":offered,
        "message":{"role":"assistant","content":"real work"}
    });
    let stream = format!("{init}\n{string_work}\n{result_row}\n");
    let (result, rows) = run_planned(&fixture, Some(offered), &stream, Some("1.2.1"), &[]);
    let invocation = result.unwrap();
    assert_eq!(invocation.launch, LaunchTerminal::Resumed);
    assert!(rows.iter().any(|row| row["step"] == "seat-turn"));
}

#[test]
fn boxed_only_resume_without_top_level_hands_marker_fails_closed() {
    let Fixture {
        _dir,
        root,
        home,
        bin,
        ..
    } = fixture("qoder-boxed-no-marker", Some("1.2.1"));
    let work = root.join("work");
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let mut input = supported_input(
        &root,
        &work,
        &home,
        "print-work-site-boxed",
        "namespace",
        "boxed",
        Some("1.2.1"),
    );
    input.as_object_mut().unwrap().remove("hands");
    let mut empty = serving("print-work-site-boxed", "namespace", "none");
    empty["dialect"]["stands"] = json!({"kind": "namespace"});
    input[crate::native_controls::SERVING_INPUTS] = empty;
    let err = plan_turn(&bin, &extra(), Some(offered), false, &input, None)
        .err()
        .expect("boxed-only resume assessment without hands marker must fail closed");
    assert_eq!(
        err,
        LaunchError::Mcp(mcp::McpRefusal::Unboxed { provider: "qoder" }).to_string()
    );

    // Empty assessment object still falls back to boxed-only sealed isolation.
    input["resume_context"]["assessment"] = json!({});
    let err = plan_turn(&bin, &extra(), Some(offered), false, &input, None)
        .err()
        .expect("empty assessment with boxed-only sealed isolation must fail closed");
    assert_eq!(
        err,
        LaunchError::Mcp(mcp::McpRefusal::Unboxed { provider: "qoder" }).to_string()
    );

    // Even when resume_context.assessment is absent, boxed-only sealed resume fails closed.
    input["resume_context"]
        .as_object_mut()
        .unwrap()
        .remove("assessment");
    let err = plan_turn(&bin, &extra(), Some(offered), false, &input, None)
        .err()
        .expect("boxed-only sealed isolation without hands marker must fail closed");
    assert_eq!(
        err,
        LaunchError::Mcp(mcp::McpRefusal::Unboxed { provider: "qoder" }).to_string()
    );
}

#[test]
fn duplicate_session_id_or_model_keys_in_live_stream_fail_closed() {
    let fixture = fixture("qoder-dup-keys", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let foreign = "11111111-1111-4111-8111-111111111111";

    let dup_sid_init = format!(
        "{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{foreign}\",\"session_id\":\"{offered}\",\"model\":\"Fast\"}}\n"
    );
    assert_warm_unconfirmed(
        &fixture,
        offered,
        &dup_sid_init,
        "stream_unmeasured",
        "dup_sid_init",
    );

    let dup_model_init = format!(
        "{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{offered}\",\"model\":\"Auto\",\"model\":\"Fast\"}}\n"
    );
    assert_warm_unconfirmed(
        &fixture,
        offered,
        &dup_model_init,
        "stream_unmeasured",
        "dup_model_init",
    );

    let base = tool_rows(offered);
    let lines: Vec<&str> = base.lines().collect();
    let dup_sid_result = format!(
        "{}\n{}\n{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"{foreign}\",\"session_id\":\"{offered}\"}}\n",
        lines[0], lines[1]
    );
    assert_warm_err_unstarted(
        &fixture,
        offered,
        &dup_sid_result,
        |err| matches!(err, TurnError::LateOther(words) if words.starts_with("stream_unmeasured:")),
    );
}

#[test]
fn init_session_mismatch_after_result_file_returns_typed_variant() {
    let fixture = fixture("qoder-init-mismatch-late", Some("1.2.1"));
    let offered = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
    let foreign = "11111111-1111-4111-8111-111111111111";
    let result_path = fixture.root.join("result.json");
    fs::write(&result_path, "{}").unwrap();
    let bad_init = format!(
        "{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"{foreign}\",\"model\":\"Fast\"}}\n"
    );
    let planned = plan(&fixture.bin, Some(offered), &fixture.input, None);
    let mut launch = planned.launch;
    let file = fixture.root.join("qoder-late-init.ndjson");
    fs::write(&file, &bad_init).unwrap();
    launch.command[0] = executable(
        &fixture.root,
        "qodercli-late-init",
        &format!(
            "#!/bin/sh\ncat >/dev/null\n(i=0; while [ \"$i\" -lt 200 ]; do ps -o stat= -p $$ | grep -q Z && break; sleep 0.01; i=$((i + 1)); done; cat '{}') &\nexit 0\n",
            file.display()
        ),
    )
    .to_string_lossy()
    .into_owned();
    let mut kept = planned.kept.unwrap();
    kept.record_version("1.2.1".to_string());
    let workdir = kept.workdir.clone();
    let mut rows = Vec::new();
    let result = invoke_kept(
        &launch,
        kept,
        "prompt",
        &json!({"workdir": workdir, "result_path": result_path}),
        &[],
        &mut |row| rows.push(row.row.clone()),
    );
    assert!(matches!(
        result,
        Err(TurnError::InitSessionMismatch(ref words))
            if words.starts_with("session_mismatch:") && words.contains("init")
    ));
    assert!(rows.iter().all(|row| row["step"] != "harness-started"));
}

#[test]
fn config_auth_reads_refuse_symlink_config_dir_and_accept_symlink_operator_dir() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let real_config = root.join("real-config");
    let link_config = root.join("link-config");
    let real_op = root.join("real-op");
    let link_op = root.join("link-op");
    fs::create_dir(&real_config).unwrap();
    fs::create_dir(&real_op).unwrap();
    fs::write(real_op.join("auth.json"), "{\"tok\":\"from-linked-op\"}").unwrap();
    std::os::unix::fs::symlink(&real_config, &link_config).unwrap();
    std::os::unix::fs::symlink(&real_op, &link_op).unwrap();

    assert!(config::auth_bindings(&link_config).is_err());
    let secrets = config::stage_auth(&real_config, Some(&link_op)).unwrap();
    assert!(secrets.iter().any(|(_, bytes)| bytes == b"from-linked-op"));
    let missing = config::auth_bindings(&root.join("absent")).unwrap_err();
    assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
    assert!(config::stage_auth(&real_config, Some(&root.join("missing-op"))).is_ok());

    let locked_dir = root.join("locked-dir");
    fs::create_dir(&locked_dir).unwrap();
    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000)).unwrap();
    let dir_err = config::auth_bindings(&locked_dir).unwrap_err();
    fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(dir_err.kind(), std::io::ErrorKind::PermissionDenied);

    let locked_op = root.join("locked-op");
    fs::create_dir(&locked_op).unwrap();
    let locked_auth = locked_op.join("auth.json");
    fs::write(&locked_auth, "{\"tok\":\"secret\"}").unwrap();
    fs::set_permissions(&locked_auth, fs::Permissions::from_mode(0o000)).unwrap();
    let file_err = config::auth_bindings(&locked_op).unwrap_err();
    fs::set_permissions(&locked_auth, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(file_err.kind(), std::io::ErrorKind::PermissionDenied);
}

/// A rejoin whose allowance is spent is no refusal to start, and publishes
/// no session: its error names the allowance, worked or not.
#[test]
fn a_rejoin_out_of_allowance_ends_naming_it() {
    let offered = uuid::Uuid::from_u128(7).to_string();
    let fixture = fixture("quota", Some("1.2.1"));
    let rows = tool_rows(&offered);
    let init = rows.lines().next().unwrap().to_owned();
    for stdout in [init, rows] {
        let planned = plan(&fixture.bin, Some(&offered), &fixture.input, None);
        assert!(planned.kept.as_ref().unwrap().is_warm());
        let mut launch = planned.launch;
        let bin = fake_stream(&fixture.root, &stdout);
        let failing = fs::read_to_string(&bin).unwrap() + "echo 'error_code: 112' >&2\nexit 1\n";
        fs::write(&bin, failing).unwrap();
        launch.command[0] = bin;
        let (ended, rows) = invoke(&launch, planned.kept, Some("1.2.1"), &[]);
        let error = ended.map(|_| ()).unwrap_err();
        assert!(matches!(error, TurnError::QuotaExhausted), "{error}");
        assert_eq!(error.to_string(), crate::adapters::qoder::quota::EXHAUSTED);
        assert!(
            rows.iter().all(|row| row["step"] == "seat-turn"),
            "{rows:?}"
        );
    }
}
