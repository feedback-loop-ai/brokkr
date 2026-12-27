use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::export;
use super::fold::Fold;
use super::wire::{parse_export, parse_stream_row};
use super::TurnError;
use crate::adapter_data::AdapterKind;
use crate::adapters::step::Step;
use crate::adapters::{Invocation, LaunchTerminal};
use crate::drivers::secret_mask::AttemptSecrets;
use crate::drivers::tests::helpers::{
    executable, invoke_custom, kept_session_input, keyed_seat_home, launch_ctx, strings,
};
use crate::drivers::vibe::VibeDriver;
use crate::drivers::{DriverError, HarnessDriver, SeatArgv};
use crate::env_guard::EnvGuard;
use crate::native_controls::SERVING_INPUTS;
use crate::secret::{self, BoundSecret, Secret};

mod bound_words;

const SESSION: &str = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";
const MODEL: &str = "mistral-large-4-0";

fn row_turn(turn: &str, kind: &str, role: Option<&str>, session: &str, content: &str) -> String {
    json!({
        "type": kind,
        "role": role,
        "sessionId": session,
        "turnId": turn,
        "content": content,
    })
    .to_string()
}

fn row(kind: &str, role: Option<&str>, session: &str, content: &str) -> String {
    row_turn("turn-1", kind, role, session, content)
}

fn fold_rows(rows: &[&str]) -> (Result<(), TurnError>, Vec<Step>) {
    let mut fold = Fold::new(SESSION, None, &[]);
    let mut steps = Vec::new();
    for line in rows {
        if let Err(error) = fold.read(line.as_bytes(), &mut |emitted| {
            steps.push(emitted.step);
        }) {
            return (Err(error), steps);
        }
    }
    (Ok(()), steps)
}

#[test]
fn fold_reads_measured_rows_and_refuses_unmeasured_shapes() {
    let rows = [
        row("message", Some("user"), SESSION, "ask"),
        row("message", None, SESSION, "note"),
        row("reasoning", None, SESSION, "think"),
        row("effect", None, SESSION, "ran"),
        row("message", Some("assistant"), SESSION, "answer"),
    ];
    let refs: Vec<&str> = rows.iter().map(String::as_str).collect();
    let (result, steps) = fold_rows(&refs);
    assert!(result.is_ok());
    assert_eq!(steps, [Step::TurnStarted, Step::SeatTurn]);
    let mut fold = Fold::new(SESSION, None, &[]);
    assert!(!fold.confirmed());
    fold.read(rows[0].as_bytes(), &mut |_| {}).unwrap();
    fold.read(rows[4].as_bytes(), &mut |_| {}).unwrap();
    assert_eq!(fold.answer(), "answer");
    assert!(fold.started());
    assert!(fold.confirmed());

    let cases: [(&str, TurnError); 8] = [
        (
            &json!({"type":"message","role":"assistant","sessionId":SESSION,"turnId":"t","content":{"x":1}}).to_string(),
            TurnError::Content,
        ),
        (&json!({"type":"message","role":"assistant","sessionId":"not-a-uuid","turnId":"t","content":"x"}).to_string(), TurnError::Session),
        (&json!({"type":"message","role":"assistant","sessionId":"32786eb8-d649-4c35-9110-c8c87a1cdb7e","turnId":"t","content":"x"}).to_string(), TurnError::Session),
        (&json!({"type":"message","role":"assistant","sessionId":SESSION,"turnId":"","content":"x"}).to_string(), TurnError::Row),
        (&json!({"type":"message","role":"system","sessionId":SESSION,"turnId":"t","content":"x"}).to_string(), TurnError::Row),
        (&json!({"type":"message","role":7,"sessionId":SESSION,"turnId":"t","content":"x"}).to_string(), TurnError::Row),
        (&json!({"type":"reasoning","role":null,"sessionId":SESSION,"turnId":"t","content":{"a":1}}).to_string(), TurnError::Content),
        (&json!({"type":"message","role":"user","sessionId":SESSION,"turnId":"t","content":{"a":1}}).to_string(), TurnError::Content),
    ];
    for (line, expected) in &cases {
        let actual = fold_rows(&[*line]).0.unwrap_err();
        assert_eq!(
            std::mem::discriminant(&actual),
            std::mem::discriminant(expected),
            "{line}"
        );
    }
    for effect_content in [json!({"tool": "workspace"}), json!(null)] {
        let effect_row = json!({
            "type": "effect", "role": null,
            "sessionId": SESSION, "turnId": "t", "content": effect_content
        })
        .to_string();
        let (result, steps) = fold_rows(&[effect_row.as_str()]);
        assert!(result.is_ok(), "{effect_row}");
        assert_eq!(steps, [Step::TurnStarted, Step::SeatTurn], "{effect_row}");
    }
    let mut offered = Fold::new(SESSION, Some("11111111-1111-4111-8111-111111111111"), &[]);
    assert!(matches!(
        offered.read(
            row("message", Some("assistant"), SESSION, "x").as_bytes(),
            &mut |_| {}
        ),
        Err(TurnError::OfferedSession)
    ));
    assert!(parse_stream_row(b"not json").is_err());
    let mut echo = Fold::new(SESSION, None, &[]);
    let mut echoed = Vec::new();
    echo.read(
        row("message", Some("user"), SESSION, "prompt").as_bytes(),
        &mut |emitted| echoed.push(emitted.step),
    )
    .unwrap();
    assert!(!echo.started());
    assert!(!echo.confirmed());
    assert_eq!(echo.turn_ids(), ["turn-1"]);
    assert!(echoed.is_empty());
}

#[test]
fn fold_settles_a_user_prompt_echo_turn_identifier_without_confirming() {
    let mut fold = Fold::new(SESSION, None, &["turn-1".into()]);
    let mut settled = Vec::new();
    let mut steps = Vec::new();
    for (turn, text, expected_empty) in [("turn-1", "old", true), ("turn-2", "prompt", false)] {
        fold.read_settled(
            row_turn(turn, "message", Some("user"), SESSION, text).as_bytes(),
            &mut |emitted| steps.push(emitted.step),
            &mut |turn_id| {
                settled.push(turn_id.to_owned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(settled.is_empty(), expected_empty);
    }
    assert_eq!(settled, ["turn-2"]);
    assert_eq!(fold.turn_ids(), ["turn-2"]);
    assert!(!fold.started());
    assert!(!fold.confirmed());
    assert!(steps.is_empty());
}

#[test]
fn fold_settles_a_new_turn_before_refusing_invalid_or_missing_content() {
    let rows = [
        (
            "turn-2",
            json!({
                "type": "message",
                "role": "user",
                "sessionId": SESSION,
                "turnId": "turn-2",
                "content": {}
            })
            .to_string(),
        ),
        (
            "turn-3",
            json!({
                "type": "message",
                "role": "assistant",
                "sessionId": SESSION,
                "turnId": "turn-3"
            })
            .to_string(),
        ),
        (
            "turn-4",
            json!({
                "type": "message",
                "role": "user",
                "sessionId": SESSION,
                "turnId": "turn-4"
            })
            .to_string(),
        ),
    ];
    for (turn, invalid) in rows {
        let mut fold = Fold::new(SESSION, Some(SESSION), &["turn-1".into()]);
        let mut settled = Vec::new();
        let mut steps = Vec::new();
        let error = fold
            .read_settled(
                invalid.as_bytes(),
                &mut |emitted| steps.push(emitted.step),
                &mut |turn_id| {
                    settled.push(turn_id.to_owned());
                    Ok(())
                },
            )
            .unwrap_err();
        assert!(matches!(error, TurnError::Content), "{turn}: {error:?}");
        assert_eq!(settled, [turn]);
        assert_eq!(fold.turn_ids(), [turn]);
        assert!(!fold.started(), "{turn}");
        assert!(!fold.confirmed(), "{turn}");
        assert!(steps.is_empty(), "{turn}: {steps:?}");
    }
}

#[test]
fn fold_validates_content_on_replayed_history_turns() {
    let mut fold = Fold::new(SESSION, Some(SESSION), &["turn-1".into()]);
    let invalid = json!({
        "type": "message",
        "role": "assistant",
        "sessionId": SESSION,
        "turnId": "turn-1",
        "content": {}
    })
    .to_string();
    let error = fold.read(invalid.as_bytes(), &mut |_| {}).unwrap_err();
    assert!(matches!(error, TurnError::Content));
    assert!(fold.turn_ids().is_empty());
    assert!(!fold.started());
    assert!(!fold.confirmed());
}

#[test]
fn parse_stream_row_refuses_a_json_array() {
    let array = json!(["effect", null, SESSION, "turn-2", {}]).to_string();
    assert!(parse_stream_row(array.as_bytes()).is_err());
    assert!(parse_stream_row(row("effect", None, SESSION, "ran").as_bytes()).is_ok());
}

#[test]
fn parse_stream_row_refuses_duplicate_turn_and_session_members() {
    let duplicate_turn = format!(
        r#"{{"type":"effect","role":null,"sessionId":"{SESSION}","turnId":"turn-1","turnId":"turn-2","content":"ran"}}"#
    );
    let duplicate_session = format!(
        r#"{{"type":"effect","role":null,"sessionId":"{SESSION}","sessionId":"{SESSION}","turnId":"turn-1","content":"ran"}}"#
    );
    for (field, line) in [("turnId", duplicate_turn), ("sessionId", duplicate_session)] {
        let (error, steps) = fold_rows(&[line.as_str()]);
        assert!(matches!(error, Err(TurnError::Row)), "{field}: {error:?}");
        assert!(steps.is_empty(), "{field}");
    }
    assert!(parse_stream_row(row("effect", None, SESSION, "ran").as_bytes()).is_ok());
}

#[test]
fn fold_ignores_rows_from_a_prior_turn_of_the_kept_session() {
    let mut fold = Fold::new(SESSION, Some(SESSION), &["turn-1".into()]);
    let mut steps = Vec::new();
    fold.read(
        row_turn("turn-1", "effect", None, SESSION, "old").as_bytes(),
        &mut |emitted| steps.push(emitted.step),
    )
    .unwrap();
    assert!(!fold.started());
    assert!(!fold.confirmed());
    assert!(fold.turn_ids().is_empty());
    assert!(steps.is_empty());
    fold.read(
        row_turn("turn-2", "message", Some("assistant"), SESSION, "now").as_bytes(),
        &mut |emitted| steps.push(emitted.step),
    )
    .unwrap();
    assert!(fold.confirmed());
    assert_eq!(fold.turn_ids(), ["turn-2"]);
    assert_eq!(fold.answer(), "now");
    assert_eq!(steps, [Step::TurnStarted]);
}

#[test]
fn fold_effect_emits_a_closed_seat_turn_checkpoint() {
    let mut fold = Fold::new(SESSION, None, &[]);
    let mut rows = Vec::new();
    fold.read(
        row("effect", None, SESSION, "workspace").as_bytes(),
        &mut |emitted| rows.push(emitted.row.clone()),
    )
    .unwrap();
    assert_eq!(
        rows,
        [
            json!({"step": "turn-started"}),
            json!({"step": "seat-turn"})
        ]
    );
}

fn valid_export() -> Value {
    json!({
        "schema_version": 1,
        "vibe_version": "3.2.7",
        "session_id": SESSION,
        "outcome": "finished",
        "steps": 2,
        "stop_reason": null,
        "error": null,
        "warnings": [],
        "config": {"active_model": MODEL},
        "usage": {
            "input_tokens": 100,
            "output_tokens": 5,
            "cached_input_tokens": 20,
            "total_tokens": 105
        },
        "cost_usd": 0.25
    })
}

fn export_from(value: &Value) -> Result<super::wire::Export, TurnError> {
    export::read_export(value.to_string().as_bytes())
}

#[test]
fn export_verification_pins_schema_version_session_exit_usage_and_model() {
    let value = valid_export();
    let parsed = export_from(&value).unwrap();
    export::verify(&parsed, MODEL, SESSION, 0).unwrap();
    let meta = export::session_meta(&parsed);
    assert_eq!(meta["model"], MODEL);
    assert_eq!(meta["input_tokens"], 100);
    assert_eq!(meta["output_tokens"], 5);
    assert_eq!(meta["cache_read_tokens"], 20);
    assert_eq!(meta["num_turns"], 1);
    assert_eq!(meta["total_cost_usd"], 0.25);
    let mut free = value.clone();
    free["cost_usd"] = json!(0.0);
    free["usage"]["cached_input_tokens"] = json!(0);
    let parsed_free = export_from(&free).unwrap();
    let free_meta = export::session_meta(&parsed_free);
    assert_eq!(free_meta.get("total_cost_usd"), None);
    assert_eq!(free_meta.get("cache_read_tokens"), None);
    assert_eq!(free_meta["input_tokens"], 100);
    assert_eq!(free_meta["output_tokens"], 5);

    let mut wrong_schema = value.clone();
    wrong_schema["schema_version"] = json!(2);
    assert!(matches!(
        export_from(&wrong_schema),
        Err(TurnError::SchemaVersion(2))
    ));
    let mut wrong_version = value.clone();
    wrong_version["vibe_version"] = json!("4.0.0");
    assert!(matches!(
        export_from(&wrong_version),
        Err(TurnError::Version {
            ref found,
            measured
        }) if found == "4.0.0" && measured == "3.2.7"
    ));
    assert!(matches!(
        export_from(&json!({"x": 1})),
        Err(TurnError::Export)
    ));
    assert!(parse_export(b"[]").is_err());
    let edits: [fn(&mut Value); 6] = [
        |v| v["session_id"] = json!("11111111-1111-4111-8111-111111111111"),
        |v| v["session_id"] = json!("not-a-uuid"),
        |v| v["usage"]["cached_input_tokens"] = json!(101),
        |v| v["usage"]["total_tokens"] = json!(99),
        |v| v["cost_usd"] = json!(-1.0),
        |v| {
            v["usage"]["input_tokens"] = json!(u64::MAX);
            v["usage"]["output_tokens"] = json!(1);
            v["usage"]["cached_input_tokens"] = json!(0);
            v["usage"]["total_tokens"] = json!(u64::MAX);
        },
    ];
    for edit in edits {
        let mut edited = value.clone();
        edit(&mut edited);
        let parsed = export_from(&edited).unwrap();
        assert!(export::verify(&parsed, MODEL, SESSION, 0).is_err());
    }
    let mut wrong_exit = value.clone();
    wrong_exit["outcome"] = json!("usage_error");
    let parsed = export_from(&wrong_exit).unwrap();
    assert!(matches!(
        export::verify(&parsed, MODEL, SESSION, 0),
        Err(TurnError::OutcomeExit { .. })
    ));
    let mut no_steps = value.clone();
    no_steps["steps"] = json!(0);
    let parsed = export_from(&no_steps).unwrap();
    assert!(matches!(
        export::verify(&parsed, MODEL, SESSION, 0),
        Err(TurnError::NoSteps)
    ));
    let mut nonfinite = export_from(&value).unwrap();
    nonfinite.cost_usd = f64::NAN;
    assert!(matches!(
        export::verify(&nonfinite, MODEL, SESSION, 0),
        Err(TurnError::Usage)
    ));
    let mut wrong_model = value.clone();
    wrong_model["config"]["active_model"] = json!("mistral-5-0-flash");
    let parsed = export_from(&wrong_model).unwrap();
    assert!(matches!(
        export::verify(&parsed, MODEL, SESSION, 0),
        Err(TurnError::Substitution { .. })
    ));
    let mut odd_model = value.clone();
    odd_model["config"]["active_model"] = json!("not a plain model");
    let parsed = export_from(&odd_model).unwrap();
    let Err(TurnError::Substitution { served, .. }) = export::verify(&parsed, MODEL, SESSION, 0)
    else {
        panic!("odd model must be refused");
    };
    assert_eq!(served, "a model that is not a plain id");
}

#[test]
fn export_verification_maps_every_outcome_to_its_expected_exit() {
    let value = valid_export();
    for (outcome, exit) in [
        ("finished", 0),
        ("usage_error", 1),
        ("config_error", 1),
        ("infrastructure_failure", 2),
        ("turn_limit", 3),
        ("token_limit", 3),
        ("price_limit", 3),
        ("deadline", 3),
        ("terminated", 3),
        ("length", 3),
        ("refusal", 3),
        ("aborted", 4),
    ] {
        let mut edited = value.clone();
        edited["outcome"] = json!(outcome);
        let parsed = export_from(&edited).unwrap();
        assert_eq!(parsed.outcome.token(), outcome);
        assert_eq!(parsed.outcome.expected_exit(), exit);
        export::verify(&parsed, MODEL, SESSION, exit).unwrap();
    }
}

#[test]
fn export_refusals_are_bounded_masked_and_classified() {
    let bindings = vec![BoundSecret::mask_only(
        "SEAT_TOKEN".into(),
        Secret::new(b"top-secret".to_vec()),
    )];
    let mut value = valid_export();
    value["outcome"] = json!("usage_error");
    value["error"] = json!({"message": "unknown model top-secret", "code": "3051"});
    let parsed = export_from(&value).unwrap();
    let refusal = export::refusal(&parsed, &bindings);
    assert_eq!(refusal.class(), crate::RefusalClass::Other);
    assert_eq!(refusal.status(), None);
    assert!(refusal.words().contains("usage_error"), "{refusal}");
    assert!(refusal.words().contains("code 3051"), "{refusal}");
    assert!(refusal.words().contains("[secret:SEAT_TOKEN]"), "{refusal}");
    assert!(!refusal.words().contains("top-secret"), "{refusal}");
    for (error, class, status) in [
        (
            json!({"message": "limited", "code": "429"}),
            crate::RefusalClass::RateLimit,
            Some(429),
        ),
        (
            json!({"message": "429 too many", "code": null}),
            crate::RefusalClass::Other,
            None,
        ),
        (
            json!({"message": "server", "code": "503"}),
            crate::RefusalClass::Other,
            Some(503),
        ),
        (
            json!({"message": "429 invalid entries", "code": "400"}),
            crate::RefusalClass::Other,
            Some(400),
        ),
        (
            json!({"message": "bad", "code": "600"}),
            crate::RefusalClass::Other,
            None,
        ),
    ] {
        let mut value = valid_export();
        value["outcome"] = json!("refusal");
        value["error"] = error;
        let parsed = export_from(&value).unwrap();
        let refusal = export::refusal(&parsed, &[]);
        assert_eq!(refusal.class(), class);
        assert_eq!(refusal.status(), status);
    }
    let mut value = valid_export();
    value["outcome"] = json!("aborted");
    value["stop_reason"] = json!("user aborted");
    let parsed = export_from(&value).unwrap();
    assert!(export::refusal(&parsed, &[])
        .words()
        .contains("user aborted"));
    let finished = export_from(&valid_export()).unwrap();
    assert_eq!(export::refusal(&finished, &[]).words(), "finished");
    let mut strange_code = valid_export();
    strange_code["outcome"] = json!("usage_error");
    strange_code["error"] = json!({"message": "bad", "code": "abc"});
    let parsed = export_from(&strange_code).unwrap();
    assert_eq!(export::refusal(&parsed, &[]).status(), None);
    let _ = secret::mask_text(b"", &[]);
}

#[test]
fn shows_work_recognizes_steps_tokens_or_cost() {
    let mut base = valid_export();
    base["outcome"] = json!("turn_limit");
    base["steps"] = json!(0);
    base["usage"] = json!({
        "input_tokens": 0, "output_tokens": 0,
        "cached_input_tokens": 0, "total_tokens": 0
    });
    base["cost_usd"] = json!(0.0);
    assert!(!export::shows_work(&export_from(&base).unwrap()));
    for edit in [
        |v: &mut Value| v["steps"] = json!(1),
        |v: &mut Value| {
            v["usage"] = json!({
                "input_tokens": 1, "output_tokens": 0,
                "cached_input_tokens": 0, "total_tokens": 1
            });
        },
        |v: &mut Value| v["cost_usd"] = json!(0.5),
    ] {
        let mut value = base.clone();
        edit(&mut value);
        assert!(export::shows_work(&export_from(&value).unwrap()));
    }
}

#[test]
fn config_error_with_a_structured_code_does_not_follow_429_prose() {
    let mut value = valid_export();
    value["outcome"] = json!("config_error");
    value["error"] = json!({"message": "429 is not a valid setting", "code": "400"});
    let parsed = export_from(&value).unwrap();
    let refusal = export::refusal(&parsed, &[]);
    assert_eq!(refusal.class(), crate::RefusalClass::Other);
    assert_eq!(refusal.status(), Some(400));
    assert!(refusal.words().contains("code 400"), "{refusal}");
    value["error"] = json!({"message": "429 invalid entries", "code": null});
    let parsed = export_from(&value).unwrap();
    let refusal = export::refusal(&parsed, &[]);
    assert_eq!(refusal.class(), crate::RefusalClass::Other);
    assert_eq!(refusal.status(), None);
    assert!(refusal.words().contains("429 invalid entries"), "{refusal}");
}

#[test]
fn read_export_buffer_checks_size_before_reading_and_bounds_a_growing_file() {
    use std::io::{Seek, SeekFrom};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sparse.json");
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    file.set_len(super::EXPORT_LIMIT + 1).unwrap();
    let meta = file.metadata().unwrap();
    assert!(matches!(
        super::read_export_buffer(&meta, &mut file),
        Err(TurnError::Export)
    ));
    assert_eq!(file.stream_position().unwrap(), 0);
    assert_eq!(file.seek(SeekFrom::Start(0)).unwrap(), 0);

    let path = dir.path().join("growing.json");
    fs::write(&path, b"x").unwrap();
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let meta = file.metadata().unwrap();
    file.set_len(super::EXPORT_LIMIT + 32).unwrap();
    assert!(matches!(
        super::read_export_buffer(&meta, &mut file),
        Err(TurnError::Export)
    ));
    // The reader stops at one byte past the limit even when the file grew
    // well past it after the metadata check.
    assert_eq!(file.stream_position().unwrap(), super::EXPORT_LIMIT + 1);
    let small = dir.path().join("small.json");
    fs::write(&small, b"{}").unwrap();
    let mut file = fs::File::open(&small).unwrap();
    let meta = file.metadata().unwrap();
    assert_eq!(super::read_export_buffer(&meta, &mut file).unwrap(), b"{}");
}

fn write_fake(root: &Path) -> String {
    let script = r#"#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
if [ "$1" = "--version" ]; then cat "$here/version"; exit 0; fi
chosen_model=""
session=""
mode=""
output_dir=""
while test "$#" -ne 0; do
  case "$1" in
    --model) chosen_model="$2"; shift 2 ;;
    --session-id) mode=session-id; session="$2"; shift 2 ;;
    --resume) mode=resume; session="$2"; shift 2 ;;
    --output-dir) output_dir="$2"; shift 2 ;;
    *) shift ;;
  esac
done
if [ "$mode" = "resume" ]; then
  if [ ! -f "$VIBE_HOME/sessions" ] || ! grep -Fxq "$session" "$VIBE_HOME/sessions"; then
    exit 9
  fi
else
  if [ "$mode" != "session-id" ]; then exit 9; fi
  printf '%s\n' "$session" >> "$VIBE_HOME/sessions"
fi
printf '%s' "$mode" > "$here/seen-mode"
printf '%s' "$session" > "$here/seen-session"
printf '%s' "$chosen_model" > "$here/seen-model"
printf '%s' "$VIBE_HOME" > "$here/seen-vibe-home"
if [ -f "$here/hold" ]; then sleep 20; fi
if [ -f "$here/no-export" ]; then
  :
elif [ -f "$here/export-dir" ]; then
  mkdir -p "$output_dir/export.json"
elif [ -f "$here/export-symlink" ]; then
  ln -s "$here/export.tpl" "$output_dir/export.json"
elif [ -f "$here/huge-export" ]; then
  sed -e "s/__SESSION__/$session/" -e "s/__MODEL__/$chosen_model/" "$here/export.tpl" > "$output_dir/export.json"
  head -c 4194305 /dev/zero >> "$output_dir/export.json"
else
  sed -e "s/__SESSION__/$session/" -e "s/__MODEL__/$chosen_model/" "$here/export.tpl" > "$output_dir/export.json"
fi
if [ -f "$here/child.stderr" ]; then cat "$here/child.stderr" >&2; fi
if [ -f "$here/stream.tpl" ]; then sed "s/__SESSION__/$session/g" "$here/stream.tpl"; fi
if [ ! -f "$here/no-result" ]; then
  if [ -f "$here/result-secret" ]; then
    printf '{"result":"complete","notes":"top-secret"}' > result.json
  else
    printf '{"result":"complete"}' > result.json
  fi
fi
if [ -f "$here/signal" ]; then kill -KILL $$; fi
if [ -f "$here/exit" ]; then exit "$(cat "$here/exit")"; fi
"#;
    executable(root, "fake-vibe", script)
}

fn sealed_resume_serving() -> crate::native_controls::SealedServing {
    let mut sealed = crate::native_controls::SealedServing::default();
    sealed.isolation.cold = crate::native_controls::SealedAssessment::Measured;
    sealed.isolation.replacement = crate::native_controls::SealedAssessment::Measured;
    sealed.isolation.resume.insert(
        "vibe-work-site".into(),
        crate::native_controls::SealedAssessment::Measured,
    );
    sealed
}

struct Case {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Case {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("work")).unwrap();
        fs::create_dir(root.join("scratch")).unwrap();
        Self { _dir: dir, root }
    }

    fn write_stream(&self, line: &str) {
        fs::write(self.root.join("stream.tpl"), format!("{line}\n")).unwrap();
    }

    fn bindings(&self) -> Vec<BoundSecret> {
        vec![BoundSecret::mask_only(
            "SEAT_TOKEN".into(),
            Secret::new(b"top-secret".to_vec()),
        )]
    }

    fn input(&self) -> Value {
        let mut input = json!({
            "scratch_dir": self.root.join("scratch"),
            "workdir": self.root.join("work"),
            "result_path": self.root.join("work/result.json"),
        });
        input[SERVING_INPUTS] = sealed_resume_serving().value();
        input
    }

    fn env(&self) -> EnvGuard {
        let mut env = EnvGuard::lock();
        env.set("HOME", self.root.to_str().unwrap());
        env.set("MISTRAL_API_KEY", "fixture-api-key");
        env
    }

    fn drive(&self, bin: &str) -> (Result<Invocation, DriverError>, Vec<Step>) {
        let _env = self.env();
        let (result, rows) = self.invoke_in(bin, &self.input(), None);
        (result, rows.into_iter().map(|(step, _)| step).collect())
    }

    fn invoke_in(
        &self,
        bin: &str,
        input: &Value,
        session: Option<&str>,
    ) -> (Result<Invocation, DriverError>, Vec<(Step, Value)>) {
        let seat = SeatArgv::parse_for(
            AdapterKind::Vibe,
            &strings(&["--model", MODEL, "--thinking", "low"]),
        );
        let work = self.root.join("work");
        let mut ctx = launch_ctx(bin, &seat, work.to_str().unwrap(), input);
        ctx.session = session;
        ctx.secrets = AttemptSecrets::new(self.bindings());
        match invoke_custom(&VibeDriver, &ctx, false) {
            Ok((result, rows)) => (Ok(result), rows),
            Err(error) => (Err(error), Vec::new()),
        }
    }
}

fn write_template(case: &Case, export: &Value) {
    let text = export
        .to_string()
        .replace(SESSION, "__SESSION__")
        .replace(MODEL, "__MODEL__");
    fs::write(case.root.join("export.tpl"), text).unwrap();
}

fn prepared(edit: impl FnOnce(&mut Value)) -> (Case, String) {
    let case = Case::new();
    let bin = write_fake(&case.root);
    let mut export = valid_export();
    edit(&mut export);
    write_template(&case, &export);
    (case, bin)
}

fn zero_work(export: &mut Value, outcome: &str, error: Value) {
    export["outcome"] = json!(outcome);
    export["error"] = error;
    export["steps"] = json!(0);
    export["usage"] = json!({
        "input_tokens": 0, "output_tokens": 0,
        "cached_input_tokens": 0, "total_tokens": 0
    });
    export["cost_usd"] = json!(0.0);
}

fn prepared_zero_work(outcome: &str, error: Value) -> (Case, String) {
    prepared(|export| zero_work(export, outcome, error))
}

fn drive_exit_one(case: &Case, bin: &str) -> (Invocation, Vec<Step>) {
    fs::write(case.root.join("exit"), "1").unwrap();
    let (result, steps) = case.drive(bin);
    (result.unwrap(), steps)
}

fn assert_rate_limited(invocation: &Invocation) {
    assert_eq!(invocation.exit_code, 1);
    assert_eq!(invocation.session_meta.len(), 0);
    assert!(invocation.answer.is_none());
    let refusal = invocation
        .refusal
        .as_ref()
        .expect("pre-session refusal must stand");
    assert_eq!(refusal.class(), crate::RefusalClass::RateLimit);
    assert_eq!(refusal.status(), Some(429));
}

fn marker(case: &Case, name: &str) {
    fs::write(case.root.join(name), "").unwrap();
}

fn assert_reported_usage(meta: &serde_json::Map<String, Value>) {
    assert_eq!(meta["input_tokens"], 100);
    assert_eq!(meta["output_tokens"], 5);
    assert_eq!(meta["cache_read_tokens"], 20);
    assert_eq!(meta["total_cost_usd"], 0.25);
}

fn drive_failed_turn(case: &Case, bin: &str) -> (Invocation, Vec<Step>) {
    fs::write(case.root.join("exit"), "3").unwrap();
    let (result, steps) = case.drive(bin);
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 3);
    assert!(invocation.refusal.is_none());
    assert!(invocation.answer.is_none());
    (invocation, steps)
}

#[test]
fn invoke_folds_success_and_masks_answers_and_stderr() {
    let (case, bin) = prepared(|export| export["warnings"] = json!(["warn top-secret"]));
    fs::write(
        case.root.join("stream.tpl"),
        format!(
            "{}\n{}\n{}\n{}\n",
            row("message", Some("user"), "__SESSION__", "hi"),
            row("reasoning", None, "__SESSION__", "top-secret"),
            row("effect", None, "__SESSION__", "call"),
            row(
                "message",
                Some("assistant"),
                "__SESSION__",
                "answer top-secret"
            ),
        ),
    )
    .unwrap();
    fs::write(case.root.join("child.stderr"), "stderr top-secret\n").unwrap();
    let (result, steps) = case.drive(&bin);
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 0);
    assert_eq!(invocation.session_meta["model"], MODEL);
    assert_reported_usage(&invocation.session_meta);
    assert_eq!(
        invocation.answer,
        Some(Value::String("answer [secret:SEAT_TOKEN]".into()))
    );
    assert_eq!(invocation.stderr, "stderr [secret:SEAT_TOKEN]\n");
    assert_eq!(invocation.launch, LaunchTerminal::Cold);
    assert_eq!(
        steps,
        [
            Step::TurnStarted,
            Step::SeatTurn,
            Step::HarnessStarted,
            Step::Transcript,
            Step::TurnCompleted
        ]
    );
    assert_eq!(
        fs::read_to_string(case.root.join("seen-model")).unwrap(),
        MODEL
    );
    let (case, bin) = prepared(|export| {
        export["cost_usd"] = json!(0.0);
        export["usage"]["cached_input_tokens"] = json!(0);
    });
    fs::write(
        case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row("message", Some("assistant"), "__SESSION__", "ok")
        ),
    )
    .unwrap();
    let (result, steps) = case.drive(&bin);
    let invocation = result.unwrap();
    assert_eq!(invocation.session_meta.get("total_cost_usd"), None);
    assert_eq!(
        steps,
        [
            Step::TurnStarted,
            Step::HarnessStarted,
            Step::Transcript,
            Step::TurnCompleted
        ]
    );
}

#[test]
fn invoke_delivers_typed_pre_session_refusal_and_masks_its_words() {
    let (case, bin) = prepared_zero_work(
        "usage_error",
        json!({"message": "bad top-secret", "code": "429"}),
    );
    let (invocation, steps) = drive_exit_one(&case, &bin);
    assert_eq!(steps, Vec::<Step>::new());
    assert_rate_limited(&invocation);
    let refusal = invocation.refusal.as_ref().unwrap();
    assert!(refusal.words().contains("usage_error"));
    assert!(refusal.words().contains("[secret:SEAT_TOKEN]"));
    assert!(!refusal.words().contains("top-secret"));
}

#[test]
fn user_prompt_echo_only_does_not_begin_work_or_suppress_pre_session_refusal() {
    let (case, bin) = prepared_zero_work(
        "config_error",
        json!({"message": "429 invalid entries", "code": "429"}),
    );
    fs::write(
        case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row("message", Some("user"), "__SESSION__", "prompt echo")
        ),
    )
    .unwrap();
    let (invocation, steps) = drive_exit_one(&case, &bin);
    assert!(steps.is_empty(), "{steps:?}");
    assert_rate_limited(&invocation);
}

#[test]
fn failed_work_turns_carry_distinct_typed_outcomes_and_diagnostics() {
    let mut observed = Vec::new();
    for (outcome, message) in [
        ("turn_limit", "limit reached"),
        ("price_limit", "price ceiling reached"),
    ] {
        let (case, bin) = prepared(|export| {
            export["outcome"] = json!(outcome);
            export["error"] = json!({"message": message});
        });
        let (invocation, steps) = drive_failed_turn(&case, &bin);
        assert_eq!(steps, Vec::<Step>::new());
        let diagnostic = format!("{outcome}: {message}");
        assert_eq!(invocation.failure_diagnostic, diagnostic);
        let step_name = invocation.session_meta["step_name"]
            .as_str()
            .expect("the finishing checkpoint carries the diagnostic");
        assert_eq!(step_name, diagnostic);
        assert_eq!(invocation.session_meta["num_turns"], 1);
        assert_reported_usage(&invocation.session_meta);
        observed.push((invocation.failure_diagnostic, step_name.to_owned()));
    }
    assert_ne!(observed[0], observed[1]);
}

#[test]
fn invoke_journals_usage_on_a_failed_turn_after_work() {
    let (case, bin) = prepared(|export| {
        export["outcome"] = json!("turn_limit");
        export["error"] = json!({"message": "limit top-secret"});
    });
    fs::write(
        case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row("message", Some("assistant"), "__SESSION__", "partial")
        ),
    )
    .unwrap();
    let (invocation, steps) = drive_failed_turn(&case, &bin);
    assert_reported_usage(&invocation.session_meta);
    assert_eq!(steps, [Step::TurnStarted]);
}

#[test]
fn invoke_treats_export_evidence_of_work_as_a_post_session_failure() {
    let (case, bin) = prepared(|export| {
        export["outcome"] = json!("turn_limit");
        export["error"] = json!({"message": "limit top-secret"});
        export["steps"] = json!(2);
    });
    let (invocation, steps) = drive_failed_turn(&case, &bin);
    assert_eq!(invocation.session_meta["input_tokens"], 100);
    assert_eq!(invocation.session_meta["output_tokens"], 5);
    assert_eq!(steps, Vec::<Step>::new());
}

#[test]
fn invoke_masks_an_ansi_split_secret_in_stderr() {
    let (case, bin) = prepared(|_| {});
    fs::write(case.root.join("child.stderr"), "stderr ABCD\x1b[31mEFGH\n").unwrap();
    let _env = case.env();
    let seat = SeatArgv::parse_for(
        AdapterKind::Vibe,
        &strings(&["--model", MODEL, "--thinking", "low"]),
    );
    let work = case.root.join("work");
    let input = case.input();
    let mut ctx = launch_ctx(&bin, &seat, work.to_str().unwrap(), &input);
    ctx.secrets = AttemptSecrets::new(vec![BoundSecret::mask_only(
        "SITE_KEY".into(),
        Secret::new(b"ABCDEFGH".to_vec()),
    )]);
    let (result, _) = invoke_custom(&VibeDriver, &ctx, false).unwrap();
    assert_eq!(result.stderr, "stderr [secret:SITE_KEY]\n");
}

#[test]
fn invoke_reports_signal_without_a_result() {
    let (case, bin) = prepared(|_| {});
    marker(&case, "signal");
    let (result, _) = case.drive(&bin);
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, -1);
    assert!(invocation.session_meta.is_empty());
    assert!(invocation.refusal.is_none());
    assert!(invocation.answer.is_none());
}

#[test]
fn invoke_reports_a_spawn_failure_as_unstarted() {
    let (case, _) = prepared(|_| {});
    let (result, _) = case.drive("/no/such/vibe-binary");
    assert!(matches!(result, Err(DriverError::Unstarted(_))));
}

#[test]
fn invoke_refuses_stale_or_non_file_result_paths_before_spawn() {
    for (make_dir, expected) in [
        (false, "vibe result path already existed"),
        (true, "vibe result path is not a regular file"),
    ] {
        let (case, bin) = prepared(|_| {});
        let result_path = case.root.join("work/result.json");
        if make_dir {
            fs::create_dir(&result_path).unwrap();
        } else {
            fs::write(&result_path, "stale").unwrap();
        }
        let (result, _) = case.drive(&bin);
        let Err(DriverError::MaskedVibe(words)) = result else {
            panic!("expected result-path refusal");
        };
        assert!(words.contains(expected), "{words}");
        assert!(!case.root.join("seen-model").exists());
    }
    let (case, bin) = prepared(|_| {});
    std::os::unix::fs::symlink(
        case.root.join("outside"),
        case.root.join("work/result.json"),
    )
    .unwrap();
    let (result, _) = case.drive(&bin);
    assert!(
        matches!(result, Err(DriverError::MaskedVibe(ref words)) if words.contains("not a regular file"))
    );
    let (case, bin) = prepared(|_| {});
    let blocker = case.root.join("blocker");
    fs::write(&blocker, "x").unwrap();
    let mut input = case.input();
    input["result_path"] = json!(blocker.join("result.json"));
    let _env = case.env();
    let (result, _) = case.invoke_in(&bin, &input, None);
    assert!(
        matches!(result, Err(DriverError::MaskedVibe(ref words)) if words.contains("already existed"))
    );
}

#[test]
fn invoke_refuses_missing_non_file_or_oversized_exports() {
    for name in ["no-export", "export-dir", "export-symlink", "huge-export"] {
        let (case, bin) = prepared(|_| {});
        marker(&case, name);
        let (result, _) = case.drive(&bin);
        let Err(DriverError::MaskedVibe(words)) = result else {
            panic!("{name}: expected export refusal");
        };
        assert!(
            words.contains("export could not be read"),
            "{name}: {words}"
        );
    }
}

#[test]
fn invoke_refuses_malformed_stream_and_export_disagreements() {
    let (case, bin) = prepared(|_| {});
    fs::write(case.root.join("stream.tpl"), "not json\n").unwrap();
    let (result, _) = case.drive(&bin);
    assert!(
        matches!(result, Err(DriverError::MaskedVibe(ref words)) if words.contains("unreadable stream row"))
    );
    type Edit = (&'static str, fn(&mut Value));
    let edits: [Edit; 3] = [
        ("does not match exit code", |v| {
            v["outcome"] = json!("finished");
        }),
        ("served model", |v| {
            v["config"]["active_model"] = json!("mistral-5-0-flash");
        }),
        ("schema version 2", |v| {
            v["schema_version"] = json!(2);
        }),
    ];
    for (expected, edit) in edits {
        let (case, bin) = prepared(edit);
        if expected.contains("exit code") {
            fs::write(case.root.join("exit"), "2").unwrap();
        }
        let (result, _) = case.drive(&bin);
        let Err(DriverError::MaskedVibe(words)) = result else {
            panic!("{expected}: expected refusal");
        };
        assert!(words.contains(expected), "{expected}: {words}");
    }
}

#[test]
fn invoke_refuses_a_bad_stream_session_or_content() {
    for template in [
        row(
            "message",
            Some("assistant"),
            "11111111-1111-4111-8111-111111111111",
            "x",
        ),
        json!({"type":"message","role":"assistant","sessionId":"__SESSION__","turnId":"t","content":4})
            .to_string(),
    ] {
        let (case, bin) = prepared(|_| {});
        fs::write(case.root.join("stream.tpl"), format!("{template}\n")).unwrap();
        let (result, _) = case.drive(&bin);
        assert!(matches!(result, Err(DriverError::MaskedVibe(_))));
    }
}

fn kept_input(case: &Case, home: &Path) -> Value {
    let mut input = kept_session_input(case.input(), home, &case.root);
    let mut sealed = sealed_resume_serving();
    sealed.isolation.measured_versions = vec!["3.2.7".into()];
    input[SERVING_INPUTS] = sealed.value();
    input
}

fn kept_identity(home: &str) -> Value {
    serde_json::from_str(
        &fs::read_to_string(Path::new(home).join(".brokkr-vibe-identity")).unwrap(),
    )
    .unwrap()
}

fn unread_turn() -> crate::adapters::stream_turn::Turn {
    crate::adapters::stream_turn::Turn {
        exit_code: 1,
        clean: false,
        unread: true,
        captured: crate::adapters::stderr::CapturedStderr::for_test(
            crate::adapters::stderr::StderrEnd::Eof,
        ),
    }
}

struct KeptFixture {
    case: Case,
    root: PathBuf,
    home: PathBuf,
    bin: String,
    input: Value,
}

impl KeptFixture {
    fn new() -> Self {
        let case = Case::new();
        let root = case.root.canonicalize().unwrap();
        let home = keyed_seat_home(&root, "kept-vibe-test");
        let bin = write_fake(&case.root);
        fs::write(case.root.join("version"), "vibe 3.2.7\n").unwrap();
        write_template(&case, &valid_export());
        let input = kept_input(&case, &home);
        Self {
            case,
            root,
            home,
            bin,
            input,
        }
    }

    fn rejoin_input(&self, session: &str, kept_home: &str) -> Value {
        let mut input = self.input.clone();
        input["resume_context"]["owned_target"] = json!({
            "provider_id": session,
            "persistence_locator": session,
            "persistence_home": kept_home,
        });
        input["resume_context"]["originating_harness_version"] = json!("3.2.7");
        input
    }

    fn invoke(
        &self,
        input: &Value,
        session: Option<&str>,
    ) -> Result<(Invocation, Vec<(Step, Value)>), DriverError> {
        self.invoke_bound(input, session, self.case.bindings())
    }

    fn with_context<T>(
        &self,
        input: &Value,
        session: Option<&str>,
        bindings: Vec<BoundSecret>,
        run: impl FnOnce(&crate::drivers::LaunchContext<'_>) -> T,
    ) -> T {
        let mut env = EnvGuard::lock();
        env.set("HOME", self.root.to_str().unwrap());
        env.set("MISTRAL_API_KEY", "fixture-api-key");
        let seat = SeatArgv::parse_for(
            AdapterKind::Vibe,
            &strings(&["--model", MODEL, "--thinking", "low"]),
        );
        let work = self.case.root.join("work");
        let mut ctx = launch_ctx(&self.bin, &seat, work.to_str().unwrap(), input);
        ctx.session = session;
        ctx.secrets = AttemptSecrets::new(bindings);
        run(&ctx)
    }

    fn invoke_bound(
        &self,
        input: &Value,
        session: Option<&str>,
        bindings: Vec<BoundSecret>,
    ) -> Result<(Invocation, Vec<(Step, Value)>), DriverError> {
        self.with_context(input, session, bindings, |ctx| {
            invoke_custom(&VibeDriver, ctx, false)
        })
    }

    fn invoke_turn(
        &self,
        input: &Value,
        session: Option<&str>,
        observed: Option<&str>,
    ) -> (Result<Invocation, TurnError>, Vec<(Step, Value)>) {
        self.with_context(input, session, self.case.bindings(), |ctx| {
            let plan = VibeDriver
                .plan_launch(ctx, false)
                .expect("kept plan must build");
            let mut rows = Vec::new();
            let result = super::invoke(plan, ctx, observed.map(str::to_owned), &mut |emitted| {
                rows.push((emitted.step, emitted.row.clone()));
            });
            (result, rows)
        })
    }

    fn confirmed_failed_turn(&self) -> (String, Value) {
        let (session, kept_home) = self.cold_and_clear_result();
        let mut export = valid_export();
        export["outcome"] = json!("price_limit");
        export["error"] = json!({"message": "price ceiling reached"});
        write_template(&self.case, &export);
        fs::write(self.case.root.join("exit"), "3").unwrap();
        fs::write(
            self.case.root.join("stream.tpl"),
            format!(
                "{}\n",
                row_turn(
                    "turn-2",
                    "message",
                    Some("assistant"),
                    "__SESSION__",
                    "partial"
                )
            ),
        )
        .unwrap();
        let rejoin = self.rejoin_input(&session, &kept_home);
        (session, rejoin)
    }

    fn cold_and_clear_result(&self) -> (String, String) {
        let stream = self.case.root.join("stream.tpl");
        fs::write(
            &stream,
            format!(
                "{}\n",
                row_turn(
                    "turn-1",
                    "message",
                    Some("assistant"),
                    "__SESSION__",
                    "first"
                )
            ),
        )
        .unwrap();
        let (cold, _) = self.invoke(&self.input, None).unwrap();
        let ids = self.cold_session(&cold);
        fs::remove_file(&stream).unwrap();
        fs::remove_file(self.case.root.join("work/result.json")).unwrap();
        ids
    }

    fn cold_session(&self, result: &Invocation) -> (String, String) {
        let session = result.session_meta["transcript"]["locator"]
            .as_str()
            .unwrap()
            .to_owned();
        let kept_home = result.session_meta["transcript"]["home"]
            .as_str()
            .unwrap()
            .to_owned();
        (session, kept_home)
    }

    fn assert_seen(&self, mode: &str, session: &str, home: &str) {
        assert_eq!(
            fs::read_to_string(self.case.root.join("seen-mode")).unwrap(),
            mode
        );
        assert_eq!(
            fs::read_to_string(self.case.root.join("seen-session")).unwrap(),
            session
        );
        assert_eq!(
            fs::read_to_string(self.case.root.join("seen-vibe-home")).unwrap(),
            home,
            "the child must use the staged VIBE_HOME that holds its history"
        );
    }

    fn launch_row<'a>(&self, rows: &'a [(Step, Value)]) -> &'a Value {
        rows.iter()
            .find(|(step, _)| *step == Step::HarnessStarted)
            .map(|(_, row)| row)
            .unwrap()
    }

    fn assert_cold_root<'a>(&self, rows: &'a [(Step, Value)], session: &str) -> &'a Value {
        let launch = self.launch_row(rows);
        assert_eq!(launch["launch"], "cold");
        assert_eq!(launch["root_session"]["kind"], "vibe-session");
        assert_eq!(launch["root_session"]["id"], session);
        launch
    }

    fn retry_unconfirmed_rejoin(&self, rejoin: &Value, session: &str, kept_home: &str) {
        assert_eq!(
            kept_identity(kept_home)["turn_ids"],
            json!(["turn-1", "turn-2"])
        );
        let result_path = self.case.root.join("work/result.json");
        if result_path.exists() {
            fs::remove_file(result_path).unwrap();
        }
        self.case
            .write_stream(&row_turn("turn-2", "effect", None, "__SESSION__", "ran"));
        let (retry, rows) = self.invoke_turn(rejoin, Some(session), Some("3.2.7"));
        assert!(matches!(retry, Err(TurnError::UnconfirmedResume)));
        assert!(rows.is_empty(), "{rows:?}");
    }

    fn declined_rejoin_input(&self, session: &str, kept_home: &str) -> Value {
        let mut input = self.rejoin_input(session, kept_home);
        input["resume_context"]["originating_harness_version"] = json!("3.2.6");
        input
    }
}

#[test]
fn kept_session_cold_and_rejoin_publish_the_exact_root() {
    let fixture = KeptFixture::new();
    fixture
        .case
        .write_stream(&row("message", Some("assistant"), "__SESSION__", "first"));
    let (cold, rows) = fixture.invoke(&fixture.input, None).unwrap();
    assert_eq!(cold.exit_code, 0);
    let (session, kept_home) = fixture.cold_session(&cold);
    fixture.assert_seen("session-id", &session, &kept_home);
    assert_eq!(cold.session_meta["transcript"]["kind"], "vibe-session");
    assert!(Path::new(&kept_home).starts_with(&fixture.home));
    assert!(kept_home.contains("vibe-home-"));
    let launch = fixture.assert_cold_root(&rows, &session);
    assert_eq!(launch["root_session"]["harness_version"], "3.2.7");
    assert_eq!(launch["root_session"]["persistent"], true);

    fs::remove_file(fixture.case.root.join("work/result.json")).unwrap();
    fs::write(
        fixture.case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row_turn(
                "turn-2",
                "message",
                Some("assistant"),
                "__SESSION__",
                "second"
            )
        ),
    )
    .unwrap();
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    let (warm, rows) = fixture.invoke(&rejoin, Some(&session)).unwrap();
    assert_eq!(warm.launch, LaunchTerminal::Resumed);
    assert_eq!(warm.exit_code, 0);
    assert_eq!(warm.answer, Some(Value::String("second".into())));
    fixture.assert_seen("resume", &session, &kept_home);
    let launch = fixture.launch_row(&rows);
    assert_eq!(launch["launch"], "resumed");
    assert_eq!(launch["root_session"]["id"], session);
}

#[test]
fn kept_turn_publishes_no_persistent_root_when_unqualified() {
    let mutations: [fn(&mut Value); 2] = [
        |input| {
            input["resume_context"]
                .as_object_mut()
                .unwrap()
                .remove("declared_root_session_kind");
        },
        |input| {
            input["resume_context"]["assessment"] = json!({});
        },
    ];
    for mutate in mutations {
        let fixture = KeptFixture::new();
        let mut input = fixture.input.clone();
        mutate(&mut input);
        fixture
            .case
            .write_stream(&row("message", Some("assistant"), "__SESSION__", "first"));
        let (cold, rows) = fixture.invoke(&input, None).unwrap();
        assert_eq!(cold.exit_code, 0);
        assert_eq!(cold.session_meta["transcript"]["kind"], "vibe-session");
        let launch = fixture.launch_row(&rows);
        assert!(
            launch.get("root_session").is_none(),
            "an unqualified turn must not publish a persistent root: {launch}"
        );
        assert!(rows.iter().any(|(step, _)| *step == Step::Transcript));
    }
}

#[test]
fn kept_rejoin_refuses_a_finished_export_the_stream_never_confirmed() {
    let fixture = KeptFixture::new();
    let (session, kept_home) = fixture.cold_and_clear_result();
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    let (result, rows) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.7"));
    assert!(matches!(result, Err(TurnError::UnconfirmedResume)));
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn kept_rejoin_refuses_unconfirmed_failure_exports_of_every_class() {
    for (outcome, exit, error) in [
        (
            "config_error",
            1,
            json!({"message": "bad config", "code": "429"}),
        ),
        (
            "infrastructure_failure",
            2,
            json!({"message": "service down"}),
        ),
    ] {
        let fixture = KeptFixture::new();
        let (session, kept_home) = fixture.cold_and_clear_result();
        let mut export = valid_export();
        zero_work(&mut export, outcome, error);
        write_template(&fixture.case, &export);
        fs::write(fixture.case.root.join("exit"), exit.to_string()).unwrap();
        let rejoin = fixture.rejoin_input(&session, &kept_home);
        let (result, rows) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.7"));
        assert!(
            matches!(result, Err(TurnError::UnconfirmedResume)),
            "{outcome}"
        );
        assert!(rows.is_empty(), "{outcome}: {rows:?}");
    }
}

#[test]
fn kept_rejoin_drops_a_replayed_prior_turn_row_and_never_recounts_it() {
    let fixture = KeptFixture::new();
    fs::write(
        fixture.case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row_turn("turn-1", "effect", None, "__SESSION__", "old")
        ),
    )
    .unwrap();
    let (cold, rows) = fixture.invoke(&fixture.input, None).unwrap();
    assert_eq!(cold.exit_code, 0);
    assert!(rows.iter().any(|(step, _)| *step == Step::SeatTurn));
    let (session, kept_home) = fixture.cold_session(&cold);
    fs::remove_file(fixture.case.root.join("work/result.json")).unwrap();
    let mut export = valid_export();
    export["steps"] = json!(1);
    write_template(&fixture.case, &export);
    let rejoin = fixture.rejoin_input(&session, &kept_home);

    let (only_old, rows) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.7"));
    assert!(matches!(only_old, Err(TurnError::UnconfirmedResume)));
    assert!(rows.is_empty(), "{rows:?}");
    fs::remove_file(fixture.case.root.join("work/result.json")).unwrap();

    let fresh = format!(
        "{}\n{}",
        row_turn("turn-1", "effect", None, "__SESSION__", "old"),
        row_turn(
            "turn-2",
            "message",
            Some("assistant"),
            "__SESSION__",
            "fresh"
        )
    );
    fs::write(fixture.case.root.join("stream.tpl"), fresh).unwrap();
    let (warm, rows) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.7"));
    let warm = warm.expect("the current turn row confirms the rejoin");
    assert_eq!(warm.launch, LaunchTerminal::Resumed);
    assert_eq!(warm.answer, Some(Value::String("fresh".into())));
    assert!(
        !rows.iter().any(|(step, _)| *step == Step::SeatTurn),
        "the replayed prior effect must not be counted again: {rows:?}"
    );
}

#[test]
fn discordant_probe_and_export_versions_never_publish_a_root() {
    let fixture = KeptFixture::new();
    let (result, rows) = fixture.invoke_turn(&fixture.input, None, Some("3.2.8"));
    assert!(matches!(
        result,
        Err(TurnError::ProbeVersion { observed, export })
            if observed == "3.2.8" && export == "3.2.7"
    ));
    assert!(rows.is_empty(), "{rows:?}");
}

fn config_error_template(case: &Case) {
    let mut failed = valid_export();
    failed["outcome"] = json!("config_error");
    failed["error"] = json!({"message": "bad config"});
    failed["steps"] = json!(0);
    failed["usage"] = json!({
        "input_tokens": 0, "output_tokens": 0,
        "cached_input_tokens": 0, "total_tokens": 0
    });
    failed["cost_usd"] = json!(0.0);
    write_template(case, &failed);
}

fn decline_fixture() -> (KeptFixture, String, String) {
    let fixture = KeptFixture::new();
    let (session, kept_home) = fixture.cold_and_clear_result();
    config_error_template(&fixture.case);
    fs::write(fixture.case.root.join("exit"), "1").unwrap();
    (fixture, session, kept_home)
}

fn hidden_bindings(root: &Path) -> Vec<BoundSecret> {
    let hidden = root.to_str().unwrap().to_owned();
    vec![BoundSecret::mask_only(
        "SEAT_TOKEN".into(),
        Secret::new(hidden.into_bytes()),
    )]
}

#[test]
fn kept_rejoin_version_drift_declines_cold_and_refuses_the_discordant_export() {
    let fixture = KeptFixture::new();
    let (session, kept_home) = fixture.cold_and_clear_result();
    let mut export = valid_export();
    export["vibe_version"] = json!("4.0.0");
    write_template(&fixture.case, &export);
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    let (result, _) = fixture.invoke_turn(&rejoin, Some(&session), Some("4.0.0"));
    assert!(matches!(
        result,
        Err(TurnError::Version { found, measured })
            if found == "4.0.0" && measured == "3.2.7"
    ));
    assert_ne!(
        fs::read_to_string(fixture.case.root.join("seen-session")).unwrap(),
        session
    );
}

#[test]
fn kept_rejoin_same_major_patch_declines_to_cold_and_accepts_schema_v1_export() {
    let fixture = KeptFixture::new();
    let (session, kept_home) = fixture.cold_and_clear_result();
    let mut export = valid_export();
    export["vibe_version"] = json!("3.2.9");
    write_template(&fixture.case, &export);
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    let (result, _) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.9"));
    let invocation = result.expect("same-major 3.2.9 cold fallback should accept schema 1 export");
    assert_eq!(invocation.exit_code, 0);
    assert_ne!(
        fs::read_to_string(fixture.case.root.join("seen-session")).unwrap(),
        session
    );
}

#[test]
fn export_version_accepts_same_major_newer_and_refuses_incompatible() {
    let base = valid_export();
    for accepted in ["3.2.7", "3.2.9", "3.3.0"] {
        let mut export = base.clone();
        export["vibe_version"] = json!(accepted);
        assert_eq!(export_from(&export).unwrap().vibe_version, accepted);
    }
    for rejected in [
        "3.2.6",
        "2.9.9",
        "4.0.0",
        "3.2.9-rc.1",
        "3",
        "3.2",
        "3.2.",
        "3.2.9.0",
        "a.2.7",
        "3.2.99999999999999999999999999",
    ] {
        let mut export = base.clone();
        export["vibe_version"] = json!(rejected);
        assert!(matches!(
            export_from(&export),
            Err(TurnError::Version {
                ref found,
                measured
            }) if found == rejected && measured == "3.2.7"
        ));
    }
    assert!(!super::export::export_version_compatible("3.2.7", "bad"));
}

#[test]
fn kept_rejoin_decline_before_spawn_publishes_the_decline_row() {
    let (fixture, session, kept_home) = decline_fixture();
    let rejoin = fixture.declined_rejoin_input(&session, &kept_home);
    let (failed, rows) = fixture.invoke(&rejoin, Some(&session)).unwrap();
    assert_eq!(failed.exit_code, 1);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1["resume_refusal"], "unverified-harness");
}

#[test]
fn kept_publication_refuses_masked_addresses() {
    let fixture = KeptFixture::new();
    let result = fixture.invoke_bound(&fixture.input, None, hidden_bindings(&fixture.root));
    assert!(
        matches!(result, Err(DriverError::MaskedVibe(ref words)) if words.contains("masked by a bound secret"))
    );
}

#[test]
fn stderr_eof_guard_refuses_an_incomplete_capture() {
    use crate::adapters::stderr::{CapturedStderr, StderrEnd};
    assert!(super::require_eof(&CapturedStderr::for_test(StderrEnd::Eof)).is_ok());
    assert!(matches!(
        super::require_eof(&CapturedStderr::for_test(StderrEnd::Incomplete)),
        Err(TurnError::Stderr)
    ));
}

#[test]
fn invoke_accepts_an_input_without_a_result_path() {
    let (case, bin) = prepared(|_| {});
    let mut input = case.input();
    input.as_object_mut().unwrap().remove("result_path");
    let _env = case.env();
    let (result, _) = case.invoke_in(&bin, &input, None);
    assert!(result.is_ok());
}

#[test]
fn kept_publish_and_decline_refuse_masks_of_either_row() {
    let fixture = KeptFixture::new();
    let bindings = || {
        vec![BoundSecret::mask_only(
            "SEAT_TOKEN".into(),
            Secret::new(b"vibe".to_vec()),
        )]
    };
    let result = fixture.invoke_bound(&fixture.input, None, bindings());
    assert!(matches!(result, Err(DriverError::MaskedVibe(_))));

    let (fixture, session, kept_home) = decline_fixture();
    let rejoin = fixture.declined_rejoin_input(&session, &kept_home);
    let result = fixture.invoke_bound(&rejoin, Some(&session), bindings());
    assert!(matches!(result, Err(DriverError::MaskedVibe(_))));
}

#[test]
fn kept_transcript_address_is_masked_when_no_root_was_observed() {
    let fixture = KeptFixture::new();
    fs::write(fixture.case.root.join("version"), "").unwrap();
    let result = fixture.invoke_bound(&fixture.input, None, hidden_bindings(&fixture.root));
    assert!(matches!(result, Err(DriverError::MaskedVibe(_))));
}

#[test]
fn cold_aborted_cancel_is_a_failure_not_a_pre_session_refusal() {
    let (case, bin) = prepared(|export| {
        zero_work(export, "aborted", Value::Null);
        export["stop_reason"] = json!("user aborted");
    });
    fs::write(case.root.join("exit"), "4").unwrap();
    let (result, steps) = case.drive(&bin);
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 4);
    assert!(invocation.refusal.is_none());
    assert!(invocation.answer.is_none());
    assert_eq!(
        invocation.session_meta["step_name"],
        "aborted: user aborted"
    );
    assert!(invocation.session_meta.get("num_turns").is_none());
    assert!(steps.is_empty(), "{steps:?}");
}

#[test]
fn cold_terminated_cancel_is_a_failure_not_a_pre_session_refusal() {
    let (case, bin) = prepared(|export| {
        zero_work(export, "terminated", Value::Null);
        export["stop_reason"] = json!("terminated by signal");
    });
    fs::write(case.root.join("exit"), "3").unwrap();
    let (result, steps) = case.drive(&bin);
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 3);
    assert!(invocation.refusal.is_none());
    assert!(invocation.answer.is_none());
    assert_eq!(
        invocation.session_meta["step_name"],
        "terminated: terminated by signal"
    );
    assert!(invocation.session_meta.get("num_turns").is_none());
    assert!(steps.is_empty(), "{steps:?}");
}

#[test]
fn stream_observed_work_sets_num_turns_on_zero_counter_failures() {
    for (outcome, expected_diagnostic) in [
        ("terminated", "terminated: terminated by signal"),
        ("price_limit", "price_limit: price ceiling reached"),
    ] {
        for (kind, role, expected_steps) in [
            ("effect", None, &[Step::TurnStarted, Step::SeatTurn][..]),
            ("message", Some("assistant"), &[Step::TurnStarted][..]),
        ] {
            let (case, bin) = prepared(|export| {
                let error = if outcome == "terminated" {
                    Value::Null
                } else {
                    json!({"message": "price ceiling reached"})
                };
                zero_work(export, outcome, error);
                if outcome == "terminated" {
                    export["stop_reason"] = json!("terminated by signal");
                }
            });
            case.write_stream(&row(kind, role, "__SESSION__", "ran"));
            let (invocation, steps) = drive_failed_turn(&case, &bin);
            assert_eq!(invocation.session_meta["num_turns"], 1, "{outcome}");
            assert_eq!(
                invocation.session_meta["step_name"], expected_diagnostic,
                "{outcome}"
            );
            assert_eq!(steps.as_slice(), expected_steps);
        }
    }
}

#[test]
fn cold_kept_aborted_cancel_without_stream_rows_publishes_nothing() {
    let fixture = KeptFixture::new();
    let mut export = valid_export();
    zero_work(&mut export, "aborted", Value::Null);
    export["stop_reason"] = json!("user aborted");
    write_template(&fixture.case, &export);
    fs::write(fixture.case.root.join("exit"), "4").unwrap();
    let (result, rows) = fixture.invoke_turn(&fixture.input, None, Some("3.2.7"));
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 4);
    assert!(invocation.refusal.is_none());
    assert_eq!(
        invocation.session_meta["step_name"],
        "aborted: user aborted"
    );
    assert!(invocation.session_meta.get("num_turns").is_none());
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn settle_turn_refuses_an_unread_stdout_even_with_a_valid_export_present() {
    let fixture = KeptFixture::new();
    let mut export = valid_export();
    zero_work(
        &mut export,
        "config_error",
        json!({"message": "bad config", "code": "429"}),
    );
    let turn = unread_turn();
    let fold = Fold::new(SESSION, None, &[]);
    let result = fixture.with_context(&fixture.input, None, fixture.case.bindings(), |ctx| {
        let plan = VibeDriver.plan_launch(ctx, false).unwrap();
        let mut export = export.clone();
        export["session_id"] = json!(plan.session_id);
        fs::write(plan.out_dir.join("export.json"), export.to_string()).unwrap();
        super::settle_turn(&plan, ctx, &fold, &turn, None, &mut |_| {})
    });
    let Err(error) = result else {
        panic!("an unread stdout must not settle a turn")
    };
    assert!(matches!(error, TurnError::Unread));
    assert_eq!(
        error.to_string(),
        "vibe stream could not be read to its end"
    );
}

#[test]
fn kept_rejoin_records_a_turn_id_before_its_effect_and_refuses_malformed_tail_replay() {
    let fixture = KeptFixture::new();
    let (session, kept_home) = fixture.cold_and_clear_result();
    let mut export = valid_export();
    export["steps"] = json!(1);
    write_template(&fixture.case, &export);
    fs::write(
        fixture.case.root.join("stream.tpl"),
        format!(
            "{}\nnot json\n",
            row_turn("turn-2", "effect", None, "__SESSION__", "ran")
        ),
    )
    .unwrap();
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    let (result, rows, seat_marker) =
        fixture.with_context(&rejoin, Some(&session), fixture.case.bindings(), |ctx| {
            let plan = VibeDriver.plan_launch(ctx, false).unwrap();
            let mut rows = Vec::new();
            let mut seat_marker = None;
            let result = super::invoke(plan, ctx, Some("3.2.7".into()), &mut |emitted| {
                if emitted.step == Step::SeatTurn {
                    seat_marker = Some(kept_identity(&kept_home)["turn_ids"].clone());
                }
                rows.push((emitted.step, emitted.row.clone()));
            });
            (result, rows, seat_marker)
        });
    assert!(matches!(result, Err(TurnError::Row)));
    assert!(rows.iter().any(|(step, _)| *step == Step::SeatTurn));
    assert_eq!(
        seat_marker,
        Some(json!(["turn-1", "turn-2"])),
        "the marker must already hold the turn when SeatTurn is emitted"
    );
    fixture.retry_unconfirmed_rejoin(&rejoin, &session, &kept_home);
}

#[test]
fn kept_rejoin_records_an_observed_user_echo_before_unread_stdout() {
    let fixture = KeptFixture::new();
    let (session, kept_home) = fixture.cold_and_clear_result();
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    fixture.with_context(&rejoin, Some(&session), fixture.case.bindings(), |ctx| {
        let mut plan = VibeDriver.plan_launch(ctx, false).unwrap();
        let mut fold = Fold::new(&plan.session_id, plan.offered.as_deref(), &plan.seen_turns);
        let mut settled = Vec::new();
        fold.read_settled(
            row_turn(
                "turn-2",
                "message",
                Some("user"),
                &plan.session_id,
                "prompt",
            )
            .as_bytes(),
            &mut |_| {},
            &mut |turn_id| {
                settled.push(turn_id.to_owned());
                plan.record_turn_id(turn_id).map_err(TurnError::from)
            },
        )
        .unwrap();
        assert_eq!(settled, ["turn-2"]);
        assert!(!fold.started());
        assert!(!fold.confirmed());
        let turn = unread_turn();
        let result =
            super::settle_turn(&plan, ctx, &fold, &turn, Some("3.2.7".into()), &mut |_| {});
        assert!(matches!(result, Err(TurnError::Unread)));
    });
    fixture.retry_unconfirmed_rejoin(&rejoin, &session, &kept_home);
}

#[test]
fn kept_cold_turn_without_stream_rows_publishes_no_persistent_root() {
    let fixture = KeptFixture::new();
    let (cold, rows) = fixture.invoke(&fixture.input, None).unwrap();
    assert_eq!(cold.exit_code, 0);
    assert_eq!(cold.session_meta["transcript"]["kind"], "vibe-session");
    assert!(rows
        .iter()
        .all(|(step, row)| { *step != Step::HarnessStarted || row.get("root_session").is_none() }));
    let (_, kept_home) = fixture.cold_session(&cold);
    assert_eq!(kept_identity(&kept_home)["turn_ids"], json!([]));
}

#[test]
fn kept_turn_with_an_oversized_turn_id_fails_closed_without_a_root() {
    let fixture = KeptFixture::new();
    let huge = "t".repeat(65_536);
    fs::write(
        fixture.case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row_turn(&huge, "message", Some("assistant"), "__SESSION__", "big")
        ),
    )
    .unwrap();
    let (result, rows) = fixture.invoke_turn(&fixture.input, None, Some("3.2.7"));
    assert!(matches!(
        result,
        Err(TurnError::Launch(
            crate::drivers::vibe::launch::Error::Identity(_)
        ))
    ));
    assert!(rows.is_empty(), "{rows:?}");
}

#[test]
fn kept_rejoin_confirmed_failed_turn_publishes_the_resumed_launch_and_root() {
    let fixture = KeptFixture::new();
    let (session, rejoin) = fixture.confirmed_failed_turn();
    let (result, rows) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.7"));
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 3);
    assert_eq!(invocation.launch, LaunchTerminal::Resumed);
    assert!(invocation.refusal.is_none());
    assert_reported_usage(&invocation.session_meta);
    assert!(invocation.session_meta["step_name"]
        .as_str()
        .unwrap()
        .starts_with("price_limit"));
    let launch = fixture.launch_row(&rows);
    assert_eq!(launch["launch"], "resumed");
    assert_eq!(launch["root_session"]["kind"], "vibe-session");
    assert_eq!(launch["root_session"]["id"], session);
    assert!(rows.iter().any(|(step, _)| *step == Step::Transcript));
}

#[test]
fn cold_kept_failed_turn_after_fresh_work_publishes_the_confirmed_session() {
    let fixture = KeptFixture::new();
    let mut export = valid_export();
    export["outcome"] = json!("price_limit");
    export["error"] = json!({"message": "price ceiling reached"});
    write_template(&fixture.case, &export);
    fs::write(fixture.case.root.join("exit"), "3").unwrap();
    fs::write(
        fixture.case.root.join("stream.tpl"),
        format!(
            "{}\n",
            row_turn(
                "turn-1",
                "message",
                Some("assistant"),
                "__SESSION__",
                "partial"
            )
        ),
    )
    .unwrap();
    let (result, rows) = fixture.invoke_turn(&fixture.input, None, Some("3.2.7"));
    let invocation = result.unwrap();
    assert_eq!(invocation.exit_code, 3);
    assert!(invocation.refusal.is_none());
    assert!(invocation.failure_diagnostic.starts_with("price_limit"));
    assert_eq!(invocation.session_meta["num_turns"], 1);
    let (session, kept_home) = fixture.cold_session(&invocation);
    fixture.assert_cold_root(&rows, &session);
    assert!(rows.iter().any(|(step, _)| *step == Step::Transcript));
    assert!(Path::new(&kept_home).is_dir());
}

#[test]
fn kept_rejoin_confirmed_failed_turn_refuses_a_masked_address() {
    let fixture = KeptFixture::new();
    let (session, rejoin) = fixture.confirmed_failed_turn();
    let result = fixture.invoke_bound(&rejoin, Some(&session), hidden_bindings(&fixture.root));
    assert!(
        matches!(result, Err(DriverError::MaskedVibe(ref words)) if words.contains("masked by a bound secret"))
    );
}

#[test]
fn a_probe_start_to_vibe_is_refused_before_it_launches() {
    let (case, bin) = prepared(|_| {});
    let mut env = case.env();
    env.set("BROKKR_VIBE_BIN", &bin);
    let mut input = case.input();
    input["role_path"] = json!("/dev/null");
    let start = json!({
        "effect_id": "effect",
        "attempt_id": "attempt",
        "probe": true,
        "input": input,
    });
    let mut messages = Vec::new();
    crate::adapters::start::run_seat_unread(
        AdapterKind::Vibe,
        &strings(&["--model", MODEL, "--thinking", "low"]),
        &start,
        None,
        &mut |body| messages.push(body),
    );
    assert!(
        !messages
            .iter()
            .any(|body| matches!(body, crate::Body::Accepted { .. })),
        "{messages:?}"
    );
    match messages.as_slice() {
        [crate::Body::Result {
            status: crate::ResultStatus::Failed,
            error: Some(error),
            ..
        }] => assert_eq!(
            error,
            "seat refused to start: this driver does not advertise the one-turn probe"
        ),
        other => panic!("a probe start is refused determinately: {other:?}"),
    }
    assert!(!case.root.join("seen-model").exists());
}

#[test]
fn fold_and_export_accept_live_vibe_327_wire_shape() {
    let stream = [
        json!({
            "id": "message-1", "sessionId": SESSION, "turnId": "turn-1",
            "createdAt": 1, "updatedAt": 1, "generationStatus": "completed",
            "type": "message", "role": "user", "source": "turn_start",
            "content": [{"type": "text", "text": "Reply OK"}]
        })
        .to_string(),
        json!({
            "id": "reasoning-1", "sessionId": SESSION, "turnId": "turn-1",
            "type": "reasoning", "text": "thinking", "summary": [],
            "outcome": {"type": "committed"}
        })
        .to_string(),
        json!({
            "id": "effect-1", "sessionId": SESSION, "turnId": "turn-1",
            "type": "effect", "toolCallId": "call-1", "title": "read",
            "state": "completed", "detail": {}
        })
        .to_string(),
        json!({
            "id": "assistant-1", "sessionId": SESSION, "turnId": "turn-1",
            "type": "message", "role": "assistant", "source": "harness",
            "content": [{"type": "text", "text": "OK"}, {"type": "text", "text": "!"}]
        })
        .to_string(),
    ];
    let refs: Vec<&str> = stream.iter().map(String::as_str).collect();
    let (result, steps) = fold_rows(&refs);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(steps, [Step::TurnStarted, Step::SeatTurn]);
    let mut fold = Fold::new(SESSION, None, &[]);
    for line in &refs {
        fold.read(line.as_bytes(), &mut |_| {}).unwrap();
    }
    assert_eq!(fold.answer(), "OK!");

    let live_export = json!({
        "schema_version": 1,
        "vibe_version": crate::drivers::vibe::VERSION,
        "session_id": SESSION,
        "outcome": "finished",
        "steps": 2,
        "stop_reason": null,
        "error": null,
        "exit_code": 0,
        "journal_dir": "session",
        "started_at": "2026-12-22T17:14:42Z",
        "ended_at": "2026-12-22T17:14:48Z",
        "limits": {"max_turns": null},
        "config": {"active_model": "mistral-5-0-flash", "theme": "flexoki"},
        "usage": {
            "input_tokens": 17570,
            "output_tokens": 82,
            "cached_input_tokens": 10752,
            "total_tokens": 17652
        },
        "cost_usd": 0.0
    });
    let parsed = export_from(&live_export).unwrap();
    assert!(parsed.warnings.is_empty());
    assert_eq!(parsed.config.active_model, "mistral-5-0-flash");

    let mut with_structured_warnings = live_export.clone();
    with_structured_warnings["warnings"] = json!([
        {"message": "skill could not be loaded", "source": "skill.md"},
        "plain warning"
    ]);
    with_structured_warnings["cost_usd"] = json!(null);
    with_structured_warnings["steps"] = json!(null);
    with_structured_warnings["usage"] = json!(null);
    let parsed_warnings = export_from(&with_structured_warnings).unwrap();
    assert_eq!(
        parsed_warnings.warnings,
        ["skill could not be loaded", "plain warning"]
    );
    assert_eq!(parsed_warnings.cost_usd, 0.0);
    assert_eq!(parsed_warnings.steps, 0);
    assert_eq!(parsed_warnings.usage.total_tokens, 0);
}
