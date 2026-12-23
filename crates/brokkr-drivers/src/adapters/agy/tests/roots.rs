//! Settled driver roots (#1325 R1) and masked signed-out stderr (#1325 R2).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;

use brokkr_core::seat::AGY_TRANSCRIPT_KIND;

use super::super::effort::EffortNotice;
use super::super::keep::{self, KeepNotice};
use super::super::rejoin::RejoinNotice;
use super::super::restore::RestoreNotice;
use super::super::roots::{DriverRoot, SettledRoots};
use super::judged::bound;
use super::rejoin_launch::support::{rejoin_input_for, UUID_A};
use super::*;

const TEST_UUID: &str = "11111111-2222-3333-4444-555555555555";

fn launch_world() -> (World, PathBuf, Value, Vec<String>) {
    let mut world = World::new();
    let bin = fake_agy(&world.seat(), TOOL_LESS, "", true, 0);
    world.set(&bin);
    let input = world.input(None);
    let extra = argv(&["--model", FLASH]);
    (world, bin, input, extra)
}

fn drive_signed_out(
    stdout: &str,
    stderr: &str,
    declared: bool,
    bindings: &[secret::BoundSecret],
) -> Invocation {
    let mut world = World::new();
    let bin = fake_agy(&world.seat(), stdout, stderr, false, 1);
    world.set(&bin);
    let mut input = world.input(None);
    if declared {
        input["resume_context"] = json!({
            "declared_transcript_kind": AGY_TRANSCRIPT_KIND,
        });
    }
    let inv = drive_flash(&bin, StartMode::default(), &input, bindings).unwrap();
    assert!(world.homes_gone());
    inv
}

/// `SettledRoots::settle` refuses relative `HOME` and temporary roots without
/// touching the process environment or working directory, keeps unset/empty
/// `HOME` as `None` (signed out downstream), hands absolute symlinked roots
/// down byte-for-byte unchanged, pins both refusal strings, and withholds
/// non-UTF-8 path bytes (#1325 R1).
#[test]
fn settling_roots_refuses_relative_roots_preserves_symlinks_and_keeps_empty_home_signed_out() {
    let root = tempfile::tempdir().unwrap();
    let real_temp = root.path().join("real-temp");
    let real_home = root.path().join("real-home");
    std::fs::create_dir(&real_temp).unwrap();
    std::fs::create_dir(&real_home).unwrap();
    let linked_temp = root.path().join("linked-temp");
    let linked_home = root.path().join("linked-home");
    std::os::unix::fs::symlink(&real_temp, &linked_temp).unwrap();
    std::os::unix::fs::symlink(&real_home, &linked_home).unwrap();

    for bad_temp in [PathBuf::from("rel-temp"), PathBuf::from("")] {
        let err =
            SettledRoots::settle(bad_temp, Some(real_home.as_os_str().to_os_string())).unwrap_err();
        assert!(matches!(
            err,
            LaunchError::RelativeRoot(DriverRoot::TempDir)
        ));
    }

    for bad_home in ["rel-home", r"C:\operator-home"] {
        let err =
            SettledRoots::settle(real_temp.clone(), Some(OsString::from(bad_home))).unwrap_err();
        assert!(matches!(err, LaunchError::RelativeRoot(DriverRoot::Home)));
    }

    for absent in [None, Some(OsString::new())] {
        let settled = SettledRoots::settle(real_temp.clone(), absent).unwrap();
        let homes = settled.homes();
        assert_eq!(homes.temp, real_temp.as_path());
        assert_eq!(homes.operator, None);
    }

    let settled = SettledRoots::settle(
        linked_temp.clone(),
        Some(linked_home.as_os_str().to_os_string()),
    )
    .unwrap();
    let homes = settled.homes();
    assert_eq!(homes.temp, linked_temp.as_path());
    assert_eq!(homes.operator, Some(linked_home.as_path()));

    assert_eq!(
        LaunchError::RelativeRoot(DriverRoot::Home).to_string(),
        "refusing to invoke the agent CLI: the driver's HOME is a relative path; set an \
         absolute path (#1325)"
    );
    assert_eq!(
        LaunchError::RelativeRoot(DriverRoot::TempDir).to_string(),
        "refusing to invoke the agent CLI: the driver's temporary directory is a relative path; \
         set an absolute path (#1325)"
    );

    let secret = bound("PART", "secret");
    let non_utf8_home = OsString::from_vec(b"rel-secret-\xfe".to_vec());
    let home_err = SettledRoots::settle(real_temp, Some(non_utf8_home)).unwrap_err();
    assert!(matches!(
        home_err,
        LaunchError::RelativeRoot(DriverRoot::Home)
    ));
    let home_words = rendered(&Ended::Launch(home_err), std::slice::from_ref(&secret));
    assert_eq!(
        home_words,
        LaunchError::RelativeRoot(DriverRoot::Home).to_string()
    );
    assert!(!home_words.contains("secret") && !home_words.contains('\u{fffd}'));

    let non_utf8_temp = PathBuf::from(OsString::from_vec(b"tmp-secret-\xff".to_vec()));
    let temp_err = SettledRoots::settle(non_utf8_temp, None).unwrap_err();
    assert!(matches!(
        temp_err,
        LaunchError::RelativeRoot(DriverRoot::TempDir)
    ));
    let temp_words = rendered(&Ended::Launch(temp_err), &[secret]);
    assert_eq!(
        temp_words,
        LaunchError::RelativeRoot(DriverRoot::TempDir).to_string()
    );
    assert!(!temp_words.contains("secret") && !temp_words.contains('\u{fffd}'));
}

/// Relative roots driven through the launch path (`plan_turn_in` and `drive`)
/// refuse with the typed refusal before making an engine HOME, writing any
/// link or starting agy, without mutating `TMPDIR` or the process working
/// directory; empty or unset `HOME` stays `SignedOut` (#1325 R1).
#[test]
fn relative_roots_refuse_at_launch_and_empty_home_stays_signed_out() {
    let (mut world, bin, input, extra) = launch_world();
    let binary = bin.to_string_lossy();
    let (_root, real_operator, real_temp) = home_root();

    let rel_temp = plan_turn_in(
        &binary,
        &extra,
        &input,
        false,
        &[],
        (
            PathBuf::from("relative-temp"),
            Some(real_operator.as_os_str().to_os_string()),
        ),
    );
    assert!(matches!(
        rel_temp,
        Err(Ended::Launch(LaunchError::RelativeRoot(
            DriverRoot::TempDir
        )))
    ));
    assert!(world.homes_gone());

    let rel_home = plan_turn_in(
        &binary,
        &extra,
        &input,
        false,
        &[],
        (real_temp.clone(), Some(OsString::from("relative-home"))),
    );
    assert!(matches!(
        rel_home,
        Err(Ended::Launch(LaunchError::RelativeRoot(DriverRoot::Home)))
    ));
    world.env.set("HOME", "relative-home");
    let driven_rel = drive_flash(&bin, StartMode::default(), &input, &[]);
    assert_eq!(
        driven_rel.map(drop),
        Err(LaunchError::RelativeRoot(DriverRoot::Home).to_string())
    );
    assert!(world.homes_gone());
    assert!(!world.seat().join("started").exists());

    for absent in [None, Some(OsString::new())] {
        let signed_out = plan_turn_in(
            &binary,
            &extra,
            &input,
            false,
            &[],
            (real_temp.clone(), absent),
        );
        assert!(matches!(
            signed_out,
            Err(Ended::Launch(LaunchError::SignedOut))
        ));
    }
    assert!(world.homes_gone());
}

/// Absolute temporary and `HOME` roots containing symbolic links are handed
/// down byte-for-byte unchanged through `plan_turn_in`, with links resolving
/// to the operator's real entries (#1325 R1).
#[test]
fn symlinked_absolute_roots_keep_their_bytes_and_link_real_entries() {
    let (world, bin, input, extra) = launch_world();
    let binary = bin.to_string_lossy();

    let (root, real_operator, real_temp) = home_root();
    let linked_temp = root.path().join("linked-temp");
    let linked_operator = root.path().join("linked-operator");
    std::os::unix::fs::symlink(&real_temp, &linked_temp).unwrap();
    std::os::unix::fs::symlink(&real_operator, &linked_operator).unwrap();
    // Ensure real_temp remains private for reaper checks.
    std::fs::set_permissions(&real_temp, std::fs::Permissions::from_mode(0o700)).unwrap();

    let prepared = plan_turn_in(
        &binary,
        &extra,
        &input,
        false,
        &[],
        (
            linked_temp.clone(),
            Some(linked_operator.as_os_str().to_os_string()),
        ),
    )
    .unwrap();
    assert_eq!(
        prepared.operator_home.as_deref(),
        Some(linked_operator.as_path())
    );
    let engine_home = Path::new(prepared.home.path());
    assert!(engine_home.is_absolute());
    assert!(engine_home.starts_with(&linked_temp));
    let login_link = engine_home.join(".gemini/antigravity-cli/antigravity-oauth-token");
    assert_eq!(
        std::fs::read_link(&login_link).unwrap(),
        linked_operator.join(".gemini/antigravity-cli/antigravity-oauth-token")
    );
    assert!(login_link.is_file());
    let cargo_link = engine_home.join(".cargo");
    assert_eq!(
        std::fs::read_link(&cargo_link).unwrap(),
        linked_operator.join(".cargo")
    );
    assert!(cargo_link.join("bin").is_dir());
    drop(prepared);
    assert!(world.homes_gone());
}

/// A signed-out turn without a keep notice masks bound words in
/// `SIGN_IN_WITHHELD`, still decides "signed out" on the unmasked output, and
/// leaves stderr byte-for-byte unchanged when no binding matches (#1325 R2).
#[test]
fn signed_out_stderr_masks_bound_words_alone() {
    let plain = drive_signed_out(SIGNED_OUT, "", false, &[bound("OTHER", "unrelated-token")]);
    assert_eq!(
        plain.refusal.as_ref().map(PreSessionRefusal::words),
        Some(signed_out_words("ERROR").as_str())
    );
    assert_eq!(plain.stderr, SIGN_IN_WITHHELD);

    let alone = drive_signed_out(
        SIGNED_OUT,
        "",
        false,
        &[bound("WORD", "attempt"), bound("MARKER", "authentication")],
    );
    assert_eq!(
        alone.refusal.as_ref().map(PreSessionRefusal::words),
        Some(signed_out_words("ERROR").as_str())
    );
    assert!(!alone.stderr.contains("attempt"), "{}", alone.stderr);
    assert_eq!(
        alone.stderr,
        SIGN_IN_WITHHELD.replace("attempt", "[secret:WORD]")
    );

    let from_stderr = drive_signed_out(
        "",
        SIGNED_OUT_STDERR,
        false,
        &[bound("WORD", "sign-in"), bound("MARKER", "authentication")],
    );
    assert_eq!(
        from_stderr.refusal.as_ref().map(PreSessionRefusal::words),
        Some(SIGNED_OUT_WORDS)
    );
    assert!(
        !from_stderr.stderr.contains("sign-in"),
        "{}",
        from_stderr.stderr
    );
    assert_eq!(
        from_stderr.stderr,
        SIGN_IN_WITHHELD.replace("sign-in", "[secret:WORD]")
    );
}

/// A signed-out turn with a keeper's notice joined beside `SIGN_IN_WITHHELD`
/// masks bound words of `SIGN_IN_WITHHELD`, still decides "signed out" on the
/// unmasked output, and is byte-for-byte unchanged without matching bindings
/// (#1325 R2).
#[test]
fn signed_out_stderr_masks_bound_words_beside_a_keep_notice() {
    let signed_out_with_init = format!(
        "{{\"event\":\"init\",\"conversation_id\":\"{TEST_UUID}\",\"init\":{{\"model\":\"{FLASH}\"}}}}\n{SIGNED_OUT}"
    );
    let plain_beside = drive_signed_out(&signed_out_with_init, "", true, &[]);
    assert_eq!(
        plain_beside.refusal.as_ref().map(PreSessionRefusal::words),
        Some(signed_out_words("ERROR").as_str())
    );
    assert_eq!(
        plain_beside.stderr,
        format!("{SIGN_IN_WITHHELD}{}\n", KeepNotice::RefusedToStart)
    );

    let masked_beside = drive_signed_out(
        &signed_out_with_init,
        "",
        true,
        &[
            bound("WORD", "attempt"),
            bound("ENGINE", "brokkr"),
            bound("MARKER", "authentication"),
        ],
    );
    assert_eq!(
        masked_beside.refusal.as_ref().map(PreSessionRefusal::words),
        Some(signed_out_words("ERROR").as_str())
    );
    assert!(
        !masked_beside.stderr.contains("attempt"),
        "{}",
        masked_beside.stderr
    );
    assert!(
        !masked_beside.stderr.contains("brokkr"),
        "{}",
        masked_beside.stderr
    );
    let expected_withheld = SIGN_IN_WITHHELD
        .replace("brokkr", "[secret:ENGINE]")
        .replace("attempt", "[secret:WORD]");
    assert_eq!(
        masked_beside.stderr,
        format!("{expected_withheld}{}\n", KeepNotice::RefusedToStart)
    );
}

fn write_notice_fake_agy(dir: &Path, transcript: Option<&str>, db_bytes: Option<&str>) -> PathBuf {
    let stdout = format!(
        "{{\"event\":\"init\",\"conversation_id\":\"{TEST_UUID}\",\"init\":{{\"model\":\"{FLASH}\"}}}}\n         {{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"response\":\"OK\"}}}}\n"
    );
    let mut extra = String::new();
    if let Some(body) = transcript {
        let path = dir.join("transcript.src");
        std::fs::write(&path, body).unwrap();
        extra.push_str(&format!(
            "mkdir -p \"$HOME/.gemini/antigravity-cli/brain/{TEST_UUID}/.system_generated/logs\"\n             cp '{}' \"$HOME/.gemini/antigravity-cli/brain/{TEST_UUID}/.system_generated/logs/transcript.jsonl\"\n",
            path.display()
        ));
    }
    if let Some(db) = db_bytes {
        let path = dir.join("db.src");
        std::fs::write(&path, db).unwrap();
        extra.push_str(&format!(
            "mkdir -p \"$HOME/.gemini/antigravity-cli/conversations\"\n             cp '{}' \"$HOME/.gemini/antigravity-cli/conversations/{TEST_UUID}.db\"\n",
            path.display()
        ));
    }
    let out_file = dir.join("stdout.src");
    std::fs::write(&out_file, stdout).unwrap();
    let script = dir.join("fake-agy-notice");
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then printf '1.5.18\\n'; exit 0; fi\n         cat >/dev/null\n{extra}cat '{}'\n",
        out_file.display()
    );
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn drive_notice_turn(
    transcript: Option<&str>,
    db_bytes: Option<&str>,
    resume_offer: Option<&str>,
    declare_root: bool,
    bindings: &[secret::BoundSecret],
) -> Invocation {
    let mut world = World::new();
    let bin = write_notice_fake_agy(&world.seat(), transcript, db_bytes);
    world.set(&bin);
    let (input, mode) = match resume_offer {
        Some(offered) => {
            let parent = world
                .operator_home()
                .join(".local/state/brokkr/agy-conversations");
            std::fs::create_dir_all(&parent).unwrap();
            std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
            let input = rejoin_input_for(&world, offered, "1.5.18", "not applicable", "none");
            let mode = StartMode {
                session: Some(offered),
                ..StartMode::default()
            };
            (input, mode)
        }
        None => {
            let mut input = world.input(None);
            let mut ctx = json!({"declared_transcript_kind": AGY_TRANSCRIPT_KIND});
            if declare_root {
                ctx["declared_root_session_kind"] = json!(AGY_TRANSCRIPT_KIND);
            }
            input["resume_context"] = ctx;
            (input, StartMode::default())
        }
    };
    drive_flash(&bin, mode, &input, bindings).unwrap()
}

fn printed_err_notice(notice: &impl std::fmt::Display, bindings: &[secret::BoundSecret]) -> String {
    let mut outcome: Result<Invocation, Ended> = Err(Ended::Driver(String::new()));
    let mut printed = None;
    keep::report_notice_with(&mut outcome, notice, bindings, |line| {
        printed = Some(line.to_string());
    });
    printed.expect("Err outcome must write notice to driver stderr")
}

/// Every notice the agy driver joins onto invocation stderr from the keeper,
/// the restorer (and rejoin keeper) and the effort reading passes the same
/// mask `SIGN_IN_WITHHELD` does (#1577 item 2).
#[test]
fn keep_restore_and_effort_notices_mask_bound_words_on_joined_stderr() {
    let user_row = "{\"step_index\":1,\"type\":\"USER_INPUT\"}\n";
    let effort_row =
        format!("{{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"model\":\"{FLASH}\"}}\n");
    let cases = [
        (
            "keep",
            None,
            None,
            None,
            false,
            "absent",
            "agy transcript not kept: transcript file is [secret:WORD]\n",
        ),
        (
            "restore",
            Some(user_row),
            Some("non-empty-db"),
            Some(UUID_A),
            true,
            "skipped",
            "agy rejoin [secret:WORD]: kept conversation state is absent\n",
        ),
        (
            "rejoin",
            Some(user_row),
            Some(""),
            None,
            true,
            "database",
            "agy rejoin state not kept: conversation [secret:WORD] is empty\n",
        ),
        (
            "effort",
            Some(effort_row.as_str()),
            None,
            None,
            false,
            "effort",
            "agy applied [secret:WORD] not reported: transcript model slug does not carry an \
             [secret:WORD] for the launched model\n",
        ),
    ];
    for (label, transcript, db, offer, root, word, expected) in cases {
        let inv = drive_notice_turn(transcript, db, offer, root, &[bound("WORD", word)]);
        assert_eq!(inv.stderr, expected, "{label}");
        assert!(!inv.stderr.contains(word), "{label}: {}", inv.stderr);
    }
}

/// On an `Err` turn outcome, `keep::report_notice` also masks keeper, restorer,
/// rejoin-keeper and effort notices before printing them to driver stderr
/// (#1577 item 2).
#[test]
fn keep_restore_and_effort_notices_mask_bound_words_on_printed_err_path() {
    assert_eq!(
        printed_err_notice(&KeepNotice::RefusedToStart, &[bound("WORD", "refused")]),
        "agy transcript not kept: turn [secret:WORD] to start and recorded no transcript"
    );
    assert_eq!(
        printed_err_notice(&RestoreNotice::Absent, &[bound("WORD", "skipped")]),
        "agy rejoin [secret:WORD]: kept conversation state is absent"
    );
    assert_eq!(
        printed_err_notice(&RejoinNotice::EmptyDatabase, &[bound("WORD", "database")]),
        "agy rejoin state not kept: conversation [secret:WORD] is empty"
    );
    assert_eq!(
        printed_err_notice(&EffortNotice::Disagreed, &[bound("WORD", "disagreed")]),
        "agy applied effort not reported: PLANNER_RESPONSE rows [secret:WORD] on effort"
    );
}
