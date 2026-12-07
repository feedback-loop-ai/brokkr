//! Whole-row tests for doctor's measured-version comparison (#1240).

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_runtime::agents::{
    Adapter, McpAxis, McpHands, McpHost, McpInvocation, McpIsolation, McpMeasurement, McpShape,
    McpSupport,
};
use brokkr_runtime::{Adapters, Availability, Presence};

use super::*;
use crate::doctor::no_composite;

/// Fake version probe for tests about other doctor behaviour: answers a
/// version each shipped adapter actually measured so incompatible-major rows
/// do not mask the subject under test (#1240).
pub(crate) fn measured_present(program: &str) -> Probe {
    let version = match program {
        "claude" => "2.1.316",
        "codex" => "0.164.0",
        "dsh" => "0.2.1-rc.2",
        _ => "1.0.0",
    };
    Probed::Answered(version.into()).into()
}

fn shipped_adapter(provider: &str) -> Adapter {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let adapters = Adapters::load(&root).unwrap();
    let adapter = adapters
        .providers()
        .find(|adapter| adapter.provider == provider)
        .unwrap_or_else(|| panic!("missing shipped adapter {provider}"))
        .clone();
    adapter
}

fn shape(invocation: McpInvocation, hands: McpHands) -> McpShape {
    McpShape {
        invocation,
        hands,
        host: McpHost::Linux,
    }
}

fn measurement(version: &str) -> McpMeasurement {
    let measured = McpAxis::Measured {
        evidence: "fixture".into(),
    };
    McpMeasurement {
        version: version.into(),
        isolation: McpIsolation {
            ambient: measured.clone(),
            native_write: measured.clone(),
            store_read: measured.clone(),
            process_read: measured,
        },
    }
}

fn with_measured_versions(mut adapter: Adapter, versions: &[&str]) -> Adapter {
    let slots = [
        shape(McpInvocation::Cold, McpHands::NoHands),
        shape(McpInvocation::Cold, McpHands::Boxed),
        shape(McpInvocation::Replacement, McpHands::NoHands),
        shape(McpInvocation::Replacement, McpHands::Boxed),
    ];
    let mut shapes = BTreeMap::new();
    for (slot, version) in slots.into_iter().zip(versions.iter().copied()) {
        shapes.insert(slot, measurement(version));
    }
    adapter.mcp = McpSupport::Declared {
        carriage: McpAxis::Measured {
            evidence: "fixture".into(),
        },
        shapes,
    };
    adapter
}

fn run_provider(
    adapter: &Adapter,
    probe: fn(&str) -> Probe,
    composite: CompositeProbe,
) -> (String, bool, Presence) {
    let mut report = Report::empty();
    let mut availability = Availability::unspecified();
    probe_provider(&mut report, &mut availability, adapter, probe, composite);
    (
        report.render(),
        report.healthy,
        availability.presence(&adapter.provider),
    )
}

#[test]
fn all_measured_versions_equal_keeps_row_unchanged_even_with_leading_banner() {
    let codex = shipped_adapter("codex");
    let (row, healthy, presence) = run_provider(
        &codex,
        |_| Probed::Answered("codex-cli 0.164.0".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "ok       codex: codex-cli 0.164.0 · serves astra (gpt-6.2-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)"
    );
}

#[test]
fn compatible_against_one_measured_version_warns_and_names_both() {
    let codex = shipped_adapter("codex");
    let (row, healthy, presence) = run_provider(
        &codex,
        |_| Probed::Answered("codex-cli 0.159.0".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "warn     codex: codex-cli 0.159.0 · serves astra (gpt-6.2-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra) · \
         observed 0.159.0 differs from measured 0.164.0 (same major, compatible)"
    );
}

#[test]
fn compatible_against_multiple_measured_versions_names_each_differing_once_in_stable_order() {
    let claude = shipped_adapter("claude");
    // Differs from all three distinct measured versions (2.1.287, 2.1.308, 2.1.316).
    let (row, healthy, _) = run_provider(
        &claude,
        |_| Probed::Answered("2.1.251 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(
        row,
        "warn     claude: 2.1.251 (Claude Code) · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
         observed 2.1.251 differs from measured 2.1.287, 2.1.308, 2.1.316 (same major, compatible)"
    );

    // Equals one measured shape (2.1.287), differs from the other two (2.1.308, 2.1.316).
    let (row, healthy, _) = run_provider(
        &claude,
        |_| Probed::Answered("2.1.287 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(
        row,
        "warn     claude: 2.1.287 (Claude Code) · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
         observed 2.1.287 differs from measured 2.1.308, 2.1.316 (same major, compatible)"
    );
}

#[test]
fn cannot_be_compared_with_shipped_lanetally_warns_and_names_both_as_written() {
    let lanetally = shipped_adapter("lanetally");
    let (row, healthy, presence) = run_provider(
        &lanetally,
        |_| Probed::Answered("2.1.287 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "warn     lanetally: 2.1.287 (Claude Code) · serves fable-tallied (claude-fable-5-2), \
         opus-tallied (claude-opus-5-5), sonnet-tallied (claude-sonnet-5-5) · \
         observed '2.1.287' cannot be compared with measured \
         'unpublished: launcher sha256 b886c95ab275956bfef3ba0d9e6c617ec0878abdbddbd7369d2fe27903205dfb \
         running session-wrapper.sh 4614bb7 sha256 ecac09b98a39eeb618812e4d5838c35f0b9ed48482d345befed4f198fbc325d7 \
         over claude 2.1.287', \
         'unpublished: launcher sha256 b886c95ab275956bfef3ba0d9e6c617ec0878abdbddbd7369d2fe27903205dfb \
         running session-wrapper.sh 4614bb7 sha256 ecac09b98a39eeb618812e4d5838c35f0b9ed48482d345befed4f198fbc325d7 \
         over claude 2.1.308'"
    );
}

#[test]
fn cannot_be_compared_cleans_control_and_invisible_format_chars_from_measured_text() {
    let adapter =
        with_measured_versions(shipped_adapter("codex"), &["custom\u{1b}[2J\u{202e}build"]);
    let (row, healthy, _) = run_provider(
        &adapter,
        |_| Probed::Answered("0.164.0".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert!(!row.contains('\u{1b}'));
    assert!(!row.contains('\u{202e}'));
    assert_eq!(
        row,
        "warn     codex: 0.164.0 · serves astra (gpt-6.2-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra) · \
         observed '0.164.0' cannot be compared with measured 'custom[2J<U+202E>build'"
    );
}

#[test]
fn incompatible_major_emits_missing_unhealthy_row_naming_only_different_major_versions() {
    let claude = shipped_adapter("claude");
    let (row, healthy, presence) = run_provider(
        &claude,
        |_| Probed::Answered("3.0.0 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(!healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "MISSING  claude: 3.0.0 (Claude Code) · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
         observed 3.0.0 differs from measured 2.1.287, 2.1.308, 2.1.316 \
         (different major version is not compatible)"
    );

    // Mixed adapter: one matching major (2.0.0), one different major (1.5.0),
    // and one incomparable string; worst is Incompatible and only 1.5.0 is named.
    let mixed = with_measured_versions(
        shipped_adapter("codex"),
        &["2.0.0", "1.5.0", "unpublished: custom"],
    );
    let (row, healthy, _) = run_provider(
        &mixed,
        |_| Probed::Answered("2.0.0".into()).into(),
        no_composite,
    );
    assert!(!healthy);
    assert_eq!(
        row,
        "MISSING  codex: 2.0.0 · serves astra (gpt-6.2-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra) · \
         observed 2.0.0 differs from measured 1.5.0 (different major version is not compatible)"
    );
}

#[test]
fn providers_with_no_shapes_or_no_version_token_or_missing_binary_stay_unchanged() {
    // Inapplicable (exec)
    let exec = shipped_adapter("exec");
    let (row, healthy, _) = run_provider(
        &exec,
        |_| Probed::Answered("POSIX shell".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(
        row,
        "ok       exec: POSIX shell · serves no abstract model yet"
    );

    let codex = shipped_adapter("codex");
    let codex_serves = serves(&codex);
    let mut legacy = codex.clone();
    legacy.mcp = McpSupport::Legacy { flag: None };
    let empty_shapes = with_measured_versions(codex.clone(), &[]);
    type ProbeFn = fn(&str) -> Probe;
    let unchanged_cases: [(Adapter, ProbeFn, &str); 3] = [
        (legacy, |_| Probed::Answered("9.9.9".into()).into(), "9.9.9"),
        (
            empty_shapes,
            |_| Probed::Answered("9.9.9".into()).into(),
            "9.9.9",
        ),
        (
            codex.clone(),
            |_| Probed::Answered("codex-dev-build".into()).into(),
            "codex-dev-build",
        ),
    ];
    for (adapter, probe, shown) in unchanged_cases {
        let (row, healthy, _) = run_provider(&adapter, probe, no_composite);
        assert!(healthy);
        assert_eq!(row, format!("ok       codex: {shown} · {codex_serves}"));
    }

    // Missing binary
    let (row, healthy, presence) = run_provider(&codex, |_| Probed::NotFound.into(), no_composite);
    assert!(healthy);
    assert_eq!(presence, Presence::Unavailable);
    assert_eq!(
        row,
        "warn     codex: binary 'codex' not found — seats resolving to this provider \
         will fail to spawn · \
         serves astra (gpt-6.2-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)"
    );

    // Silent binary
    let (row, healthy, presence) = run_provider(&codex, |_| Probed::Silent.into(), no_composite);
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "warn     codex: binary 'codex' found on PATH, and its version probe printed no version · \
         serves astra (gpt-6.2-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)"
    );
}

fn dsh_observed(
    adapter: &Adapter,
    probe: fn(&str) -> Probe,
    warning: bool,
    suffix: &str,
) -> Observed {
    Observed {
        binary: adapter.binary.clone(),
        version: probe(&adapter.binary).version(),
        warning,
        suffix: suffix.into(),
        cause: None,
    }
}

const DSH_OK_SUFFIX: &str = "composite deadbeef plugin feedface (no declared wrapper_digest)";
const DSH_WARN_SUFFIX: &str =
    "composite deadbeef plugin feedface (differs from the declared wrapper_digest feedface)";

fn dsh_composite_ok(adapter: &Adapter, probe: fn(&str) -> Probe) -> Observed {
    dsh_observed(adapter, probe, false, DSH_OK_SUFFIX)
}

fn dsh_composite_warn(adapter: &Adapter, probe: fn(&str) -> Probe) -> Observed {
    dsh_observed(adapter, probe, true, DSH_WARN_SUFFIX)
}

#[test]
fn dsh_row_follows_all_four_version_answers() {
    let dsh = shipped_adapter("dsh");
    let dsh_serves = serves(&dsh);

    // 1. Same (single measured version 0.2.1-rc.2)
    let dsh_same = with_measured_versions(dsh.clone(), &["0.2.1-rc.2"]);
    let (row, healthy, _) = run_provider(
        &dsh_same,
        |_| Probed::Answered("0.2.1-rc.2".into()).into(),
        dsh_composite_ok,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!("ok       dsh: 0.2.1-rc.2 · {dsh_serves} · {DSH_OK_SUFFIX}")
    );

    // 2. Compatible (shipped dsh.json has 0.1.5-rc.1 and 0.2.1-rc.2; guide sample 0.1.5-rc.2)
    let (row, healthy, _) = run_provider(
        &dsh,
        |_| Probed::Answered("0.1.5-rc.2".into()).into(),
        dsh_composite_ok,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!(
            "warn     dsh: 0.1.5-rc.2 · {dsh_serves} · {DSH_OK_SUFFIX} · \
             observed 0.1.5-rc.2 differs from measured 0.1.5-rc.1, 0.2.1-rc.2 \
             (same major, compatible)"
        )
    );

    // 3. CannotCompare (fourth component observed against shipped dsh.json)
    let (row, healthy, _) = run_provider(
        &dsh,
        |_| Probed::Answered("0.2.1.4".into()).into(),
        dsh_composite_ok,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!(
            "warn     dsh: 0.2.1.4 · {dsh_serves} · {DSH_OK_SUFFIX} · \
             observed '0.2.1.4' cannot be compared with measured '0.1.5-rc.1', '0.2.1-rc.2'"
        )
    );

    // 4. Incompatible (major 1 vs shipped dsh.json major 0)
    let (row, healthy, _) = run_provider(
        &dsh,
        |_| Probed::Answered("1.0.0".into()).into(),
        dsh_composite_ok,
    );
    assert!(!healthy);
    assert_eq!(
        row,
        format!(
            "MISSING  dsh: 1.0.0 · {dsh_serves} · {DSH_OK_SUFFIX} · \
             observed 1.0.0 differs from measured 0.1.5-rc.1, 0.2.1-rc.2 \
             (different major version is not compatible)"
        )
    );
}

#[test]
fn a_row_that_warned_already_keeps_its_reason_and_gains_the_version_result() {
    let dsh = shipped_adapter("dsh");
    let dsh_serves = serves(&dsh);
    let dsh_same = with_measured_versions(dsh.clone(), &["0.2.1-rc.2"]);

    // Same + already warning composite keeps the warning byte for byte
    let (row, healthy, _) = run_provider(
        &dsh_same,
        |_| Probed::Answered("0.2.1-rc.2".into()).into(),
        dsh_composite_warn,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!("warn     dsh: 0.2.1-rc.2 · {dsh_serves} · {DSH_WARN_SUFFIX}")
    );

    // Compatible + already warning composite keeps composite warning and adds version warning
    let (row, healthy, _) = run_provider(
        &dsh,
        |_| Probed::Answered("0.1.5-rc.2".into()).into(),
        dsh_composite_warn,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!(
            "warn     dsh: 0.1.5-rc.2 · {dsh_serves} · {DSH_WARN_SUFFIX} · \
             observed 0.1.5-rc.2 differs from measured 0.1.5-rc.1, 0.2.1-rc.2 \
             (same major, compatible)"
        )
    );

    // Incompatible + already warning composite keeps composite warning and upgrades to MISSING
    let (row, healthy, _) = run_provider(
        &dsh,
        |_| Probed::Answered("1.0.0".into()).into(),
        dsh_composite_warn,
    );
    assert!(!healthy);
    assert_eq!(
        row,
        format!(
            "MISSING  dsh: 1.0.0 · {dsh_serves} · {DSH_WARN_SUFFIX} · \
             observed 1.0.0 differs from measured 0.1.5-rc.1, 0.2.1-rc.2 \
             (different major version is not compatible)"
        )
    );
}
