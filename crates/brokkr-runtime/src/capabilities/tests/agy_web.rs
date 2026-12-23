//! Resolution of the shipped `agy.json` example adapter and the
//! `agy-native-search` dialect (#1269, S3/S4/S5).

use std::path::Path;

use brokkr_protocol::native_controls::Origin;

use super::*;

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn load_agy_native() -> (NativeInventory, String) {
    let bytes = std::fs::read(repo_root().join("docs/examples/adapters/agy.json")).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    let native = NativeInventory::parse("adapter 'agy'", doc.get("native_capabilities")).unwrap();
    native.check_declared("adapter 'agy'", "agy").unwrap();
    let digest = sha256_bytes(&bytes);
    (native, digest)
}

fn agy_world(grants: Value) -> (TempDir, Authority) {
    let dir = TempDir::new_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let root = dir.path();
    define(root, "web-search", &["reads", "egress"]);
    define(root, "web-fetch", &["reads", "egress"]);
    let search_dialect =
        std::fs::read_to_string(repo_root().join("dialects/tools/agy-native-search.json")).unwrap();
    std::fs::create_dir_all(root.join(DIALECTS_DIR)).unwrap();
    std::fs::write(
        root.join(DIALECTS_DIR).join("agy-native-search.json"),
        search_dialect,
    )
    .unwrap();
    dialect(
        root,
        &json!({
            "schema": "brokkr.tool-dialect/v1",
            "name": "agy-test-fetch",
            "serves": "web-fetch",
            "kind": "provider-native",
            "provider": "agy",
            "adapter_key": "web-fetch",
            "tools": ["read_url_content"],
            "classes": ["reads", "egress"],
            "egress": "uncontracted",
            "sends": {"description": "test fetch dialect", "seat_composed": true},
            "restrictions": {"type": "object", "additionalProperties": false}
        }),
    );
    let auth = authority(root, grants);
    (dir, auth)
}

fn agy_serving<'a>(native: &'a (NativeInventory, String)) -> Serving<'a> {
    Serving {
        provider: "agy",
        harness: "agy",
        model: Some("gemini-4-neon"),
        native: Some((&native.0, &native.1)),
        unloaded: None,
        authored: &[],
        written: &[],
        fragment: &[],
        provenance: launch::Provenance::NONE,
        auth: &[],
    }
}

#[test]
fn agy_example_holds_web_search_with_dialect_denies_without_and_drops_web_fetch() {
    let native = load_agy_native();

    // Granted web-search through agy-native-search: plan holds web-search and admits search_web.
    let (_dir_on, auth_on) = agy_world(json!({
        "web-search": {"dialect": "agy-native-search"}
    }));
    let ask_search = asks(json!({"web-search": "wants"}));
    let held = auth_on.resolve(&ask_search, &agy_serving(&native)).unwrap();
    assert_eq!(held.held.keys().collect::<Vec<_>>(), ["web-search"]);
    assert_eq!(held.held["web-search"].dialect, "agy-native-search");
    assert_eq!(held.held["web-search"].tools, ["search_web"]);
    let controls = held.controls();
    assert_eq!(controls["on"], json!(["web-search"]));
    assert_eq!(controls["off"], json!(["web-fetch"]));
    assert_eq!(controls["admits"], json!({"web-search": ["search_web"]}));
    assert_eq!(controls["argv"], json!([]));
    assert!(controls.get("selection").is_none(), "{controls}");
    let NativePlan::Known {
        contribution,
        expected,
        ..
    } = &held.native
    else {
        panic!("expected known plan");
    };
    assert_eq!(
        contribution.segment("agy", "agy", expected).unwrap(),
        Segment {
            origin: Origin::Native,
            argv: Vec::new(),
        }
    );

    // Without the grant: plan denies web-search and admits nothing.
    let (_dir_off, auth_off) = agy_world(json!({}));
    let denied = auth_off
        .resolve(&ask_search, &agy_serving(&native))
        .unwrap();
    assert!(denied.held.is_empty(), "{:?}", denied.held);
    let controls = denied.controls();
    assert_eq!(controls["on"], json!([]));
    assert_eq!(controls["off"], json!(["web-fetch", "web-search"]));
    assert_eq!(controls["admits"], json!({}));

    // Grant of web-fetch: dropped with the measured reason from agy.json.
    let (_dir_fetch, auth_fetch) = agy_world(json!({
        "web-fetch": {"dialect": "agy-test-fetch"}
    }));
    let ask_fetch = asks(json!({"web-fetch": "wants"}));
    let dropped = auth_fetch
        .resolve(&ask_fetch, &agy_serving(&native))
        .unwrap();
    assert!(dropped.held.is_empty(), "{:?}", dropped.held);
    let reason = &dropped.not_held["web-fetch"];
    assert_eq!(
        reason,
        "provider 'agy' cannot switch it on (Antigravity CLI 1.5.14 and 1.5.25 give the model \
         no URL-fetching tool in print mode: across web-02-off-fetch, web-04-on-prior-fetch, \
         web-06-on-allow-fetch to web-09-on-allow-fetch-local-neon (1.5.14) and \
         web25-04-on-prior-fetch, web25-07-on-allow-fetch-neon to \
         web25-09-on-allow-fetch-local-neon (1.5.25), no fetch call ever reached the hook and a \
         loopback page was never requested, and web-12-own-tools-* / web25-12-own-tools-* name \
         no fetch tool (docs/evidence/adapters/agy-cli-1-5.md, Fourteenth measurement)); native capability remains OFF"
    );
}

fn selection_entry(tools: &[&str], on: Value, off: Value, flags: Option<Value>) -> Value {
    let mut doc = json!({
        "known": {
            "web-search": {
                "capability": "web-search",
                "tools": tools,
                "on": on,
                "off": off,
                "restrictions": {"unsupported": "none"},
                "evidence": {"source": "s", "scope": "s", "limitations": []}
            }
        }
    });
    if let Some(flags) = flags {
        doc["selection"] = flags;
    }
    doc
}

/// FA.1 & FA.5: Qoder, exec and custom drivers are NOT exempted from requiring
/// top-level `selection` list flags; a flagless OFF selection refuses at load
/// with main's exact words (and with top-level flags loads cleanly for opaque
/// harnesses without a modelled grammar).
#[test]
fn flagless_off_selection_refuses_qoder_exec_and_custom_drivers_with_mains_words() {
    let raw = selection_entry(
        &["WebSearch"],
        json!({"default": "measured on"}),
        json!({"selection": {"include": [], "allow": [], "deny": ["WebSearch"]}}),
        None,
    );
    let parsed = NativeInventory::parse("adapter 'custom'", Some(&raw)).unwrap();
    let expected = "adapter 'custom' 'native_capabilities' key 'web-search' uses a selection \
                    control, but the adapter declares no 'selection' list flags to express it with"
        .to_string();
    for harness in ["qoder", "exec", "custom-driver"] {
        assert_eq!(
            parsed.check_declared("adapter 'custom'", harness),
            Err(expected.clone()),
            "{harness}"
        );
    }

    // With top-level selection flags, unmodelled harnesses still load as on main.
    let with_flags = selection_entry(
        &["WebSearch"],
        json!({"default": "measured on"}),
        json!({"selection": {"include": [], "allow": [], "deny": ["WebSearch"]}}),
        Some(json!({
            "include": {"flag": "--tools", "separator": ","},
            "allow": {"flag": "--allow", "separator": ","},
            "deny": {"flag": "--deny", "separator": ","}
        })),
    );
    let parsed_with_flags = NativeInventory::parse("adapter 'custom'", Some(&with_flags)).unwrap();
    for harness in ["qoder", "exec", "custom-driver"] {
        assert_eq!(
            parsed_with_flags.check_declared("adapter 'custom'", harness),
            Ok(()),
            "{harness}"
        );
    }
}

fn assert_agy_refused(label: &str, raw: Value, expected: &str) {
    let parsed = NativeInventory::parse("adapter 'agy'", Some(&raw)).unwrap();
    assert_eq!(
        parsed.check_declared("adapter 'agy'", "agy"),
        Err(expected.to_string()),
        "{label}"
    );
}

/// FA.2 & FA.5: an `agy` adapter refuses an OFF selection, an ON selection
/// setting `allow` or `deny`, and any top-level `selection` flags mapping at
/// load, naming the key and half and echoing no declared token.
#[test]
fn agy_refuses_off_selection_allow_deny_and_top_level_flags_at_load() {
    assert_agy_refused(
        "off-selection",
        selection_entry(
            &["search_web"],
            json!({"default": "on"}),
            json!({"selection": {"include": [], "allow": [], "deny": ["search_web"]}}),
            None,
        ),
        "adapter 'agy' 'native_capabilities' key 'web-search' OFF uses a selection control, \
         which harness 'agy' cannot deliver without list flags",
    );
    let allow_or_deny = "adapter 'agy' 'native_capabilities' key 'web-search' ON selection sets \
                         'allow' or 'deny', which harness 'agy' cannot deliver without list flags";
    assert_agy_refused(
        "on-allow-non-empty",
        selection_entry(
            &["search_web"],
            json!({"selection": {"include": ["search_web"], "allow": ["search_web"], "deny": []}}),
            json!({"default": "off"}),
            None,
        ),
        allow_or_deny,
    );
    assert_agy_refused(
        "on-deny-non-empty",
        selection_entry(
            &["search_web"],
            json!({"selection": {"include": [], "allow": [], "deny": ["search_web"]}}),
            json!({"default": "off"}),
            None,
        ),
        allow_or_deny,
    );
    assert_agy_refused(
        "top-level-selection-flags",
        selection_entry(
            &["search_web"],
            json!({"selection": {"include": ["search_web"], "allow": [], "deny": []}}),
            json!({"default": "off"}),
            Some(json!({
                "include": {"flag": "--tools", "separator": ","},
                "allow": {"flag": "--allow", "separator": ","},
                "deny": {"flag": "--deny", "separator": ","}
            })),
        ),
        "adapter 'agy' 'native_capabilities' declares 'selection' list flags, which harness \
         'agy' does not accept because its driver delivers tool selections out-of-band",
    );
}

/// FA.2 & FA.5: an `agy` ON selection whose `include` is not the entry's exact
/// `tools` (empty, a subset, or another tool name) refuses at load without
/// echoing any declared token.
#[test]
fn agy_refuses_on_selection_whose_include_does_not_match_tools_at_load() {
    let expected = "adapter 'agy' 'native_capabilities' key 'web-search' ON selection 'include' \
                    must match the entry's 'tools', which is the only selection harness 'agy' \
                    delivers without list flags";
    for (label, tools, include) in [
        ("empty", &["search_web"][..], &[][..]),
        (
            "subset",
            &["search_web", "extra_tool"][..],
            &["search_web"][..],
        ),
        ("other-name", &["search_web"][..], &["run_command"][..]),
    ] {
        assert_agy_refused(
            label,
            selection_entry(
                tools,
                json!({"selection": {"include": include, "allow": [], "deny": []}}),
                json!({"default": "off"}),
                None,
            ),
            expected,
        );
    }
}

/// FA.3: even if an unchecked flagless inventory reaches `Authority::resolve`
/// directly, `native_plan` refuses non-exempt selections rather than silently
/// discarding their lists.
#[test]
fn native_plan_never_drops_flagless_selection_lists_even_without_check_declared() {
    let ask_search = asks(json!({"web-search": "wants"}));

    // Unchecked Qoder OFF selection without flags refuses in native_plan.
    let qoder_raw = selection_entry(
        &["WebSearch"],
        json!({"default": "on"}),
        json!({"selection": {"include": [], "allow": [], "deny": ["WebSearch"]}}),
        None,
    );
    let qoder_native = (
        NativeInventory::parse("adapter 'qoder'", Some(&qoder_raw)).unwrap(),
        "digest".to_string(),
    );
    let (_dir_q, auth_q) = agy_world(json!({}));
    let qoder_serving = Serving {
        provider: "qoder",
        harness: "qoder",
        model: None,
        native: Some((&qoder_native.0, &qoder_native.1)),
        unloaded: None,
        authored: &[],
        written: &[],
        fragment: &[],
        provenance: launch::Provenance::NONE,
        auth: &[],
    };
    assert_eq!(
        auth_q.resolve(&ask_search, &qoder_serving).unwrap_err(),
        "seat 'research' (office 'researcher') in realm 'private': adapter 'qoder' \
         'native_capabilities' key 'web-search' uses a selection control, but the adapter declares \
         no 'selection' list flags to express it with"
    );

    // Unchecked agy ON selection setting `deny` refuses in native_plan.
    let agy_bad_raw = selection_entry(
        &["search_web"],
        json!({"selection": {"include": [], "allow": [], "deny": ["search_web"]}}),
        json!({"default": "off"}),
        None,
    );
    let agy_bad = (
        NativeInventory::parse("adapter 'agy'", Some(&agy_bad_raw)).unwrap(),
        "digest".to_string(),
    );
    let (_dir_a, auth_a) = agy_world(json!({
        "web-search": {"dialect": "agy-native-search"}
    }));
    assert_eq!(
        auth_a
            .resolve(&ask_search, &agy_serving(&agy_bad))
            .unwrap_err(),
        "seat 'research' (office 'researcher') in realm 'private': adapter 'agy' \
         'native_capabilities' key 'web-search' ON selection sets 'allow' or 'deny', which harness \
         'agy' cannot deliver without list flags"
    );
}

/// #1269: the shipped `docs/examples/adapters/agy.json` with ONLY its
/// `driver` replaced by a wrapper command is refused at adapter load with
/// main's exact selection-flag message: the flagless `web-search` ON selection
/// holds only for `brokkr driver agy`, never for a custom driver or wrapper.
#[test]
fn shipped_agy_example_behind_a_wrapper_driver_is_refused_at_load() {
    let dir = TempDir::new_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let mut doc: Value = serde_json::from_slice(
        &std::fs::read(repo_root().join("docs/examples/adapters/agy.json")).unwrap(),
    )
    .unwrap();
    doc["driver"] = json!(["sh", "-c", "exec brokkr driver agy"]);
    let path = dir.path().join("agy.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    let err = crate::agents::Adapters::load(dir.path()).unwrap_err();
    let crate::agents::LibraryError::Invalid(message) = err else {
        panic!("expected LibraryError::Invalid, got {err:?}");
    };
    assert_eq!(
        message,
        format!(
            "adapter 'agy' ({}) 'native_capabilities' key 'web-search' uses a selection control, \
             but the adapter declares no 'selection' list flags to express it with",
            path.display()
        )
    );
}
