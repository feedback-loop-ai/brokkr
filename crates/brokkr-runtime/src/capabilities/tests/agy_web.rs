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
    assert!(
        reason.contains("provider 'agy' cannot switch it on")
            && reason.contains(
                "Antigravity CLI 1.5.14 and 1.5.25 give the model no URL-fetching tool in print mode"
            ),
        "{reason}"
    );
}
