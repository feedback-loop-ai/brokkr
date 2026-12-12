use super::*;
use crate::engine::{Engine, EngineError};

const HOST: &str = "api.example.test";

fn policy(port: u16) -> Value {
    json!({"rules": [{"host": HOST, "ports": [port], "path_prefixes": ["/v1"]}]})
}

fn seat(egress: Value) -> Value {
    exec_gate(Some(json!({"kind": "workspace", "egress": egress})), None)
}

fn fixture() -> Fixture {
    let fixture = Fixture::new();
    fixture.write_adapter(adapter("exec", Some("untrusted"), Some(true)));
    fixture
}

#[test]
fn hands_egress_is_strict_typed_and_pinned_on_resume() {
    use brokkr_protocol::hands_data::SpecRefusal;

    let fixture = fixture();
    let mut shared = seat(policy(443));
    shared["hands"]["network"] = json!(true);
    for (declared, expected) in [
        (shared, SpecRefusal::EgressWithNetwork),
        (
            seat(json!({"rules": [], "extra": true})),
            SpecRefusal::EgressShape,
        ),
        (
            seat(policy(0)),
            SpecRefusal::EgressPolicy {
                reason: "egress rule port must be non-zero".into(),
            },
        ),
    ] {
        let Err(CompileError::Egress { site, source }) = fixture.compile(declared) else {
            panic!("expected typed hands.egress compile refusal");
        };
        assert_eq!((site.as_str(), source), ("work", expected));
    }

    let bundle = fixture.compile(seat(policy(443))).unwrap();
    let spec = &bundle.hands["work"];
    let policy = spec.egress.as_ref().unwrap();
    assert_eq!(spec.to_value()["egress"]["rules"][0]["host"], HOST);
    assert_eq!(
        bundle.manifest["egress"],
        json!({"work": policy.canonical_digest().unwrap()})
    );
    assert!(bundle.manifest["hands"]["work"].get("egress").is_none());
    let db = fixture.dir.path().join("runs.sqlite");
    let store = brokkr_store::Store::open(&db).unwrap();
    let engine = Engine::start(store, bundle, "egress", None).unwrap();
    let run = engine.run_id.clone();
    drop(engine);
    let changed = fixture.compile(seat(self::policy(8443))).unwrap();
    let refused = Engine::resume(brokkr_store::Store::open(&db).unwrap(), changed, &run, None);
    assert!(
        matches!(refused, Err(EngineError::ManifestMismatch { run_id, detail })
        if run_id == run && detail == "hands.egress differs from the policy digest pinned at run start")
    );

    let file = fixture.bundle_dir().join("bundle.json");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace(r#""rules": ["#, r#""rules": [], "rules": ["#);
    std::fs::write(&file, text).unwrap();
    let refused = Bundle::compile_with(
        &fixture.bundle_dir(),
        &fixture.agents(),
        &fixture.adapters(),
    );
    assert!(refused
        .err()
        .unwrap()
        .to_string()
        .contains("key 'rules' is written twice"));
}

#[test]
fn egress_names_every_unsupported_realm_boundary() {
    let fixture = fixture();
    let mut bundle = fixture.compile(seat(policy(443))).unwrap();
    for boundary in [
        Boundary::Container,
        Boundary::Harness,
        Boundary::Open,
        Boundary::Seatbelt,
    ] {
        bundle.boundary = boundary;
        let store = brokkr_store::Store::open(&fixture.dir.path().join("refused.sqlite")).unwrap();
        let refused = Engine::start(store, bundle.clone(), "egress", None);
        assert!(
            matches!(refused, Err(EngineError::EgressBoundary { site, boundary: named })
            if site == "work" && named == boundary)
        );
    }
}

#[test]
fn policyless_hands_manifest_and_start_journal_golden() {
    let fixture = fixture();
    let bundle = fixture
        .compile(exec_gate(Some(json!("workspace")), None))
        .unwrap();
    let mut manifest = bundle.manifest.clone();
    manifest["engine"] = json!("engine-version");
    let store = brokkr_store::Store::open(&fixture.dir.path().join("golden.db")).unwrap();
    let engine = crate::engine::Engine::start(store, bundle, "policy-free", None).unwrap();
    let run_id = engine.run_id.clone();
    let store = engine.into_store();
    let mut pinned = store.manifest(&run_id).unwrap();
    pinned["engine"] = json!("engine-version");
    let events = store.load(&run_id).unwrap();
    let mut payloads = json!(events
        .iter()
        .map(|event| (event.event_type, &event.payload))
        .collect::<Vec<_>>());
    payloads[0][1]["manifest"]["engine"] = json!("engine-version");
    for charter in payloads[0][1]["charters"].as_array_mut().unwrap() {
        charter["binding"] = json!("charter-inode-binding");
    }
    let digest = brokkr_core::canonical::sha256_hex;
    // The control ran this fixture at 28252c4d28. Normalize only the engine
    // release version and inode bindings, and omit envelope clocks and IDs.
    assert_eq!(manifest, pinned);
    assert_eq!(
        digest(&manifest),
        "c7c75ab2c0fb8dda8d8a6e7fd4c9025b78a58b96723f03578c55c2a70712a521"
    );
    assert_eq!(
        digest(&payloads),
        "28a456f0104c866a3b2e767e7771bc53cdab5ddf6a9f58a07e68fc29af2719eb"
    );
}
