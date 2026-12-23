use serde_json::{json, Value};

use super::{BoxedRestrictions, RestrictionDrift};
use crate::adapter_data::{ResumePin, ResumeVersion, UnmeasuredResume};
use crate::adapters::row::Row;
use crate::adapters::{mcp, LaunchPlan};
use crate::drivers::claude::tests::{seal_claude_boxed_launch, seal_claude_work_site};
use crate::drivers::tests::helpers::strings;
use crate::native_controls::SealedBoundary;

fn unmeasured() -> UnmeasuredResume {
    let pin = ResumePin {
        applies_to: "2.1.336".into(),
        semver_compatible: true,
    };
    match pin.judge("2.1.356", Some("2.1.336")) {
        ResumeVersion::Compatible(versions) => versions,
        other => panic!("2.1.356 is in range, not {other:?}"),
    }
}

fn plan(tools: &str, unmeasured: Option<UnmeasuredResume>) -> LaunchPlan {
    let command = strings(&["claude", "-p", "--tools", tools, "--resume", "s"]);
    LaunchPlan {
        rejoining: Some("s".into()),
        unmeasured,
        ..LaunchPlan::cold(command, "claude-session", None)
    }
}

fn boxed(boundary: SealedBoundary) -> Value {
    let prefix = strings(&["--permission-mode", "acceptEdits"]);
    let input = json!({"workdir": "/work/repo"});
    seal_claude_boxed_launch(input, "/work/repo", boundary, &prefix, Vec::new(), &[]).1
}

fn held(tools: &str) -> BoxedRestrictions {
    let input = boxed(SealedBoundary::Namespace);
    BoxedRestrictions::of(
        "claude",
        &plan(tools, Some(unmeasured())),
        &mcp::Edge::new(&input),
    )
    .expect("a boxed rejoin on an unmeasured version is checked")
}

fn read(held: &mut BoxedRestrictions, row: Value) -> Result<(), RestrictionDrift> {
    held.check(&Row::new(&row, &[]))
}

fn init(servers: Value, tools: Value) -> Value {
    json!({"type": "system", "subtype": "init", "mcp_servers": servers, "tools": tools})
}

fn engine() -> Value {
    json!([{"name": "brokkr", "status": "connected", "source": "dynamic"}])
}

#[test]
fn only_a_boxed_rejoin_on_an_unmeasured_version_is_checked() {
    let unboxed = seal_claude_work_site(
        "2.1.336",
        "/work/repo",
        &strings(&["--permission-mode", "acceptEdits"]),
        &[],
    );
    let boxed_input = boxed(SealedBoundary::Namespace);
    for (label, input, versions) in [
        ("a measured version", &boxed_input, None),
        ("an unboxed seat", &unboxed, Some(unmeasured())),
        ("an unsealed launch", &Value::Null, Some(unmeasured())),
    ] {
        assert_eq!(
            BoxedRestrictions::of("claude", &plan("", versions), &mcp::Edge::new(input)),
            None,
            "{label}"
        );
    }
    for boundary in [
        SealedBoundary::Namespace,
        SealedBoundary::Seatbelt,
        SealedBoundary::Container,
    ] {
        let input = boxed(boundary);
        assert!(
            BoxedRestrictions::of(
                "claude",
                &plan("", Some(unmeasured())),
                &mcp::Edge::new(&input)
            )
            .is_some(),
            "{boundary:?}"
        );
    }
}

#[test]
fn an_init_with_the_engines_server_and_the_held_tools_alone_passes() {
    let mut bare = held("");
    let shown = init(engine(), json!(["mcp__brokkr__workspace"]));
    assert_eq!(read(&mut bare, shown), Ok(()));
    assert_eq!(read(&mut bare, json!({"type": "assistant"})), Ok(()));

    // A tool the launch gave the seat by name is one it holds.
    let mut searching = held("WebSearch,Read");
    let shown = init(
        engine(),
        json!(["Read", "WebSearch", "mcp__brokkr__workspace"]),
    );
    assert_eq!(read(&mut searching, shown), Ok(()));
}

#[test]
fn each_departure_from_the_measured_init_is_its_own_drift() {
    let workspace = json!(["mcp__brokkr__workspace"]);
    let tool = |name: &str| RestrictionDrift::Tool { name: name.into() };
    let server = |name: &str| RestrictionDrift::Server { name: name.into() };
    let long = "n".repeat(100);
    for (row, drift) in [
        (
            init(engine(), json!(["mcp__brokkr__workspace", "Bash"])),
            tool("Bash"),
        ),
        (
            init(engine(), json!(["mcp__github__push"])),
            tool("mcp__github__push"),
        ),
        (init(engine(), json!([long])), tool(&"n".repeat(80))),
        (
            init(
                json!([{"name": "brokkr"}, {"name": "github"}]),
                workspace.clone(),
            ),
            server("github"),
        ),
        (
            init(json!([]), workspace.clone()),
            RestrictionDrift::Unserved,
        ),
        (
            init(json!(["brokkr"]), workspace.clone()),
            RestrictionDrift::Unread,
        ),
        (init(Value::Null, workspace), RestrictionDrift::Unread),
        (init(engine(), Value::Null), RestrictionDrift::Unread),
        (init(engine(), json!([7])), RestrictionDrift::Unread),
    ] {
        assert_eq!(read(&mut held(""), row.clone()), Err(drift), "{row}");
    }
}

#[test]
fn a_turn_before_any_init_is_drift_and_every_later_init_is_checked() {
    let mut early = held("");
    assert_eq!(
        read(&mut early, json!({"type": "rate_limit_event"})),
        Ok(())
    );
    assert_eq!(
        read(&mut early, json!({"type": "assistant"})),
        Err(RestrictionDrift::Unshown)
    );

    let mut later = held("");
    let shown = init(engine(), json!(["mcp__brokkr__workspace"]));
    assert_eq!(read(&mut later, shown), Ok(()));
    assert_eq!(
        read(&mut later, init(engine(), json!(["Edit"]))),
        Err(RestrictionDrift::Tool {
            name: "Edit".into()
        })
    );
}

#[test]
fn each_drift_names_what_the_operator_should_look_at() {
    for (drift, text) in [
        (
            RestrictionDrift::Unread,
            "the resumed session's init does not list its tools and MCP servers as every \
             measured boxed rejoin does, so nothing shows the box's restrictions hold",
        ),
        (
            RestrictionDrift::Unserved,
            "the resumed session's init does not list the engine's MCP server 'brokkr'",
        ),
        (
            RestrictionDrift::Server {
                name: "github".into(),
            },
            "the resumed session's init lists the MCP server 'github' beside the engine's \
             'brokkr'",
        ),
        (
            RestrictionDrift::Tool {
                name: "Bash".into(),
            },
            "the resumed session's init lists the tool 'Bash', which the boxed seat does not hold",
        ),
        (
            RestrictionDrift::Unshown,
            "the resumed session began a turn before any init showed the box's restrictions hold",
        ),
    ] {
        assert_eq!(drift.to_string(), text);
    }
}
