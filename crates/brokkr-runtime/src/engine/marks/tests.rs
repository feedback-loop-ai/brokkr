//! The hands-access mark a boxed site carries (#896 round 2).

use brokkr_core::realms::{Boundary, BOUNDARIES};
use brokkr_protocol::adapters::ACCESS;
use brokkr_protocol::hands::HandsSpec;
use brokkr_protocol::native_controls::Access;
use serde_json::{json, Value};

use super::super::tests::{engine, set_site_hands, single_body};
use super::super::Engine;
use crate::bundle::{HandsState, SiteFacts};

/// The access `engine` marks site `work` with for a `gate` or not, over an
/// input that carried a stale one.
fn mark(engine: &Engine, gate: bool) -> Option<Value> {
    let mut input = json!({ACCESS: "stale", "context": {}});
    engine.marks().access("work", gate, &mut input);
    input.get(ACCESS).cloned()
}

/// A boxed site with hands is marked from the access its office declared,
/// or from the gate class where no office declared one; a site without
/// hands, unknown or unregistered, or one Brokkr does not box, carries no
/// access, and the stale carrier is gone.
#[test]
fn only_a_boxed_site_with_hands_carries_its_access() {
    let (_dir, mut engine) = engine(single_body(vec!["d".into()]));
    let mut rows = Vec::new();
    for facts in [None, Some(HandsState::Unknown), Some(HandsState::NoHands)] {
        match facts {
            None => {
                engine.bundle.sites.remove("work");
            }
            Some(hands) => {
                let facts = SiteFacts {
                    hands,
                    ..Default::default()
                };
                engine.bundle.sites.insert("work".into(), facts);
            }
        }
        for boundary in BOUNDARIES {
            engine.boundary = boundary;
            rows.push([mark(&engine, true), mark(&engine, false)]);
        }
    }
    assert_eq!(rows, vec![[None, None]; 3 * BOUNDARIES.len()]);

    set_site_hands(&mut engine.bundle, "work", HandsSpec::default());
    for boundary in BOUNDARIES {
        engine.boundary = boundary;
        let expected = match boundary {
            Boundary::Namespace | Boundary::Seatbelt | Boundary::Container => {
                [Some(json!("read-only")), Some(json!("writes"))]
            }
            Boundary::Harness | Boundary::Open => [None, None],
        };
        let marked = [mark(&engine, true), mark(&engine, false)];
        assert_eq!(marked, expected, "{boundary}");
    }
    // Every model site's spawn-time marks carry the office's own access,
    // not the class: a read-only office hired at work class is read-only.
    engine.boundary = Boundary::Namespace;
    engine.bundle.sites.get_mut("work").unwrap().access = Some(Access::ReadOnly);
    let mut input = json!({"context": {}});
    engine.marks().site("work", false, None, &mut input);
    assert_eq!(input[ACCESS], json!("read-only"));
    engine.bundle.sites.get_mut("work").unwrap().access = Some(Access::Writes);
    let mut input = json!({"context": {}});
    engine.marks().site("work", true, None, &mut input);
    assert_eq!(input[ACCESS], json!("writes"));
}

/// Spawn-time route credential stamping (decision 0012 proposed 2026-11-30
/// addendum, #1461 item 5, R2): per candidate, with `secrets_file`, cleared
/// on fallback to a candidate without one, never merged into `secrets`, and
/// refusing a non-UTF-8 store path on `spawn.refusal`.
#[test]
fn stamp_route_credential_is_per_candidate_clears_stale_and_refuses_non_utf8_store() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use crate::agents::{route_credential::RouteCredential, Candidate, HarnessHands, Lowering};
    use crate::engine::marks::{stamp_route_credential, ROUTE_CREDENTIAL};
    use crate::engine::SiteSpawn;

    let make_candidate = |cred: Option<RouteCredential>| Candidate {
        agent: "worker".into(),
        model: "qwen".into(),
        effort: None,
        provider: "dsh".into(),
        argv: vec!["dsh".into()],
        hands_fragment: Vec::new(),
        harness: HarnessHands::default(),
        resume: Default::default(),
        hands_notice: None,
        route_overlay: None,
        route_credential: cred,
        lowering: Lowering::Unavailable,
    };

    let dash = make_candidate(Some(RouteCredential {
        route: "dashscope".into(),
        variable: "DASHSCOPE_API_KEY".into(),
        kind: Some(brokkr_protocol::adapters::AdapterKind::Dsh),
    }));
    let deep = make_candidate(Some(RouteCredential {
        route: "deepseek-official".into(),
        variable: "DEEPSEEK_API_KEY".into(),
        kind: Some(brokkr_protocol::adapters::AdapterKind::Dsh),
    }));
    let plain = make_candidate(None);

    let store = Path::new("/tmp/kept/secrets.env");
    let mut spawn = SiteSpawn::inherit(vec!["dsh".into()]);
    let mut input = json!({"phase": "work"});

    stamp_route_credential(None, Some(&dash), store, &mut spawn, &mut input);
    assert_eq!(input[ROUTE_CREDENTIAL], json!("DASHSCOPE_API_KEY"));
    assert_eq!(input["secrets_file"], json!("/tmp/kept/secrets.env"));
    assert!(input.get("secrets").is_none());
    assert!(spawn.refusal.is_none());

    stamp_route_credential(None, Some(&deep), store, &mut spawn, &mut input);
    assert_eq!(input[ROUTE_CREDENTIAL], json!("DEEPSEEK_API_KEY"));
    assert_eq!(input["secrets_file"], json!("/tmp/kept/secrets.env"));

    stamp_route_credential(None, Some(&plain), store, &mut spawn, &mut input);
    assert!(input.get(ROUTE_CREDENTIAL).is_none());

    let facts = SiteFacts {
        inline_route_credential: Some(RouteCredential {
            route: "spark".into(),
            variable: "SPARK_API_KEY".into(),
            kind: Some(brokkr_protocol::adapters::AdapterKind::Dsh),
        }),
        ..Default::default()
    };
    stamp_route_credential(Some(&facts), None, store, &mut spawn, &mut input);
    assert_eq!(input[ROUTE_CREDENTIAL], json!("SPARK_API_KEY"));
    assert_eq!(input["secrets_file"], json!("/tmp/kept/secrets.env"));

    let bad = Path::new(OsStr::from_bytes(b"/tmp/bad\xffstore.env"));
    let mut bad_spawn = SiteSpawn::inherit(vec!["dsh".into()]);
    let mut bad_input = json!({"phase": "work"});
    stamp_route_credential(None, Some(&dash), bad, &mut bad_spawn, &mut bad_input);
    assert!(bad_input.get(ROUTE_CREDENTIAL).is_none());
    assert_eq!(
        bad_spawn.refusal,
        Some(
            crate::engine::input::Unspelled {
                which: crate::engine::input::RunPath::Store,
                path: bad.to_path_buf(),
            }
            .to_string()
        )
    );
}

/// A bundle with no dsh candidate builds byte-identical seat inputs (no
/// `route_credential`, no `secrets`, no `secrets_file` added).
#[test]
fn bundle_with_no_dsh_candidate_builds_byte_identical_seat_inputs() {
    use brokkr_core::fold::fold;
    use brokkr_store::Store;

    let dir = tempfile::tempdir().unwrap();
    let adapters = dir.path().join("adapters");
    let agents = dir.path().join("agents");
    let bundle_dir = dir.path().join("bundle");
    std::fs::create_dir_all(&adapters).unwrap();
    std::fs::create_dir_all(agents.join("roles")).unwrap();
    std::fs::create_dir_all(bundle_dir.join("roles")).unwrap();
    std::fs::create_dir_all(dir.path().join("work")).unwrap();
    std::fs::write(agents.join("roles/r.md"), "# role\n").unwrap();
    std::fs::write(bundle_dir.join("roles/r.md"), "# role\n").unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    std::fs::copy(
        root.join("adapters/claude.json"),
        adapters.join("claude.json"),
    )
    .unwrap();
    std::fs::write(
        agents.join("coder.json"),
        serde_json::to_string(&json!({
            "description": "coder",
            "charter": "roles/r.md",
            "models": ["sonnet"],
            "efforts": {"sonnet": "high"}
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        bundle_dir.join("policy.json"),
        crate::bundle::secret_binding_tests::POLICY,
    )
    .unwrap();
    std::fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string(&json!({
            "name": "no-dsh",
            "policy": "policy.json",
            "seats": {
                "work": {"agent": "coder", "results": ["built"]},
                "review": {
                    "role": "roles/r.md",
                    "results": ["clean"],
                    "driver": {"command": ["true"]}
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let bundle = crate::bundle::Bundle::compile_with(&bundle_dir, &agents, &adapters).unwrap();
    let store = Store::open(&dir.path().join("forge.db")).unwrap();
    let engine = Engine::start(store, bundle, "identical", Some(dir.path().join("work"))).unwrap();
    let state = fold(&engine.store.load(&engine.run_id).unwrap()).unwrap();
    let mut input = engine.seat_input(&state, "work", "fx-1").unwrap();
    let before = serde_json::to_string(&input).unwrap();
    let link = match engine.bundle.seats["work"].body.selected(None).unwrap().0 {
        crate::bundle::ExecutableBody::Invocation(crate::bundle::Invocation::Single {
            candidates,
            ..
        }) => &candidates[0],
        _ => panic!("expected single"),
    };
    let mut spawn = crate::engine::SiteSpawn::inherit(link.argv.clone());
    crate::engine::marks::stamp_route_credential(
        engine.bundle.sites.get("work"),
        Some(link),
        &engine.secrets_store_path(),
        &mut spawn,
        &mut input,
    );
    let after = serde_json::to_string(&input).unwrap();
    assert_eq!(before, after);
    assert!(input.get(crate::engine::marks::ROUTE_CREDENTIAL).is_none());
    assert!(input.get("secrets").is_none());
    assert!(input.get("secrets_file").is_none());
}
