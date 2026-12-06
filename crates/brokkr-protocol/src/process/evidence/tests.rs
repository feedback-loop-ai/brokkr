//! Content-free evidence (#433): each byte's class, the text of each
//! class and of each JSON error kind, pinned once.

use super::*;

#[test]
fn evidence_names_the_length_the_first_byte_class_and_a_digest_prefix() {
    assert_eq!(
        Evidence::of(b"not json\n").to_string(),
        "9 bytes (first byte: letter; sha256: 3c48773b404d8500)"
    );
    assert_eq!(
        Evidence::of(b"").to_string(),
        "0 bytes (first byte: none; sha256: e3b0c44298fc1c14)"
    );
}

#[test]
fn every_byte_has_the_class_its_ascii_predicates_give_it() {
    for byte in 0..=u8::MAX {
        let expected = if byte.is_ascii_alphabetic() {
            "letter"
        } else if byte.is_ascii_digit() {
            "digit"
        } else if byte.is_ascii_punctuation() {
            "punctuation"
        } else if byte.is_ascii_whitespace() {
            "whitespace"
        } else if byte.is_ascii_control() {
            "control"
        } else {
            "non-ASCII"
        };
        assert_eq!(
            FirstByte::of(byte).to_string(),
            expected,
            "byte {byte:#04x}"
        );
    }
}

/// Each JSON error kind is named, with its place, and the line only as
/// evidence; a read error, which a string never meets, included.
#[test]
fn an_unreadable_line_names_the_error_kind_and_place_and_no_content() {
    let read = serde_json::Error::io(std::io::Error::other("injected"));
    for (line, error, expected) in [
        ("{\n", None, "end-of-input error at line 2 column 0 of 2 bytes (first byte: punctuation; sha256: a6fb08fda1acb957)"),
        ("{\"proto\":\"forge-driver/v1\"}\n", None, "data error at line 1 column 27 of 28 bytes (first byte: punctuation; sha256: be653b846244c6ec)"),
        ("not json\n", None, "syntax error at line 1 column 2 of 9 bytes (first byte: letter; sha256: 3c48773b404d8500)"),
        ("x", Some(read), "read error at line 0 column 0 of 1 bytes (first byte: letter; sha256: 2d711642b726b044)"),
    ] {
        let error =
            error.unwrap_or_else(|| serde_json::from_str::<crate::Message>(line).unwrap_err());
        assert_eq!(
            unreadable(&error, line),
            format!("unreadable driver message: a JSON {expected}")
        );
    }
}

/// Each message is named by the `type` tag serde writes for it on the
/// wire, and by nothing of its fields.
#[test]
fn a_message_is_named_by_its_wire_type_alone() {
    use crate::{Body, Message, ResultStatus};
    let (effect_id, attempt_id) = (String::from("effect"), String::from("attempt"));
    let bodies = [
        Body::Hello {
            engine_version: "0".into(),
        },
        Body::Start {
            probe: None,
            effect_id: effect_id.clone(),
            attempt_id: attempt_id.clone(),
            seat: "seat".into(),
            input: serde_json::json!({}),
            idempotency_key: None,
        },
        Body::Resume {
            effect_id: effect_id.clone(),
            attempt_id: attempt_id.clone(),
            session_ref: "session".into(),
            idempotency_key: None,
        },
        Body::Cancel {
            effect_id: effect_id.clone(),
        },
        Body::Shutdown,
        Body::Capabilities {
            probe: None,
            driver: "driver".into(),
            version: "1".into(),
            supports: Vec::new(),
        },
        Body::Accepted {
            effect_id: effect_id.clone(),
            attempt_id: attempt_id.clone(),
            session_ref: None,
            idempotency_key: None,
        },
        Body::Checkpoint {
            effect_id: effect_id.clone(),
            attempt_id: attempt_id.clone(),
            data: serde_json::json!({}),
        },
        Body::Result {
            refusal: None,
            effect_id: effect_id.clone(),
            attempt_id,
            status: ResultStatus::Failed,
            result: None,
            error: None,
        },
        Body::Cancelled { effect_id },
    ];
    for body in bodies {
        let wire = serde_json::to_value(Message::new(body.clone())).unwrap();
        assert_eq!(
            of_type(&body),
            format!("message of type `{}`", wire["type"].as_str().unwrap())
        );
    }
    assert_eq!(of_type(&Body::Shutdown), "message of type `shutdown`");
}

/// A field the driver chose is named by its wire name and its bytes as
/// evidence, beside the value the engine wants (#667).
#[test]
fn a_mismatched_field_is_named_by_its_evidence_beside_the_wanted_value() {
    assert_eq!(
        mismatch("driver spoke another protocol", "proto", "not json\n", "v1"),
        "driver spoke another protocol: its `proto` field held 9 bytes \
         (first byte: letter; sha256: 3c48773b404d8500), want 'v1'"
    );
}

/// A driver's stderr is named in a reason by its evidence and no byte of
/// its content, an empty one in fixed words (#1199).
#[test]
fn a_reason_names_the_driver_stderr_by_evidence_alone() {
    let stderr = DriverStderr::of("bad UNBOUND-SENTINEL-1199\n");
    assert_eq!(
        stderr.named("agent CLI exited 3"),
        "agent CLI exited 3; driver stderr: 26 bytes \
         (first byte: letter; sha256: 64fce7ef828f2eb8)"
    );
    assert_eq!(
        DriverStderr::of("").named("agent CLI exited 3"),
        "agent CLI exited 3; driver stderr: empty"
    );
}

/// The tail the engine's stderr is told: its last 2000 characters, each
/// line under the attempt id, cut on a character, nothing for nothing.
#[test]
fn the_told_tail_is_the_last_characters_each_line_under_the_attempt() {
    let told = |stderr: &str| {
        let mut out = Vec::new();
        DriverStderr::of(stderr).tell("attempt-1", &mut out);
        String::from_utf8(out).unwrap()
    };
    assert_eq!(
        told("one\ntwo\n"),
        "attempt-1: driver stderr: one\nattempt-1: driver stderr: two\n"
    );
    let long = ["dropped\n", &"é".repeat(2000)].concat();
    assert_eq!(
        told(&long),
        ["attempt-1: driver stderr: ", &"é".repeat(2000), "\n"].concat()
    );
    assert_eq!(told(""), "", "nothing is told of nothing");
}

/// A tell to a writer that refuses every byte drops each refusal: it
/// neither panics nor stops short of the next line (#1199).
#[test]
fn a_tell_to_a_failing_writer_drops_the_refusal() {
    /// Keeps what it was offered and takes none of it.
    struct Closed(Vec<String>);
    impl std::io::Write for Closed {
        fn write(&mut self, offered: &[u8]) -> std::io::Result<usize> {
            self.0.push(String::from_utf8_lossy(offered).into_owned());
            Err(std::io::Error::other("closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("closed"))
        }
    }
    let mut closed = Closed(Vec::new());
    DriverStderr::of("one\ntwo\n").tell("attempt-1", &mut closed);
    let offered = closed.0.iter().filter(|said| said.starts_with("attempt-1"));
    assert_eq!(
        offered.count(),
        2,
        "each line was offered, its refusal dropped"
    );
}
