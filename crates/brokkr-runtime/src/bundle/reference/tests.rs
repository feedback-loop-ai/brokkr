//! Direct unit coverage for dispatch admission guards and inline borrow
//! refusals across compiler passes (#1481).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::json;

use super::*;
use crate::agents::{
    Adapters, Agent, Candidate, ChainEntry, HarnessHands, Library, Lowering, Presence, Report,
};
use crate::argv::tests::ENGINE;
use crate::bundle::capability_record::{
    record_dialect_capabilities, record_inline_capabilities, CapabilitySite,
};
use crate::bundle::model_policy::enforce_model_pins;
use crate::bundle::survey::Refusals;
use crate::bundle::{CapabilityAdapters, Invocation, Limits, Seat, SeatBody, SiteFacts};
use crate::capabilities::Authority;

fn write_raw_adapter(dir: &Path, name: &str) -> Adapters {
    let adapters_dir = dir.join("adapters");
    std::fs::create_dir_all(&adapters_dir).unwrap();
    let body = json!({
        "provider": name,
        "trust_tier": "trusted",
        "binary": "/bin/sh",
        "driver": ["/bin/sh", "-c"],
        "models": {},
        "model_flag": "unsupported",
        "efforts": [],
        "effort_flag": "unsupported",
        "tool_permissions": "unsupported",
        "mcp": "unsupported"
    });
    std::fs::write(
        adapters_dir.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&body).unwrap(),
    )
    .unwrap();
    Adapters::load(&adapters_dir).unwrap()
}

#[test]
fn check_report_and_expanded_dispatch_refuse_missing_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let adapters = write_raw_adapter(dir.path(), "other");
    let agents_dir = dir.path().join("agents");
    std::fs::create_dir_all(agents_dir.join("charters")).unwrap();
    std::fs::write(agents_dir.join("charters/w.md"), "# w\n").unwrap();
    std::fs::write(
        agents_dir.join("w.json"),
        serde_json::to_vec_pretty(&json!({
            "description": "w",
            "charter": "charters/w.md",
            "models": ["m"]
        }))
        .unwrap(),
    )
    .unwrap();
    let library = Library::load(&agents_dir).unwrap();
    let agent: Agent = library.agent("w").unwrap().clone();
    let report = Report {
        agent,
        entries: vec![ChainEntry {
            model: "m".into(),
            effort: None,
            provider: Some("missing".into()),
            presence: Presence::Unknown,
            gap: None,
            argv: vec!["/bin/sh".into()],
            hands_fragment: Vec::new(),
            harness: HarnessHands::default(),
            notices: Vec::new(),
            route_overlay: None,
            route_credential: None,
            lowering: Lowering::Unavailable,
        }],
        chosen: Some(0),
    };
    let report_err = check_report_dispatch("work", &report, &adapters).unwrap_err();
    assert_eq!(
        report_err.to_string(),
        "bundle: seat 'work': adapter 'missing' not found in loaded adapters"
    );

    let entry = &report.entries[0];
    let candidate = Candidate {
        agent: report.agent.name.clone(),
        model: entry.model.clone(),
        effort: entry.effort.clone(),
        provider: entry.provider.clone().unwrap(),
        argv: entry.argv.clone(),
        hands_fragment: entry.hands_fragment.clone(),
        harness: entry.harness.clone(),
        resume: Default::default(),
        hands_notice: None,
        route_overlay: entry.route_overlay.clone(),
        route_credential: entry.route_credential.clone(),
        lowering: entry.lowering.clone(),
    };
    let expand_err =
        check_expanded_dispatch("work", &candidate, &candidate.argv, &adapters, false).unwrap_err();
    assert_eq!(
        expand_err.to_string(),
        "bundle: seat 'work': adapter 'missing' not found in loaded adapters"
    );
}

#[test]
fn inline_borrow_refuses_in_model_policy_and_capability_record_passes() {
    let dir = tempfile::tempdir().unwrap();
    let claude_adapters = write_raw_adapter(dir.path(), "claude");
    let cmd: Vec<String> = [
        "{brokkr}",
        "driver",
        "claude",
        "--",
        "--model",
        "claude-sonnet-4-6",
        "--effort",
        "high",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    let seat = Seat {
        gate: crate::bundle::GateAssessment::AllGate,
        results: vec!["complete".into()],
        inputs: Vec::new(),
        secrets: Vec::new(),
        limits: Limits::default(),
        body: SeatBody::Invocation(Invocation::Single {
            role_path: dir.path().join("role.md"),
            command: cmd.clone(),
            written: cmd,
            candidates: Vec::new(),
            class: crate::bundle::SeatClass::Work,
        }),
        gate_read: None,
    };
    let mut seats = BTreeMap::new();
    seats.insert("work".into(), seat);
    let pin_err = enforce_model_pins(&seats, Some(&claude_adapters)).unwrap_err();
    assert_eq!(
        pin_err.to_string(),
        "bundle: seat 'work': inline command dispatches driver 'claude', but adapter 'claude' \
         declared driver reads as raw command; the adapter named 'claude' must declare a driver \
         that dispatches 'claude', or be renamed so the inline seat does not borrow its facts"
    );

    let authority = Authority::nothing("test", dir.path());
    let raw = json!({
        "class": "work",
        "driver": {"command": ["{brokkr}", "driver", "claude", "--", "--model", "claude-sonnet-4-6", "--effort", "high"]}
    });
    let at = CapabilitySite {
        authority: &authority,
        adapters: CapabilityAdapters::loaded(&claude_adapters),
        what: "work",
        raw: &raw,
    };
    let mut sites = BTreeMap::new();
    let mut refusals = Refusals::Compile;
    let cap_err = record_inline_capabilities(&at, (&ENGINE, dir.path()), &mut sites, &mut refusals)
        .unwrap_err();
    assert_eq!(cap_err.to_string(), pin_err.to_string());

    let exec_dir = tempfile::tempdir().unwrap();
    let exec_adapters = write_raw_adapter(exec_dir.path(), "exec");
    let dialect_raw = json!({"dialect": "check"});
    let dialect_at = CapabilitySite {
        authority: &authority,
        adapters: CapabilityAdapters::loaded(&exec_adapters),
        what: "verify:check",
        raw: &dialect_raw,
    };
    let mut dialect_sites = BTreeMap::new();
    dialect_sites.insert("verify:check".into(), SiteFacts::default());
    let mut dialect_refusals = Refusals::Compile;
    let dialect_err =
        record_dialect_capabilities(&dialect_at, &mut dialect_sites, &mut dialect_refusals)
            .unwrap_err();
    assert_eq!(
        dialect_err.to_string(),
        "bundle: seat 'verify:check': inline command dispatches driver 'exec', but adapter 'exec' \
         declared driver reads as raw command; the adapter named 'exec' must declare a driver \
         that dispatches 'exec', or be renamed so the inline seat does not borrow its facts"
    );
}

#[test]
fn inline_borrow_refuses_in_tier_and_route_links_and_raw_inline_borrows_no_adapter() {
    let dir = tempfile::tempdir().unwrap();
    let exec_adapters = write_raw_adapter(dir.path(), "exec");
    let exec_cmd: Vec<String> = ["{brokkr}", "driver", "exec", "--", "true"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let expected = concat!(
        "bundle: seat 'work': inline command dispatches driver 'exec', but adapter 'exec' ",
        "declared driver reads as raw command; the adapter named 'exec' must declare a driver ",
        "that dispatches 'exec', or be renamed so the inline seat does not borrow its facts",
    );

    let tier_err = crate::bundle::tier::judge(
        ("work", &exec_cmd),
        &[],
        crate::bundle::SeatClass::Work,
        &exec_adapters,
        &[],
    )
    .unwrap_err();
    assert_eq!(tier_err.to_string(), expected);

    let raw_exec = json!({
        "class": "gate",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}
    });
    let Err(route_err) = crate::bundle::route_links("work", &raw_exec, &[], &exec_adapters) else {
        panic!("mismatched exec adapter must refuse in route_links");
    };
    assert_eq!(route_err.to_string(), expected);

    // Raw inline command borrows no adapter: `route_links` returns (None, None)
    // and `record_inline_capabilities` seals `<custom>` with no adapter facts,
    // even when raw adapters named `exec` and `true` are loaded.
    let adapters_dir = dir.path().join("adapters");
    std::fs::write(
        adapters_dir.join("true.json"),
        serde_json::to_vec_pretty(&json!({
            "provider": "true",
            "trust_tier": "trusted",
            "binary": "/bin/true",
            "driver": ["/bin/true"],
            "models": {},
            "model_flag": "unsupported",
            "efforts": [],
            "effort_flag": "unsupported",
            "tool_permissions": "unsupported",
            "mcp": "unsupported"
        }))
        .unwrap(),
    )
    .unwrap();
    let both = Adapters::load(&adapters_dir).unwrap();
    let raw_cmd = json!({
        "class": "work",
        "driver": {"command": ["/bin/true"]}
    });
    let links = crate::bundle::route_links("work", &raw_cmd, &[], &both).unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].1, None);
    assert!(links[0].2.is_none());

    let authority = Authority::nothing("test", dir.path());
    let at = CapabilitySite {
        authority: &authority,
        adapters: CapabilityAdapters::loaded(&both),
        what: "work",
        raw: &raw_cmd,
    };
    let mut sites = BTreeMap::new();
    let mut refusals = Refusals::Compile;
    record_inline_capabilities(&at, (&ENGINE, dir.path()), &mut sites, &mut refusals).unwrap();
    let facts = &sites["work"];
    let caps = facts.capabilities.as_ref().unwrap();
    assert_eq!(caps.outcomes.len(), 1);
    assert_eq!(caps.outcomes[0].provider, "<custom>");
    assert_eq!(caps.outcomes[0].harness, "<custom>");
    assert!(matches!(
        caps.outcomes[0].native,
        crate::capabilities::NativePlan::Unmeasured { .. }
    ));
    assert_eq!(facts.driver, None);
    assert_eq!(facts.inline_route_credential, None);
    assert_eq!(facts.pins, crate::bundle::pins::exec());
}
