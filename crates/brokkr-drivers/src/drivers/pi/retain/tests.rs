use serde_json::json;

use super::*;
use crate::adapters::step::Step;
use crate::adapters::tests::binding;
use crate::adapters::LaunchTerminal;

#[test]
fn pi_settled_publish_emits_the_exact_checked_row_for_cold_and_resumed_turns() {
    let dir = tempfile::tempdir().unwrap();
    let id = "7f3c2a10-0000-4000-8000-00000000e099";
    let cwd = dir.path().to_str().unwrap();
    let header_value = json!({
        "id": id,
        "timestamp": "2026-12-10T12:56:52.241Z",
        "cwd": cwd,
        "version": 3,
    });
    let header: Header = serde_json::from_value(header_value).unwrap();
    let line = json!({
        "type": "session",
        "id": id,
        "timestamp": "2026-12-10T12:56:52.241Z",
        "cwd": cwd,
        "version": 3,
    });
    std::fs::write(
        dir.path().join(format!("2026-12-10_{id}.jsonl")),
        format!("{line}\n"),
    )
    .unwrap();
    let session = Session::locate(dir.path(), &header).unwrap();
    let publication = Publication {
        boxed: false,
        transcript: true,
        version: Some(super::super::VERSION.into()),
        refusal: None,
    };

    for (offered, expected_launch, expected_terminal) in [
        (None, "cold", LaunchTerminal::Cold),
        (Some(id), "resumed", LaunchTerminal::Resumed),
        (
            Some("7f3c2a10-0000-4000-8000-00000000e000"),
            "cold",
            LaunchTerminal::Mismatch,
        ),
    ] {
        let ready = publication.prepared(&session, offered, &[]).unwrap();
        let checked_transcript = (ready.transcript_row.step, ready.transcript_row.row.clone());
        let checked_launch = (ready.launch.step, ready.launch.row.clone());
        let mut emitted = Vec::new();
        let published = ready.send(None, &mut |row| emitted.push((row.step, row.row.clone())));
        assert_eq!(emitted, vec![checked_transcript, checked_launch.clone()]);
        assert_eq!(checked_launch.0, Step::HarnessStarted);
        assert_eq!(checked_launch.1["launch"], expected_launch);
        assert_eq!(checked_launch.1["root_session"]["id"], id);
        assert_eq!(published.hold.terminal(), expected_terminal);

        let masked = publication.prepared(&session, offered, &[binding("LAUNCH", expected_launch)]);
        assert!(matches!(masked, Err(LaunchError::MaskedAddress)));
    }
}
