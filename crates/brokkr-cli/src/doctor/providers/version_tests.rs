//! Whole-row tests for doctor's measured-version comparison (#1240).

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use brokkr_drivers::adapters::{DshInvocation, DshSelection, DshUnprepared};
use brokkr_protocol::adapter_data::parse_observed_version;
use brokkr_runtime::agents::{
    Adapter, McpAxis, McpHands, McpHost, McpInvocation, McpIsolation, McpMeasurement, McpShape,
    McpSupport,
};
use brokkr_runtime::{Adapters, Availability, Presence};

use super::*;
use crate::doctor::version::{invocation_version, tool_probed, VersionAnswer};
use crate::doctor::{dsh_provider_line_with, no_composite};

const CLAUDE_MEASURED_VERSIONS: &str = "2.1.287, 2.1.308, 2.1.316, 2.1.336";
const CODEX_MEASURED_VERSIONS: &str = "0.164.0, 0.166.0";

/// Fake version probe for tests about other doctor behaviour: answers a
/// version each shipped adapter actually measured so incompatible-major rows
/// do not mask the subject under test (#1240).
pub(crate) fn measured_present(program: &str) -> Probe {
    let version = match program {
        "claude" => "2.1.308",
        "codex" => "0.164.0",
        "dsh" => "0.2.1-rc.2",
        _ => "1.0.0",
    };
    Probed::Answered(version.into()).into()
}

/// Qoder's example adapter, loaded from the directory the guide tells an
/// operator to copy it into.
fn example_adapter(provider: &str) -> Adapter {
    let dir = tempfile::tempdir().unwrap();
    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/examples/adapters")
        .join(format!("{provider}.json"));
    std::fs::copy(example, dir.path().join(format!("{provider}.json"))).unwrap();
    let adapters = Adapters::load(dir.path()).unwrap();
    let adapter = adapters
        .providers()
        .find(|adapter| adapter.provider == provider)
        .unwrap_or_else(|| panic!("missing example adapter {provider}"))
        .clone();
    adapter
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

/// Stage an executable script via a child writer and atomic rename so this
/// test process never holds a write descriptor on the inode (avoiding ETXTBSY).
fn stage_fake_binary(dir: &Path, name: &str, script_body: &str) -> PathBuf {
    let staged = dir.join(format!(".{name}.staging"));
    let mut writer = Command::new("/bin/sh")
        .arg("-c")
        .arg("cat > \"$0\"")
        .arg(&staged)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writer
        .stdin
        .take()
        .expect("piped")
        .write_all(script_body.as_bytes())
        .unwrap();
    assert!(writer.wait().unwrap().success(), "staging {name}");
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)).unwrap();
    let target = dir.join(name);
    std::fs::rename(&staged, &target).unwrap();
    target
}

/// The scratch directory of `test`, given only once it plays alone. A probed
/// child leads a group of its own, so beside another test's live attempt the
/// attempt tracker reads it as an adopted orphan and reaps or kills it before
/// doctor's own wait, and the probe reports no answer (#1088).
fn own_tempdir(test: &str) -> Option<tempfile::TempDir> {
    let test = format!("doctor::providers::version_tests::{test}");
    brokkr_protocol::process::in_its_own_engine(&test).then(|| tempfile::tempdir().unwrap())
}

/// Stage a fake binary whose `--version` writes exact `raw_stdout` bytes and
/// exits 0, then run doctor's real `tool_probed` + `probe_provider` path.
fn run_real_fake_binary(
    provider: &str,
    dir: &Path,
    name: &str,
    raw_stdout: &[u8],
) -> (String, bool, Presence) {
    let payload = dir.join(format!("{name}.bin"));
    std::fs::write(&payload, raw_stdout).unwrap();
    let script = format!("#!/bin/sh\ncat '{}'\n", payload.display());
    let bin = stage_fake_binary(dir, name, &script);
    let mut adapter = shipped_adapter(provider);
    adapter.binary = bin.display().to_string();
    run_provider(&adapter, tool_probed, no_composite)
}

#[test]
fn raw_bytes_binding_matches_parse_observed_version_directly() {
    let cases: &[&[u8]] = &[
        b"2.1.251 (Claude Code)\n",
        b"codex-cli 0.159.0\n",
        b"9.0.0\t(Claude Code)\n",
        b"codex-cli\t9.0.0\n",
        b"\n9.0.0\n",
        b"\r\n  9.0.0 (Claude Code)\r\n",
        b"9.0.0\r(Claude Code)\n",
        b"2.1.316 \xff\n",
        b"2.1.\x07316\n",
        b"\xef\xbb\xbf9.0.0\n",
        b"\xef\xbb\xbf 9.0.0\n",
        b"codex-dev-build\n",
        b"v2.1.316\n",
        b"",
    ];
    for &raw in cases {
        let answer = VersionAnswer::from_bytes(raw);
        assert_eq!(
            answer.token,
            parse_observed_version(raw),
            "doctor token diverged from drivers' reader for raw={raw:?}"
        );
    }
}

#[test]
fn real_fake_binary_tab_banner_and_blank_first_line_emit_missing_unhealthy_rows() {
    let Some(dir) =
        own_tempdir("real_fake_binary_tab_banner_and_blank_first_line_emit_missing_unhealthy_rows")
    else {
        return;
    };
    let claude_serves = "serves fable (claude-fable-5-2), haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5)";
    let codex_serves =
        "serves astra (gpt-6.3-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)";
    struct MissingCase<'a> {
        provider: &'a str,
        name: &'a str,
        raw: &'a [u8],
        shown: &'a str,
        serves_text: &'a str,
        measured: &'a str,
    }
    let cases = [
        // F1 case 1a: tab-separated banner on Claude (`9.0.0\t(Claude Code)`)
        MissingCase {
            provider: "claude",
            name: "claude-tab",
            raw: b"9.0.0\t(Claude Code)\n",
            shown: "9.0.0(Claude Code)",
            serves_text: claude_serves,
            measured: CLAUDE_MEASURED_VERSIONS,
        },
        // F1 case 1b: tab-separated banner on Codex (`codex-cli\t9.0.0`)
        MissingCase {
            provider: "codex",
            name: "codex-tab",
            raw: b"codex-cli\t9.0.0\n",
            shown: "codex-cli9.0.0",
            serves_text: codex_serves,
            measured: CODEX_MEASURED_VERSIONS,
        },
        // F1 case 2: blank first line with another major on the second (`\n9.0.0\n`)
        MissingCase {
            provider: "claude",
            name: "claude-blank",
            raw: b"\n9.0.0\n",
            shown: "9.0.0",
            serves_text: claude_serves,
            measured: CLAUDE_MEASURED_VERSIONS,
        },
        // Extra edge: bare carriage return separating token and banner (`9.0.0\r(Claude Code)\n`)
        MissingCase {
            provider: "claude",
            name: "claude-cr",
            raw: b"9.0.0\r(Claude Code)\n",
            shown: "9.0.0(Claude Code)",
            serves_text: claude_serves,
            measured: CLAUDE_MEASURED_VERSIONS,
        },
    ];
    for case in cases {
        let (row, healthy, presence) =
            run_real_fake_binary(case.provider, dir.path(), case.name, case.raw);
        assert!(!healthy, "{}", case.name);
        assert_eq!(presence, Presence::Available, "{}", case.name);
        assert_eq!(
            row,
            format!(
                "MISSING  {}: {} · {} · observed 9.0.0 differs from measured {} (different major version is not compatible)",
                case.provider, case.shown, case.serves_text, case.measured
            ),
            "{}",
            case.name
        );
    }
}

#[test]
fn real_fake_binary_non_utf8_and_control_char_in_token_emit_f2_warn_rows() {
    let Some(dir) =
        own_tempdir("real_fake_binary_non_utf8_and_control_char_in_token_emit_f2_warn_rows")
    else {
        return;
    };

    // F1 case 3: non-UTF-8 byte beside a version (`2.1.316 \xff\n`) -> F2 warn
    let (row, healthy, presence) =
        run_real_fake_binary("claude", dir.path(), "claude-nonutf8", b"2.1.316 \xff\n");
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "warn     claude: 2.1.316 \u{fffd} · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
         no version could be read from the binary's answer"
    );

    // F1 case 4: control character inside the token (`2.1.\x07316\n`) -> F2 warn
    let (row, healthy, presence) =
        run_real_fake_binary("claude", dir.path(), "claude-ctrl", b"2.1.\x07316\n");
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "warn     claude: 2.1.316 · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
         no version could be read from the binary's answer"
    );

    // Extra edge: UTF-8 BOM glued to token (`\xef\xbb\xbf9.0.0\n`) -> drivers read None -> F2 warn
    let (row, healthy, _) =
        run_real_fake_binary("claude", dir.path(), "claude-bom", b"\xef\xbb\xbf9.0.0\n");
    assert!(healthy);
    assert_eq!(
        row,
        "warn     claude: <U+FEFF>9.0.0 · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
         no version could be read from the binary's answer"
    );

    // Extra edge: version printed to stderr only (stdout empty) -> Probed::Silent
    let stderr_bin = stage_fake_binary(dir.path(), "claude-stderr", "#!/bin/sh\necho 9.0.0 >&2\n");
    let mut adapter = shipped_adapter("claude");
    adapter.binary = stderr_bin.display().to_string();
    let (row, healthy, presence) = run_provider(&adapter, tool_probed, no_composite);
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "warn     claude: binary '{}' found at '{}', and its version probe \
             printed no version · serves fable (claude-fable-5-2), \
             haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5)",
            stderr_bin.display(),
            stderr_bin.display()
        )
    );
}

#[test]
fn real_fake_dsh_binary_reads_raw_bytes_through_invocation_version() {
    let Some(dir) = own_tempdir("real_fake_dsh_binary_reads_raw_bytes_through_invocation_version")
    else {
        return;
    };
    let dsh = shipped_adapter("dsh");
    let dsh_serves = serves(&dsh);

    let cases: [(&str, &[u8], &str, bool); 4] = [
        (
            "dsh-tab",
            b"9.0.0\t(dsh)\n",
            "MISSING  dsh: 9.0.0(dsh) · {SERVES} · composite unreadable: the DSH layout is unreadable: no dsh home \
             (no declared wrapper_digest) · observed 9.0.0 differs from measured \
             {MEASURED} (different major version is not compatible)",
            false,
        ),
        (
            "dsh-blank",
            b"\n9.0.0\n",
            "MISSING  dsh: 9.0.0 · {SERVES} · composite unreadable: the DSH layout is unreadable: no dsh home \
             (no declared wrapper_digest) · observed 9.0.0 differs from measured \
             {MEASURED} (different major version is not compatible)",
            false,
        ),
        (
            "dsh-nonutf8",
            b"0.2.1-rc.2 \xff\n",
            "warn     dsh: 0.2.1-rc.2 \u{fffd} · {SERVES} · composite unreadable: the DSH layout is unreadable: no dsh home \
             (no declared wrapper_digest) · no version could be read from the binary's answer",
            true,
        ),
        (
            "dsh-ctrl",
            b"0.2.\x071-rc.2\n",
            "warn     dsh: 0.2.1-rc.2 · {SERVES} · composite unreadable: the DSH layout is unreadable: no dsh home \
             (no declared wrapper_digest) · no version could be read from the binary's answer",
            true,
        ),
    ];

    for (name, raw, expected_template, expected_healthy) in cases {
        let (row, healthy, presence, _) = run_real_fake_dsh(dir.path(), name, raw);
        assert_eq!(presence, Presence::Available, "{name}");
        assert_eq!(healthy, expected_healthy, "{name}");
        assert_eq!(
            row,
            expected_template
                .replace("{SERVES}", &dsh_serves)
                .replace("{MEASURED}", &DSH_MEASURED.join(", ")),
            "{name}"
        );
    }
}

#[test]
fn the_shipped_codex_resume_version_keeps_the_row_unchanged_with_a_leading_banner() {
    let codex = shipped_adapter("codex");
    let (row, healthy, presence) = run_provider(
        &codex,
        |_| Probed::Answered("codex-cli 0.166.0".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "ok       codex: codex-cli 0.166.0 · serves astra (gpt-6.3-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)\n\
         warn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later (installed 0.166.0)"
    );
}

#[test]
fn an_unmeasured_codex_version_warns_and_names_both_measured_versions() {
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
        format!(
            "warn     codex: codex-cli 0.159.0 · serves astra (gpt-6.3-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra) · \
 observed 0.159.0 differs from measured {CODEX_MEASURED_VERSIONS} (same major, compatible)\n\
warn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later (installed 0.159.0)"
        )
    );
}

#[test]
fn multiple_measured_versions_of_one_major_accept_any_match_and_warn_on_unmeasured_patch() {
    let claude = shipped_adapter("claude");
    // An unmeasured patch warns and names every measured version.
    let (row, healthy, _) = run_provider(
        &claude,
        |_| Probed::Answered("2.1.251 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!(
            "warn     claude: 2.1.251 (Claude Code) · serves fable (claude-fable-5-2), \
             haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
             observed 2.1.251 differs from measured {CLAUDE_MEASURED_VERSIONS} (same major, compatible)"
        )
    );

    // A measured version still produces an ok row.
    let (row, healthy, _) = run_provider(
        &claude,
        |_| Probed::Answered("2.1.287 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(
        row,
        "ok       claude: 2.1.287 (Claude Code) · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5)"
    );
}

fn assert_codex_missing_row(measured: &[&str], observed: &str, expected_measured: &str) {
    let adapter = with_measured_versions(shipped_adapter("codex"), measured);
    let codex_serves = serves(&adapter);
    let mut report = Report::empty();
    let mut availability = Availability::unspecified();
    let answer = VersionAnswer::from(observed);
    let obs = Observed {
        binary: adapter.binary.clone(),
        version: Some(answer.clone()),
        warning: false,
        suffix: String::new(),
        cause: None,
    };
    availability.record(&adapter.provider, Presence::Available);
    emit_answered(&mut report, &adapter, &answer, &codex_serves, &obs);
    assert!(!report.healthy);
    assert_eq!(
        report.render(),
        format!(
            "MISSING  codex: {observed} · {codex_serves} · observed {observed} differs from measured {expected_measured} (different major version is not compatible)"
        )
    );
}

#[test]
fn f3_never_lowers_incompatible_or_cannot_compare_even_when_one_measured_version_matches() {
    // Two majors (1.0.0 and 2.0.0) with observed equal to 2.0.0 -> still MISSING.
    assert_codex_missing_row(&["1.0.0", "2.0.0"], "2.0.0", "1.0.0");

    // One matching version (2.0.0) and one incomparable entry -> still warn (CannotCompare).
    let with_free_text =
        with_measured_versions(shipped_adapter("codex"), &["2.0.0", "unpublished: custom"]);
    let (row, healthy, _) = run_provider(
        &with_free_text,
        |_| Probed::Answered("2.0.0".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(
        row,
        "warn     codex: 2.0.0 · serves astra (gpt-6.3-astra), \
         luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra) · \
 observed '2.0.0' cannot be compared: the record's measured version is not a version number"
    );
}

#[test]
fn cannot_be_compared_with_shipped_lanetally_omits_digests_and_counts_non_version_entries() {
    let lanetally = shipped_adapter("lanetally");
    let (row, healthy, presence) = run_provider(
        &lanetally,
        |_| Probed::Answered("2.1.287 (Claude Code)".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert!(!row.contains("sha256"), "{row}");
    assert!(!row.contains("session-wrapper.sh"), "{row}");
    assert_eq!(
        row,
        "warn     lanetally: 2.1.287 (Claude Code) · serves fable-tallied (claude-fable-5-2), \
         opus-tallied (claude-opus-5-5), sonnet-tallied (claude-sonnet-5-5) · \
 observed '2.1.287' cannot be compared: 2 measured versions in the record are not version numbers"
    );
}

#[test]
fn cannot_be_compared_covers_single_non_version_and_mixed_version_and_non_version_entries() {
    let codex = shipped_adapter("codex");
    let codex_serves = serves(&codex);

    // Single non-version entry (with terminal escapes) is never printed.
    let one_non_version = with_measured_versions(codex.clone(), &["custom\u{1b}[2J\u{202e}build"]);
    let (row, healthy, _) = run_provider(
        &one_non_version,
        |_| Probed::Answered("0.164.0".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert!(!row.contains('\u{1b}'));
    assert!(!row.contains('\u{202e}'));
    assert!(!row.contains("custom"));
    assert_eq!(
        row,
        format!(
            "warn     codex: 0.164.0 · {codex_serves} · \
 observed '0.164.0' cannot be compared: the record's measured version is not a version number\n\
warn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later (installed 0.164.0)"
        )
    );

    // Mixed: version number + 1 non-version, and version number + 2 non-versions.
    let mixed_cases: [(&[&str], &str); 2] = [
        (
            &["0.164.0", "unpublished: one"],
            "1 measured version that is not a version number",
        ),
        (
            &["0.164.0", "unpublished: one", "unpublished: two"],
            "2 measured versions that are not version numbers",
        ),
    ];
    for (versions, suffix) in mixed_cases {
        let adapter = with_measured_versions(codex.clone(), versions);
        let (row, healthy, _) = run_provider(
            &adapter,
            |_| Probed::Answered("0.2.1.4".into()).into(),
            no_composite,
        );
        assert!(healthy);
        assert!(!row.contains("unpublished"));
        assert_eq!(
            row,
            format!(
                "warn     codex: 0.2.1.4 · {codex_serves} · observed '0.2.1.4' cannot be compared with measured '0.164.0' and {suffix}\nwarn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later (observed '0.2.1.4' cannot be compared)"
            )
        );
    }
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
        format!(
            "MISSING  claude: 3.0.0 (Claude Code) · serves fable (claude-fable-5-2), \
             haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · \
             observed 3.0.0 differs from measured {CLAUDE_MEASURED_VERSIONS} \
             (different major version is not compatible)"
        )
    );

    // Mixed adapter: one matching major (2.0.0), one different major (1.5.0),
    // and one incomparable string; worst is Incompatible and only 1.5.0 is named.
    assert_codex_missing_row(&["2.0.0", "1.5.0", "unpublished: custom"], "2.0.0", "1.5.0");
}

#[test]
fn providers_with_no_shapes_or_missing_binary_stay_unchanged_and_tokenless_answer_warns() {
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
    let unchanged_cases: [(Adapter, ProbeFn, &str); 2] = [
        (legacy, |_| Probed::Answered("9.9.9".into()).into(), "9.9.9"),
        (
            empty_shapes,
            |_| Probed::Answered("9.9.9".into()).into(),
            "9.9.9",
        ),
    ];
    for (adapter, probe, shown) in unchanged_cases {
        let (row, healthy, _) = run_provider(&adapter, probe, no_composite);
        assert!(healthy);
        assert_eq!(row, format!("ok       codex: {shown} · {codex_serves}"));
    }

    // F2: declared shapes + answered binary with no readable version token -> warn
    let (row, healthy, presence) = run_provider(
        &codex,
        |_| Probed::Answered("codex-dev-build".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "warn     codex: codex-dev-build · {codex_serves} · \
             no version could be read from the binary's answer\n\
             warn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later \
             (no version could be read from the binary's answer)"
        )
    );

    // Missing binary
    let (row, healthy, presence) = run_provider(&codex, |_| Probed::NotFound.into(), no_composite);
    assert!(healthy);
    assert_eq!(presence, Presence::Unavailable);
    assert_eq!(
        row,
        "warn     codex: binary 'codex' not found — seats resolving to this provider \
         will fail to spawn · \
         serves astra (gpt-6.3-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)"
    );

    // Silent binary
    let (row, healthy, presence) = run_provider(&codex, |_| Probed::Silent.into(), no_composite);
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        "warn     codex: binary 'codex' found on PATH, and its version probe printed no version · \
         serves astra (gpt-6.3-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)"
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
        version: probe(&adapter.binary).probed.answer(),
        warning,
        suffix: suffix.into(),
        cause: None,
    }
}

const DSH_MEASURED: [&str; 3] = ["0.1.5-rc.1", "0.2.1-rc.2", "0.2.2-rc.5"];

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
    let measured = DSH_MEASURED.join(", ");

    // 1. Same (the current DSH release is measured by the shipped record).
    let (row, healthy, _) = run_provider(
        &dsh,
        |_| Probed::Answered("0.2.2-rc.5".into()).into(),
        dsh_composite_ok,
    );
    assert!(healthy);
    assert_eq!(
        row,
        format!("ok       dsh: 0.2.2-rc.5 · {dsh_serves} · {DSH_OK_SUFFIX}")
    );

    // 2. Compatible (the guide sample is outside the measured versions).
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
 observed 0.1.5-rc.2 differs from measured {measured} \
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
 observed '0.2.1.4' cannot be compared with measured {}",
            format_args!("'{}'", DSH_MEASURED.join("', '"))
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
 observed 1.0.0 differs from measured {measured} \
 (different major version is not compatible)"
        )
    );
}

#[test]
fn a_row_that_warned_already_keeps_its_reason_and_gains_the_version_result() {
    let dsh = shipped_adapter("dsh");
    let dsh_serves = serves(&dsh);
    let measured = DSH_MEASURED.join(", ");

    // Same (F3 match on shipped dsh.json) + already warning composite keeps the warning byte for byte
    let (row, healthy, _) = run_provider(
        &dsh,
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
 observed 0.1.5-rc.2 differs from measured {measured} \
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
 observed 1.0.0 differs from measured {measured} \
 (different major version is not compatible)"
        )
    );
}

fn run_real_fake_dsh(
    dir: &Path,
    name: &str,
    raw: &[u8],
) -> (String, bool, Presence, std::path::PathBuf) {
    let dsh = shipped_adapter("dsh");
    let dsh_serves = serves(&dsh);
    let payload = dir.join(format!("{name}.bin"));
    std::fs::write(&payload, raw).unwrap();
    let bin = stage_fake_binary(
        dir,
        name,
        &format!("#!/bin/sh\ncat '{}'\n", payload.display()),
    );
    let observed = dsh_provider_line_with(
        &dsh,
        invocation_version,
        || {
            Ok(DshSelection {
                executable: bin.display().to_string(),
                admission: Err(DshUnprepared::Unlocated {
                    invocation: DshInvocation::of(&bin),
                    cause: brokkr_drivers::adapters::CompositeError::Config("no dsh home".into()),
                }),
            })
        },
        |_| unreachable!("unlocated home skips composite"),
    );
    let mut report = Report::empty();
    let presence = match &observed.version {
        Some(version) => {
            emit_answered(&mut report, &dsh, version, &dsh_serves, &observed);
            Presence::Available
        }
        None => {
            report_not_found(&mut report, &dsh, observed, &dsh_serves);
            Presence::Unavailable
        }
    };
    (report.render(), report.healthy, presence, bin)
}

#[test]
fn real_fake_binary_answers_longer_than_read_cap_match_drivers() {
    let Some(dir) = own_tempdir("real_fake_binary_answers_longer_than_read_cap_match_drivers")
    else {
        return;
    };
    let claude_serves = "serves fable (claude-fable-5-2), haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5)";
    let codex_serves =
        "serves astra (gpt-6.3-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra)";

    // Valid UTF-8 multibyte character split across byte 4096 still yields token 9.0.0 -> MISSING.
    let mut split_utf8 = b"9.0.0 (Claude Code)\n".to_vec();
    split_utf8.extend(std::iter::repeat_n(b'a', 4075));
    split_utf8.extend_from_slice("é".as_bytes());
    let (row, healthy, presence) =
        run_real_fake_binary("claude", dir.path(), "claude-split-utf8", &split_utf8);
    assert!(!healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "MISSING  claude: 9.0.0 (Claude Code) · {claude_serves} · observed 9.0.0 differs from measured {CLAUDE_MEASURED_VERSIONS} (different major version is not compatible)"
        )
    );

    // >4096 bytes of leading banner text before 9.0.0 -> MISSING.
    let long_banner = format!("{} 9.0.0\n", "a".repeat(4096));
    let (row, healthy, _) = run_real_fake_binary(
        "codex",
        dir.path(),
        "codex-long-banner",
        long_banner.as_bytes(),
    );
    assert!(!healthy);
    assert_eq!(
        row,
        format!(
            "MISSING  codex: {} · {codex_serves} · observed 9.0.0 differs from measured {CODEX_MEASURED_VERSIONS} (different major version is not compatible)",
            "a".repeat(4096)
        )
    );

    // >4096 blank lines before 9.0.0 -> MISSING (display falls back to token on provider row).
    let long_blanks = format!("{}9.0.0\n", "\n".repeat(4096));
    let (row, healthy, _) = run_real_fake_binary(
        "claude",
        dir.path(),
        "claude-long-blanks",
        long_blanks.as_bytes(),
    );
    assert!(!healthy);
    assert_eq!(
        row,
        format!(
            "MISSING  claude: 9.0.0 · {claude_serves} · observed 9.0.0 differs from measured {CLAUDE_MEASURED_VERSIONS} (different major version is not compatible)"
        )
    );

    // Token straddling byte 4096 (`0.164.0-beta`) is not truncated to measured `0.164.0`.
    let straddling = format!("{} 0.164.0-beta\n", "a".repeat(4088));
    let (row, healthy, _) =
        run_real_fake_binary("codex", dir.path(), "codex-straddle", straddling.as_bytes());
    assert!(healthy);
    assert_eq!(
        row,
        format!(
            "warn     codex: {} 0.164.0 · {codex_serves} · observed 0.164.0-beta differs from measured {CODEX_MEASURED_VERSIONS} (same major, compatible)\n\
warn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later (installed 0.164.0-beta)",
            "a".repeat(4088)
        )
    );

    // Invalid UTF-8 past byte 4096 rejects the whole answer -> F2 warn (not silent ok).
    let mut late_bad = b"0.164.0\n".to_vec();
    late_bad.extend(std::iter::repeat_n(b'a', 4088));
    late_bad.push(0xff);
    let (row, healthy, _) = run_real_fake_binary("codex", dir.path(), "codex-late-bad", &late_bad);
    assert!(healthy);
    assert_eq!(
        row,
        format!(
            "warn     codex: 0.164.0 · {codex_serves} · no version could be read from the binary's answer\nwarn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later (no version could be read from the binary's answer)"
        )
    );

    // Same uncapped streaming holds for dsh through invocation_version.
    let dsh_serves = serves(&shipped_adapter("dsh"));
    let (row, healthy, presence, _) =
        run_real_fake_dsh(dir.path(), "dsh-long-blanks", long_blanks.as_bytes());
    assert!(!healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "MISSING  dsh: 9.0.0 · {dsh_serves} · composite unreadable: the DSH layout is unreadable: no dsh home (no declared wrapper_digest) · observed 9.0.0 differs from measured {} (different major version is not compatible)",
            DSH_MEASURED.join(", ")
        )
    );
}

#[test]
fn blank_first_line_does_not_alter_non_provider_or_no_shape_rows() {
    let dir = tempfile::tempdir().unwrap();
    let payload = dir.path().join("blank-ver.bin");
    std::fs::write(&payload, b"\n0.11.0\n").unwrap();
    let bin = stage_fake_binary(
        dir.path(),
        "blank-tool",
        &format!("#!/bin/sh\ncat '{}'\n", payload.display()),
    );
    // Non-provider rows (git, python3, boundary/bwrap floor) read Probed::version(),
    // which keeps safe_line's empty first line byte for byte unchanged.
    assert_eq!(
        tool_probed(&bin.display().to_string()).version(),
        Some(String::new())
    );

    // A provider whose adapter declares no shapes (Inapplicable) keeps printed no version.
    let mut exec = shipped_adapter("exec");
    exec.binary = bin.display().to_string();
    let (row, healthy, presence) = run_provider(&exec, tool_probed, no_composite);
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "warn     exec: binary '{}' found at '{}', and its version probe printed no version · {}",
            bin.display(),
            bin.display(),
            serves(&exec)
        )
    );
}

#[test]
fn silent_and_blank_tokenless_answers_are_classified_consistently() {
    let dir = tempfile::tempdir().unwrap();
    let claude_serves = "serves fable (claude-fable-5-2), haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5)";
    let dsh_serves = serves(&shipped_adapter("dsh"));

    // Blank first line + non-empty tokenless second line -> F2 warn with no empty display slot.
    let (row, healthy, presence) = run_real_fake_binary(
        "claude",
        dir.path(),
        "claude-blank-tokenless",
        b"\nno-version-here\n",
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "warn     claude: {claude_serves} · no version could be read from the binary's answer"
        )
    );

    // Same blank-first-line tokenless answer on dsh -> F2 warn with no empty display slot.
    let (row, healthy, presence, _) =
        run_real_fake_dsh(dir.path(), "dsh-blank-tokenless", b"\nno-version-here\n");
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "warn     dsh: {dsh_serves} · composite unreadable: the DSH layout is unreadable: no dsh home (no declared wrapper_digest) · no version could be read from the binary's answer"
        )
    );

    // Truly silent dsh (0 bytes stdout) -> invocation_version returns None (not an empty display slot).
    let (row, healthy, presence, silent_bin) = run_real_fake_dsh(dir.path(), "dsh-silent", b"");
    assert!(healthy);
    assert_eq!(presence, Presence::Unavailable);
    assert_eq!(
        row,
        format!(
            "warn     dsh: binary '{}' not found — seats resolving to this provider will fail to spawn · {dsh_serves}",
            silent_bin.display()
        )
    );
}

/// Under the operator's drift ruling a same-major patch upgrade warns in
/// `brokkr doctor` and leaves the row healthy, never `MISSING` or refusing
/// the launch (#1235, #1234): Qoder's example carries its 1.1.95 MCP shapes
/// and 1.2.1 resume shapes, and an installed 1.1.101 is the drift `warn`
/// row. The driver's major-version guard agrees: the same-major observed
/// token is returned, not refused.
#[test]
fn qoder_1_1_101_is_a_drift_warning_not_a_refusal() {
    let qoder = example_adapter("qoder");
    let qoder_serves = serves(&qoder);
    let (row, healthy, presence) = run_provider(
        &qoder,
        |_| Probed::Answered("1.1.101".into()).into(),
        no_composite,
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert_eq!(
        row,
        format!(
            "warn     qoder: 1.1.101 · {qoder_serves} · observed 1.1.101 differs from measured \
             1.1.95, 1.2.1 (same major, compatible)"
        )
    );
    let (major, healthy, _) = run_provider(
        &qoder,
        |_| Probed::Answered("2.0.0".into()).into(),
        no_composite,
    );
    assert!(
        !healthy,
        "a different major is the unhealthy row, not 1.1.101"
    );
    assert!(major.starts_with("MISSING  qoder: 2.0.0"), "{major}");
}

/// Issue #1715: `brokkr doctor` warns when the installed Codex CLI is older
/// than a model's declared `min_cli_version` floor (Astra 6.3 needs 0.177.1),
/// naming the alias, model id, floor and installed version without failing
/// health, and stays silent on the floor once the installed version meets it.
#[test]
fn shipped_codex_warns_below_astra_cli_floor_and_is_silent_at_or_above_it() {
    let codex = shipped_adapter("codex");
    let codex_serves = serves(&codex);
    assert_eq!(
        codex
            .model_min_cli_versions
            .get("astra")
            .map(String::as_str),
        Some("0.177.1")
    );

    type ProbeCase<'a> = (&'a str, &'a str, fn(&str) -> Probe);
    let older: [ProbeCase<'_>; 3] = [
        ("codex-cli 0.174.0", "0.174.0", |_| {
            Probed::Answered("codex-cli 0.174.0".into()).into()
        }),
        ("codex-cli 0.177.0", "0.177.0", |_| {
            Probed::Answered("codex-cli 0.177.0".into()).into()
        }),
        ("codex-cli 0.177.1-rc.1", "0.177.1-rc.1", |_| {
            Probed::Answered("codex-cli 0.177.1-rc.1".into()).into()
        }),
    ];
    for (banner, installed, probe) in older {
        let (row, healthy, presence) = run_provider(&codex, probe, no_composite);
        assert!(healthy, "{banner} must warn, not fail health");
        assert_eq!(presence, Presence::Available);
        assert_eq!(
            row,
            format!(
                "warn     codex: {banner} · {codex_serves} · observed {installed} differs from \
                 measured {CODEX_MEASURED_VERSIONS} (same major, compatible)\n\
                 warn     codex: astra (gpt-6.3-astra) needs CLI 0.177.1 or later \
                 (installed {installed})"
            )
        );
    }

    let meets: [ProbeCase<'_>; 3] = [
        ("codex-cli 0.177.1", "0.177.1", |_| {
            Probed::Answered("codex-cli 0.177.1".into()).into()
        }),
        ("codex-cli 0.177.1+build.2", "0.177.1+build.2", |_| {
            Probed::Answered("codex-cli 0.177.1+build.2".into()).into()
        }),
        ("codex-cli 0.177.3", "0.177.3", |_| {
            Probed::Answered("codex-cli 0.177.3".into()).into()
        }),
    ];
    for (banner, installed, probe) in meets {
        let (row, healthy, presence) = run_provider(&codex, probe, no_composite);
        assert!(healthy, "{banner}");
        assert_eq!(presence, Presence::Available);
        assert_eq!(
            row,
            format!(
                "warn     codex: {banner} · {codex_serves} · observed {installed} differs from \
                 measured {CODEX_MEASURED_VERSIONS} (same major, compatible)"
            )
        );
    }
}

/// Issue #1715: per-model CLI version floors also fire on an adapter with no
/// measured MCP shapes (including a blank-first-line `--version` banner), in
/// alias order, only for models whose floor exceeds the installed version, and
/// with control characters in the concrete model id escaped through `Safe`.
fn floor_only_adapter() -> Adapter {
    let mut adapter = shipped_adapter("codex");
    adapter.mcp = McpSupport::Legacy { flag: None };
    adapter.models = BTreeMap::from([
        ("alpha".into(), "model-alpha\u{1b}[2J".into()),
        ("beta".into(), "model-beta".into()),
        ("gamma".into(), "model-gamma".into()),
    ]);
    adapter.model_min_cli_versions = BTreeMap::from([
        ("alpha".into(), "0.177.1".into()),
        ("beta".into(), "0.174.0".into()),
    ]);
    adapter
}

fn run_real_fake_adapter(
    mut adapter: Adapter,
    dir: &Path,
    name: &str,
    raw_stdout: &[u8],
) -> (String, bool, Presence, PathBuf) {
    let payload = dir.join(format!("{name}.bin"));
    std::fs::write(&payload, raw_stdout).unwrap();
    let bin = stage_fake_binary(
        dir,
        name,
        &format!("#!/bin/sh\ncat '{}'\n", payload.display()),
    );
    adapter.binary = bin.display().to_string();
    let (row, healthy, presence) = run_provider(&adapter, tool_probed, no_composite);
    (row, healthy, presence, bin)
}

#[test]
fn model_cli_floors_work_without_measured_shapes_and_escape_model_ids() {
    let dir = tempfile::tempdir().unwrap();
    let (row, healthy, presence, _) = run_real_fake_adapter(
        floor_only_adapter(),
        dir.path(),
        "blank-floor",
        b"\n0.174.0\n",
    );
    assert!(healthy);
    assert_eq!(presence, Presence::Available);
    assert!(!row.contains('\u{1b}'), "{row:?}");
    assert_eq!(
        row,
        "ok       codex: 0.174.0 · serves alpha (model-alpha[2J), beta (model-beta), \
         gamma (model-gamma)\n\
         warn     codex: alpha (model-alpha[2J) needs CLI 0.177.1 or later (installed 0.174.0)"
    );
}

/// Proposed decision 0185: floor-only adapters downgrade blank, tokenless
/// `--version` answers to `Probed::Silent` (never emitting a version-less `ok`
/// row), and emit floor warnings on both incomparable (`CannotCompare`) and
/// unreadable (`token == None`) versions, including when a non-semver measured
/// shape matches the observed banner.
#[test]
fn floor_only_blank_tokenless_downgrades_to_silent_and_unverifiable_versions_warn() {
    let dir = tempfile::tempdir().unwrap();
    let adapter = floor_only_adapter();
    let floor_serves = "serves alpha (model-alpha[2J), beta (model-beta), gamma (model-gamma)";

    for (name, raw) in [
        ("blank-nl", &b"\n"[..]),
        ("blank-spaces", &b"   \n"[..]),
        ("blank-tokenless-line", &b"\nno-version-here\n"[..]),
    ] {
        let (row, healthy, presence, bin) =
            run_real_fake_adapter(adapter.clone(), dir.path(), name, raw);
        assert!(healthy, "{name}");
        assert_eq!(presence, Presence::Available, "{name}");
        assert_eq!(
            row,
            format!(
                "warn     codex: binary '{}' found at '{}', and its version probe printed no version · {floor_serves}",
                bin.display(),
                bin.display()
            ),
            "{name}"
        );
    }

    let assert_unverifiable =
        |adapter: Adapter, name: &str, raw: &[u8], banner: &str, reason: &str| {
            let (row, healthy, presence, _) = run_real_fake_adapter(adapter, dir.path(), name, raw);
            assert!(healthy, "{name}");
            assert_eq!(presence, Presence::Available, "{name}");
            assert_eq!(
                row,
                format!(
                    "ok       codex: {banner} · {floor_serves}\n\
                     warn     codex: alpha (model-alpha[2J) needs CLI 0.177.1 or later ({reason})\n\
                     warn     codex: beta (model-beta) needs CLI 0.174.0 or later ({reason})"
                ),
                "{name}"
            );
        };

    // Floor-only adapter with non-semver token (`0.174` -> CannotCompare) warns per floor.
    assert_unverifiable(
        adapter.clone(),
        "short-ver",
        b"mytool 0.174\n",
        "mytool 0.174",
        "observed '0.174' cannot be compared",
    );

    // Floor-only adapter with non-blank tokenless banner (`mytool dev`) warns per floor.
    assert_unverifiable(
        adapter.clone(),
        "dev-ver",
        b"mytool dev\n",
        "mytool dev",
        "no version could be read from the binary's answer",
    );

    // Matching non-semver measured shape (`0.174`) leaves the provider row `ok`,
    // yet declared floors still warn on `CannotCompare`.
    let non_semver_measured = with_measured_versions(adapter, &["0.174"]);
    assert_unverifiable(
        non_semver_measured,
        "matching-non-semver",
        b"mytool 0.174\n",
        "mytool 0.174",
        "observed '0.174' cannot be compared",
    );
}
