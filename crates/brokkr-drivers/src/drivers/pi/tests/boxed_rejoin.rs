use super::*;
use crate::native_controls::{SealedAssessment, SealedBoundary, ARTIFACT_ROOT, SERVING_INPUTS};

pub(super) const ID: &str = "22222222-3333-4444-8555-666666666666";

macro_rules! capture {
    ($name:literal) => {
        crate::drivers::tests::helpers::cached_adapter_recording!(
            "../../docs/evidence/adapters/pi-cli-1-10",
            $name
        )
    };
}

fn boxed_resume(boundary: SealedBoundary, shape: &str) -> Value {
    let mut sealed = boxed_serving();
    sealed.dialect.stands = Some(boundary);
    sealed.isolation.replacement = SealedAssessment::Measured;
    sealed
        .isolation
        .resume
        .insert(shape.into(), SealedAssessment::Measured);
    sealed.isolation.measured_versions = vec![VERSION.into()];
    sealed.value()
}

const BOXED_SHAPE: &str = "print-work-site-boxed";

fn box_hands(fake: &mut SessionReplay) {
    fake.input[ARTIFACT_ROOT] = json!(fake.dir.path());
    fake.input[SERVING_INPUTS] = boxed_resume(SealedBoundary::Namespace, BOXED_SHAPE);
    fake.input["hands"] = json!("boxed");
    fake.input["boundary"] = json!("namespace");
}

pub(super) fn offered() -> (SessionReplay, SeatArgv) {
    offered_with_header(ID, capture!("boxed-cold.ndjson").lines().next().unwrap())
}

fn offered_with_header(id: &str, header: &str) -> (SessionReplay, SeatArgv) {
    let mut fake = SessionReplay::new();
    box_hands(&mut fake);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &strings(&[MODEL_FLAG, FLASH]));
    let cold = capture!("boxed-cold.ndjson");
    let original = cold.lines().next().unwrap();
    fake.prepare_cold(
        &capture!("boxed-rejoin.session.jsonl").replacen(original, header, 1),
        Replay {
            stdout: &cold.replacen(original, header, 1),
            stderr: capture!("boxed-cold.stderr"),
            exit: capture!("boxed-cold.exit"),
        },
    );
    let (cold, rows) = fake.drive(&fake.context(&seat, None), id);
    assert_eq!(answer(&cold.unwrap()), "BOXED-OK-TURN-1");
    fake.offer_from(&rows, id);
    (fake, seat)
}

fn assert_restricted(ctx: &LaunchContext<'_>, boxed: bool) {
    let plan = plan_with(ctx, false, || KILLED_ID.into()).unwrap();
    assert!(!PiDriver.qualifies_rejoin(&plan));
    assert!(matches!(plan.turn.decline(), Some(Decline::Restrictions)));
    assert_eq!(
        plan.turn.decline().map(Decline::token),
        Some("restrictions-unavailable")
    );
    assert!(matches!(
        kept_turn(&plan).start,
        session::Start::Cold { .. }
    ));
    assert_eq!(plan.turn.boxed(), boxed);
}

fn assert_native_restricted(boundary: SealedBoundary) {
    let (mut fake, seat, _) = SessionReplay::offered();
    let mut sealed = sealed_pi_resume();
    sealed.dialect.stands = Some(boundary);
    fake.input[SERVING_INPUTS] = sealed.value();
    assert_restricted(&fake.context(&seat, Some(RESUME_ID)), false);
}

#[test]
fn native_rejoin_refuses_open_boundary() {
    assert_native_restricted(SealedBoundary::Open);
}

#[test]
fn native_rejoin_refuses_harness_boundary() {
    assert_native_restricted(SealedBoundary::Harness);
}

#[test]
fn boxed_rejoin_cannot_borrow_the_native_measurement() {
    let (mut fake, seat) = offered();
    fake.input[SERVING_INPUTS] = boxed_resume(SealedBoundary::Namespace, REJOIN.standing.1);
    fake.input["boundary"] = json!("not applicable");
    fake.input["hands"] = json!("none");
    assert_restricted(&fake.context(&seat, Some(ID)), true);
}

#[test]
fn boxed_rejoin_cannot_borrow_the_namespace_boundary() {
    let (mut fake, seat) = offered();
    for boundary in [SealedBoundary::Container, SealedBoundary::Seatbelt] {
        fake.input[SERVING_INPUTS] = boxed_resume(boundary, BOXED_SHAPE);
        assert_restricted(&fake.context(&seat, Some(ID)), true);
    }
}

fn assert_rejoin_refused(
    fake: &SessionReplay,
    ctx: &LaunchContext<'_>,
    wire: &str,
    expected: &str,
) {
    fake.set_turn(synthetic(wire));
    let (result, rows) = fake.drive(ctx, "");
    assert_turn_refused(result, expected);
    assert_retracted_id(&rows, ID);
}

#[test]
fn boxed_rejoin_refuses_removals_alongside_the_expected_addition() {
    let (fake, seat) = offered();
    let ctx = fake.context(&seat, Some(ID));
    let removed = r#"[{"name":"mcp__brokkr__workspace"}]"#;
    for (value, expected) in [
        (
            removed,
            "hands_unconfirmed: pi declared tools [], expected [mcp__brokkr__workspace]",
        ),
        (
            r#""bad""#,
            "stream_unmeasured: pi's stdout did not carry a complete JSONL turn",
        ),
    ] {
        let wire = capture!("boxed-rejoin-bad-mcp.ndjson").replace(
            &format!(r#""toolsRemoved":{removed}"#),
            &format!(r#""toolsAdded":{removed},"toolsRemoved":{value}"#),
        );
        assert_rejoin_refused(&fake, &ctx, &wire, expected);
    }
}

#[test]
fn boxed_rejoin_by_path_reports_only_the_recorded_warm_turn() {
    let id = "22222222-3333-4444-8555-666666666699";
    let stdout = capture!("boxed-rejoin-by-path.ndjson");
    // Seed the cold fixture with the separate path capture's version 3 header.
    let (fake, seat) = offered_with_header(id, stdout.lines().next().unwrap());
    fake.set_turn(Replay {
        stdout,
        stderr: capture!("boxed-rejoin-by-path.stderr"),
        exit: capture!("boxed-rejoin-by-path.exit"),
    });
    let (result, rows) = fake.drive(&fake.context(&seat, Some(id)), "");
    let invocation = result.unwrap();
    assert_eq!(answer(&invocation), "BYPATH-OK-TURN-2");
    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Resumed);
    assert_eq!(invocation.session_meta["num_turns"], 2);
    assert_eq!(invocation.session_meta["input_tokens"], 440);
    assert_eq!(invocation.session_meta["output_tokens"], 35);
    assert_eq!(rows.last().unwrap()["root_session"]["id"], id);
    assert_tool_pairs(&rows[..2], &[crate::adapters::DEFAULT_WORKSPACE_TOOL]);
}

#[test]
fn pi_kept_hands_cannot_change_in_either_direction() {
    let (mut native, seat, file) = SessionReplay::offered();
    box_hands(&mut native);
    assert_plan_decline(&native.context(&seat, Some(RESUME_ID)), "instance-changed");
    assert!(file.is_file());

    let (mut boxed, seat) = offered();
    boxed.input[SERVING_INPUTS] = sealed_pi_resume().value();
    boxed.input["boundary"] = json!("not applicable");
    boxed.input["hands"] = json!("none");
    assert_plan_decline(&boxed.context(&seat, Some(ID)), "instance-changed");
}

#[test]
fn pi_boxed_rejoin_checks_identity_and_workspace_on_the_new_turn() {
    let (fake, seat) = offered();
    let ctx = fake.context(&seat, Some(ID));
    let warm = capture!("boxed-rejoin.ndjson");
    fake.set_turn(synthetic(warm));
    let (result, rows) = fake.drive(&ctx, "");
    let invocation = result.unwrap();
    assert_eq!(answer(&invocation), "BOXED-OK-TURN-2");
    assert_eq!(invocation.launch, crate::adapters::LaunchTerminal::Resumed);
    assert_eq!(invocation.session_meta["input_tokens"], 440);
    assert_eq!(invocation.session_meta["output_tokens"], 35);
    assert_eq!(rows.last().unwrap()["root_session"]["id"], ID);

    let missing = "hands_unconfirmed: pi declared tools [], expected [mcp__brokkr__workspace]";
    let bad = capture!("boxed-rejoin-bad-mcp.ndjson");
    let silent = bad
        .lines()
        .filter(|row| !row.contains(r#""role":"system""#))
        .collect::<Vec<_>>()
        .join("\n");
    for (wire, expected) in [
        (bad.to_owned(), missing),
        (silent, missing),
        (warm.replace(ID, RESUME_ID), "pi's session id differed"),
        (
            warm.replace(r#""name":"mcp__brokkr__workspace""#, r#""name":"bash""#),
            "hands_unconfirmed: pi requested tool 'bash', expected [mcp__brokkr__workspace]",
        ),
        (
            warm.replace(
                r#""toolName":"mcp__brokkr__workspace""#,
                r#""toolName":"bash""#,
            ),
            "hands_unconfirmed: pi started tool 'bash', expected [mcp__brokkr__workspace]",
        ),
    ] {
        assert_rejoin_refused(&fake, &ctx, &wire, expected);
    }
}

#[test]
fn pi_version_drift_rebuilds_a_boxed_cold_command() {
    let (fake, seat) = offered();
    let ctx = fake.context(&seat, Some(ID));
    let mut plan = plan_with(&ctx, false, || RESUME_ID.into()).unwrap();
    let home = kept_turn(&plan).start.home().to_owned();
    assert_eq!(plan.command[6], "--session");
    plan.observe_version(ctx.bin, Some("1.9.0".into())).unwrap();
    assert_eq!(
        plan.turn.decline().map(Decline::token),
        Some("unverified-harness")
    );
    assert_ne!(kept_turn(&plan).start.home(), home);
    assert_eq!(&plan.command[6..8], ["--session-id", RESUME_ID]);
    for argv in [&plan.command, &plan.probe_command] {
        assert!(argv
            .windows(3)
            .any(|args| args == ["-e", "builtin:mcp", "--no-builtin-tools"]));
        assert!(!argv
            .iter()
            .any(|arg| matches!(arg.as_str(), "--tools" | "--no-mcp" | "--allow-bash")));
    }
}
