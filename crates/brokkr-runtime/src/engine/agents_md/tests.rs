use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::symlink;

use brokkr_core::agents_md::{
    AgentsMdContentError, AgentsMdPresent, AgentsMdRecord, FILENAME, MAX_BYTES, SITES_FIELD,
};
use brokkr_core::canonical::sha256_bytes;
use brokkr_protocol::adapter_data::AGENTS_MD_TEXT;
use serde_json::json;

use super::{
    forward_if_receiving, forward_input, load, load_reader, stamp_input, strip_if_exec,
    AgentsMdLoadError, DeliveryPlan, LoadedAgentsMd, PreparedAgentsMd,
};
use std::path::PathBuf;

use crate::bundle::{
    Aggregate, DialectExecution, ExecutableBody, Invocation, MemberLaw, PanelMember, SeatClass,
    SequenceStep, StepBody,
};
use crate::engine::selection::Selection;

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("simulated read fault"))
    }
}

fn cmd(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_string()).collect()
}

fn exec_cmd() -> Vec<String> {
    cmd(&["{brokkr}", "driver", "exec", "--", "sh", "./run.sh"])
}

fn model_cmd() -> Vec<String> {
    cmd(&["{brokkr}", "driver", "claude", "--"])
}

fn single_seat(command: Vec<String>) -> Invocation {
    Invocation::Single {
        role_path: PathBuf::from("roles/r.md"),
        command,
        candidates: Vec::new(),
        written: Vec::new(),
        class: SeatClass::Work,
    }
}

fn single_step_inv(command: Vec<String>) -> Invocation<()> {
    Invocation::Single {
        role_path: PathBuf::from("roles/r.md"),
        command,
        candidates: Vec::new(),
        written: Vec::new(),
        class: (),
    }
}

fn member(name: &str, command: Vec<String>) -> PanelMember {
    PanelMember {
        name: name.to_string(),
        role_path: PathBuf::from("roles/r.md"),
        command,
        candidates: Vec::new(),
        written: Vec::new(),
        class: SeatClass::Work,
        law: MemberLaw::open(),
    }
}

fn step(name: &str, body: StepBody) -> SequenceStep {
    SequenceStep {
        name: name.into(),
        body,
        class: SeatClass::Work,
        declares_change: false,
        ends_on: vec![],
        hard_results: vec![],
        results: vec![],
        residual: brokkr_core::findings::ResidualPair::declared_in::<&str>(&[]),
    }
}

#[test]
fn load_reads_present_file_and_returns_absent_when_missing_or_only_native_file_exists() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(load(dir.path()).unwrap(), LoadedAgentsMd::Absent);

    fs::write(dir.path().join("CLAUDE.md"), "Native Claude rule").unwrap();
    assert_eq!(load(dir.path()).unwrap(), LoadedAgentsMd::Absent);

    let child = dir.path().join("subrepo");
    fs::create_dir(&child).unwrap();
    fs::write(dir.path().join(FILENAME), "Parent rule").unwrap();
    assert_eq!(load(&child).unwrap(), LoadedAgentsMd::Absent);

    let body = "# Operated repo
Always run cargo test.
";
    fs::write(child.join(FILENAME), body).unwrap();
    let loaded = load(&child).unwrap();
    let expected_digest = sha256_bytes(body.as_bytes());
    match &loaded {
        LoadedAgentsMd::Present(doc) => assert_eq!(doc.text(), body),
        LoadedAgentsMd::Absent => panic!("expected Present"),
    }
    assert_eq!(
        loaded.record(),
        AgentsMdRecord::Present(AgentsMdPresent::new(expected_digest, body.len()).unwrap())
    );
}

#[test]
fn load_refuses_symlink_directory_oversize_nul_invalid_utf8_and_io_errors() {
    let dir = tempfile::tempdir().unwrap();

    let outside = tempfile::tempdir().unwrap();
    let secret = outside.path().join("operator-agents.md");
    fs::write(&secret, "operator rule").unwrap();
    let link = dir.path().join(FILENAME);
    symlink(&secret, &link).unwrap();
    let err = load(dir.path()).unwrap_err();
    assert!(matches!(err, AgentsMdLoadError::Symlink));
    assert_eq!(
        err.to_string(),
        "refusing AGENTS.md: symbolic links are not followed"
    );
    fs::remove_file(&link).unwrap();

    fs::create_dir(&link).unwrap();
    let err = load(dir.path()).unwrap_err();
    assert!(matches!(err, AgentsMdLoadError::NotRegularFile));
    assert_eq!(
        err.to_string(),
        "refusing AGENTS.md: expected a regular file"
    );
    fs::remove_dir(&link).unwrap();

    fs::write(&link, vec![b'a'; MAX_BYTES + 1]).unwrap();
    let err = load(dir.path()).unwrap_err();
    assert!(matches!(
        err,
        AgentsMdLoadError::Content(AgentsMdContentError::TooLarge { limit: MAX_BYTES })
    ));
    assert_eq!(
        err.to_string(),
        "refusing AGENTS.md exceeds the 65536-byte limit"
    );

    fs::write(&link, b"hello\0world").unwrap();
    assert!(matches!(
        load(dir.path()).unwrap_err(),
        AgentsMdLoadError::Content(AgentsMdContentError::NulByte)
    ));

    fs::write(&link, [0xff, 0xfe]).unwrap();
    assert!(matches!(
        load(dir.path()).unwrap_err(),
        AgentsMdLoadError::Content(AgentsMdContentError::InvalidUtf8)
    ));

    let not_a_dir = dir.path().join("file-workdir");
    fs::write(&not_a_dir, "x").unwrap();
    let err = load(&not_a_dir).unwrap_err();
    assert!(matches!(err, AgentsMdLoadError::Read(_)));
    assert!(err.to_string().starts_with("could not read AGENTS.md: "));

    let err = load_reader(FailingReader).unwrap_err();
    assert!(matches!(err, AgentsMdLoadError::Read(_)));
    assert!(err.to_string().contains("simulated read fault"));
}

#[test]
fn delivery_plan_partitions_single_panel_and_sequence_bodies() {
    let sel = Selection::new();

    let single_model = single_seat(model_cmd());
    assert_eq!(
        DeliveryPlan::of(ExecutableBody::Invocation(&single_model), &sel),
        DeliveryPlan::All
    );

    let single_exec = single_seat(exec_cmd());
    assert_eq!(
        DeliveryPlan::of(ExecutableBody::Invocation(&single_exec), &sel),
        DeliveryPlan::None
    );

    let all_model_panel = Invocation::Panel {
        members: vec![member("a", model_cmd()), member("b", model_cmd())],
        aggregate: Aggregate::UnanimousPass,
    };
    assert_eq!(
        DeliveryPlan::of(ExecutableBody::Invocation(&all_model_panel), &sel),
        DeliveryPlan::All
    );

    let pure_exec_panel = Invocation::Panel {
        members: vec![member("a", exec_cmd())],
        aggregate: Aggregate::UnanimousPass,
    };
    assert_eq!(
        DeliveryPlan::of(ExecutableBody::Invocation(&pure_exec_panel), &sel),
        DeliveryPlan::None
    );

    let mixed_panel = Invocation::Panel {
        members: vec![member("model_a", model_cmd()), member("exec_b", exec_cmd())],
        aggregate: Aggregate::UnanimousPass,
    };
    assert_eq!(
        DeliveryPlan::of(ExecutableBody::Invocation(&mixed_panel), &sel),
        DeliveryPlan::Sites(vec!["model_a".into()])
    );

    let dialect_only = vec![step(
        "check",
        StepBody::Dialect {
            execution: DialectExecution {
                argv: cmd(&["cargo", "test"]),
                state: None,
            },
        },
    )];
    assert_eq!(
        DeliveryPlan::of(
            ExecutableBody::Sequence {
                steps: &dialect_only
            },
            &sel
        ),
        DeliveryPlan::None
    );

    let mixed_seq = vec![
        step(
            "check",
            StepBody::Dialect {
                execution: DialectExecution {
                    argv: cmd(&["cargo", "test"]),
                    state: None,
                },
            },
        ),
        step("prep", StepBody::Invocation(single_step_inv(exec_cmd()))),
        step("work", StepBody::Invocation(single_step_inv(model_cmd()))),
        step(
            "review",
            StepBody::Invocation(Invocation::Panel {
                members: vec![member("m1", model_cmd()), member("e1", exec_cmd())],
                aggregate: Aggregate::UnanimousPass,
            }),
        ),
    ];
    assert_eq!(
        DeliveryPlan::of(ExecutableBody::Sequence { steps: &mixed_seq }, &sel),
        DeliveryPlan::Sites(vec!["work".into(), "review:m1".into()])
    );
}

#[test]
fn prepared_agents_md_skips_exec_stamps_mixed_sites_and_strips_exec_children() {
    let dir = tempfile::tempdir().unwrap();
    let sel = Selection::new();

    // Pure exec skips loading even when AGENTS.md is oversize, clears stale key, and stamps nothing.
    fs::write(dir.path().join(FILENAME), vec![b'x'; MAX_BYTES + 1]).unwrap();
    let single_exec = single_seat(exec_cmd());
    let mut input = json!({AGENTS_MD_TEXT: "stale"});
    let exec_prepared = PreparedAgentsMd::prepare(
        dir.path(),
        ExecutableBody::Invocation(&single_exec),
        &sel,
        &mut input,
    )
    .unwrap();
    assert!(input.get(AGENTS_MD_TEXT).is_none());
    let mut exec_started = json!({"effect_id": "e1", "attempt_id": "a1", "driver": "exec"});
    exec_prepared.stamp_started(&mut exec_started);
    assert!(exec_started.get("agents_md").is_none());
    assert!(exec_started.get(SITES_FIELD).is_none());

    // Model site refuses oversize AGENTS.md.
    let single_model = single_seat(model_cmd());
    assert!(matches!(
        PreparedAgentsMd::prepare(
            dir.path(),
            ExecutableBody::Invocation(&single_model),
            &sel,
            &mut input,
        ),
        Err(AgentsMdLoadError::Content(AgentsMdContentError::TooLarge {
            limit: MAX_BYTES
        }))
    ));

    // Valid file: mixed panel stamps agents_md + agents_md_sites and forwards only to model members.
    fs::write(dir.path().join(FILENAME), "Keep builds green.").unwrap();
    let mixed_panel = Invocation::Panel {
        members: vec![member("model_a", model_cmd()), member("exec_b", exec_cmd())],
        aggregate: Aggregate::UnanimousPass,
    };
    let mixed_prepared = PreparedAgentsMd::prepare(
        dir.path(),
        ExecutableBody::Invocation(&mixed_panel),
        &sel,
        &mut input,
    )
    .unwrap();
    assert_eq!(input[AGENTS_MD_TEXT], json!("Keep builds green."));
    let mut mixed_started = json!({"effect_id": "e2", "attempt_id": "a2", "driver": "panel"});
    mixed_prepared.stamp_started(&mut mixed_started);
    assert_eq!(
        mixed_started["agents_md"],
        json!({
            "status": "present",
            "sha256": sha256_bytes(b"Keep builds green."),
            "bytes": "Keep builds green.".len(),
        })
    );
    assert_eq!(mixed_started[SITES_FIELD], json!(["model_a"]));

    let mut model_child = json!({"seat": "review:model_a"});
    forward_if_receiving(&mut model_child, &input, &model_cmd());
    assert_eq!(model_child[AGENTS_MD_TEXT], json!("Keep builds green."));

    let mut exec_child = json!({"seat": "review:exec_b"});
    forward_if_receiving(&mut exec_child, &input, &exec_cmd());
    assert!(exec_child.get(AGENTS_MD_TEXT).is_none());

    strip_if_exec(&mut model_child, &model_cmd());
    assert_eq!(model_child[AGENTS_MD_TEXT], json!("Keep builds green."));
    strip_if_exec(&mut model_child, &exec_cmd());
    assert!(model_child.get(AGENTS_MD_TEXT).is_none());

    // Absent file on single model site stamps absent without agents_md_sites.
    fs::remove_file(dir.path().join(FILENAME)).unwrap();
    let absent_prepared = PreparedAgentsMd::prepare(
        dir.path(),
        ExecutableBody::Invocation(&single_model),
        &sel,
        &mut input,
    )
    .unwrap();
    assert!(input.get(AGENTS_MD_TEXT).is_none());
    let mut absent_started = json!({"effect_id": "e3", "attempt_id": "a3", "driver": "claude"});
    absent_prepared.stamp_started(&mut absent_started);
    assert_eq!(absent_started["agents_md"], json!({"status": "absent"}));
    assert!(absent_started.get(SITES_FIELD).is_none());

    // Non-object and absent forwarding stay safe.
    let mut non_object = json!("not-an-object");
    stamp_input(&LoadedAgentsMd::Absent, &mut non_object);
    assert_eq!(non_object, json!("not-an-object"));
    let mut bare_child = json!({"seat": "s"});
    forward_input(&mut bare_child, &input);
    assert!(bare_child.get(AGENTS_MD_TEXT).is_none());
}
