//! A `resume` to a driver whose `supports` declares no receipt poisons the
//! exchange, so its start launches nothing (#1190; decision 0030), and a
//! start is read once or refused by name (#346).

use std::path::Path;

use serde_json::{json, Value};

use brokkr_protocol::seat_input::SiteInput;

use super::super::probe::ProbeRequest;
use super::super::{AdapterKind, OfferState, StartRefusal};
use super::{hello_and_start, reoffered, serve_io, SeatStart, Unread, Unstarted};
use crate::{env_guard::EnvGuard, Body, Message, ResultStatus};

const HANDLE: &str = "session-1190";

/// The kinds whose `supports` declares receipt, or the kinds that declare none.
fn declaring(receipt: bool) -> Vec<AdapterKind> {
    let kinds = AdapterKind::ALL.iter().copied();
    kinds
        .filter(|kind| super::super::supports(*kind).is_empty() != receipt)
        .collect()
}

/// What `kind`'s driver answers to `hello`, a `resume` correlated to the
/// start when `offered`, then the start of `input`.
fn answers(kind: AdapterKind, extra: &[String], input: Value, offered: bool) -> Vec<Message> {
    let (hello, start) = hello_and_start(input);
    let offer = Message::new(Body::Resume {
        effect_id: "effect".into(),
        attempt_id: "attempt".into(),
        session_ref: HANDLE.into(),
        idempotency_key: None,
    });
    let mut wire = vec![hello];
    wire.extend(offered.then(|| serde_json::to_string(&offer).unwrap()));
    wire.push(start);
    let mut output = Vec::new();
    serve_io(kind, extra, wire.join("\n").as_bytes(), &mut output).unwrap();
    let output = String::from_utf8(output).unwrap();
    output
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// An exec start in `dir` whose command leaves `dir/spawned` behind.
fn exec_start(dir: &Path) -> (Vec<String>, Value) {
    let role = dir.join("role.md");
    std::fs::write(&role, "role").unwrap();
    let command = format!("touch '{}'", dir.join("spawned").display());
    let input = json!({
        "dialect_exec": {"failure_result": "ambiguous", "success_result": "clear"},
        "result_path": dir.join("out.json"),
        "workdir": dir,
        "role_path": role,
    });
    (vec!["sh".into(), "-c".into(), command], input)
}

#[test]
fn a_resume_to_a_driver_that_declares_no_receipt_launches_nothing() {
    let _env = EnvGuard::lock();
    let silent = declaring(false);
    assert_eq!(silent, [AdapterKind::Exec]);
    let refusal = "resume exchange refused: resume offered to a driver that declares no resume";
    // Each kind's (whether it answered capabilities then one failed result,
    // that result's error, whether its command spawned), all compared at once.
    let seen: Vec<_> = silent
        .iter()
        .map(|&kind| {
            let dir = tempfile::tempdir().unwrap();
            let (extra, input) = if kind == AdapterKind::Exec {
                exec_start(dir.path())
            } else {
                (Vec::new(), json!({}))
            };
            let answers = answers(kind, &extra, input, true);
            let shaped = matches!(
                answers.as_slice(),
                [
                    Message {
                        body: Body::Capabilities { .. },
                        ..
                    },
                    Message {
                        body: Body::Result {
                            status: ResultStatus::Failed,
                            result: None,
                            ..
                        },
                        ..
                    },
                ]
            );
            let error = match answers.last().map(|answer| &answer.body) {
                Some(Body::Result { error, .. }) => error.clone(),
                _ => None,
            };
            (kind, shaped, error, dir.path().join("spawned").exists())
        })
        .collect();
    let refused = silent
        .iter()
        .map(|&kind| (kind, true, Some(refusal.to_string()), false));
    assert_eq!(seen, refused.collect::<Vec<_>>());
}

#[test]
fn the_same_exec_start_with_no_resume_spawns_its_command() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let (extra, input) = exec_start(dir.path());
    answers(AdapterKind::Exec, &extra, input, false);
    assert!(dir.path().join("spawned").exists());
}

#[test]
fn a_driver_that_declares_receipt_holds_a_well_formed_offer() {
    let receivers = declaring(true);
    let expected = [
        AdapterKind::Claude,
        AdapterKind::Lanetally,
        AdapterKind::Codex,
        AdapterKind::Dsh,
        AdapterKind::Qoder,
        AdapterKind::Opencode,
        AdapterKind::Agy,
        AdapterKind::Pi,
        AdapterKind::Grok,
        AdapterKind::Muse,
        AdapterKind::Vibe,
    ];
    assert_eq!(receivers, expected);
    for kind in receivers {
        let correlation = ("effect".to_string(), "attempt".to_string());
        let held = reoffered(kind, &OfferState::None, true, correlation, Some(HANDLE));
        assert!(
            matches!(&held, OfferState::Pending(offer)
                if offer.effect_id == "effect" && offer.attempt_id == "attempt"
                    && offer.handle == HANDLE),
            "{kind:?} did not hold the offer"
        );
    }
}

/// #346: a start is read once into its typed correlation, probe marker,
/// echo key and site input, an absent input reading as an empty one.
#[test]
fn a_start_is_read_once_into_its_typed_fields() {
    let start = json!({"effect_id": "fx", "attempt_id": "a1", "idempotency_key": "k",
        "input": {"workdir": "/w", "result_path": "/r.json", "role_path": "role.md"}});
    let Ok(read) = SeatStart::read(&start) else {
        panic!("a well-formed start is read")
    };
    let typed = (
        read.effect_id.as_str(),
        read.attempt_id.as_str(),
        read.probe,
    );
    assert_eq!(typed, ("fx", "a1", false));
    assert_eq!(read.idempotency_key.as_deref(), Some("k"));
    let site = SiteInput {
        workdir: Some("/w".into()),
        result_path: Some("/r.json".into()),
        scratch_dir: None,
    };
    assert_eq!((read.site, read.input), (site, start["input"].clone()));
    let Ok(bare) = SeatStart::read(&json!({"effect_id": "fx", "attempt_id": "a1"})) else {
        panic!("a start with no input is read")
    };
    assert_eq!((bare.site, bare.input), (SiteInput::default(), json!({})));
}

/// #346: a start that names no correlation, a malformed probe marker, a
/// correlation that is not text, or an input whose typed fields are not
/// text launches nothing, refused by name under the ids it did name.
#[test]
fn a_start_that_cannot_be_read_is_refused_by_name() {
    let unstarted = |effect_id: &str, attempt_id: &str, refusal: Unread| Unstarted {
        effect_id: effect_id.into(),
        attempt_id: attempt_id.into(),
        refusal,
    };
    let cases = [
        (
            json!({"effect_id": 7, "attempt_id": "a1"}),
            unstarted("", "", StartRefusal::Malformed("start").into()),
        ),
        (
            json!({"effect_id": "", "attempt_id": "a1"}),
            unstarted(
                "",
                "a1",
                StartRefusal::MissingCorrelation("effect_id").into(),
            ),
        ),
        (
            json!({"effect_id": "fx", "probe": false}),
            unstarted("fx", "", ProbeRequest::Malformed.into()),
        ),
        (
            json!({"effect_id": "fx", "attempt_id": "a1", "input": {"result_path": 7}}),
            unstarted("fx", "a1", StartRefusal::Malformed("input").into()),
        ),
    ];
    for (start, refused) in cases {
        let Err(unread) = SeatStart::read(&start) else {
            panic!("{start} is refused")
        };
        assert_eq!(unread, refused, "{start}");
    }
    // On the wire, the refusal is the start's one answer: no `accepted`.
    let failed = Message::new(Body::Result {
        refusal: None,
        effect_id: "effect".into(),
        attempt_id: "attempt".into(),
        status: ResultStatus::Failed,
        result: None,
        error: Some(
            "seat refused to start: its input is not the shape the driver protocol names".into(),
        ),
    });
    // Each message's own id is fresh, so the bodies are compared without it.
    let wire = |message: &Message| {
        let mut value = serde_json::to_value(message).unwrap();
        value.as_object_mut().unwrap().remove("msg_id");
        value
    };
    for kind in [AdapterKind::Exec, AdapterKind::Opencode, AdapterKind::Pi] {
        let answered = answers(kind, &[], json!({"result_path": 7}), false);
        assert_eq!(wire(answered.last().unwrap()), wire(&failed), "{kind:?}");
        assert_eq!(
            answered.len(),
            2,
            "{kind:?} sends capabilities, then the refusal"
        );
    }
}

#[test]
fn the_resume_docs_name_the_kinds_that_declare_no_receipt() {
    let guide = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/guides/provider-adapters.md"),
    )
    .unwrap();
    let section = guide.split_once("## Resume —").unwrap().1;
    let silent = declaring(false);
    let names: Vec<_> = silent.iter().map(|kind| kind.command_name()).collect();
    let verb = if names.len() == 1 {
        "declares"
    } else {
        "declare"
    };
    assert!(section.contains(&format!(
        "Only `{}` {verb} no `resume` receipt.",
        names.join("` and `")
    )));
    let rows: Vec<_> = section
        .lines()
        .filter_map(|row| {
            if row.starts_with("| `") && row.contains("declares no `resume` receipt") {
                row.split('`').nth(1)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(rows, names);
    let title: Vec<_> = silent.iter().map(|kind| format!("{kind:?}")).collect();
    let prefix = if title.len() == 1 { "Only " } else { "" };
    let expected = format!(
        "/// {prefix}{} {verb} no `resume` receipt.",
        title.join(" and ")
    );
    for (module, source) in [
        ("adapters", include_str!("../../adapters.rs")),
        ("dispatch", include_str!("../dispatch.rs")),
    ] {
        assert_eq!(
            source
                .lines()
                .filter(|line| line.starts_with(&expected))
                .count(),
            1,
            "{module} must document the non-resuming kinds once"
        );
    }
}

pub(in crate::adapters) fn invoke_with_secrets(
    kind: AdapterKind,
    extra: &[String],
    prompt: &str,
    input: &Value,
    (session, probe): (Option<&str>, bool),
    secrets: crate::drivers::secret_mask::AttemptSecrets,
    emit: &mut impl FnMut(&Value),
) -> Result<super::super::Invocation, String> {
    let binary = crate::overrides::read(crate::overrides::Override::of_driver(kind)).unwrap();
    let pinned = super::super::Pinned::of(&binary, extra);
    super::super::SeatInvocation {
        kind,
        pinned,
        prompt,
        start: &SeatStart::for_invocation(input, probe),
        session,
        secrets,
    }
    .invoke_with_stager(&mut |row| emit(&row.row), super::super::stage_prompt)
}
