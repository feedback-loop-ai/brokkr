use super::*;
use crate::engine::{Engine, EngineError};
use brokkr_hands::egress::EgressProxyError;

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
        (seat(json!([[]])), SpecRefusal::EgressShape),
        (
            seat(json!({"rules": [[HOST, [443], null, null, null]]})),
            SpecRefusal::EgressShape,
        ),
        (
            seat(json!({"rules": [{"host": HOST, "credential": ["X-Key", null, "K", null]}]})),
            SpecRefusal::EgressShape,
        ),
        (shared, SpecRefusal::EgressWithNetwork),
        (
            seat(json!({"rules": [], "extra": true})),
            SpecRefusal::EgressShape,
        ),
        (
            seat(policy(0)),
            SpecRefusal::EgressPolicy(brokkr_core::egress::EgressPolicyError::ZeroPort),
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
}

#[test]
fn duplicate_egress_rules_name_the_bundle_and_source_position() {
    let fixture = fixture();
    let bundle = fixture.stage(seat(json!({"rules": []})), None);
    let bundle = bundle.canonicalize().unwrap();
    let file = bundle.join("bundle.json");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace(r#""rules": []"#, r#""rules": [], "rules": []"#);
    std::fs::write(&file, text).unwrap();
    let refusal = Bundle::compile_with(&bundle, &fixture.agents(), &fixture.adapters());
    let Err(CompileError::StrictJson { file: got, source }) = refusal else {
        panic!("expected duplicate egress rules to refuse with CompileError::StrictJson");
    };
    assert_eq!(got, file);
    assert!(source.is_data());
    assert_eq!((source.line(), source.column()), (38, 9));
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
    let mut engine = crate::engine::Engine::start(store, bundle, "policy-free", None).unwrap();
    let run_id = engine.run_id.clone();
    let startup_count = engine.store.load(&run_id).unwrap().len();
    crate::engine::egress::tests::finish_policyless_drivers(&mut engine);
    let store = engine.into_store();
    let mut pinned = store.manifest(&run_id).unwrap();
    pinned["engine"] = json!("engine-version");
    let events = store.load(&run_id).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(
                |event| event.event_type == brokkr_core::EventType::EffectCheckpointed
                    && event.payload.get("egress").is_some()
            )
            .count(),
        0
    );
    let mut payloads = json!(events[..startup_count]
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

fn credential_policy(name: &str) -> Value {
    json!({"rules": [{
        "host": HOST,
        "credential": {"header_name": "X-Key", "secret_name": name}
    }]})
}

#[test]
fn egress_credential_names_obey_the_secret_denylist_at_compile() {
    let fixture = fixture();
    let names = ["PATH", "LD_PRELOAD"];
    let found = names.map(
        |name| match fixture.compile(seat(credential_policy(name))) {
            Err(CompileError::EgressCredential {
                site,
                source: EgressProxyError::InvalidSecretName { reason },
            }) => Some((site, reason)),
            _ => None,
        },
    );
    let expected = names.map(|name| {
        Some((
            "work".into(),
            brokkr_hands::secret::validate_name(name).unwrap_err(),
        ))
    });
    assert_eq!(found, expected);
}

#[test]
fn egress_conflicting_explicit_placeholders_are_refused_at_compile() {
    let fixture = fixture();
    let mut policy = credential_policy("K");
    policy["rules"][0]["credential"]["placeholder_token"] = json!("tok-aaaaaaaa");
    let mut other = policy["rules"][0].clone();
    other["host"] = json!("other.example.test");
    other["credential"]["placeholder_token"] = json!("tok-bbbbbbbb");
    policy["rules"].as_array_mut().unwrap().push(other);
    let refused = fixture.compile(seat(policy));
    assert!(matches!(refused, Err(CompileError::EgressCredential {
        site,
        source: EgressProxyError::ConflictingPlaceholders { secret_name },
    }) if site == "work" && secret_name == "K"));
}

fn shadowing_base_policy() -> Value {
    let mut policy = credential_policy("K");
    let rule = &mut policy["rules"][0];
    rule["ports"] = json!([443, 8443]);
    rule["path_prefixes"] = json!(["/v1", "/v2"]);
    rule["credential"]["placeholder_token"] = json!("tok-aaaaaaaa");
    let mut other = rule.clone();
    other["ports"] = json!([8443, 443]);
    other["path_prefixes"] = json!(["/v2", "/v1"]);
    other["credential"] = json!({
        "header_name": "x-key",
        "secret_name": "OTHER",
        "placeholder_token": "tok-bbbbbbbb",
    });
    let rules = policy["rules"].as_array_mut().unwrap();
    rules.push(other);
    rules[0]["credential"]["header_name"] = json!("X-Key");
    policy
}

fn selector_pair(base: &Value, first_selectors: Value, second_selectors: Value) -> Value {
    let mut policy = base.clone();
    let rules = policy["rules"].as_array_mut().unwrap();
    for (rule, selectors) in rules.iter_mut().zip([first_selectors, second_selectors]) {
        let map = rule.as_object_mut().unwrap();
        map.remove("path_prefixes");
        map.extend(selectors.as_object().unwrap().clone());
    }
    policy
}

#[test]
fn identical_egress_match_criteria_cannot_shadow_a_different_header_binding() {
    let fixture = fixture();
    let policy = shadowing_base_policy();
    let pair = |first, second| selector_pair(&policy, first, second);
    let mut scheme_conflict = policy.clone();
    scheme_conflict["rules"][1]["credential"] = policy["rules"][0]["credential"].clone();
    scheme_conflict["rules"][1]["credential"]["scheme"] = json!("Different");
    let mut unauthenticated_first = policy.clone();
    unauthenticated_first["rules"][0]
        .as_object_mut()
        .unwrap()
        .remove("credential");
    let mut different_header = policy.clone();
    different_header["rules"][1]["credential"]["header_name"] = json!("Authorization");
    let all_methods = json!(["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"]);
    for conflicting in [
        policy.clone(),
        scheme_conflict,
        unauthenticated_first,
        different_header,
        pair(json!({}), json!({"methods": all_methods})),
        pair(json!({}), json!({"path_prefixes": ["/"]})),
        pair(
            json!({}),
            json!({"methods": all_methods, "path_prefixes": ["/", "/v1"]}),
        ),
        pair(
            json!({"path_prefixes": ["/v1"]}),
            json!({"path_prefixes": ["/v1", "/v1/chat"]}),
        ),
        pair(
            json!({"path_prefixes": ["/v1", "/v1/chat"]}),
            json!({"path_prefixes": ["/v1"]}),
        ),
        pair(
            json!({"path_prefixes": ["/v1"]}),
            json!({"path_prefixes": ["/v1", "/v1/"]}),
        ),
        pair(
            json!({}),
            json!({"methods": ["POST"], "path_prefixes": ["/"]}),
        ),
        pair(
            json!({}),
            json!({"methods": all_methods, "path_prefixes": ["/v1"]}),
        ),
        pair(
            json!({"path_prefixes": ["/v1"]}),
            json!({"path_prefixes": ["/v1/chat"]}),
        ),
        pair(json!({"ports": [443, 8443]}), json!({"ports": [443]})),
    ] {
        let refused = fixture.compile(seat(conflicting));
        let Err(CompileError::EgressCredential {
            site,
            source:
                EgressProxyError::ShadowedCredential {
                    first: 0,
                    second: 1,
                },
        }) = refused
        else {
            panic!("expected a typed shadowing refusal, got {refused:?}");
        };
        assert_eq!(site, "work");
    }

    let mut same_binding = pair(
        json!({}),
        json!({"methods": ["POST"], "path_prefixes": ["/v1"]}),
    );
    same_binding["rules"][1]["credential"] = same_binding["rules"][0]["credential"].clone();
    same_binding["rules"][1]["credential"]["header_name"] = json!("x-key");
    for allowed in [
        same_binding,
        pair(json!({"methods": ["POST"]}), json!({})),
        pair(json!({"path_prefixes": ["/v1"]}), json!({})),
        pair(
            json!({"path_prefixes": ["/v1/"]}),
            json!({"path_prefixes": ["/v1"]}),
        ),
        pair(
            json!({"path_prefixes": ["/v1"]}),
            json!({"path_prefixes": ["/v10"]}),
        ),
        pair(json!({"ports": [443]}), json!({"ports": [443, 8443]})),
    ] {
        let bundle = fixture.compile(seat(allowed)).unwrap();
        assert_eq!(bundle.hands["work"].egress.as_ref().unwrap().rules.len(), 2);
    }
}

#[test]
fn namespace_model_hands_without_a_checked_egress_transport_refuse_typed() {
    let fixture = Fixture::new();
    let mut model = super::super::seat("judge", Some("work"), None);
    model["hands"] = json!({"kind": "workspace", "egress": policy(443)});
    let refusal = fixture.compile_bounded(model, Boundary::Namespace);
    assert!(matches!(refusal, Err(CompileError::EgressExecRequired { site }) if site == "work"));

    fixture.write_boxed_agent("confined", &[("confined", "checked", None)]);
    let agent = fixture.agents().join("confined.json");
    let mut definition: Value = serde_json::from_slice(&std::fs::read(&agent).unwrap()).unwrap();
    definition["hands"] = json!({"kind": "workspace", "egress": policy(443)});
    std::fs::write(&agent, serde_json::to_vec(&definition).unwrap()).unwrap();
    let refusal = fixture.compile_bounded(boxed_seat("confined", "work"), Boundary::Namespace);
    assert!(matches!(refusal, Err(CompileError::EgressExecRequired { site }) if site == "work"));
}

#[test]
fn pin_manifest_preserves_typed_egress_policy_error() {
    use brokkr_core::egress::{EgressPolicy, EgressPolicyError, EgressRule};
    use brokkr_protocol::hands_data::{HandsSpec, SpecRefusal};

    let mut hands = std::collections::BTreeMap::new();
    hands.insert(
        "work".to_string(),
        HandsSpec {
            network: false,
            binds: Vec::new(),
            max_cpus: None,
            egress: Some(EgressPolicy {
                rules: vec![EgressRule {
                    host: HOST.to_string(),
                    ports: vec![0],
                    methods: None,
                    path_prefixes: None,
                    credential: None,
                }],
            }),
        },
    );
    let mut manifest = json!({});
    let err = crate::bundle::hands::pin_manifest(&hands, &mut manifest).unwrap_err();
    assert!(matches!(
        err,
        CompileError::Egress {
            site,
            source: SpecRefusal::EgressPolicy(EgressPolicyError::ZeroPort),
        } if site == "work"
    ));
}

#[test]
fn union_of_earlier_egress_rules_cannot_shadow_a_credential_binding() {
    let fixture = fixture();
    let union_shadowed = json!({
        "rules": [
            {"host": HOST, "ports": [443]},
            {"host": HOST, "ports": [8443]},
            {
                "host": HOST,
                "ports": [443, 8443],
                "credential": {"header_name": "X-Key", "secret_name": "KEY_A"}
            }
        ]
    });
    assert!(matches!(
        fixture.compile(seat(union_shadowed)),
        Err(CompileError::EgressCredential {
            site,
            source: EgressProxyError::ShadowedCredential { first: 0, second: 2 },
        }) if site == "work"
    ));
}
