//! Unit and driver tests for reading applied effort from Antigravity CLI's
//! kept `transcript.jsonl` (#1324, decision 0035 rulings 3 and 6).

use std::ffi::OsStr;
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde_json::json;

use super::super::effort::{
    read_effort, read_kept, read_kept_bytes, split_rows, EffortNotice, EffortReading, LineCounter,
    TranscriptTrack,
};
use super::super::keep::{self, KeepNotice};
use super::super::{invoke, plan_turn, StartMode};
use super::judged::bound;
use super::rejoin_launch::support::{rejoin_input_for, UUID_A};
use super::World;
use crate::adapters::Invocation;
use crate::secret::BoundSecret;

fn evidence_transcript(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evidence/adapters/agy-cli-1-5")
            .join(name),
    )
    .unwrap_or_else(|e| panic!("read committed evidence transcript {name}: {e}"))
}

fn first_rows(bytes: &[u8], count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in split_rows(bytes).take(count) {
        out.extend_from_slice(row);
        out.push(b'\n');
    }
    out
}

fn planner_row(model_json: &str) -> Vec<u8> {
    format!("{{\"step_index\":1,\"type\":\"PLANNER_RESPONSE\",\"model\":{model_json}}}\n")
        .into_bytes()
}

/// Every committed thirteenth-measurement transcript (`effort-*`) and the
/// seventh-measurement `l2-neon-effort` transcript yield the exact effort their
/// measurement records, including both readings of the rejoined transcripts
/// (A1, A2).
#[test]
fn committed_evidence_transcripts_yield_their_measured_efforts() {
    let effort_01 = evidence_transcript("effort-01-neon-high-then-low.transcript.ndjson");
    let effort_01_cold = first_rows(&effort_01, 2);
    assert_eq!(
        read_effort(&effort_01_cold, "gemini-4-neon", 0, &[]),
        EffortReading::Applied("high".to_string()),
    );
    assert_eq!(
        read_effort(&effort_01, "gemini-4-neon", 2, &[]),
        EffortReading::Applied("low".to_string()),
    );

    let effort_03 = evidence_transcript("effort-03-neon-no-effort.transcript.ndjson");
    assert_eq!(
        read_effort(&effort_03, "gemini-4-neon", 0, &[]),
        EffortReading::Applied("high".to_string()),
    );

    let effort_04 = evidence_transcript("effort-04-carbon-medium.transcript.ndjson");
    assert_eq!(
        read_effort(&effort_04, "gemini-4-carbon", 0, &[]),
        EffortReading::Applied("medium".to_string()),
    );

    let effort_05 = evidence_transcript("effort-05-sonnet-high.transcript.ndjson");
    assert_eq!(
        read_effort(&effort_05, "claude-sonnet-5-5", 0, &[]),
        EffortReading::Applied("high".to_string()),
    );

    let l2_neon = evidence_transcript("l2-neon-effort.transcript.ndjson");
    let l2_neon_cold = first_rows(&l2_neon, 2);
    assert_eq!(
        read_effort(&l2_neon_cold, "gemini-4-neon", 0, &[]),
        EffortReading::Applied("high".to_string()),
    );
    assert_eq!(
        read_effort(&l2_neon, "gemini-4-neon", 2, &[]),
        EffortReading::Applied("low".to_string()),
    );

    // Rejoin that added zero rows never falls back to the earlier turn's row.
    assert_eq!(
        read_effort(&effort_01_cold, "gemini-4-neon", 2, &[]),
        EffortReading::NotReported(None),
    );
}

/// A3: exact split after `<base_model>-`, one word passing `effort_token` with
/// no hyphen; every mismatch, empty/compound/unclamped remainder, and
/// non-string/absent/duplicate `model` settles as `not reported` with its typed
/// notice.
#[test]
fn a3_exact_split_rejects_mismatched_unclamped_and_malformed_rows() {
    let base = "gemini-4-neon";
    let too_long_effort = format!("{base}-{}", "a".repeat(41));
    let too_long_slug = format!("{base}-{}", "a".repeat(80));

    let unexpected = [
        ("other-model", "gemini-4-carbon-medium"),
        ("base-alone", "gemini-4-neon"),
        ("prefix-no-hyphen", "gemini-4-neon2-high"),
        ("other-unclamped", "other model!"),
    ];
    for (label, slug) in unexpected {
        assert_eq!(
            read_effort(&planner_row(&format!("\"{slug}\"")), base, 0, &[]),
            EffortReading::NotReported(Some(EffortNotice::UnexpectedSlug)),
            "{label}",
        );
    }

    let invalid_effort = [
        ("empty-remainder", "gemini-4-neon-"),
        ("hyphen-remainder", "gemini-4-neon-high-extra"),
        ("leading-underscore", "gemini-4-neon-_high"),
        ("over-40-chars", too_long_effort.as_str()),
        ("over-80-slug", too_long_slug.as_str()),
        ("disallowed-bang", "gemini-4-neon-bad!"),
        ("trailing-space", "gemini-4-neon-high "),
    ];
    for (label, slug) in invalid_effort {
        assert_eq!(
            read_effort(&planner_row(&format!("\"{slug}\"")), base, 0, &[]),
            EffortReading::NotReported(Some(EffortNotice::InvalidEffort)),
            "{label}",
        );
    }

    let malformed: &[(&str, &[u8])] = &[
        ("number", b"{\"type\":\"PLANNER_RESPONSE\",\"model\":42}\n"),
        ("null", b"{\"type\":\"PLANNER_RESPONSE\",\"model\":null}\n"),
        ("array", b"{\"type\":\"PLANNER_RESPONSE\",\"model\":[\"gemini-4-neon-high\"]}\n"),
        ("object", b"{\"type\":\"PLANNER_RESPONSE\",\"model\":{\"slug\":\"gemini-4-neon-high\"}}\n"),
        ("absent", b"{\"type\":\"PLANNER_RESPONSE\",\"step_index\":1}\n"),
        (
            "duplicate-model",
            b"{\"type\":\"PLANNER_RESPONSE\",\"model\":\"gemini-4-neon-high\",\"model\":\"gemini-4-neon-low\"}\n",
        ),
        (
            "duplicate-type",
            b"{\"type\":\"USER_INPUT\",\"type\":\"PLANNER_RESPONSE\",\"model\":\"gemini-4-neon-high\"}\n",
        ),
    ];
    for (label, raw) in malformed {
        assert_eq!(
            read_effort(raw, base, 0, &[]),
            EffortReading::NotReported(Some(EffortNotice::MalformedModel)),
            "{label}",
        );
    }

    // With no PLANNER_RESPONSE row, non-UTF-8, non-JSON, non-object, and
    // non-PLANNER_RESPONSE lines settle as NotReported(None) with no notice.
    let mut mixed = Vec::new();
    mixed.extend_from_slice(b"\xff\xfe\n");
    mixed.extend_from_slice(b"not json\n");
    mixed.extend_from_slice(b"[1,2,3]\n");
    mixed.extend_from_slice(b"{\"type\":\"USER_INPUT\",\"model\":\"gemini-4-carbon-low\"}\n");
    mixed.extend_from_slice(b"{\"type\":123,\"model\":\"gemini-4-carbon-low\"}\n");
    assert_eq!(
        read_effort(&mixed, base, 0, &[]),
        EffortReading::NotReported(None),
    );
}

/// A4: rows of this invocation that disagree yield `not reported` with a typed
/// notice; agreeing rows yield their shared effort; a valid row beside an
/// invalid or truncated/unparseable row settles as `not reported`.
#[test]
fn a4_disagreeing_and_mixed_rows_settle_not_reported() {
    let base = "gemini-4-neon";
    let mut disagree = planner_row("\"gemini-4-neon-high\"");
    disagree.extend_from_slice(&planner_row("\"gemini-4-neon-low\""));
    assert_eq!(
        read_effort(&disagree, base, 0, &[]),
        EffortReading::NotReported(Some(EffortNotice::Disagreed)),
    );

    let mut agree = planner_row("\"gemini-4-neon-medium\"");
    agree.extend_from_slice(&planner_row("\"gemini-4-neon-medium\""));
    assert_eq!(
        read_effort(&agree, base, 0, &[]),
        EffortReading::Applied("medium".to_string()),
    );

    let mut valid_then_bad = planner_row("\"gemini-4-neon-high\"");
    valid_then_bad.extend_from_slice(&planner_row("\"gemini-4-carbon-high\""));
    assert_eq!(
        read_effort(&valid_then_bad, base, 0, &[]),
        EffortReading::NotReported(Some(EffortNotice::UnexpectedSlug)),
    );

    // A truncated, non-object, or non-UTF-8 row beside a valid PLANNER_RESPONSE
    // row fails closed so a truncated disagreeing row cannot leave the first
    // row's effort standing.
    let mut valid_then_truncated = planner_row("\"gemini-4-neon-high\"");
    valid_then_truncated
        .extend_from_slice(b"{\"type\":\"PLANNER_RESPONSE\",\"model\":\"gemini-4-neon-lo");
    assert_eq!(
        read_effort(&valid_then_truncated, base, 0, &[]),
        EffortReading::NotReported(Some(EffortNotice::MalformedRow)),
    );

    let mut truncated_then_valid =
        b"{\"type\":\"PLANNER_RESPONSE\",\"model\":\"gemini-4-neon-lo\n".to_vec();
    truncated_then_valid.extend_from_slice(&planner_row("\"gemini-4-neon-high\""));
    assert_eq!(
        read_effort(&truncated_then_valid, base, 0, &[]),
        EffortReading::NotReported(Some(EffortNotice::MalformedRow)),
    );

    let mut valid_then_non_utf8 = planner_row("\"gemini-4-neon-high\"");
    valid_then_non_utf8.extend_from_slice(b"\xff\xfe\n");
    assert_eq!(
        read_effort(&valid_then_non_utf8, base, 0, &[]),
        EffortReading::NotReported(Some(EffortNotice::MalformedRow)),
    );
}

/// A5: bound secret values and any seat-chosen slug (paths, URLs, clean slugs,
/// or unclamped prose) appear in clear in neither the record nor any notice;
/// every notice variant's display text is pinned once.
#[test]
fn a5_bound_values_and_unclamped_prose_never_reach_record_or_notice() {
    let tok = "SuperSecretToken99";
    let bindings = [bound("API_TOKEN", tok)];
    let base = "gemini-4-neon";

    // Even when the bound value would otherwise pass effort_token cleanly as
    // `<base>-<secret>`, it must settle as not reported and withhold the slug.
    let valid_shaped = planner_row(&format!("\"{base}-{tok}\""));
    let reading = read_effort(&valid_shaped, base, 0, &bindings);
    assert_eq!(
        reading,
        EffortReading::NotReported(Some(EffortNotice::MaskedSlug)),
    );
    let rendered = match reading {
        EffortReading::NotReported(Some(n)) => n.to_string(),
        other => panic!("expected MaskedSlug, got {other:?}"),
    };
    assert!(!rendered.contains(tok), "{rendered}");
    assert!(!rendered.contains("API_TOKEN"), "{rendered}");

    // Bound secret inside an unrelated slug is also masked and withheld.
    let mismatched = planner_row(&format!("\"other-{tok}\""));
    assert_eq!(
        read_effort(&mismatched, base, 0, &bindings),
        EffortReading::NotReported(Some(EffortNotice::MaskedSlug)),
    );

    // Seat-chosen paths, URLs, model-shaped slugs, and unclamped prose are all
    // withheld from every rendered notice (keep.rs invariant: no seat-chosen
    // id, path, or content reaches a notice).
    let seat_chosen = [
        (
            "path-slug",
            "/home/op/.ssh/id_ed25519",
            EffortNotice::UnexpectedSlug,
        ),
        (
            "url-slug",
            "https://example.test/exfil",
            EffortNotice::UnexpectedSlug,
        ),
        (
            "other-model-slug",
            "gemini-4-carbon-medium",
            EffortNotice::UnexpectedSlug,
        ),
        (
            "invalid-effort-slug",
            "gemini-4-neon-_bad",
            EffortNotice::InvalidEffort,
        ),
        (
            "unclamped-prose",
            "gemini-4-neon-bad! seat prose\ninjection",
            EffortNotice::InvalidEffort,
        ),
    ];
    for (label, slug, expected_notice) in seat_chosen {
        let reading = read_effort(&planner_row(&format!("{slug:?}")), base, 0, &[]);
        let notice = match reading {
            EffortReading::NotReported(Some(n)) => n,
            other => panic!("{label}: expected {expected_notice:?}, got {other:?}"),
        };
        assert_eq!(notice, expected_notice, "{label}");
        let text = notice.to_string();
        assert!(!text.contains(slug), "{label}: {text}");
        assert!(!text.contains("id_ed25519"), "{label}: {text}");
        assert!(!text.contains("example.test"), "{label}: {text}");
        assert!(!text.contains("seat prose"), "{label}: {text}");
    }

    // Disagreeing slugs are also withheld from the notice text.
    let mut disagree = planner_row("\"gemini-4-neon-high\"");
    disagree.extend_from_slice(&planner_row("\"gemini-4-neon-low\""));
    let disagree_notice = match read_effort(&disagree, base, 0, &[]) {
        EffortReading::NotReported(Some(n)) => n,
        other => panic!("expected Disagreed, got {other:?}"),
    };
    assert_eq!(disagree_notice, EffortNotice::Disagreed);
    assert!(!disagree_notice.to_string().contains("gemini-4-neon"));

    // Pin Display text of each EffortNotice variant once (decision 0071 ruling 8).
    assert_eq!(
        EffortNotice::MalformedModel.to_string(),
        "agy applied effort not reported: a PLANNER_RESPONSE row had no valid model string",
    );
    assert_eq!(
        EffortNotice::MalformedRow.to_string(),
        "agy applied effort not reported: a transcript row could not be parsed as a JSON object",
    );
    assert_eq!(
        EffortNotice::MaskedSlug.to_string(),
        "agy applied effort not reported: transcript model slug matched a bound secret",
    );
    assert_eq!(
        EffortNotice::UnexpectedSlug.to_string(),
        "agy applied effort not reported: transcript model slug does not carry an effort for the \
         launched model",
    );
    assert_eq!(
        EffortNotice::InvalidEffort.to_string(),
        "agy applied effort not reported: transcript model slug has an invalid effort remainder",
    );
    assert_eq!(
        EffortNotice::Disagreed.to_string(),
        "agy applied effort not reported: PLANNER_RESPONSE rows disagreed on effort",
    );
}

/// `LineCounter` agrees with `split_rows` across chunk boundaries, and
/// `TranscriptTrack` matches only `.system_generated/logs/transcript.jsonl`.
#[test]
fn line_counter_and_transcript_track_bind() {
    let samples: &[&[u8]] = &[
        b"",
        b"\n",
        b"one",
        b"one\n",
        b"one\ntwo",
        b"one\ntwo\n",
        b"one\n\n",
    ];
    for sample in samples {
        let expected = split_rows(sample).count();
        for chunk_size in [1usize, 2, 3, 64] {
            let mut counter = LineCounter::default();
            counter.feed(b"");
            for chunk in sample.chunks(chunk_size) {
                counter.feed(chunk);
            }
            assert_eq!(
                counter.count(),
                expected,
                "sample={sample:?} chunk_size={chunk_size}",
            );
        }
    }

    let root = TranscriptTrack::BrainRoot;
    assert!(!root.is_transcript_file(OsStr::new("transcript.jsonl")));
    assert_eq!(root.step_dir(OsStr::new("other")), TranscriptTrack::Off);
    let sg = root.step_dir(OsStr::new(".system_generated"));
    assert_eq!(sg, TranscriptTrack::SystemGenerated);
    assert_eq!(sg.step_dir(OsStr::new("other")), TranscriptTrack::Off);
    let logs = sg.step_dir(OsStr::new("logs"));
    assert_eq!(logs, TranscriptTrack::Logs);
    assert!(logs.is_transcript_file(OsStr::new("transcript.jsonl")));
    assert!(!logs.is_transcript_file(OsStr::new("other.jsonl")));
    assert_eq!(logs.step_dir(OsStr::new("nested")), TranscriptTrack::Off);
    assert_eq!(
        TranscriptTrack::Off.step_dir(OsStr::new(".system_generated")),
        TranscriptTrack::Off,
    );
}

/// A6: `read_kept_bytes` obeys private-dir, no-symlink, regular-file, and cap
/// checks without failing a turn.
#[test]
fn read_kept_bytes_fails_closed_on_unsafe_or_oversized_kept_files() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("agy-conversations");
    let conv = parent.join(UUID_A);
    std::fs::create_dir_all(&conv).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&conv, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Missing file -> None.
    assert_eq!(read_kept_bytes(&parent, UUID_A, 1024), None);

    // Regular file within cap -> Some.
    let file = conv.join("transcript.jsonl");
    std::fs::write(&file, b"hello\n").unwrap();
    assert_eq!(
        read_kept_bytes(&parent, UUID_A, 1024),
        Some(b"hello\n".to_vec())
    );

    // Over cap -> None.
    assert_eq!(read_kept_bytes(&parent, UUID_A, 3), None);

    // Non-private conv dir -> None.
    std::fs::set_permissions(&conv, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(read_kept_bytes(&parent, UUID_A, 1024), None);
    std::fs::set_permissions(&conv, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Symlink at transcript.jsonl -> None.
    let real = tmp.path().join("target.jsonl");
    std::fs::write(&real, b"hello\n").unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&real, &file).unwrap();
    assert_eq!(read_kept_bytes(&parent, UUID_A, 1024), None);

    // Directory at transcript.jsonl -> None.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert_eq!(read_kept_bytes(&parent, UUID_A, 1024), None);
}

/// A6: when a kept transcript's kept copy cannot be read at effort-read time
/// (non-private kept directory or missing kept file), `read_kept` returns
/// `NotReported(None)` without modifying what was kept.
#[test]
fn read_kept_returns_not_reported_without_notice_when_kept_copy_unreadable() {
    let tmp = tempfile::tempdir().unwrap();
    let engine_home = tmp.path().join("engine");
    let op_home = tmp.path().join("op");
    let logs = engine_home
        .join(".gemini/antigravity-cli/brain")
        .join(UUID_A)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::create_dir_all(&op_home).unwrap();

    let source = evidence_transcript("effort-03-neon-no-effort.transcript.ndjson");
    let src_file = logs.join("transcript.jsonl");
    std::fs::write(&src_file, &source).unwrap();
    std::fs::set_permissions(&src_file, std::fs::Permissions::from_mode(0o644)).unwrap();

    let kept = keep::keep_with_cap(UUID_A, &engine_home, Some(&op_home), 1024)
        .expect("keep valid transcript");
    let kept_conv = kept.home().join(kept.locator());
    let kept_file = kept_conv.join("transcript.jsonl");
    let kept_ref = kept.transcript_value();
    assert_eq!(
        read_kept(&kept, "gemini-4-neon", 0, &[]),
        EffortReading::Applied("high".to_string()),
    );

    // Non-private kept conversation dir: `read_kept` settles as NotReported(None)
    // and leaves the kept file and reference untouched.
    std::fs::set_permissions(&kept_conv, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        read_kept(&kept, "gemini-4-neon", 0, &[]),
        EffortReading::NotReported(None),
    );
    assert_eq!(std::fs::read(&kept_file).unwrap(), source);
    assert_eq!(kept.transcript_value(), kept_ref);

    // Missing kept copy after permissions are restored: `read_kept` still settles
    // as NotReported(None) without recreating the file.
    std::fs::set_permissions(&kept_conv, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_file(&kept_file).unwrap();
    assert_eq!(
        read_kept(&kept, "gemini-4-neon", 0, &[]),
        EffortReading::NotReported(None),
    );
    assert!(!kept_file.exists());
    assert_eq!(kept.transcript_value(), kept_ref);
}

fn fake_agy_script(
    dir: &Path,
    name: &str,
    uuid: &str,
    model: &str,
    transcript_bytes: &[u8],
) -> PathBuf {
    let transcript_src = dir.join(format!("{name}.transcript.src"));
    std::fs::write(&transcript_src, transcript_bytes).unwrap();
    let stdout = format!(
        "{{\"event\":\"init\",\"conversation_id\":\"{uuid}\",\"init\":{{\"model\":\"{model}\"}}}}\n\
         {{\"event\":\"step_update\",\"step_update\":{{\"step_type\":\"agent_response\",\"state\":\"DONE\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":2,\"thinking_tokens\":0,\"cache_read_tokens\":0}}}}}}\n\
         {{\"event\":\"result\",\"result\":{{\"conversation_id\":\"{uuid}\",\"status\":\"SUCCESS\",\"response\":\"READY\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":2,\"thinking_tokens\":0,\"cache_read_tokens\":0}}}}}}\n"
    );
    let stdout_src = dir.join(format!("{name}.stdout.src"));
    std::fs::write(&stdout_src, stdout).unwrap();
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then\n\
           printf '1.5.23\\n'\n\
           exit 0\n\
         fi\n\
         cat >/dev/null\n\
         mkdir -p \"$HOME/.gemini/antigravity-cli/conversations\"\n\
         printf 'db-bytes' > \"$HOME/.gemini/antigravity-cli/conversations/{uuid}.db\"\n\
         logs=\"$HOME/.gemini/antigravity-cli/brain/{uuid}/.system_generated/logs\"\n\
         mkdir -p \"$logs\"\n\
         cp '{}' \"$logs/transcript.jsonl\"\n\
         chmod 0644 \"$logs/transcript.jsonl\"\n\
         cat '{}'\n\
         exit 0\n",
        transcript_src.display(),
        stdout_src.display(),
    );
    let bin = dir.join(name);
    let mut handle = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o755)
        .open(&bin)
        .unwrap();
    handle.write_all(script.as_bytes()).unwrap();
    bin
}

/// End-to-end driver cold turn + confirmed rejoin over the committed
/// `effort-01-neon-high-then-low.transcript.ndjson` (A1, A2, A7):
/// - Turn 1 (cold, pinned `--effort low` while transcript echoes `high`) records
///   `high` in `session_meta` without refusal or comparison (A7).
/// - Turn 2 (confirmed rejoin over turn 1's kept state, transcript now holding
///   all 5 rows of `effort-01`) skips turn 1's 2 restored rows and records
///   `low`, never `high` and never `not reported` (A2).
#[test]
fn driver_cold_and_rejoin_turns_record_each_invocations_own_effort() {
    let effort_01 = evidence_transcript("effort-01-neon-high-then-low.transcript.ndjson");
    let effort_01_cold = first_rows(&effort_01, 2);

    let mut world = World::new();
    let seat_dir = world.seat();
    let bin1 = fake_agy_script(
        &seat_dir,
        "agy-t1",
        UUID_A,
        "gemini-4-neon",
        &effort_01_cold,
    );
    world.set(&bin1);

    // Cold turn: pinned --effort low, echoed high -> records "high" (A7).
    let mut input1 = world.input(None);
    input1["resume_context"] = json!({
        "declared_transcript_kind": "agy-conversation",
        "declared_root_session_kind": "agy-conversation",
    });
    let extra1 = [
        "--model".to_string(),
        "gemini-4-neon".to_string(),
        "--effort".to_string(),
        "low".to_string(),
    ];
    let prep1 =
        plan_turn(bin1.to_str().unwrap(), &extra1, &input1, false, &[]).expect("cold turn plans");
    let inv1 = invoke(
        &prep1,
        StartMode::default(),
        &input1,
        "cold",
        &[],
        &mut |_| {},
    )
    .expect("cold turn succeeds");
    assert_eq!(inv1.stderr, "");
    assert_eq!(inv1.session_meta.get("effort"), Some(&json!("high")));

    // Confirmed rejoin: restore_into_home sees turn 1's 2 restored rows;
    // fake agy writes the full 5-row effort-01 file; turn 2 records "low".
    let bin2 = fake_agy_script(&seat_dir, "agy-t2", UUID_A, "gemini-4-neon", &effort_01);
    world.set(&bin2);
    let input2 = rejoin_input_for(
        &world,
        UUID_A,
        "1.5.23",
        brokkr_core::realms::NOT_APPLICABLE,
        "none",
    );
    let extra2 = [
        "--model".to_string(),
        "gemini-4-neon".to_string(),
        "--effort".to_string(),
        "low".to_string(),
    ];
    let prep2 =
        plan_turn(bin2.to_str().unwrap(), &extra2, &input2, true, &[]).expect("rejoin turn plans");
    let inv2 = invoke(
        &prep2,
        StartMode {
            session: Some(UUID_A),
            probe: false,
        },
        &input2,
        "rejoin",
        &[],
        &mut |_| {},
    )
    .expect("rejoin turn succeeds");
    assert_eq!(inv2.stderr, "");
    assert_eq!(inv2.session_meta.get("effort"), Some(&json!("low")));
}

fn declared_transcript_input(mut input: serde_json::Value) -> serde_json::Value {
    input["resume_context"] = json!({ "declared_transcript_kind": "agy-conversation" });
    input
}

fn run_cold_turn(
    bin: &Path,
    extra: &[String],
    input: &serde_json::Value,
    mode: StartMode,
    bindings: &[BoundSecret],
) -> Invocation {
    let prep = plan_turn(bin.to_str().unwrap(), extra, input, false, bindings).unwrap();
    invoke(&prep, mode, input, "p", bindings, &mut |_| {}).unwrap()
}

/// A5 & A6 through the driver:
/// - A probe turn, an undeclared transcript kind, and a refusal to start keep
///   nothing, leave `session_meta["effort"]` absent, and emit no effort notice.
/// - A boxed cold turn records its echoed effort cleanly.
/// - A kept transcript whose `PLANNER_RESPONSE` slug holds a bound secret
///   leaves `session_meta["effort"]` absent and leaks nothing into stderr.
#[test]
fn driver_a5_a6_secret_probe_undeclared_and_boxed_turns_bind() {
    let effort_03 = evidence_transcript("effort-03-neon-no-effort.transcript.ndjson");
    let mut world = World::new();
    let seat_dir = world.seat();
    let bin = fake_agy_script(&seat_dir, "agy-a6", UUID_A, "gemini-4-neon", &effort_03);
    world.set(&bin);
    let extra = ["--model", "gemini-4-neon", "--effort", "high"].map(str::to_string);
    let kept_path = world
        .operator_home()
        .join(".local/state/brokkr/agy-conversations")
        .join(UUID_A)
        .join("transcript.jsonl");

    // Undeclared transcript kind: nothing kept, no effort, no notice.
    let inv = run_cold_turn(&bin, &extra, &world.input(None), StartMode::default(), &[]);
    assert_eq!(inv.session_meta.get("effort"), None);
    assert_eq!(inv.stderr, "");
    assert!(!kept_path.exists());

    // Probe turn with declared transcript kind: nothing kept, no effort, no notice.
    let declared = declared_transcript_input(world.input(None));
    let probe = StartMode {
        session: None,
        probe: true,
    };
    let inv = run_cold_turn(&bin, &extra, &declared, probe, &[]);
    assert_eq!(inv.session_meta.get("effort"), None);
    assert_eq!(inv.stderr, "");
    assert!(!kept_path.exists());

    // Refusal to start (substituted model): nothing kept, no effort, only the
    // keeper's RefusedToStart notice (no effort notice).
    let sub_bin = fake_agy_script(&seat_dir, "agy-sub", UUID_A, "gemini-4-carbon", &effort_03);
    world.set(&sub_bin);
    let inv = run_cold_turn(&sub_bin, &extra, &declared, StartMode::default(), &[]);
    assert_eq!(
        inv.refusal,
        Some(crate::PreSessionRefusal::from_parts(
            crate::RefusalClass::Other,
            "model_substituted: the seat pinned \"gemini-4-neon\" and agy served \"gemini-4-carbon\""
                .to_string(),
            None,
            None,
        )),
    );
    assert_eq!(inv.session_meta.get("effort"), None);
    assert_eq!(
        inv.session_meta["transcript"],
        json!({"kind": "none", "locator": "", "home": ""}),
    );
    assert_eq!(inv.stderr, format!("{}\n", KeepNotice::RefusedToStart));
    assert!(!kept_path.exists());
    world.set(&bin);

    // Boxed cold turn with declared transcript kind records its echoed effort.
    let boxed = declared_transcript_input(super::boxed::boxed_input(&world));
    let inv = run_cold_turn(&bin, &extra, &boxed, StartMode::default(), &[]);
    assert_eq!(inv.session_meta.get("effort"), Some(&json!("high")));
    assert_eq!(inv.stderr, "");

    drop(world);
    // Kept transcript with a bound secret inside the effort slot settles as
    // absent in session_meta and emits MaskedSlug without leaking the secret.
    let mut secret_world = World::new();
    let tok = "BoundValForEffort77";
    let secret_row = planner_row(&format!("\"gemini-4-neon-{tok}\""));
    let secret_bin = fake_agy_script(
        &secret_world.seat(),
        "agy-secret",
        UUID_A,
        "gemini-4-neon",
        &secret_row,
    );
    secret_world.set(&secret_bin);
    let secret_in = declared_transcript_input(secret_world.input(None));
    let bindings = [bound("MY_SECRET", tok)];
    let inv = run_cold_turn(
        &secret_bin,
        &extra,
        &secret_in,
        StartMode::default(),
        &bindings,
    );
    assert_eq!(inv.session_meta.get("effort"), None);
    assert_eq!(inv.stderr, format!("{}\n", EffortNotice::MaskedSlug));
    assert!(!inv.stderr.contains(tok));
}
