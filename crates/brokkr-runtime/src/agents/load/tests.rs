//! The order the loaders refuse in, step against step (#288 slice L).
//! Each row writes one definition that fails two adjacent steps of
//! `parse_adapter`, `resume_assessment` or `parse_agent`, and the earlier
//! step's refusal is the one reported. A row's text names the file's own
//! description as `{what}`. Inside each step the reads are bound the same
//! way (#288 slice N): a row fails two adjacent reads of one step, and
//! the earlier read's refusal is the one reported.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{Adapters, Library, LibraryError};
use crate::agents::RootShapeUnmet;

/// Each row's patch written over `loadable` as `file`, alone in a fresh
/// canonical directory beside a charter that declares nothing, and
/// loaded: the refusals observed, beside each row's text with `{what}`
/// read as `described` makes it of the file's path.
fn refusals<T: std::fmt::Debug>(
    rows: &[(Value, &str)],
    (file, loadable): (&str, &Value),
    load: fn(&Path) -> Result<T, LibraryError>,
    described: fn(&Path) -> String,
) -> (Vec<String>, Vec<String>) {
    rows.iter()
        .map(|(patch, expected)| {
            let dir = tempfile::tempdir().unwrap();
            let root: PathBuf = dir.path().canonicalize().unwrap();
            let mut body = loadable.clone();
            for (key, value) in patch.as_object().unwrap() {
                body[key] = value.clone();
            }
            std::fs::create_dir(root.join("charters")).unwrap();
            std::fs::write(root.join("charters/plain.md"), "# office\n").unwrap();
            std::fs::write(root.join(file), body.to_string()).unwrap();
            let refused = load(&root).unwrap_err().to_string();
            (
                refused,
                expected.replace("{what}", &described(&root.join(file))),
            )
        })
        .unzip()
}

/// Each row's refusal from `Adapters::load`, over an adapter that loads.
/// The smallest claude adapter that loads.
fn loadable_adapter() -> Value {
    json!({
        "effort_flag": "--effort", "efforts": ["high"], "model_flag": "--model",
        "models": {"opus": "claude-opus-5"}, "mcp": "unsupported", "provider": "claude",
        "tool_permissions": "unsupported", "binary": "claude",
        "driver": ["{brokkr}", "driver", "claude", "--"],
    })
}

fn adapter_refusals(rows: &[(Value, &str)]) -> (Vec<String>, Vec<String>) {
    let loadable = loadable_adapter();
    refusals(rows, ("claude.json", &loadable), Adapters::load, |path| {
        format!("adapter 'claude' ({})", path.display())
    })
}

/// A typed MCP shape measured on this adapter's own harness and binary,
/// which admission refuses when the adapter declares no boxed hands.
fn boxed_mcp() -> Value {
    let measured = json!({"measured": "m"});
    json!({"carriage": measured, "shapes": [{
        "invocation": "cold", "hands": "boxed", "ambient": measured,
        "native_write": measured, "store_read": measured, "process_read": measured,
        "measured_on": {"harness": "claude", "binary": "claude", "version": "1.0.0",
                        "host": "linux"},
    }]})
}

/// #1461: a route's credential obeys the one rule a bound name obeys, so an
/// adapter whose route declares a reserved variable does not load, and the
/// refusal names the route, the variable and the rule.
#[test]
fn a_route_declaring_a_reserved_credential_name_does_not_load() {
    let rows = [
        (
            json!({"credentials": {"spark": "PATH"}}),
            "{what} 'credentials.spark' is \"PATH\"; a credential is the NAME of an environment \
             variable (^[A-Z][A-Z0-9_]*$), never a value: secret name 'PATH' is denylisted \
             (the loader prefixes LD_ and DYLD_, the start-up variables BASH_ENV, ENV and \
             NODE_OPTIONS, PATH, IFS and the BROKKR_ prefix are never bindable)",
        ),
        (
            json!({"credentials": {"dashscope": "BROKKR_DSH_BIN"}}),
            "{what} 'credentials.dashscope' is \"BROKKR_DSH_BIN\"; a credential is the NAME of \
             an environment variable (^[A-Z][A-Z0-9_]*$), never a value: secret name \
             'BROKKR_DSH_BIN' is denylisted (the loader prefixes LD_ and DYLD_, the start-up \
             variables BASH_ENV, ENV and NODE_OPTIONS, PATH, IFS and the BROKKR_ prefix are \
             never bindable)",
        ),
        (
            json!({"credentials": {"spark": "LD_AUDIT"}}),
            "{what} 'credentials.spark' is \"LD_AUDIT\"; a credential is the NAME of an \
             environment variable (^[A-Z][A-Z0-9_]*$), never a value: secret name 'LD_AUDIT' \
             is denylisted (the loader prefixes LD_ and DYLD_, the start-up variables \
             BASH_ENV, ENV and NODE_OPTIONS, PATH, IFS and the BROKKR_ prefix are never \
             bindable)",
        ),
    ];
    let (observed, expected) = adapter_refusals(&rows);
    assert_eq!(observed, expected);
}

/// #1461: a credential that is no name may be a pasted key, so the refusal
/// shows it once, in the row's own words: the name rule, whose words repeat
/// the string, is not added to it.
#[test]
fn a_credential_that_is_no_name_is_shown_once() {
    let rows = [(
        json!({"credentials": {"dashscope": "fake-pasted?key*1461"}}),
        "{what} 'credentials.dashscope' is \"fake-pasted?key*1461\"; a credential is the NAME \
         of an environment variable (^[A-Z][A-Z0-9_]*$), never a value",
    )];
    let (observed, expected) = adapter_refusals(&rows);
    assert_eq!(observed, expected);
}

#[test]
fn an_adapter_failing_two_adjacent_steps_reports_the_earlier() {
    let rows = [
        // pinning, then hands; and inside pinning, efforts, then effortless routes.
        (
            json!({"efforts": ["Xhigh"], "hands": "maybe"}),
            "{what} 'efforts' names 'Xhigh', which does not match ^[a-z][a-z0-9-]*$",
        ),
        (
            json!({"efforts": ["Xhigh"], "effortless_routes": []}),
            "{what} 'efforts' names 'Xhigh', which does not match ^[a-z][a-z0-9-]*$",
        ),
        // hands, then resume.
        (
            json!({"hands": "maybe", "resume": true}),
            "{what} 'hands' is the string 'maybe'; the only legal string here is \
             \"unsupported\" — a provider's missing capability is declared, never inferred",
        ),
        // resume, then credentials.
        (
            json!({"resume": true, "credentials": []}),
            "{what} 'resume' must be an object of named execution shapes; a bare value \
             cannot say WHICH shape was measured, and a shape nobody named enables nothing",
        ),
        // credentials, then MCP admission.
        (
            json!({"credentials": [], "mcp": boxed_mcp()}),
            "{what} 'credentials' must be an object of route name → environment variable name",
        ),
        // MCP admission, then the fields settled after it.
        (
            json!({"mcp": boxed_mcp(), "trust_tier": "trusetd"}),
            "{what} 'mcp' shape 'cold' with hands 'boxed' on linux names hands this adapter \
             does not declare; a measurement supplies no hands",
        ),
    ];
    let (observed, expected) = adapter_refusals(&rows);
    assert_eq!(observed, expected);
}

#[test]
fn an_adapter_step_failing_two_adjacent_reads_reports_the_earlier() {
    let rows = [
        // invocation: the native inventory, then the provider.
        (
            json!({"native_capabilities": 7, "provider": "codex"}),
            "{what} 'native_capabilities' at '': it does not satisfy '/type'",
        ),
        // the native inventory, then the provider's own string read.
        (
            json!({"native_capabilities": 7, "provider": 7}),
            "{what} 'native_capabilities' at '': it does not satisfy '/type'",
        ),
        // the provider's file name, then the binary.
        (
            json!({"provider": "codex", "binary": 7}),
            "{what} declares provider 'codex' but the file is named 'claude.json'; the file \
             name is the provider name",
        ),
        // the binary, then the driver.
        (
            json!({"binary": 7, "driver": 7}),
            "{what} needs a non-empty string 'binary'",
        ),
        // served: the models, then the judges.
        (
            json!({"models": 7, "judges": 7}),
            "{what} needs 'models' as an object of strings",
        ),
        // the judges' names, then whether each is served.
        (
            json!({"judges": ["Opus"]}),
            "{what} 'judges' names 'Opus', which does not match ^[a-z][a-z0-9-]*$",
        ),
        // tool permissions: the gap's keys, then its reason.
        (
            json!({"tool_permissions": {"unsupported": 7, "unmeasured": 1}}),
            "{what} 'tool_permissions' has unknown key 'unmeasured'; known keys: unsupported",
        ),
        // the mapping's keys, then its flag.
        (
            json!({"tool_permissions": {"flag": 7, "x": 1}}),
            "{what} 'tool_permissions' has unknown key 'x'; known keys: flag, separator, names",
        ),
        // the flag, then the separator.
        (
            json!({"tool_permissions": {"flag": 7, "separator": 7}}),
            "{what} 'tool_permissions' needs a non-empty string 'flag'",
        ),
        // the separator, then the names.
        (
            json!({"tool_permissions": {"flag": "--allow", "separator": 7, "names": 7}}),
            "{what} 'tool_permissions' needs a non-empty string 'separator'",
        ),
        // pinning: the hint, then the model flag.
        (
            json!({"hint": 7, "model_flag": 7}),
            "{what} needs a non-empty string 'hint'",
        ),
        // the model flag, then the efforts.
        (
            json!({"model_flag": 7, "efforts": 7}),
            "{what} needs 'model_flag': the flag this provider takes, or the explicit string \
             \"unsupported\"",
        ),
        // an effortless route's name, then its measurement.
        (
            json!({"effortless_routes": {"us/east": ""}}),
            "{what} 'effortless_routes' names 'us/east', which does not match \
             ^[A-Za-z0-9._:-]+$",
        ),
        // hands: a notice beside the gap, then the gap's keys.
        (
            json!({"hands": {"unsupported": "measured", "notice": 7}}),
            "{what} 'hands.notice' needs a supported, non-empty 'hands.workspace' fragment; a \
             discovery notice names the workspace tool that fragment serves (decision 0069)",
        ),
        // the gap's keys, then its reason.
        (
            json!({"hands": {"unsupported": 7, "unmeasured": 1}}),
            "{what} 'hands' has unknown key 'unmeasured'; known keys: unsupported",
        ),
        // the fragment's keys, then the workspace.
        (
            json!({"hands": {"workspace": 7, "x": 1}}),
            "{what} 'hands' has unknown key 'x'; known keys: workspace, harness, notice",
        ),
        // the notice, then the harness.
        (
            json!({"hands": {"workspace": [], "notice": 7, "harness": 7}}),
            "{what} 'hands.notice' needs a supported, non-empty 'hands.workspace' fragment; a \
             discovery notice names the workspace tool that fragment serves (decision 0069)",
        ),
        // settled: the trust tier, then the egress class.
        (
            json!({"trust_tier": "trusetd", "egress": "lokal"}),
            "{what} 'trust_tier' is \"trusetd\"; the vocabulary is closed — \"trusted\" or \
             \"untrusted\" — and an absent tier is untrusted",
        ),
        // the egress class, then the routes.
        (
            json!({"egress": "lokal", "routes": []}),
            "{what} 'egress' is \"lokal\"; the egress vocabulary is closed — \"local\", \
             \"contracted\" or \"uncontracted\" — and an absent class is uncontracted (decision 0036 ruling 1)",
        ),
        // the routes, then the harness's authentication.
        (
            json!({"routes": [], "harness_auth": 7}),
            "{what} 'routes' must be an object of route name → egress class",
        ),
        // the harness's authentication, then the effort flag.
        (
            json!({"harness_auth": 7, "effort_flag": 7}),
            "{what} 'harness_auth' must be an object of exactly 'names' and a non-empty \
             'measured' (it is not an object)",
        ),
    ];
    let (observed, expected) = adapter_refusals(&rows);
    assert_eq!(observed, expected);
}

/// The strict parse of the bytes read, which a definition alone cannot
/// fail beside a field, is refused ahead of the native inventory; and the
/// digest, of those same bytes, is no read of its own, so an absent file
/// leaves the effort flag's refusal standing (the controller's rulings R9
/// and R37). Each step is called with a map and bytes that disagree.
#[test]
fn an_adapter_step_failing_a_field_and_its_file_reports_the_earlier() {
    let dir = tempfile::tempdir().unwrap();
    let twice = br#"{"native_capabilities": 7, "native_capabilities": 7}"#;
    let (_, problem) = super::json_of(twice, &dir.path().join("claude.json")).unwrap();
    let native = json!({"native_capabilities": 7});
    let invocation =
        super::adapter::invocation("claude", native.as_object().unwrap(), problem, "w");
    let effort = json!({"effort_flag": 7});
    let absent = dir.path().join("absent.json");
    let settled = super::adapter::settled(
        effort.as_object().unwrap(),
        &BTreeMap::new(),
        (&absent, b""),
        "w",
        &[],
    );
    assert_eq!(
        [
            invocation.err().map(|e| e.to_string()),
            settled.err().map(|e| e.to_string())
        ],
        [
            Some("w: key 'native_capabilities' is written twice at line 1 column 52".to_string()),
            Some(
                "w needs 'effort_flag': the flag this provider takes, or the explicit string \
                 \"unsupported\""
                    .to_string()
            ),
        ]
    );
}

/// Decision 0075 ruling 2: `record_kinds` is an object of a `transcript`
/// kind and an optional `root_session` kind, each one seat-record v8 kind
/// and never `none`; anything else refuses by the rule it broke.
#[test]
fn a_record_kinds_declaration_refuses_every_other_shape() {
    let kind_rule = "must be one kind of at most 40 bytes matching \
                     ^[a-z][a-z0-9]*(-[a-z0-9]+)*$, and not 'none'";
    let rows = [
        (
            json!({"record_kinds": "trellis-trail"}),
            "{what} 'record_kinds' must be a JSON object".to_string(),
        ),
        (
            json!({"record_kinds": {"transcript": "trellis-trail", "home": "/h"}}),
            "{what} 'record_kinds' has unknown key 'home'; known keys: transcript, root_session, \
             resume_shape"
                .to_string(),
        ),
        (
            json!({"record_kinds": {"root_session": "trellis-thread"}}),
            "{what} 'record_kinds' needs a non-empty string 'transcript'".to_string(),
        ),
        (
            json!({"record_kinds": {"transcript": "Trellis"}}),
            format!("{{what}} 'record_kinds' 'transcript' {kind_rule}"),
        ),
        (
            json!({"record_kinds": {"transcript": "none"}}),
            format!("{{what}} 'record_kinds' 'transcript' {kind_rule}"),
        ),
        (
            json!({"record_kinds": {"transcript": "trellis-trail", "root_session": "none"}}),
            format!("{{what}} 'record_kinds' 'root_session' {kind_rule}"),
        ),
    ];
    let rows: Vec<(Value, &str)> = (rows.iter())
        .map(|(patch, text)| (patch.clone(), text.as_str()))
        .collect();
    let (observed, expected) = adapter_refusals(&rows);
    assert_eq!(observed, expected);
}

/// A root session kind with no `resume` member at all is refused by its
/// own variant, naming the adapter: a rejoin is declared, never defaulted
/// (decision 0075 ruling 1; the controller's ruling R6). Its text is
/// pinned once, here.
#[test]
fn a_root_session_kind_without_a_resume_is_refused_by_its_own_variant() {
    let dir = tempfile::tempdir().unwrap();
    let mut adapter = loadable_adapter();
    adapter["record_kinds"] =
        json!({"transcript": "trellis-trail", "root_session": "trellis-thread"});
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("claude.json");
    std::fs::write(&path, adapter.to_string()).unwrap();
    let refusal = Adapters::load(&root).unwrap_err();
    let named = format!("adapter 'claude' ({})", path.display());
    assert!(
        matches!(&refusal, LibraryError::RootWithoutResume { adapter } if *adapter == named),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.to_string(),
        format!(
            "{named} 'record_kinds' declares a 'root_session' kind and the adapter declares no \
             'resume'; a rejoin is declared, never defaulted (decision 0075 ruling 1)"
        )
    );
}

fn load_two_shape_adapter(kinds: Value) -> (Result<Adapters, LibraryError>, String) {
    let shape = json!({"status": "unsupported", "identity": {"unknown": "fixture"},
        "classes": ["work"], "boundaries": ["not applicable"], "hands": "none",
        "reason": "fixture: cannot rejoin"});
    let dir = tempfile::tempdir().unwrap();
    let mut adapter = loadable_adapter();
    adapter["resume"] = json!({"headless": shape, "boxed": shape});
    adapter["record_kinds"] = kinds;
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("claude.json");
    std::fs::write(&path, adapter.to_string()).unwrap();
    let named = format!("adapter 'claude' ({})", path.display());
    (Adapters::load(&root), named)
}

/// A root session kind names the shape or non-empty list of distinct shapes
/// of the adapter's `resume` its seats rejoin by (ruling R14; #1492):
/// missing `resume_shape`, rootless `resume_shape`, empty list, repeated name,
/// and undeclared name (string or list) are each refused by their own cause,
/// naming the adapter.
#[test]
fn a_root_session_kind_names_the_declared_shapes_it_rejoins_by() {
    let loaded = load_two_shape_adapter;
    let (trail, thread) = ("trellis-trail", "trellis-thread");
    for (kinds, unmet, text) in [
        (
            json!({"transcript": trail, "root_session": thread}),
            RootShapeUnmet::Unnamed,
            "declares a 'root_session' kind and no 'resume_shape' it rejoins by",
        ),
        (
            json!({"transcript": trail, "resume_shape": "headless"}),
            RootShapeUnmet::Rootless,
            "names a 'resume_shape' and declares no 'root_session' kind to rejoin",
        ),
        (
            json!({"transcript": trail, "resume_shape": ["headless"]}),
            RootShapeUnmet::Rootless,
            "names a 'resume_shape' and declares no 'root_session' kind to rejoin",
        ),
        (
            json!({"transcript": trail, "root_session": thread, "resume_shape": []}),
            RootShapeUnmet::Empty,
            "names an empty 'resume_shape' list",
        ),
        (
            json!({"transcript": trail, "root_session": thread, "resume_shape": ["headless", "headless"]}),
            RootShapeUnmet::Repeated("headless".into()),
            "names 'resume_shape' 'headless' more than once",
        ),
        (
            json!({"transcript": trail, "root_session": thread, "resume_shape": "interactive"}),
            RootShapeUnmet::Undeclared("interactive".into()),
            "names 'resume_shape' 'interactive', which its 'resume' does not declare",
        ),
        (
            json!({"transcript": trail, "root_session": thread, "resume_shape": ["headless", "interactive"]}),
            RootShapeUnmet::Undeclared("interactive".into()),
            "names 'resume_shape' 'interactive', which its 'resume' does not declare",
        ),
    ] {
        let (refusal, named) = loaded(kinds);
        let refusal = refusal.unwrap_err();
        assert!(
            matches!(&refusal, LibraryError::RootShape { adapter, unmet: found }
                if *adapter == named && *found == unmet),
            "{refusal:?}"
        );
        let text = format!("{named} 'record_kinds' {text} (decision 0075 ruling 1)");
        assert_eq!(refusal.to_string(), text);
    }
}

/// A single string `resume_shape` and the same name as a one-member list
/// parse to the same declaration (and so behave identically in loader, offer,
/// compile, and driver), while their source-byte adapter digests differ so
/// the two spellings pin differently (M2, #1492). Empty or non-string/list
/// values are refused with the updated type-union message (L4).
#[test]
fn resume_shape_string_and_one_member_list_parse_identically_pin_differently_and_reject_bad_types()
{
    let loaded = load_two_shape_adapter;
    let (trail, thread) = ("trellis-trail", "trellis-thread");
    for (bad, suffix) in [
        (
            json!(42),
            "must be a non-empty string or an array of non-empty strings",
        ),
        (
            json!(""),
            "must be a non-empty string or an array of non-empty strings",
        ),
        (
            json!(null),
            "must be a non-empty string or an array of non-empty strings",
        ),
        (json!([""]), "must hold non-empty strings only"),
        (json!(["headless", 7]), "must hold non-empty strings only"),
    ] {
        let kinds = json!({"transcript": trail, "root_session": thread, "resume_shape": bad});
        let (refusal, named) = loaded(kinds);
        let expected = format!("{named} 'record_kinds' 'resume_shape' {suffix}");
        assert!(
            matches!(&refusal, Err(LibraryError::Invalid(msg)) if *msg == expected),
            "{refusal:?}"
        );
    }
    let single_str =
        loaded(json!({"transcript": trail, "root_session": thread, "resume_shape": "headless"}))
            .0
            .unwrap();
    let single_list =
        loaded(json!({"transcript": trail, "root_session": thread, "resume_shape": ["headless"]}))
            .0
            .unwrap();
    let expected_single = Some(crate::agents::kinds::RootKind {
        kind: thread.into(),
        resume_shape: vec!["headless".into()],
    });
    assert_eq!(
        single_str
            .adapter("claude")
            .unwrap()
            .record_kinds
            .as_ref()
            .unwrap()
            .root_session,
        expected_single
    );
    assert_eq!(
        single_list.adapter("claude").unwrap().record_kinds,
        single_str.adapter("claude").unwrap().record_kinds
    );
    assert_ne!(
        single_list.adapter("claude").unwrap().digest,
        single_str.adapter("claude").unwrap().digest
    );

    let both = loaded(
        json!({"transcript": trail, "root_session": thread, "resume_shape": ["headless", "boxed"]}),
    )
    .0
    .unwrap();
    assert_eq!(
        both.adapter("claude")
            .unwrap()
            .record_kinds
            .as_ref()
            .unwrap()
            .root_session,
        Some(crate::agents::kinds::RootKind {
            kind: thread.into(),
            resume_shape: vec!["headless".into(), "boxed".into()],
        })
    );
}

/// One read (the controller's ruling R9 of 2026-11-21): an adapter is
/// what the bytes it was read from declare, strictly parsed, and its
/// digest, the witness its site pins, is of those bytes, whatever the
/// file at its path holds by then — here a key written twice and another
/// transcript kind.
#[test]
fn an_adapter_declares_and_digests_the_one_read_of_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("claude.json");
    let mut read = loadable_adapter();
    read["record_kinds"] = json!({"transcript": "trellis-trail"});
    let mut later = loadable_adapter();
    later["record_kinds"] = json!({"transcript": "other-trail"});
    let later = format!("{{\"provider\": \"claude\", {}", &later.to_string()[1..]);
    std::fs::write(&path, later).unwrap();
    let bytes = read.to_string().into_bytes();
    let what = super::models::described("claude", &path);
    let (adapter, _) = super::adapter_from("claude", &path, &what, &bytes).unwrap();
    assert_eq!(adapter.digest, brokkr_core::canonical::sha256_bytes(&bytes));
    let declared = crate::agents::kinds::RecordKinds {
        transcript: "trellis-trail".to_string(),
        root_session: None,
    };
    assert_eq!(adapter.record_kinds, Some(declared));
}

/// An adapter file whose bytes are not UTF-8 is refused naming the file,
/// in the JSON parser's words (the controller's ruling R37): no lenient
/// read stands in for the strict one its bytes cannot take. Its text is
/// pinned once, here.
#[test]
fn an_adapter_whose_bytes_are_not_utf8_is_refused_naming_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let path = root.join("claude.json");
    let text = loadable_adapter().to_string();
    let (model, rest) = text.split_at(text.find("claude-opus-5").unwrap() + 13);
    std::fs::write(&path, [model.as_bytes(), b"\xff", rest.as_bytes()].concat()).unwrap();
    let refusal = Adapters::load(&root).unwrap_err();
    // serde_json >= 1.0.157 points at the first invalid UTF-8 byte rather than
    // the closing quote of the string (`model.len() + 1`, 1-based).
    let column = model.len() + 1;
    let text = format!(
        "{}: invalid unicode code point at line 1 column {column}",
        path.display()
    );
    assert!(
        matches!(&refusal, LibraryError::Invalid(found) if *found == text),
        "{refusal:?}"
    );
}

#[test]
fn a_resume_shape_failing_two_adjacent_steps_reports_the_earlier() {
    let shape = |patch: Value| {
        let mut shape = json!({"status": "unmeasured", "identity": {"unknown": "u"},
                               "classes": [], "boundaries": [], "hands": "boxed"});
        for (key, value) in patch.as_object().unwrap() {
            shape[key] = value.clone();
        }
        json!({"resume": {"cold": shape}})
    };
    let rows = [
        // the shape's name, then the shape.
        (
            json!({"resume": {"Cold": 7}}),
            "{what} 'resume' names shape 'Cold', which does not match ^[a-z][a-z0-9-]*$",
        ),
        // the shape's keys, then its status.
        (
            json!({"resume": {"cold": {"invented": 1}}}),
            "{what} 'resume' 'cold' has unknown key 'invented'; known keys: status, identity, \
             classes, boundaries, hands, evidence, limitations, reason",
        ),
        // the status, then the identity.
        (
            json!({"resume": {"cold": {"status": "maybe"}}}),
            "{what} 'resume' 'cold' needs 'status': one of unmeasured, unsupported, supported",
        ),
        // the evidence, then the limitations.
        (
            shape(json!({"evidence": 7, "limitations": 7})),
            "{what} 'resume' 'cold' 'evidence' must be a JSON object",
        ),
        // the limitations, then the reason.
        (
            shape(json!({"limitations": [""], "reason": ""})),
            "{what} 'resume' 'cold' 'limitations' must be a bounded non-empty line of at most \
             400 characters",
        ),
        // the reason, then the two enablement rules.
        (
            shape(json!({"status": "supported", "reason": ""})),
            "{what} 'resume' 'cold' needs a non-empty string 'reason'",
        ),
        // the identity, then the classes.
        (
            shape(json!({"identity": 7, "classes": 7})),
            "{what} 'resume' 'cold' 'identity' is required: either the measured form \
             {\"version\": ..., \"applies_to\": ...} or the explicit \
             {\"unknown\": \"<measured reason>\"}",
        ),
        // the classes' names, then the boundaries.
        (
            shape(json!({"classes": ["Fresh"], "boundaries": 7})),
            "{what} 'resume' 'cold' 'classes' names 'Fresh', which does not match \
             ^[a-z][a-z0-9-]*$",
        ),
        // the boundaries, then the hands.
        (
            shape(json!({"boundaries": 7, "hands": 7})),
            "{what} 'resume' 'cold' needs 'boundaries' as an array of strings",
        ),
        // the hands, then the evidence.
        (
            shape(json!({"hands": 7, "evidence": 7})),
            "{what} 'resume' 'cold' needs a non-empty string 'hands'",
        ),
        // enablement: the measured identity, then the four evidence references.
        (
            shape(json!({"status": "supported"})),
            "{what} 'resume' 'cold' is 'supported' with an unknown identity; only a MEASURED \
             identity can support enablement, because the per-invocation version check needs \
             a pinned version to compare the observed one against",
        ),
    ];
    let (observed, expected) = adapter_refusals(&rows);
    assert_eq!(observed, expected);
}

#[test]
fn an_agent_failing_two_adjacent_steps_reports_the_earlier() {
    let loadable = json!({"models": ["opus"], "charter": "charters/plain.md", "description": "d"});
    let rows = [
        // capabilities, then the description and charter.
        (
            json!({"capabilities": ["web-search"], "description": ""}),
            "agent 'tester' 'capabilities' must be an object from capability name to \
             \"requires\" or \"wants\"; a request names no dialect, tool or grant, because \
             only realms.json grants (decision 0065 ruling 3)",
        ),
        // the model chain, then the tools.
        (
            json!({"models": [], "tools": []}),
            "{what} 'models' is empty; an agent names at least one model",
        ),
        // the tools, then the hands.
        (
            json!({"tools": [], "hands": 7}),
            "{what} 'tools' must be a JSON object",
        ),
        // the hands, then the limits.
        (
            json!({"hands": 7, "limits": []}),
            "{what} 'hands': hands must be \"workspace\" or an object, got 7",
        ),
        // the limits, then the inputs.
        (
            json!({"limits": [], "inputs": 7}),
            "{what} 'limits' must be a JSON object",
        ),
        // the inputs, then the charter's check of what the office asks for.
        (
            json!({"inputs": 7, "capabilities": {"web-search": "requires"}}),
            "{what} needs 'inputs' as an array of strings",
        ),
        // the office: the description, then the charter.
        (
            json!({"description": "", "charter": 7}),
            "{what} needs a non-empty string 'description'",
        ),
        // the chain: the models' names, then the efforts.
        (
            json!({"models": ["Opus"], "efforts": 7}),
            "{what} 'models' names 'Opus', which does not match ^[a-z][a-z0-9-]*$",
        ),
    ];
    let (observed, expected) = refusals(&rows, ("tester.json", &loadable), Library::load, |path| {
        format!("agent 'tester' ({})", path.display())
    });
    assert_eq!(observed, expected);
}

#[test]
fn an_agent_s_invalid_hands_spec_stays_typed_through_library_load() {
    use brokkr_protocol::hands_data::SpecRefusal;

    let tree = tempfile::tempdir().unwrap();
    std::fs::write(
        tree.path().join("charter.md"),
        "# tester
",
    )
    .unwrap();
    let path = tree.path().join("tester.json");
    let body = serde_json::json!({
        "description": "tester",
        "charter": "charter.md",
        "models": ["opus"],
        "hands": {"kind": "workspace", "network": "yes"},
    });
    std::fs::write(&path, serde_json::to_string(&body).unwrap()).unwrap();
    let expected_what = format!(
        "agent 'tester' ({})",
        path.canonicalize().unwrap().display()
    );
    match Library::load(tree.path()) {
        Err(LibraryError::Hands { what, problem }) => {
            assert_eq!(what, expected_what);
            assert_eq!(
                problem,
                SpecRefusal::Network {
                    got: "\"yes\"".to_string(),
                }
            );
        }
        other => panic!("expected LibraryError::Hands(SpecRefusal::Network), got {other:?}"),
    }
}

#[test]
fn provisional_only_adapters_refuse_non_provisional_models_and_judges() {
    let raw = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/examples/adapters/muse.json"),
    )
    .unwrap();
    let example: serde_json::Value = serde_json::from_str(&raw).unwrap();
    for (label, mutate) in [
        (
            "non_provisional",
            Box::new(|doc: &mut serde_json::Value| {
                doc["models"]["muse-spark-1-3"] = json!("muse-spark-1.3");
            }) as Box<dyn Fn(&mut serde_json::Value)>,
        ),
        (
            "non_empty_judges",
            Box::new(|doc: &mut serde_json::Value| {
                doc["judges"] = json!(["muse-spark-1-3"]);
            }),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = example.clone();
        mutate(&mut doc);
        let path = dir.path().join("muse.json");
        std::fs::write(&path, serde_json::to_string(&doc).unwrap()).unwrap();
        let err = Adapters::load(dir.path()).unwrap_err();
        let expected = format!(
            "{} dispatches 'muse', which requires every model to be provisional and judges to be empty",
            super::models::described("muse", &path.canonicalize().unwrap())
        );
        assert!(
            matches!(&err, LibraryError::Invalid(reason) if reason == &expected),
            "{label}: {err:?}"
        );
    }
}
