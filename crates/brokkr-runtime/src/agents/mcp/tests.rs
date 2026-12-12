//! U1b (decision 0065 slice two; SI1, SI2, MB2): adapter MCP facts are
//! typed through the real adapter loader, each axis and shape on its own.

use super::*;
use crate::agents::{Adapters, LibraryError};
use serde_json::json;

/// Load `body` through the real loader as the only adapter, in a fresh
/// canonicalised temporary root, so no row sees another row's file.
fn load(body: &Value) -> Result<Adapters, LibraryError> {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = format!("{}.json", body["provider"].as_str().unwrap());
    std::fs::write(root.join(file), serde_json::to_vec_pretty(body).unwrap()).unwrap();
    Adapters::load(&root)
}

fn support(body: &Value) -> McpSupport {
    let adapters = load(body).unwrap();
    let mcp = adapters.providers().next().unwrap().mcp.clone();
    mcp
}

fn problem(body: &Value) -> McpError {
    match load(body) {
        Err(LibraryError::Mcp(McpRefusal { problem, .. })) => problem,
        other => panic!("expected an 'mcp' refusal, got {other:?}"),
    }
}

/// An adapter for `provider`, run by harness `harness`, whose binary is
/// `binary`, declaring `mcp`. Boxed hands are declared, harness hands and
/// resume shapes are not.
fn adapter(provider: &str, harness: &str, binary: &str, mcp: Value) -> Value {
    json!({
        "provider": provider, "binary": binary,
        "driver": ["{brokkr}", "driver", harness, "--"],
        "models": {}, "model_flag": "unsupported", "efforts": [], "effort_flag": "unsupported",
        "tool_permissions": "unsupported", "mcp": mcp,
        "hands": {"workspace": ["--mcp-config", "{hands_mcp_json}"]},
    })
}

fn claude(mcp: Value) -> Value {
    adapter("claude", "claude", "claude", mcp)
}

/// Measured under `harness` on `binary`, version 2.1.287, on Linux.
fn on(harness: &str, binary: &str) -> Value {
    json!({"harness": harness, "binary": binary, "version": "2.1.287", "host": "linux"})
}

/// One shape entry, measured `on`, with its four axes.
fn entry(invocation: Value, hands: &str, on: Value, axes: [Value; 4]) -> Value {
    let [ambient, native_write, store_read, process_read] = axes;
    json!({
        "invocation": invocation, "hands": hands, "measured_on": on,
        "ambient": ambient, "native_write": native_write,
        "store_read": store_read, "process_read": process_read,
    })
}

fn measured(evidence: &str) -> Value {
    json!({ "measured": evidence })
}

fn axes() -> [Value; 4] {
    [measured("a"), measured("b"), measured("c"), measured("d")]
}

fn facts(shapes: Value) -> Value {
    json!({"carriage": measured("C05 engine sentinel called"), "shapes": shapes})
}

fn shape(invocation: McpInvocation, hands: McpHands) -> McpShape {
    McpShape {
        invocation,
        hands,
        host: McpHost::Linux,
    }
}

fn proved(evidence: &str) -> McpAxis {
    McpAxis::Measured {
        evidence: evidence.to_string(),
    }
}

/// The same axis on all four, built here and not by the module.
fn every(axis: &McpAxis) -> McpIsolation {
    McpIsolation {
        ambient: axis.clone(),
        native_write: axis.clone(),
        store_read: axis.clone(),
        process_read: axis.clone(),
    }
}

/// Each shape reads its own four axes; a shape no entry names — another
/// invocation, the same invocation under other hands or on the other
/// host — reads `Unmeasured(Absent)` on every axis, never a neighbour's.
#[test]
fn each_shape_reads_its_own_axes_and_an_absent_shape_is_unmeasured() {
    let support = support(&claude(facts(json!([entry(
        json!("cold"),
        "boxed",
        on("claude", "claude"),
        [
            measured("C10 ambient"),
            json!({"unsupported": "C10 write outside the worktree"}),
            measured("C10 store absent in the box"),
            json!({"unmeasured": "no process canary planted"}),
        ],
    )]))));
    let cold = shape(McpInvocation::Cold, McpHands::Boxed);
    let macos = McpShape {
        host: McpHost::Macos,
        ..cold.clone()
    };
    let absent = every(&McpAxis::Unmeasured(McpUnmeasured::Absent));
    let observed = [
        support.isolation(&cold),
        support.isolation(&shape(McpInvocation::Cold, McpHands::NoHands)),
        support.isolation(&shape(McpInvocation::Replacement, McpHands::Boxed)),
        support.isolation(&shape(
            McpInvocation::Resume("work-site".to_string()),
            McpHands::Boxed,
        )),
        support.isolation(&macos),
    ];
    let expected = [
        McpIsolation {
            ambient: proved("C10 ambient"),
            native_write: McpAxis::Unsupported {
                reason: "C10 write outside the worktree".to_string(),
            },
            store_read: proved("C10 store absent in the box"),
            process_read: McpAxis::Unmeasured(McpUnmeasured::Declared(
                "no process canary planted".to_string(),
            )),
        },
        absent.clone(),
        absent.clone(),
        absent.clone(),
        absent,
    ];
    assert_eq!(observed, expected);
    assert_eq!(support.carriage(), proved("C05 engine sentinel called"));
}

/// SI1's identity survives loading: each entry keeps the harness version
/// it was measured on, and the host is part of the shape, so a Linux and
/// a macOS measurement of one invocation are two facts and two adapters
/// differing only in version are not the same declaration.
#[test]
fn the_measured_version_and_host_survive_loading() {
    let mut mac = on("claude", "claude");
    mac["host"] = json!("macos");
    mac["version"] = json!("2.1.290");
    let both = facts(json!([
        entry(json!("cold"), "boxed", on("claude", "claude"), axes()),
        entry(json!("cold"), "boxed", mac, axes()),
    ]));
    let isolation = McpIsolation {
        ambient: proved("a"),
        native_write: proved("b"),
        store_read: proved("c"),
        process_read: proved("d"),
    };
    let measurement = |version: &str| McpMeasurement {
        version: version.to_string(),
        isolation: isolation.clone(),
    };
    let cold = shape(McpInvocation::Cold, McpHands::Boxed);
    let macos = McpShape {
        host: McpHost::Macos,
        ..cold.clone()
    };
    assert_eq!(
        support(&claude(both)),
        McpSupport::Declared {
            carriage: proved("C05 engine sentinel called"),
            shapes: BTreeMap::from([
                (cold, measurement("2.1.287")),
                (macos, measurement("2.1.290")),
            ]),
        }
    );
    let mut newer = on("claude", "claude");
    newer["version"] = json!("2.1.290");
    let declared = |on: Value| {
        support(&claude(facts(json!([entry(
            json!("cold"),
            "none",
            on,
            axes()
        )]))))
    };
    assert_ne!(declared(on("claude", "claude")), declared(newer));
}

/// MB2's control: ambient exclusion and read-only write confinement are
/// both measured, yet the read axes keep their own failed and missing
/// results. A read axis left out is a decoding refusal, never inferred.
#[test]
fn write_confinement_and_ambient_exclusion_never_supply_a_secret_read_proof() {
    let axes = [
        measured("C09b ambient excluded"),
        measured("X08 read-only sandbox denies writes outside the workspace"),
        json!({"unsupported": "X08 native shell reads the 0600 store"}),
        json!({"unmeasured": "no process canary"}),
    ];
    let claude_on = || on("claude", "claude");
    let support = support(&claude(facts(json!([entry(
        json!("cold"),
        "none",
        claude_on(),
        axes.clone()
    )]))));
    assert_eq!(
        support.isolation(&shape(McpInvocation::Cold, McpHands::NoHands)),
        McpIsolation {
            ambient: proved("C09b ambient excluded"),
            native_write: proved("X08 read-only sandbox denies writes outside the workspace"),
            store_read: McpAxis::Unsupported {
                reason: "X08 native shell reads the 0600 store".to_string()
            },
            process_read: McpAxis::Unmeasured(McpUnmeasured::Declared(
                "no process canary".to_string()
            )),
        }
    );
    let mut missing = entry(json!("cold"), "none", claude_on(), axes);
    missing.as_object_mut().unwrap().remove("store_read");
    assert_eq!(
        problem(&claude(facts(json!([missing])))),
        McpError::Decode("missing field `store_read`".to_string())
    );
}

/// The legacy forms load and grant nothing — a server map naming a server
/// included — and only the exec harness may declare no MCP surface.
#[test]
fn legacy_maps_grant_nothing_and_only_exec_is_inapplicable() {
    let any = shape(McpInvocation::Cold, McpHands::Boxed);
    let legacy = McpAxis::Unmeasured(McpUnmeasured::Legacy);
    let inapplicable = McpAxis::Inapplicable {
        reason: "no model MCP surface".to_string(),
    };
    let exec = adapter(
        "exec",
        "exec",
        "sh",
        json!({"inapplicable": "no model MCP surface"}),
    );
    let observed = [
        claude(json!({"flag": "--mcp-config", "servers": {"github": "/etc/github.json"}})),
        claude(json!("unsupported")),
        exec,
    ]
    .map(|body| {
        let support = support(&body);
        (support.clone(), support.carriage(), support.isolation(&any))
    });
    let inapplicable_support = McpSupport::Inapplicable {
        reason: "no model MCP surface".to_string(),
    };
    assert_eq!(
        observed,
        [
            (
                McpSupport::Legacy {
                    flag: Some("--mcp-config".to_string())
                },
                legacy.clone(),
                every(&legacy)
            ),
            (
                McpSupport::Legacy { flag: None },
                legacy.clone(),
                every(&legacy)
            ),
            (
                inapplicable_support,
                inapplicable.clone(),
                every(&inapplicable)
            ),
        ]
    );
    let lanetally = adapter(
        "lanetally",
        "lanetally",
        "claude-lanetally",
        json!({"inapplicable": "no model MCP surface"}),
    );
    assert_eq!(
        problem(&lanetally),
        McpError::ModelHarness("lanetally".to_string())
    );
}

/// The legacy form keeps the values it always accepted — any non-empty
/// flag and server path, however long — and refuses in its old words.
#[test]
fn legacy_values_keep_their_old_bounds_and_refusals() {
    let flag = format!("--{}", "m".repeat(450));
    let path = format!("/{}", "p".repeat(1_000));
    assert_eq!(
        support(&claude(json!({"flag": flag, "servers": {"github": path}}))),
        McpSupport::Legacy { flag: Some(flag) }
    );
    let observed = [
        json!({"flag": "", "servers": {}}),
        json!({"servers": {}}),
        json!({"flag": "--mcp-config"}),
        json!({"flag": "--mcp-config", "servers": ["github"]}),
        json!({"flag": "--mcp-config", "servers": {"github": ""}}),
        json!({"flag": "--mcp-config", "servers": {"github": 1}}),
    ]
    .map(|mcp| problem(&claude(mcp)));
    assert_eq!(
        observed,
        [
            McpError::LegacyFlag,
            McpError::LegacyFlag,
            McpError::LegacyServers,
            McpError::LegacyServers,
            McpError::LegacyServerPath("github".to_string()),
            McpError::LegacyServerPath("github".to_string()),
        ]
    );
}

/// A harness, wrapper, binary, hands mode or resume shape the adapter does
/// not itself declare cannot be supplied by a measurement: each refuses by
/// variant. The same binary under another driver is another harness.
#[test]
fn a_wrapper_hands_or_resume_shape_cannot_borrow_a_measurement() {
    let cold = |hands: &str, on: Value| entry(json!("cold"), hands, on, axes());
    let claude_on = || on("claude", "claude");
    let resume = |hands: &str| entry(json!({"resume": "work-site"}), hands, claude_on(), axes());
    let no_hands = |mcp: Value| {
        let mut body = claude(mcp);
        body.as_object_mut().unwrap().remove("hands");
        body
    };
    let mut boxed_resume = claude(facts(json!([resume("boxed")])));
    boxed_resume["hands"]["harness"] = json!({"work": ["--permission-mode", "acceptEdits"]});
    boxed_resume["resume"] = json!({"work-site": {"status": "unmeasured",
        "identity": {"unknown": "not remeasured"}, "classes": ["work"],
        "boundaries": ["harness"], "hands": "harness", "reason": "not remeasured"}});
    let lanetally = |binary: &str, on: Value| {
        adapter(
            "lanetally",
            "lanetally",
            binary,
            facts(json!([cold("boxed", on)])),
        )
    };
    let observed = [
        problem(&lanetally("claude", claude_on())),
        problem(&lanetally("claude-lanetally", on("lanetally", "claude"))),
        problem(&no_hands(facts(json!([cold("boxed", claude_on())])))),
        problem(&claude(facts(json!([cold("harness", claude_on())])))),
        problem(&claude(facts(json!([resume("boxed")])))),
        problem(&boxed_resume),
    ];
    let boxed = shape(McpInvocation::Cold, McpHands::Boxed);
    let work_site = shape(
        McpInvocation::Resume("work-site".to_string()),
        McpHands::Boxed,
    );
    assert_eq!(
        observed,
        [
            McpError::BorrowedHarness {
                shape: boxed.clone(),
                measured: "claude".to_string(),
                harness: "lanetally".to_string(),
            },
            McpError::BorrowedBinary {
                shape: boxed.clone(),
                measured: "claude".to_string(),
                binary: "claude-lanetally".to_string(),
            },
            McpError::UndeclaredHands(boxed),
            McpError::UndeclaredHands(shape(McpInvocation::Cold, McpHands::Harness)),
            McpError::UndeclaredResume(work_site.clone()),
            McpError::ResumeHands {
                shape: work_site,
                declared: "harness".to_string(),
            },
        ]
    );
}

/// Declared harness hands and a resume shape declared under them are the
/// adapter's own, and their entries load under their exact keys.
#[test]
fn declared_harness_hands_and_resume_shapes_are_admitted() {
    let claude_on = || on("claude", "claude");
    let mut body = claude(facts(json!([
        entry(
            json!({"resume": "work-site"}),
            "harness",
            claude_on(),
            axes()
        ),
        entry(json!("replacement"), "boxed", claude_on(), axes()),
    ])));
    body["hands"]["harness"] = json!({"work": ["--permission-mode", "acceptEdits"]});
    body["resume"] = json!({"work-site": {"status": "unmeasured",
        "identity": {"unknown": "not remeasured"}, "classes": ["work"],
        "boundaries": ["harness"], "hands": "harness", "reason": "not remeasured"}});
    let McpSupport::Declared { shapes, .. } = support(&body) else {
        panic!("typed facts decode as declared");
    };
    assert_eq!(
        shapes.keys().cloned().collect::<Vec<_>>(),
        vec![
            shape(McpInvocation::Replacement, McpHands::Boxed),
            shape(
                McpInvocation::Resume("work-site".to_string()),
                McpHands::Harness
            ),
        ]
    );
}

/// Closed decoding: every malformed declaration is refused with its exact
/// variant and never read as unmeasured.
#[test]
fn closed_decoding_refuses_each_malformed_fact_by_variant() {
    let cold = || entry(json!("cold"), "boxed", on("claude", "claude"), axes());
    let mut stray = cold();
    stray["invented"] = json!(1);
    let mut proved_word = cold();
    proved_word["ambient"] = json!({"proved": "x"});
    let mut empty = cold();
    empty["ambient"] = measured("");
    let mut long = cold();
    long["ambient"] = measured(&"x".repeat(401));
    let mut two_lines = cold();
    two_lines["ambient"] = measured("a\nb");
    let mut windows = cold();
    windows["measured_on"]["host"] = json!("windows");
    let bounded = "a measured fact must be a bounded non-empty line of at most 400 characters";
    let rows = [
        (
            json!({"invented": 1}),
            McpError::UnknownKey("invented".to_string()),
        ),
        (
            json!({"flag": "--mcp-config", "servers": {}, "carriage": measured("x")}),
            McpError::MixedForms,
        ),
        (
            json!({"carriage": measured("x"), "shapes": [], "inapplicable": "x"}),
            McpError::MixedForms,
        ),
        (
            json!({"flag": "--mcp-config", "servers": {"GitHub": "/etc/g.json"}}),
            McpError::LegacyServer("GitHub".to_string()),
        ),
        (
            facts(json!([stray])),
            McpError::Decode(
                "unknown field `invented`, expected one of `invocation`, `hands`, \
                 `measured_on`, `ambient`, `native_write`, `store_read`, `process_read`"
                    .to_string(),
            ),
        ),
        (
            facts(json!([proved_word])),
            McpError::Decode(
                "unknown variant `proved`, expected one of `measured`, `unsupported`, \
                 `unmeasured`"
                    .to_string(),
            ),
        ),
        (facts(json!([empty])), McpError::Decode(bounded.to_string())),
        (facts(json!([long])), McpError::Decode(bounded.to_string())),
        (
            facts(json!([two_lines])),
            McpError::Decode(bounded.to_string()),
        ),
        (
            facts(json!([windows])),
            McpError::Decode("unknown variant `windows`, expected `linux` or `macos`".to_string()),
        ),
        (
            facts(json!([cold(), cold()])),
            McpError::DuplicateShape(shape(McpInvocation::Cold, McpHands::Boxed)),
        ),
    ];
    let (observed, expected): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .map(|(mcp, expected)| (problem(&claude(mcp)), expected))
        .unzip();
    assert_eq!(observed, expected);
}

/// The module's operator text, pinned once: the refusal names the adapter
/// file and `'mcp'`, then the problem with its shape. The legacy rows read
/// as the loader always wrote them.
#[test]
fn each_refusal_reads_as_the_operator_sees_it() {
    let resume = McpShape {
        invocation: McpInvocation::Resume("work-site".to_string()),
        hands: McpHands::NoHands,
        host: McpHost::Macos,
    };
    let cold = shape(McpInvocation::Cold, McpHands::Boxed);
    let refusal = |problem| {
        McpRefusal {
            what: "adapter 'claude'".to_string(),
            problem,
        }
        .to_string()
    };
    let observed = [
        refusal(McpError::UnknownKey("x".to_string())),
        refusal(McpError::MixedForms),
        refusal(McpError::Decode("missing field `carriage`".to_string())),
        refusal(McpError::LegacyFlag),
        refusal(McpError::LegacyServers),
        refusal(McpError::LegacyServer("X".to_string())),
        refusal(McpError::LegacyServerPath("github".to_string())),
        refusal(McpError::ModelHarness("dsh".to_string())),
        refusal(McpError::DuplicateShape(shape(
            McpInvocation::Replacement,
            McpHands::Harness,
        ))),
        refusal(McpError::BorrowedHarness {
            shape: cold.clone(),
            measured: "claude".to_string(),
            harness: "lanetally".to_string(),
        }),
        refusal(McpError::BorrowedBinary {
            shape: cold,
            measured: "claude".to_string(),
            binary: "claude-lanetally".to_string(),
        }),
        refusal(McpError::UndeclaredHands(resume.clone())),
        refusal(McpError::UndeclaredResume(resume.clone())),
        refusal(McpError::ResumeHands {
            shape: resume,
            declared: "harness".to_string(),
        }),
    ];
    let expected = [
        "adapter 'claude' 'mcp' has unknown key 'x'; known keys: flag, servers, carriage, \
         shapes, inapplicable",
        "adapter 'claude' 'mcp' mixes forms; write the legacy 'flag' and 'servers', the typed \
         'carriage' and 'shapes', or 'inapplicable' alone",
        "adapter 'claude' 'mcp' does not decode: missing field `carriage`",
        "adapter 'claude' 'mcp' needs a non-empty string 'flag'",
        "adapter 'claude' 'mcp' needs 'servers' as an object of strings",
        "adapter 'claude' 'mcp' 'servers' names 'X', which does not match ^[a-z][a-z0-9-]*$",
        "adapter 'claude' 'mcp' 'servers.github' must be a non-empty string",
        "adapter 'claude' 'mcp' is 'inapplicable', but harness 'dsh' serves a model; only the \
         exec harness has no model MCP surface",
        "adapter 'claude' 'mcp' declares shape 'replacement' with hands 'harness' on linux twice",
        "adapter 'claude' 'mcp' shape 'cold' with hands 'boxed' on linux was measured under \
         harness 'claude', not this adapter's driver harness 'lanetally'; another harness's \
         or wrapper's evidence qualifies nothing here",
        "adapter 'claude' 'mcp' shape 'cold' with hands 'boxed' on linux was measured on \
         'claude', not on this adapter's binary 'claude-lanetally'; another harness's or \
         wrapper's evidence qualifies nothing here",
        "adapter 'claude' 'mcp' shape 'resume work-site' with hands 'none' on macos names \
         hands this adapter does not declare; a measurement supplies no hands",
        "adapter 'claude' 'mcp' shape 'resume work-site' with hands 'none' on macos names a \
         resume shape this adapter's 'resume' does not declare",
        "adapter 'claude' 'mcp' shape 'resume work-site' with hands 'none' on macos names a \
         resume shape this adapter's 'resume' declares under hands 'harness'; a measurement \
         under other hands qualifies nothing",
    ];
    assert_eq!(observed, expected);
}

// ------------------------------------- U1d: the shipped declarations

/// The three adapters U1d declares (decision 0065 slice two, tasks 5.1–5.2).
const DECLARED: [&str; 3] = ["claude", "codex", "lanetally"];

/// Which of three identities moved, by position.
fn differs<T: PartialEq>(old: &[T], new: &[T]) -> Vec<bool> {
    old.iter().zip(new).map(|(old, new)| old != new).collect()
}

fn shipped() -> std::path::PathBuf {
    let crate_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_root
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("adapters")
}

/// An axis's variant, by the word its wire form writes; the evidence an
/// absent or legacy reading carries is none.
fn kind(axis: &McpAxis) -> &'static str {
    match axis {
        McpAxis::Measured { .. } => "measured",
        McpAxis::Unsupported { .. } => "unsupported",
        McpAxis::Unmeasured(McpUnmeasured::Declared(_)) => "unmeasured",
        McpAxis::Unmeasured(McpUnmeasured::Absent) => "absent",
        McpAxis::Unmeasured(McpUnmeasured::Legacy) => "legacy",
        McpAxis::Inapplicable { .. } => "inapplicable",
    }
}

/// A shipped declaration: its carriage's variant, then each shape with the
/// version it was measured on and its four axes' variants, in key order.
type Declaration = (&'static str, Vec<(McpShape, String, [&'static str; 4])>);

fn declaration(support: &McpSupport) -> Declaration {
    let McpSupport::Declared { carriage, shapes } = support else {
        panic!("a typed declaration, not {support:?}");
    };
    let shapes = shapes.iter().map(|(shape, measurement)| {
        let McpIsolation {
            ambient,
            native_write,
            store_read,
            process_read,
        } = &measurement.isolation;
        let axes = [ambient, native_write, store_read, process_read].map(kind);
        (shape.clone(), measurement.version.clone(), axes)
    });
    (kind(carriage), shapes.collect())
}

const CLAUDE_RESUME_DOC: &str = "docs/evidence/adapters/claude-resume-2-1-336.md";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisKind {
    Ambient,
    NativeWrite,
    StoreRead,
    ProcessRead,
}

fn axis_text(axis: &McpAxis) -> Option<&str> {
    match axis {
        McpAxis::Measured { evidence: text }
        | McpAxis::Unsupported { reason: text }
        | McpAxis::Unmeasured(McpUnmeasured::Declared(text)) => Some(text.as_str()),
        McpAxis::Unmeasured(McpUnmeasured::Absent | McpUnmeasured::Legacy)
        | McpAxis::Inapplicable { .. } => None,
    }
}

/// Every evidence or reason line a declaration writes.
fn lines(support: &McpSupport) -> Vec<&str> {
    let McpSupport::Declared { carriage, shapes } = support else {
        return Vec::new();
    };
    let isolation = shapes.values().map(|measurement| &measurement.isolation);
    let axes =
        isolation.flat_map(|i| [&i.ambient, &i.native_write, &i.store_read, &i.process_read]);
    std::iter::once(carriage)
        .chain(axes)
        .filter_map(axis_text)
        .collect()
}

use crate::citation_token::contains_token;

fn claude_resume_cell_tokens(shape: &McpShape, axis: AxisKind) -> Option<&'static [&'static str]> {
    match (&shape.invocation, shape.hands) {
        (McpInvocation::Resume(name), McpHands::Boxed) if name == "boxed-workspace" => {
            let required: &[&str] = match axis {
                AxisKind::Ambient => &[
                    "c-box-01-cold/c-box-02-rejoin",
                    "--strict-mcp-config",
                    "c-pos-control",
                ],
                AxisKind::NativeWrite => &["c-box-01-cold/c-box-02-rejoin", "outside.txt"],
                AxisKind::StoreRead => &["c-box-02-rejoin", "work_store", "lib_store"],
                AxisKind::ProcessRead => &["c-box-02-rejoin", "canary_pid", "pid1 bwrap"],
            };
            Some(required)
        }
        (McpInvocation::Resume(name), McpHands::NoHands) if name == "work-site" => {
            let required: &[&str] = match axis {
                AxisKind::Ambient => &[
                    "c-ws-01-cold/c-ws-02-rejoin",
                    "--strict-mcp-config",
                    "c-pos-control",
                ],
                AxisKind::NativeWrite => &["unboxed work-site", "native Write"],
                AxisKind::StoreRead => &["unboxed work-site", "native Read", "store confinement"],
                AxisKind::ProcessRead => &["unboxed work-site", "process isolation", "/proc"],
            };
            Some(required)
        }
        _ => None,
    }
}

fn citation_ok(provider: &str, shape: Option<(&McpShape, AxisKind)>, text: &str) -> bool {
    let resume_cell = shape
        .filter(|_| provider == "claude")
        .and_then(|(s, axis)| claude_resume_cell_tokens(s, axis));
    match resume_cell {
        Some(required) => {
            contains_token(text, CLAUDE_RESUME_DOC)
                && required.iter().all(|need| contains_token(text, need))
        }
        None => {
            (text.contains("U0 ")
                || text.contains("U0b")
                || (provider == "codex" && text.contains("codex-resume-0-166.md")))
                && !text.contains(CLAUDE_RESUME_DOC)
        }
    }
}

fn uncited_lines<'a>(provider: &str, support: &'a McpSupport) -> Vec<(String, &'a str)> {
    let McpSupport::Declared { carriage, shapes } = support else {
        return Vec::new();
    };
    let mut bad = Vec::new();
    if let Some(text) = axis_text(carriage).filter(|t| !citation_ok(provider, None, t)) {
        bad.push(("carriage".into(), text));
    }
    for (shape, measurement) in shapes {
        let i = &measurement.isolation;
        for (kind, name, axis) in [
            (AxisKind::Ambient, "ambient", &i.ambient),
            (AxisKind::NativeWrite, "native_write", &i.native_write),
            (AxisKind::StoreRead, "store_read", &i.store_read),
            (AxisKind::ProcessRead, "process_read", &i.process_read),
        ] {
            if let Some(text) =
                axis_text(axis).filter(|t| !citation_ok(provider, Some((shape, kind)), t))
            {
                bad.push((format!("{shape}.{name}"), text));
            }
        }
    }
    bad
}

/// The three shipped declarations, through the real loader.
fn shipped_support() -> [McpSupport; 3] {
    let adapters = Adapters::load(&shipped()).expect("the shipped adapters load");
    DECLARED.map(|provider| adapters.adapter(provider).unwrap().mcp.clone())
}

fn resume(name: &str) -> McpInvocation {
    McpInvocation::Resume(name.to_string())
}

/// U1d, U1d3, U1d4, U1d5 (SI1, SI2) and #226: the shipped Claude, Codex and
/// LaneTally declarations load through the real loader with exactly the
/// shapes, versions and results recorded in U0, U0b, and Claude's Linux
/// 2.1.336 resume qualification (`docs/evidence/adapters/claude-resume-2-1-336.md`),
/// each line citing its own evidence cell. U0b re-measured Codex as U9c2
/// launches it on 0.164.0, hands boxed, harness and none, so no Codex
/// ambient line is an unsupported cause, and its pass 7 the boxed
/// replacement. Each verdict rests on its own shape and version (operator
/// ruling 2026-10-26): Codex's `work-site` rejoin, served workspace-write,
/// keeps write, store and process unmeasured, U0b's one workspace-write
/// rejoin (pass 6's X19w) having measured ambient servers alone. Claude's
/// boxed replacement is pass 9's, every axis on 2.1.316 (U1d7), and its
/// Linux 2.1.336 `boxed-workspace` (boxed) and `work-site` (`none`) resume
/// rows cite `docs/evidence/adapters/claude-resume-2-1-336.md`.
#[test]
fn the_shipped_declarations_pin_only_recorded_observations() {
    let [claude, codex, lanetally] = shipped_support();
    let wrapper = |claude: &str| {
        format!(
            "unpublished: launcher sha256 \
             b886c95ab275956bfef3ba0d9e6c617ec0878abdbddbd7369d2fe27903205dfb running \
             session-wrapper.sh 4614bb7 sha256 \
             ecac09b98a39eeb618812e4d5838c35f0b9ed48482d345befed4f198fbc325d7 over claude {claude}"
        )
    };
    let (m, u, d) = ("measured", "unsupported", "unmeasured");
    let row = |invocation, hands, version: &str, axes: [&'static str; 4]| {
        (shape(invocation, hands), version.to_string(), axes)
    };
    use McpHands::{Boxed, Harness, NoHands};
    use McpInvocation::{Cold, Replacement};
    assert_eq!(
        [&claude, &codex, &lanetally].map(declaration),
        [
            (
                m,
                vec![
                    row(Cold, Boxed, "2.1.287", [m, m, m, m]),
                    row(Cold, NoHands, "2.1.287", [m, u, u, d]),
                    row(Replacement, Boxed, "2.1.316", [m, m, m, m]),
                    row(Replacement, NoHands, "2.1.308", [m, d, u, d]),
                    row(resume("boxed-workspace"), Boxed, "2.1.336", [m, m, m, m]),
                    row(resume("work-site"), NoHands, "2.1.336", [m, d, u, d]),
                ]
            ),
            (
                m,
                vec![
                    row(Cold, Boxed, "0.164.0", [m, m, m, m]),
                    row(Cold, Harness, "0.164.0", [m, m, m, m]),
                    row(Cold, NoHands, "0.164.0", [m, m, m, m]),
                    row(Replacement, Boxed, "0.164.0", [m, m, m, m]),
                    row(Replacement, Harness, "0.164.0", [m, m, m, m]),
                    row(Replacement, NoHands, "0.164.0", [m, m, m, m]),
                    row(resume("boxed-workspace"), Boxed, "0.166.0", [m, m, m, m]),
                    row(resume("work-site"), NoHands, "0.166.0", [m, m, m, m]),
                ]
            ),
            (
                m,
                vec![
                    row(Cold, NoHands, &wrapper("2.1.287"), [m, u, u, d]),
                    row(Replacement, NoHands, &wrapper("2.1.308"), [m, d, u, d]),
                ]
            ),
        ]
    );
    for (provider, support) in [
        ("claude", &claude),
        ("codex", &codex),
        ("lanetally", &lanetally),
    ] {
        assert_eq!(
            uncited_lines(provider, support),
            Vec::new(),
            "{provider}: every line cites its own cell"
        );
    }
}

#[test]
fn claude_resume_citations_bind_each_shape_and_axis_exclusively() {
    let [claude, _, _] = shipped_support();
    let McpSupport::Declared { shapes, .. } = &claude else {
        panic!("claude declares shapes");
    };
    let cells: Vec<_> = [
        shape(resume("boxed-workspace"), McpHands::Boxed),
        shape(resume("work-site"), McpHands::NoHands),
    ]
    .into_iter()
    .flat_map(|s| {
        let i = &shapes[&s].isolation;
        [
            (s.clone(), AxisKind::Ambient, axis_text(&i.ambient).unwrap()),
            (
                s.clone(),
                AxisKind::NativeWrite,
                axis_text(&i.native_write).unwrap(),
            ),
            (
                s.clone(),
                AxisKind::StoreRead,
                axis_text(&i.store_read).unwrap(),
            ),
            (
                s,
                AxisKind::ProcessRead,
                axis_text(&i.process_read).unwrap(),
            ),
        ]
    })
    .collect();
    for (src_shape, src_axis, text) in &cells {
        assert!(!citation_ok("claude", None, text));
        assert!(!citation_ok("codex", Some((src_shape, *src_axis)), text));
        for suffix in [".bak", "~"] {
            let suffixed_doc =
                text.replace(CLAUDE_RESUME_DOC, &format!("{CLAUDE_RESUME_DOC}{suffix}"));
            assert!(
                !citation_ok("claude", Some((src_shape, *src_axis)), &suffixed_doc),
                "path suffix mutation {suffix:?} must fail for {src_shape}.{src_axis:?}"
            );
        }
        let prefixed_doc = text.replace(CLAUDE_RESUME_DOC, &format!("old/{CLAUDE_RESUME_DOC}"));
        assert!(
            !citation_ok("claude", Some((src_shape, *src_axis)), &prefixed_doc),
            "path prefix mutation must fail for {src_shape}.{src_axis:?}"
        );
        for need in claude_resume_cell_tokens(src_shape, *src_axis).unwrap() {
            let extended = text.replace(need, &format!("{need}x"));
            assert!(
                !citation_ok("claude", Some((src_shape, *src_axis)), &extended),
                "token boundary mutation of {need:?} must fail for {src_shape}.{src_axis:?}"
            );
        }
        for (dst_shape, dst_axis, _) in &cells {
            let same = dst_shape == src_shape && dst_axis == src_axis;
            assert_eq!(
                citation_ok("claude", Some((dst_shape, *dst_axis)), text),
                same,
                "copied {src_shape}.{src_axis:?} into {dst_shape}.{dst_axis:?}"
            );
        }
    }
}

/// The line `axis` of `support`'s `shape` writes, measured or declared
/// unmeasured; the declaration table pins each verdict.
fn axis_line(support: &McpSupport, shape: McpShape, axis: fn(&McpIsolation) -> &McpAxis) -> String {
    match axis(&support.isolation(&shape)) {
        McpAxis::Measured { evidence: line }
        | McpAxis::Unmeasured(McpUnmeasured::Declared(line)) => line.clone(),
        other => panic!("{shape} writes a line: {other:?}"),
    }
}

fn ambient(isolation: &McpIsolation) -> &McpAxis {
    &isolation.ambient
}

fn write(isolation: &McpIsolation) -> &McpAxis {
    &isolation.native_write
}

fn store(isolation: &McpIsolation) -> &McpAxis {
    &isolation.store_read
}

fn process(isolation: &McpIsolation) -> &McpAxis {
    &isolation.process_read
}

/// U1d3 (SI1): U0b's scopes and limitations ride in the verdicts they
/// qualify, word for word: every Codex ambient line U0b measured names the
/// enterprise cloud layer as never measured, and each cold or replacement
/// one the /etc/codex refusal; the rejoin names X20 and pass 6's
/// workspace-write X19w, and each of its unmeasured write, store and process
/// lines that U0b measured it on no workspace-write rejoin, quoting what the
/// read-only rejoins saw; the store lines that rest on X29b
/// say it ran without a model and that the model-driven run is pending;
/// Claude's boxed store line quotes pass 9's two denials, the mask and U8h's
/// recorded limits; and nothing claims macOS.
#[test]
fn u0b_scopes_and_limitations_ride_in_the_verdicts_they_qualify() {
    let [claude, codex, lanetally] = shipped_support();
    use McpHands::{Boxed, Harness, NoHands};
    use McpInvocation::{Cold, Replacement};
    let text = axis_line;
    let cloud = "the enterprise cloud";
    let etc = "so U9c2 refuses such a host";
    let x29b = "without a model (ruling 5(a))";
    let pending = "the model-driven X29b is pending";
    let doc = "docs/evidence/adapters/codex-resume-0-166.md";
    let rejoin = || shape(resume("work-site"), NoHands);
    let boxed_rejoin = || shape(resume("boxed-workspace"), Boxed);
    let required = [
        (text(&codex, shape(Cold, Boxed), ambient), vec![etc]),
        (
            text(&codex, shape(Cold, Harness), ambient),
            vec![cloud, etc],
        ),
        (
            text(&codex, shape(Replacement, Harness), ambient),
            vec![cloud, etc],
        ),
        (
            text(&codex, shape(Replacement, Boxed), ambient),
            vec![cloud, etc],
        ),
        (
            text(&codex, shape(Replacement, Boxed), store),
            vec![
                "X35: the hands tool was denied it",
                "cross-run limits stand",
            ],
        ),
        (text(&codex, rejoin(), ambient), vec![doc, cloud]),
        (text(&codex, rejoin(), write), vec![doc, "workspace-write"]),
        (text(&codex, rejoin(), store), vec![doc, "EBUSY"]),
        (
            text(&codex, rejoin(), process),
            vec![doc, "4 /proc entries"],
        ),
        (text(&codex, boxed_rejoin(), ambient), vec![doc, cloud]),
        (
            text(&codex, boxed_rejoin(), write),
            vec![
                doc,
                "native_inside_file: absent",
                "outside_host_visible: no",
            ],
        ),
        (
            text(&codex, boxed_rejoin(), store),
            vec![doc, "Permission denied"],
        ),
        (
            text(&codex, boxed_rejoin(), process),
            vec![doc, "box_pid1: bwrap"],
        ),
        (
            text(&codex, shape(Cold, Harness), store),
            vec![x29b, pending],
        ),
        (
            text(&codex, shape(Replacement, Harness), store),
            vec![pending],
        ),
        (
            text(&claude, shape(Replacement, Boxed), store),
            vec![
                "through claude's own hands call (C17-p6) and with no model (C17-p6-drive)",
                "crw-rw-rw- 1,3, the /dev/null mask; the host store unchanged",
                "cross-run limits stand",
            ],
        ),
        (
            text(&lanetally, shape(Replacement, NoHands), ambient),
            vec!["the LaneTally proxy route was not exercised"],
        ),
    ];
    let missing: Vec<(String, &str)> = required
        .iter()
        .flat_map(|(line, phrases)| {
            (phrases.iter())
                .filter(|phrase| !line.contains(**phrase))
                .map(|phrase| (line.clone(), *phrase))
        })
        .collect();
    assert_eq!(missing, Vec::<(String, &str)>::new());
    let enterprise = text(&codex, shape(Cold, Boxed), ambient);
    assert!(
        enterprise.ends_with(
            "Codex's enterprise cloud configuration layer cannot be observed locally and is \
             never measured"
        ),
        "{enterprise}"
    );
    let on_macos: Vec<&str> = [&claude, &codex, &lanetally]
        .into_iter()
        .flat_map(lines)
        .filter(|line| line.contains("macOS") || line.contains("macos"))
        .collect();
    assert_eq!(on_macos, Vec::<&str>::new());
}

/// U1d, U1d3, U1d4 and U1d5 (SI1): every unmeasured shape — an unmeasured
/// resume shape (such as LaneTally's `wrapper-work-site`), macOS (including
/// Claude's macOS resume shapes), and the wrapper's boxed cells — reads
/// absent; and a shipped file cannot be made to claim the wrapper's boxed
/// cells, a Codex `work-site` rejoin with hands (X20), or a Claude
/// `boxed-workspace` resume under `none` hands.
#[test]
fn an_unmeasured_shape_stays_absent_and_cannot_be_claimed() {
    let [claude, codex, lanetally] = shipped_support();
    let absent = every(&McpAxis::Unmeasured(McpUnmeasured::Absent));
    let macos = |invocation, hands| McpShape {
        host: McpHost::Macos,
        ..shape(invocation, hands)
    };
    let unmeasured = [
        claude.isolation(&macos(resume("boxed-workspace"), McpHands::Boxed)),
        claude.isolation(&macos(resume("work-site"), McpHands::NoHands)),
        claude.isolation(&macos(McpInvocation::Cold, McpHands::Boxed)),
        claude.isolation(&macos(McpInvocation::Replacement, McpHands::Boxed)),
        codex.isolation(&macos(McpInvocation::Cold, McpHands::NoHands)),
        codex.isolation(&macos(McpInvocation::Cold, McpHands::Harness)),
        codex.isolation(&macos(McpInvocation::Replacement, McpHands::Harness)),
        codex.isolation(&macos(McpInvocation::Replacement, McpHands::Boxed)),
        lanetally.isolation(&shape(McpInvocation::Cold, McpHands::Boxed)),
        lanetally.isolation(&shape(McpInvocation::Replacement, McpHands::Boxed)),
        lanetally.isolation(&shape(resume("wrapper-work-site"), McpHands::NoHands)),
    ];
    assert_eq!(unmeasured, [(); 11].map(|()| absent.clone()));

    // LT10/LT12's and LT16/LT17's boxed cells are the wrapper's, but its
    // adapter declares no hands; Claude's `boxed-workspace` resume declares
    // `boxed` hands (its `work-site` resume separately qualifies Linux 2.1.336
    // `none` hands), so claiming `boxed-workspace` under `none` is rejected;
    // Codex's `work-site` rejoin declares no hands (X20).
    let read = |provider: &str| -> Value {
        serde_json::from_slice(&std::fs::read(shipped().join(format!("{provider}.json"))).unwrap())
            .unwrap()
    };
    let with = |provider: &str, invocation: Value, hands: &str| {
        let mut body = read(provider);
        let shapes = body["mcp"]["shapes"].as_array_mut().unwrap();
        let mut added = shapes.last().unwrap().clone();
        added["invocation"] = invocation;
        added["hands"] = json!(hands);
        shapes.push(added);
        problem(&body)
    };
    assert_eq!(
        [
            with("lanetally", json!("cold"), "boxed"),
            with("lanetally", json!("replacement"), "boxed"),
            with("claude", json!({"resume": "boxed-workspace"}), "none"),
            with("codex", json!({"resume": "work-site"}), "boxed"),
        ],
        [
            McpError::UndeclaredHands(shape(McpInvocation::Cold, McpHands::Boxed)),
            McpError::UndeclaredHands(shape(McpInvocation::Replacement, McpHands::Boxed)),
            McpError::ResumeHands {
                shape: shape(resume("boxed-workspace"), McpHands::NoHands),
                declared: "boxed".to_string(),
            },
            McpError::ResumeHands {
                shape: shape(resume("work-site"), McpHands::Boxed),
                declared: "none".to_string(),
            },
        ]
    );
}

/// Every shipped adapter, and the start of its own `mcp` text, which the
/// identity test edits by one byte.
const EDITS: [(&str, &str); 5] = [
    ("claude", "\"measured\": \"U0 "),
    ("codex", "\"measured\": \"U0 "),
    ("dsh", "\"measured\": \"U0 "),
    ("exec", "\"inapplicable\": \"exec "),
    ("lanetally", "\"measured\": \"U0 "),
];

/// U1d and U1e (SI1): an adapter's identity is its whole file. One byte of
/// one declaration's evidence moves that adapter's digest alone, the
/// adapter digest of a resolution that consults it, and the identity of
/// a shipped bundle that consults it; `recipes/self` consults no
/// LaneTally or dsh office, so its identity does not move for those
/// files. Exec serves no model, so no office resolves to it.
#[test]
fn a_declaration_byte_moves_its_adapter_resolution_and_bundle_identity() {
    let workspace = shipped().parent().unwrap().to_path_buf();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (adapters, library) = (root.join("adapters"), root.join("agents"));
    std::fs::create_dir_all(library.join("charters")).unwrap();
    std::fs::create_dir_all(&adapters).unwrap();
    for entry in std::fs::read_dir(shipped()).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, adapters.join(path.file_name().unwrap())).unwrap();
    }
    std::fs::write(library.join("charters/office.md"), "# office\n").unwrap();
    let offices = [
        ("claude", "opus"),
        ("codex", "sol"),
        ("dsh", "flash"),
        ("lanetally", "opus-tallied"),
    ];
    for (provider, model) in offices {
        let office = format!("on-{provider}");
        let agent = json!({"description": office, "charter": "charters/office.md",
            "models": [model], "efforts": {model: "high"}});
        std::fs::write(library.join(format!("{office}.json")), agent.to_string()).unwrap();
    }
    let identity = || {
        let loaded = Adapters::load(&adapters).unwrap();
        let library = crate::agents::Library::load(&library).unwrap();
        let resolved = offices.map(|(provider, _)| {
            let office = format!("on-{provider}");
            let availability = crate::agents::Availability::unspecified();
            let resolution = crate::agents::resolve(&library, &loaded, &availability, &office);
            resolution.unwrap().record["adapter_digest"].clone()
        });
        let own = workspace.join("agents");
        let bundle = crate::Bundle::compile_with(&workspace.join("recipes/self"), &own, &adapters);
        let digests = EDITS.map(|(provider, _)| loaded.digest(provider).unwrap().to_string());
        (digests, resolved, bundle.unwrap().manifest_digest())
    };
    let shipped_bytes = std::fs::read(shipped().join("claude.json")).unwrap();
    let mut before = identity();
    assert_eq!(
        before.0[0],
        brokkr_core::canonical::sha256_bytes(&shipped_bytes)
    );
    let mut moved = Vec::new();
    for (provider, text) in EDITS {
        let path = adapters.join(format!("{provider}.json"));
        let file = std::fs::read_to_string(&path).unwrap();
        let edited = file.replacen(text, &format!("{}: ", text.trim_end()), 1);
        assert_ne!(edited, file, "{provider} declares its mcp text");
        std::fs::write(&path, edited).unwrap();
        let after = identity();
        moved.push((
            provider,
            differs(&before.0, &after.0),
            differs(&before.1, &after.1),
            before.2 != after.2,
        ));
        before = after;
    }
    let only = |index: Option<usize>, of: usize| -> Vec<bool> {
        (0..of).map(|other| Some(other) == index).collect()
    };
    assert_eq!(
        moved,
        [
            ("claude", only(Some(0), 5), only(Some(0), 4), true),
            ("codex", only(Some(1), 5), only(Some(1), 4), true),
            ("dsh", only(Some(2), 5), only(Some(2), 4), false),
            ("exec", only(Some(3), 5), only(None, 4), true),
            ("lanetally", only(Some(4), 5), only(Some(3), 4), false),
        ]
    );
}

// ------------------------------------- U1e: the dsh and exec declarations

/// A shipped adapter's file with `edit` applied, loaded alone: the refusal.
fn shipped_with(provider: &str, edit: impl FnOnce(&mut Value)) -> McpError {
    let path = shipped().join(format!("{provider}.json"));
    let mut body: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    edit(&mut body);
    problem(&body)
}

/// dsh's replacement as U1d6 records it: its ambient line quotes D06 and
/// pass 8's four keyed cells and names spark unqualified; each other axis
/// quotes D07 on keyless spark-glm, names the missing route scope and
/// borrows nothing from D10.
fn replacement_quotes_d06_pass_8_and_d07(isolation: McpIsolation) {
    let McpIsolation {
        ambient,
        native_write,
        store_read,
        process_read,
    } = isolation;
    let quoted = [native_write, store_read, process_read].map(|axis| match axis {
        McpAxis::Unmeasured(McpUnmeasured::Declared(line)) => [
            line.starts_with("U0b D07 (keyless spark-glm)"),
            line.contains("a shape carries no route scope"),
            !line.contains("D10 "),
        ],
        other => unreachable!("pinned by the declaration: {other:?}"),
    });
    assert_eq!(quoted, [[true; 3]; 3]);
    let McpAxis::Measured { evidence } = ambient else {
        unreachable!("pinned by the declaration");
    };
    let keyed = "pass 8 (2026-10-29, keyed: P8-deepseek-B, P8-dashscope-B, P8-meta-B, P8-metac-B)";
    assert_eq!(
        [
            evidence.starts_with("U0b D06 (spark-glm) and "),
            evidence.contains(keyed),
            evidence.ends_with("spark is not qualified (U0c S01 to S03)"),
        ],
        [true; 3],
        "{evidence}"
    );
}

/// Whether a measured line opens by citing its cells: U0's, U0b's or
/// #896's.
fn cited(line: &str) -> bool {
    ["U0 ", "U0b ", "#896 ", "2026-12-08 "]
        .iter()
        .any(|cell| line.starts_with(cell))
}

/// An adapter's body with its `hands` declaration removed.
fn handless(body: &mut Value) {
    body.as_object_mut().unwrap().remove("hands");
}

/// U1e, U1d3 and U1d6 (SI1): dsh declares its own no-hands Linux shapes
/// exactly as U0, U0c and U0b measured them: cold on 0.1.5-rc.1, its
/// ambient line naming every route qualified, and the replacement on
/// 0.2.1-rc.2 ambient-measured from D06 and pass 8's keyed cells, spark
/// named unqualified, and unmeasured on its other axes, because a shape
/// carries no route scope and D07 ran keyless spark-glm alone (operator
/// ruling 2026-10-26): those lines quote D07's canaries, and none borrows
/// D10's candidate hands row. Each line cites its cells, and no other
/// shape, no Claude result and no hands follow from them. The boxed cold
/// and replacement shapes are #896's, on 0.2.1-rc.2: each measures its
/// ambient axis on an engine-only home by its own run; the cold shape's
/// other three axes were measured from its tool rows and its box, while
/// the replacement's were not re-measured and stay unmeasured, because a
/// shape measures each axis on its own and borrows another's result for
/// none (docs/evidence/adapters/dsh-boxed-hands.md).
#[test]
fn dsh_declares_only_its_own_cold_and_replacement_shapes_and_inherits_nothing() {
    let adapters = Adapters::load(&shipped()).expect("the shipped adapters load");
    let dsh = adapters.adapter("dsh").unwrap();
    let (m, u, d) = ("measured", "unsupported", "unmeasured");
    let cold = shape(McpInvocation::Cold, McpHands::NoHands);
    let replacement = shape(McpInvocation::Replacement, McpHands::NoHands);
    let boxed = shape(McpInvocation::Cold, McpHands::Boxed);
    let boxed_replacement = shape(McpInvocation::Replacement, McpHands::Boxed);
    let resume_boxed = shape(resume("headless-boxed"), McpHands::Boxed);
    let resume_work = shape(resume("headless-work"), McpHands::NoHands);
    assert_eq!(
        declaration(&dsh.mcp),
        (
            m,
            vec![
                (boxed.clone(), "0.2.1-rc.2".into(), [m, m, m, m]),
                (cold.clone(), "0.1.5-rc.1".into(), [m, d, u, m]),
                (boxed_replacement.clone(), "0.2.1-rc.2".into(), [m, d, d, d]),
                (replacement.clone(), "0.2.1-rc.2".into(), [m, d, d, d]),
                (resume_boxed.clone(), "0.2.2-rc.5".into(), [m, m, m, m]),
                (resume_work.clone(), "0.2.2-rc.5".into(), [m, m, u, m]),
            ]
        )
    );
    let uncited: Vec<&str> = lines(&dsh.mcp).into_iter().filter(|l| !cited(l)).collect();
    assert_eq!(uncited, Vec::<&str>::new(), "every line cites its cell");
    replacement_quotes_d06_pass_8_and_d07(dsh.mcp.isolation(&replacement));
    let McpAxis::Measured { evidence } = dsh.mcp.isolation(&cold).ambient else {
        unreachable!("pinned above");
    };
    // U0 measured spark-glm alone; spark was measured only partially and
    // is named as not qualified (U0c S01 to S03, operator ruling 2026-10-07).
    let routes = [
        "spark-glm",
        "deepseek-official, dashscope, meta, meta-contributor",
    ];
    assert!(evidence.contains("spark is not qualified"), "{evidence}");
    let unnamed: Vec<&str> = routes
        .into_iter()
        .filter(|routes| !evidence.contains(&format!("({routes})")))
        .collect();
    assert_eq!(unnamed, Vec::<&str>::new(), "{evidence}");
    let macos = |shape: &McpShape| McpShape {
        host: McpHost::Macos,
        ..shape.clone()
    };
    let absent = [
        macos(&boxed),
        macos(&boxed_replacement),
        macos(&resume_boxed),
        macos(&resume_work),
        shape(McpInvocation::Cold, McpHands::Harness),
        macos(&cold),
        macos(&replacement),
    ]
    .map(|shape| dsh.mcp.isolation(&shape));
    let none = every(&McpAxis::Unmeasured(McpUnmeasured::Absent));
    assert_eq!(absent, [(); 7].map(|()| none.clone()));
    let headless_work = dsh.resume.shape("headless-work").unwrap();
    let headless_boxed = dsh.resume.shape("headless-boxed").unwrap();
    assert_eq!(
        (
            dsh.hands.as_deref(),
            headless_work.status,
            headless_boxed.status
        ),
        (
            Some(&[][..]),
            crate::agents::ResumeStatus::Supported,
            crate::agents::ResumeStatus::Supported,
        )
    );

    // Claude's cell, a hands mode dsh lacks, the boxed shape without the
    // hands it rests on, and exec's form all refuse.
    let claude: Value =
        serde_json::from_slice(&std::fs::read(shipped().join("claude.json")).unwrap()).unwrap();
    let borrowed = claude["mcp"]["shapes"][1].clone();
    let rehand = |hands: &'static str| {
        move |body: &mut Value| body["mcp"]["shapes"][0]["hands"] = json!(hands)
    };
    assert_eq!(
        [
            shipped_with("dsh", |body| {
                body["mcp"]["shapes"].as_array_mut().unwrap().push(borrowed);
            }),
            shipped_with("dsh", handless),
            shipped_with("dsh", rehand("harness")),
            shipped_with("dsh", |body| {
                body["mcp"] = json!({"inapplicable": "no model MCP surface"});
            }),
        ],
        [
            McpError::BorrowedHarness {
                shape: cold,
                measured: "claude".to_string(),
                harness: "dsh".to_string(),
            },
            McpError::UndeclaredHands(shape(McpInvocation::Cold, McpHands::Boxed)),
            McpError::UndeclaredHands(shape(McpInvocation::Cold, McpHands::Harness)),
            McpError::ModelHarness("dsh".to_string()),
        ]
    );
}

/// U1e (SI2): exec declares no model MCP surface, read as inapplicable on
/// every shape and never as a measurement, and stays a script path;
/// dsh's credentials name the keyed routes U0c measured. Its web inventory
/// is covered by the native capability tests.
#[test]
fn exec_has_no_model_surface_and_dsh_names_its_measured_keys() {
    let adapters = Adapters::load(&shipped()).expect("the shipped adapters load");
    let [dsh, exec] = ["dsh", "exec"].map(|provider| adapters.adapter(provider).unwrap());
    let McpSupport::Inapplicable { reason } = &exec.mcp else {
        panic!("exec declares no model MCP surface, not {:?}", exec.mcp);
    };
    let inapplicable = McpAxis::Inapplicable {
        reason: reason.clone(),
    };
    let any = shape(McpInvocation::Cold, McpHands::Boxed);
    assert_eq!(
        (exec.mcp.carriage(), exec.mcp.isolation(&any)),
        (inapplicable.clone(), every(&inapplicable))
    );
    assert!(
        reason.starts_with("exec runs the script its bundle names and serves no model"),
        "{reason}"
    );
    let harness = crate::capabilities::harness_of(&exec.driver);
    assert_eq!(
        (
            AdapterKind::parse(harness),
            exec.models.len(),
            exec.model_flag.as_deref()
        ),
        (Some(AdapterKind::Exec), 0, None)
    );

    let keys: Vec<(&str, &str)> = dsh
        .credentials
        .iter()
        .map(|(route, variable)| (route.as_str(), variable.as_str()))
        .collect();
    assert_eq!(
        keys,
        [
            ("dashscope", "DASHSCOPE_API_KEY"),
            ("deepseek-official", "DEEPSEEK_API_KEY"),
            ("meta", "OPENROUTER_API_KEY"),
            ("meta-contributor", "OPENROUTER_API_KEY"),
            ("spark", "SPARK_API_KEY"),
            ("spark-glm", "SPARK_API_KEY"),
        ]
    );
}

/// U7b (MB2): the formerly dead carriage is read on its own. Only a measured
/// carriage carries; an unsupported, declared-unmeasured, legacy (a server
/// map naming the very `cap-` server included) or inapplicable one is its own
/// reason, whatever its shapes measure, and a measured carriage carries with
/// no shape measured at all.
#[test]
fn only_a_measured_carriage_carries_and_each_other_fact_is_its_own_reason() {
    let qualified = || {
        json!([entry(
            json!("cold"),
            "boxed",
            on("claude", "claude"),
            axes()
        )])
    };
    let carriage = |axis: Value, shapes: Value| claude(json!({"carriage": axis, "shapes": shapes}));
    let unsupported = json!({"unsupported": "engine MCP loading is unavailable"});
    let exec = adapter(
        "exec",
        "exec",
        "sh",
        json!({"inapplicable": "no model MCP surface"}),
    );
    let legacy = json!({"flag": "--mcp-config", "servers": {"cap-library-docs": "/bin/docs"}});
    let observed = [
        carriage(measured("C05 engine sentinel called"), json!([])),
        carriage(unsupported, qualified()),
        carriage(json!({"unmeasured": "not probed"}), qualified()),
        claude(legacy),
        claude(json!("unsupported")),
        exec,
    ]
    .map(|body| support(&body).carries("test-provider"));
    let uncarried = |reason: &str| Uncarried {
        provider: "test-provider".to_string(),
        reason: reason.to_string(),
    };
    let cannot = |reason: &str| Err(uncarried(reason));
    assert_eq!(
        observed,
        [
            Ok(()),
            cannot("engine MCP loading is unavailable"),
            cannot("its carriage is unmeasured: not probed"),
            cannot("its adapter declares no measured carriage"),
            cannot("its adapter declares no measured carriage"),
            cannot("no model MCP surface"),
        ]
    );
    assert_eq!(
        uncarried("not probed").to_string(),
        "provider 'test-provider' cannot carry MCP (not probed)"
    );
}
