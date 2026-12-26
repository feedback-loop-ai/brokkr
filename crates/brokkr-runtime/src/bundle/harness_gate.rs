//! Harness-boundary gate delivery checks (decision 0046 ruling 4; #920).
//!
//! Under the `harness` boundary, a gate whose harness grammar exposes a
//! `--permission-mode` control (Claude Code) and which declares no boxed hands
//! can deliver its result file only if the engine composes a permission mode
//! that allows headless file writes and that the launch admits (`acceptEdits`) —
//! or, for a hands gate, a measured `hands.harness.gate` fragment (checked
//! earlier by [`enforce_hands_boundary`](super::enforce_hands_boundary)). An
//! inline gate with no composed permission template, or an agent-backed
//! hands-free gate whose adapter declares none, runs headless in the harness's
//! default permission mode where every `Write` to the result path is refused;
//! compile and `doctor --bundle` refuse both before launch. A template that
//! composes `bypassPermissions` is refused here too: the final launch check
//! admits `acceptEdits` alone, so such a bundle could never start.

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::realms::Boundary;
use brokkr_protocol::native_controls::grammar::{grammar, Grammar};
use serde_json::Value;

use super::{command_parts, dispatch_driver, CompileError, HandsSpec, SiteFacts};
use crate::agents::{permission_template, Adapter, Adapters, Candidate};

/// What the hands law reads beside a site (decision 0046 ruling 4;
/// design DD22): the boundary the bundle compiles under, the directory
/// of the layer that DECLARED the site — the one its `./` resolves
/// against and the one the manifest walk digests — and the agent's hands
/// when the site names an agent.
#[derive(Clone, Copy)]
pub(super) struct SiteLaw<'a> {
    pub(super) boundary: Boundary,
    pub(super) dir: &'a Path,
    pub(super) agent_hands: Option<&'a HandsSpec>,
}

/// The measured reason beside a missing `hands.harness` member, when the
/// operator recorded one.
pub(super) fn measured(gap: &Option<String>) -> String {
    match gap {
        Some(reason) => format!(" ({reason})"),
        None => String::new(),
    }
}

/// Refuse a permission-mode-gated harness under `harness` that has no composed
/// permission mode capable of writing the result file and no measured
/// `hands.harness.gate` delivery door (#920).
///
/// Called only for `SeatClass::Gate` under `Boundary::Harness` after
/// `enforce_hands_boundary` and `enforce_route_policy` have passed, so:
/// - `adapters` is already loaded;
/// - inline model gates carry no `hands` (`inline_hands_boundary` refused
///   them), dispatch a named trusted driver (`route_policy::refuse_untrusted_gate`),
///   have already been recorded in `sites` by `record_inline_tools` (removal
///   control `an_inline_site_records_a_checked_empty_declaration_and_refuses_each_nonempty_field`
///   in `bundle::agent_tests`), and `adapters.adapter(&driver)` exists;
/// - agent-backed gates cannot declare `hands` directly on the seat
///   (`site_form::refuse_amendments`, removal control
///   `agent_reference_refuses_amendments` in `bundle::agent_tests`), so
///   `law.agent_hands` is the sole hands indicator; any hands gate already
///   proved `hands.harness.gate` in `enforce_hands_boundary`.
pub(super) fn admit_harness_gate(
    what: &str,
    raw: &Value,
    candidates: &[Candidate],
    law: SiteLaw<'_>,
    adapters: &Adapters,
    sites: &BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    if candidates.is_empty() {
        return admit_inline_harness_gate(what, raw, adapters, sites);
    }
    if law.agent_hands.is_some() {
        return Ok(());
    }
    admit_agent_harness_gate(what, candidates, adapters)
}

fn admit_inline_harness_gate(
    what: &str,
    raw: &Value,
    adapters: &Adapters,
    sites: &BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let driver = dispatch_driver(&command_parts(raw))
        .expect("enforce_route_policy verified a trusted driver dispatch");
    let Some(table) = permission_mode_grammar(&driver) else {
        return Ok(());
    };
    let template = sites[what]
        .inline_template
        .as_ref()
        .map_or(&[][..], |segment| segment.argv.as_slice());
    match composed_write(table, template) {
        ComposedWrite::Granted => return Ok(()),
        ComposedWrite::Bypass => return Err(bypass_refusal(&format!("'{what}'"), &driver)),
        ComposedWrite::Absent => {}
    }
    let adapter = adapters
        .adapter(&driver)
        .expect("enforce_route_policy verified the trusted adapter");
    Err(CompileError::Invalid(inline_refusal(
        what, &driver, adapter,
    )))
}

fn admit_agent_harness_gate(
    what: &str,
    candidates: &[Candidate],
    adapters: &Adapters,
) -> Result<(), CompileError> {
    for (index, candidate) in candidates.iter().enumerate() {
        let Some(table) = dispatch_driver(&candidate.argv)
            .as_deref()
            .and_then(permission_mode_grammar)
        else {
            continue;
        };
        let adapter = adapters
            .adapter(&candidate.provider)
            .expect("resolution mapped every link of the chain");
        match composed_write(table, permission_template(&adapter.driver)) {
            ComposedWrite::Granted => {}
            ComposedWrite::Bypass => {
                let site = format!("'{what}' gate link {}", index + 1);
                return Err(bypass_refusal(&site, &candidate.provider));
            }
            ComposedWrite::Absent => {
                return Err(CompileError::Invalid(agent_refusal(
                    what,
                    index + 1,
                    &candidate.provider,
                    adapter,
                )));
            }
        }
    }
    Ok(())
}

/// The harness grammar when that harness exposes a `--permission-mode`
/// control (so headless runs refuse file writes unless a write-granting mode
/// is composed).
fn permission_mode_grammar(driver: &str) -> Option<&'static Grammar> {
    let table = grammar(driver)?;
    table
        .options
        .iter()
        .any(|spec| spec.canonical == "--permission-mode")
        .then_some(table)
}

/// What a composed permission template does for the result file.
enum ComposedWrite {
    /// `--permission-mode acceptEdits`: headless writes pass, and the final
    /// launch check admits the mode.
    Granted,
    /// `--permission-mode bypassPermissions`, alone or beside another mode:
    /// it would write, but the final launch check always refuses it.
    Bypass,
    /// No mode that writes headless, or a template that does not parse.
    Absent,
}

/// Read the permission mode a template composes.
fn composed_write(table: &Grammar, template: &[String]) -> ComposedWrite {
    let Ok(command) = table.parse(template) else {
        return ComposedWrite::Absent;
    };
    let composes = |mode: &str| {
        command
            .nodes
            .iter()
            .any(|node| node.name() == "--permission-mode" && node.values[0] == mode)
    };
    if composes("bypassPermissions") {
        ComposedWrite::Bypass
    } else if composes("acceptEdits") {
        ComposedWrite::Granted
    } else {
        ComposedWrite::Absent
    }
}

/// Refuse a template whose permission mode the launch would refuse anyway.
fn bypass_refusal(site: &str, provider: &str) -> CompileError {
    CompileError::Invalid(format!(
        "seat {site} composes `--permission-mode bypassPermissions` from the '{provider}' \
         adapter's driver template, which every launch refuses. Set the template's mode to \
         `acceptEdits`, the one permission mode a launch admits (decision 0046 ruling 4)"
    ))
}

fn inline_refusal(what: &str, driver: &str, adapter: &Adapter) -> String {
    let gate_status = match &adapter.harness.gate {
        None => format!(
            "provider '{driver}' declares no `hands.harness.gate` fragment{}",
            measured(&adapter.harness.gate_gap)
        ),
        Some(_) => format!(
            "the engine does not lower `hands.harness.gate` onto an inline '{driver}' command"
        ),
    };
    format!(
        "seat '{what}' is an inline '{driver}' gate under the `harness` boundary with no hands \
         and no composed write permission or result delivery door ({gate_status}); headless \
         '{driver}' runs in its default permission mode and cannot write the result file. Seat \
         it through an agent, declare `tools.allow` so the adapter's permission template is \
         composed, switch to a harness with a measured `hands.harness.gate` fragment, or run \
         the realm under a boxed boundary (decision 0046 ruling 4)"
    )
}

fn agent_refusal(what: &str, link: usize, provider: &str, adapter: &Adapter) -> String {
    let gate_status = match &adapter.harness.gate {
        None => format!(
            "and declares no `hands.harness.gate` fragment{}",
            measured(&adapter.harness.gate_gap)
        ),
        Some(_) => "and this seat declares no hands to invoke `hands.harness.gate`".to_string(),
    };
    format!(
        "seat '{what}' gate link {link} resolves to provider '{provider}' under the `harness` \
         boundary, whose driver template grants no headless write permission {gate_status}; \
         headless '{provider}' runs in its default permission mode and cannot write the result \
         file. Configure a permission template on the adapter, declare hands on a harness with a \
         measured `hands.harness.gate` fragment, or run the realm under a boxed boundary \
         (decision 0046 ruling 4)"
    )
}
