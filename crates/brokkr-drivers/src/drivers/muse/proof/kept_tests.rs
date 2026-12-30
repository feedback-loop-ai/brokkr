use super::super::tests::{
    first_export, first_export_from, recording, LIVE_SESSION, PIN, UPDATED_SESSION,
};
use super::*;
use serde_json::json;
use std::io::Cursor;

fn export(doc: &Value, pin: &str, prior: Option<&Receipt>) -> Result<SessionLog, Error> {
    let session = doc["sessions"][0]["session_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    verify_turn_export(&mut Cursor::new(doc.to_string()), session, pin, 1, prior)
}

fn receipt(doc: &Value, pin: &str, prior: Option<&Receipt>) -> Receipt {
    let log = export(doc, pin, prior).unwrap();
    let session = doc["sessions"][0]["session_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    Receipt::new(
        "log".into(),
        "/work".into(),
        pin.into(),
        b"old",
        log,
        prior,
        session,
    )
    .unwrap()
}

fn first_two_turns() -> (Receipt, Value) {
    let cold = receipt(&first_export(), PIN, None);
    let mut warm: Value = serde_json::from_str(&recording("live-l2-export.json")).unwrap();
    let events = warm["events"].as_array_mut().unwrap();
    let end = events
        .iter()
        .position(|event| event["envelope"]["sequence"] == 104)
        .unwrap();
    events.truncate(end + 1);
    (cold, warm)
}

#[test]
fn muse_export_refuses_copied_context_and_foreign_roots() {
    let (cold, warm) = first_two_turns();
    for (field, value) in [
        ("is_copied_context", json!(true)),
        ("root_session_id", json!(UPDATED_SESSION)),
        ("is_copied_context", Value::Null),
        ("root_session_id", json!("bad")),
    ] {
        let mut edited = warm.clone();
        edited["sessions"][0][field] = value;
        assert!(
            matches!(export(&edited, PIN, Some(&cold)), Err(Error::Export)),
            "{field}"
        );
        edited["sessions"][0].as_object_mut().unwrap().remove(field);
        assert!(matches!(
            export(&edited, PIN, Some(&cold)),
            Err(Error::Export)
        ));
    }
}

#[test]
fn muse_untrusted_startup_rejects_mixed_commands_and_foreign_status() {
    let cold = first_export_from("cap-si2-hostile-repo-untrusted-l2-export.json");
    for (sequence, path, value) in [
        (14, "/event/task_kind", "model.meta.response"),
        (22, "/event/message", "MCP startup succeeded"),
        (26, "/record/command/kind", "session_start"),
    ] {
        let mut edited = cold.clone();
        let event = edited["events"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|event| event["envelope"]["sequence"] == sequence)
            .unwrap();
        *event["envelope"]["payload"].pointer_mut(path).unwrap() = json!(value);
        assert!(
            matches!(export(&edited, PIN, None), Err(Error::Export)),
            "{sequence}"
        );
    }
}

#[test]
fn muse_resume_must_precede_work_and_terminal_in_both_sources() {
    let (cold, warm) = first_two_turns();
    for after in [80, 94, 102] {
        let mut edited = warm.clone();
        let events = edited["events"].as_array_mut().unwrap();
        let resume = resume_index(events);
        let row = events.remove(resume);
        let work = events
            .iter()
            .position(|event| event["envelope"]["sequence"] == after)
            .unwrap();
        events.insert(work + 1, row);
        assert!(matches!(warm_log(events, &cold), Err(Error::SessionLog)));
        assert!(
            matches!(export(&edited, PIN, Some(&cold)), Err(Error::Export)),
            "after {after}"
        );
    }
}

fn resume_index(events: &[Value]) -> usize {
    events
        .iter()
        .position(|event| event["envelope"]["payload_type"] == "session.resumed")
        .unwrap()
}

fn warm_log(events: &[Value], cold: &Receipt) -> Result<SessionLog, Error> {
    let log: String = events
        .iter()
        .skip_while(|event| event["envelope"]["sequence"] != 55)
        .map(|event| format!("{}\n", event["envelope"]))
        .collect();
    read_turn_log(
        &mut log.as_bytes(),
        LIVE_SESSION.parse().unwrap(),
        PIN,
        Some(cold),
    )
}

#[test]
fn muse_resume_sequence_must_precede_each_work_record_and_terminal() {
    let (cold, warm) = first_two_turns();
    for sequence in [62, 104, -1] {
        let mut edited = warm.clone();
        let events = edited["events"].as_array_mut().unwrap();
        let index = resume_index(events);
        events[index]["envelope"]["sequence"] = json!(sequence);
        assert!(
            matches!(warm_log(events, &cold), Err(Error::SessionLog)),
            "{sequence}"
        );
        assert!(
            matches!(export(&edited, PIN, Some(&cold)), Err(Error::Export)),
            "{sequence}"
        );
    }
    for (record, sequence) in [(102, 61), (80, 60), (80, -1)] {
        let mut edited = warm.clone();
        let event = edited["events"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|event| event["envelope"]["sequence"] == record)
            .unwrap();
        event["envelope"]["sequence"] = json!(sequence);
        assert!(matches!(
            export(&edited, PIN, Some(&cold)),
            Err(Error::Export)
        ));
    }
}

#[test]
fn muse_export_gap_cannot_precede_resume_without_a_log_marker() {
    let (cold, mut warm) = first_two_turns();
    let capture: Value =
        serde_json::from_str(&recording("seat-hook-gate-updated.export.json")).unwrap();
    let mut gap = capture["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["kind"] == "gap")
        .unwrap()
        .clone();
    gap["stream"]["id"] = json!(LIVE_SESSION);
    warm["sessions"][0]["saw_history_gap"] = json!(true);
    warm["diagnostics"]["gaps"] = json!(1);
    warm["diagnostics"]["omitted_live_only"] = json!(1);
    let events = warm["events"].as_array_mut().unwrap();
    let index = resume_index(events);
    let log = warm_log(events, &cold).unwrap();
    let marker = json!({
        "retained_marker": gap["marker"],
        "schema_version": 1,
        "stream": gap["stream"],
        "position": {"id": events[index]["envelope"]["id"], "sequence": 62},
        "omitted_record": gap["omitted_record"]
    });
    let mut marked = events.clone();
    marked.insert(index + 1, json!({"envelope": marker}));
    let marked_log = warm_log(&marked, &cold).unwrap();
    marked[index + 1]["envelope"]["position"]["sequence"] = json!(61);
    assert!(matches!(warm_log(&marked, &cold), Err(Error::SessionLog)));
    events.insert(index + 1, gap);
    let exported = export(&warm, PIN, Some(&cold)).unwrap();
    assert!(marked_log.matches_export(&exported));
    assert!(!log.matches_export(&exported));

    let events = warm["events"].as_array_mut().unwrap();
    events.swap(index, index + 1);
    assert!(matches!(
        export(&warm, PIN, Some(&cold)),
        Err(Error::Export)
    ));
}

const EMBER: &str = "muse-ember-1.1";

fn changed_pin() -> (Receipt, Value) {
    let cold = receipt(&first_export(), PIN, None);
    let mut second: Value = serde_json::from_str(&recording("live-l2-export.json")).unwrap();
    let events = second["events"].as_array_mut().unwrap();
    // Use the recorded model switch as the second visit, binding it to
    // the first terminal instead of the intervening same-model visit.
    let start = events
        .iter()
        .position(|event| event["envelope"]["sequence"] == 55)
        .unwrap();
    let end = events
        .iter()
        .position(|event| event["envelope"]["sequence"] == 105)
        .unwrap();
    events.drain(start..end);
    let terminal = events
        .iter()
        .find(|event| event["envelope"]["sequence"] == 52)
        .unwrap();
    let terminal_id = terminal["envelope"]["id"].clone();
    let resume = events
        .iter_mut()
        .find(|event| event["envelope"]["payload_type"] == "session.resumed")
        .unwrap();
    let record = &mut resume["envelope"]["payload"]["record"];
    record["prior_turn_count"] = json!(1);
    record["resumed_from_record_id"] = terminal_id;
    record["resumed_from_sequence"] = json!(52);
    let prior = receipt(&second, EMBER, Some(&cold));
    let saved = serde_json::to_value(prior).unwrap();
    assert_eq!(saved["creation_model"], PIN);
    assert_eq!(saved["model"], EMBER);
    (serde_json::from_value(saved).unwrap(), second)
}

#[test]
fn muse_creation_model_survives_repeated_and_changed_pins() {
    let (prior, second) = changed_pin();
    let events = second["events"].as_array().unwrap();
    for pin in [EMBER, "muse-wonder-1.0"] {
        for sequence in [107, 108] {
            let row = events
                .iter()
                .find(|event| event["envelope"]["sequence"] == sequence)
                .unwrap();
            history::verify_models(row, pin, Some(&prior)).unwrap();
            let wrong: Value = serde_json::from_str(&row.to_string().replace(PIN, EMBER)).unwrap();
            assert!(matches!(history::verify_models(&wrong, pin, Some(&prior)),
                Err(Error::Model { expected, served }) if expected == PIN && served == EMBER));
        }
    }
}

#[test]
fn muse_third_pin_checks_the_immediately_previous_model() {
    let (prior, second) = changed_pin();
    let wonder = "muse-wonder-1.0";
    let mut row = second["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["envelope"]["payload_type"] == "runtime.model_reconfigure.completed")
        .unwrap()
        .clone();
    let record = &mut row["envelope"]["payload"]["record"];
    let spark = record["previous"].clone();
    record["previous"] = record["effective"].clone();
    record["effective"]["model_id"] = json!(wonder);
    record["effective"]["display_label"] = json!(wonder);
    history::verify_models(&row, wonder, Some(&prior)).unwrap();
    row["envelope"]["payload"]["record"]["previous"] = spark;
    assert!(matches!(
        history::verify_models(&row, wonder, Some(&prior)),
        Err(Error::Model { expected, served }) if expected == EMBER && served == PIN
    ));
}

#[test]
fn muse_receipt_bounds_the_read_even_if_the_file_grows() {
    let cold = receipt(&first_export(), PIN, None);
    let mut bytes = serde_json::to_vec(&cold).unwrap();
    let mut reader = Cursor::new(&bytes);
    assert!(
        matches!(Receipt::read(&mut reader, 65537), Err(error) if error.kind() == std::io::ErrorKind::Other)
    );
    assert_eq!(reader.position(), 0);

    bytes.resize(65538, b' ');
    let mut reader = Cursor::new(&bytes);
    assert!(
        matches!(Receipt::read(&mut reader, 65536), Err(error) if error.kind() == std::io::ErrorKind::Other)
    );
    assert_eq!(reader.position(), 65537);
}

#[test]
fn muse_oversized_log_is_refused_before_any_read() {
    use std::io::Seek;
    let cold = receipt(&first_export(), PIN, None);
    let mut file = tempfile::tempfile().unwrap();
    file.set_len(4 * 1024 * 1024 * 1024).unwrap();
    assert!(!cold.matches_file("other", &mut file).unwrap());
    assert!(!cold.matches_file("log", &mut file).unwrap());
    assert_eq!(file.stream_position().unwrap(), 0);
    file.set_len(3).unwrap();
    file.seek(std::io::SeekFrom::Start(1)).unwrap();
    assert!(!cold.matches_file("log", &mut file).unwrap());
    assert_eq!(file.stream_position().unwrap(), 3);
}

#[test]
fn muse_export_binds_each_provider_resume_and_counts_only_new_steps() {
    let (cold, warm) = first_two_turns();
    let resumed = receipt(&warm, PIN, Some(&cold));
    let full: Value = serde_json::from_str(&recording("live-l2-export.json")).unwrap();
    let old_model = "muse-ember-1.1";
    let metadata = json!({"payload_type":"runtime.command_intake.received","payload":{"record":{"command":{"kind":"turn.submit"}}}});
    history::verify_models(&metadata, old_model, Some(&resumed)).unwrap();
    let mut stale = metadata;
    stale["payload"]["record"]["command"]["model_id"] = json!(PIN);
    assert!(matches!(
        history::verify_models(&stale, old_model, Some(&resumed)),
        Err(Error::Model { .. })
    ));
    let changed = receipt(&full, "muse-ember-1.1", Some(&resumed));
    assert_eq!(changed.suffix("log", b"oldnew").unwrap(), b"new");
    assert!(matches!(
        changed.suffix("log", b"badnew"),
        Err(Error::Continuity)
    ));
    let mut edited = warm.clone();
    edited["events"][0]["kind"] = Value::Null;
    assert!(matches!(
        export(&edited, PIN, Some(&cold)),
        Err(Error::Continuity)
    ));
    verify_resume_refusals(&warm, &cold);
    assert!(matches!(
        changed.suffix("other", b"oldnew"),
        Err(Error::Continuity)
    ));
    assert!(matches!(changed.suffix("log", b""), Err(Error::Continuity)));
    assert!(!changed.matches("log", b"oldnew"));
    assert!(matches!(
        export(&first_export(), PIN, Some(&resumed)),
        Err(Error::Continuity)
    ));
}

fn verify_resume_refusals(warm: &Value, cold: &Receipt) {
    let id = LIVE_SESSION.parse().unwrap();
    let mut wrong = warm.clone();
    let events = wrong["events"].as_array_mut().unwrap();
    let index = resume_index(events);
    let refuse = |doc: &Value| {
        let log = export(doc, PIN, Some(cold)).unwrap();
        assert!(matches!(
            Receipt::new(
                "log".into(),
                "/work".into(),
                PIN.into(),
                b"old",
                log,
                Some(cold),
                id
            ),
            Err(Error::Continuity)
        ));
    };
    for (field, value) in [
        ("prior_turn_count", json!(0)),
        ("resumed_from_record_id", json!("wrong")),
        ("resumed_from_sequence", json!(1)),
        ("session_id", json!(UPDATED_SESSION)),
        ("schema_version", json!(2)),
    ] {
        let mut edited = warm.clone();
        edited["events"][index]["envelope"]["payload"]["record"][field] = value;
        refuse(&edited);
    }
    events.push(events[index].clone());
    let mut malformed = warm.clone();
    malformed["events"][index]["envelope"]["payload"]["record"]["session_id"] = json!("bad");
    assert!(matches!(
        export(&malformed, PIN, Some(cold)),
        Err(Error::Export)
    ));
    assert!(matches!(
        export(&wrong, PIN, Some(cold)),
        Err(Error::Export)
    ));
    for sequence in [51, 52] {
        let mut replayed = warm.clone();
        replayed["events"][index]["envelope"]["sequence"] = json!(sequence);
        refuse(&replayed);
    }
    let mut duplicate = warm.clone();
    let events = duplicate["events"].as_array_mut().unwrap();
    let terminal = events
        .iter()
        .find(|event| event["envelope"]["sequence"] == 102)
        .unwrap()
        .clone();
    events.push(terminal);
    assert!(matches!(
        export(&duplicate, PIN, Some(cold)),
        Err(Error::Export)
    ));
}
