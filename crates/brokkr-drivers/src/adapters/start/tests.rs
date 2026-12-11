//! A `resume` to a driver whose `supports` declares no receipt poisons the
//! exchange, so its start launches nothing (#1190; decision 0030).

use std::path::Path;

use serde_json::{json, Value};

use super::super::{AdapterKind, OfferState};
use super::{hello_and_start, reoffered, serve_io};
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
    assert_eq!(silent, [AdapterKind::Qoder, AdapterKind::Exec]);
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
        AdapterKind::Opencode,
        AdapterKind::Agy,
        AdapterKind::Pi,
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
    assert!(section.contains(&format!(
        "Only `{}` declare no `resume` receipt.",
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
    let source = include_str!("../../adapters.rs");
    let title: Vec<_> = silent.iter().map(|kind| format!("{kind:?}")).collect();
    let expected = format!("/// {} declare no `resume` receipt.", title.join(" and "));
    assert_eq!(
        source
            .lines()
            .filter(|line| line.starts_with(&expected))
            .count(),
        2
    );
}
