//! Design D5.3's admission of a typed sandbox class across a model chain:
//! `admit_local_sandbox` judges the links in ascending order and refuses at
//! the first that fails, so a chain whose every link fails names link 1.

use super::*;

#[test]
fn a_chain_whose_every_link_fails_admission_names_its_first_link() {
    let fixture = AgentFixture::new();
    let mut adapter = codex();
    adapter["models"]["sol"] = json!("gpt-6-sol");
    fixture.write("adapters/codex.json", adapter);
    // Both links dispatch codex, whose boxed fragment expresses read-only:
    // each fails the same exact-match check.
    fixture.write(
        "agents/boxed.json",
        boxed_agent(&["astra", "sol"], json!({"sandbox": "workspace-write"})),
    );
    let mut config = fixture.config();
    config["seats"]["work"] = json!({"results": ["complete"], "agent": "boxed"});
    assert_eq!(
        outcome(fixture.compile(config)),
        "bundle: seat 'work' link 1 requests 'tools.sandbox' 'workspace-write', but the \
         `hands.workspace` fragment the engine selects for provider 'codex' under the \
         `namespace` boundary expresses 'read-only'; a fragment is neither called narrower nor \
         clamped, the typed class must match it exactly — refused (design D5.3)"
    );
}

#[test]
fn egress_pins_only_the_canonical_digest_for_inline_and_agent_hands() {
    let fixture = AgentFixture::new();
    fixture.write("adapters/codex.json", codex());
    let mut agent = boxed_agent(&["astra"], json!({"sandbox":"read-only"}));
    let mut config = sandbox_seat(&fixture, None);
    config["seats"]["review"]["driver"]["command"] = codex_inline(&[]);
    config["seats"]["review"]["hands"] = json!("workspace");
    fixture.write("agents/boxed.json", agent.clone());
    std::fs::create_dir(fixture.bundle().join("@egress")).unwrap();
    fixture.write("bundle/@egress/work", json!("real file"));
    let before = fixture.compile(config.clone()).unwrap();
    assert!(before.manifest["files"]["@egress/work"].is_string());
    assert_eq!(before.manifest["files"].get("./@egress/work"), None);
    let policy = json!({"rules":[{"host":"svc.example.test","ports":[8443,443]}]});
    let hands = json!({"kind":"workspace","egress":policy});
    agent["hands"] = hands.clone();
    fixture.write("agents/boxed.json", agent);
    config["seats"]["review"]["hands"] = hands;
    let after = fixture.compile(config.clone()).unwrap();
    let spec = &after.hands["work"];
    assert_eq!(HandsSpec::parse(&spec.to_value()).unwrap(), *spec);
    assert_eq!(after.hands["review"], *spec);
    let pin = brokkr_core::canonical::sha256_hex(&json!({
        "rules":[{"host":"svc.example.test","ports":[443,8443]}]
    }));
    for site in ["work", "review"] {
        assert_eq!(after.manifest["files"][format!("./@egress/{site}")], pin);
        use brokkr_core::replay::{read_worktree_reach, ReachGap, WorktreeReach};
        assert_eq!(
            read_worktree_reach(Some(&after.manifest), site),
            WorktreeReach::BeyondWorktree(ReachGap::NetworkOn)
        );
    }
    assert_eq!(
        after.manifest["files"]["@egress/work"],
        before.manifest["files"]["@egress/work"]
    );
    assert_eq!(layer_drift(&after, &after.dir), None);
    assert_eq!(before.manifest["hands"], after.manifest["hands"]);
    assert_ne!(before.manifest_digest(), after.manifest_digest());
    let schema = workspace_root().join("contracts/run-manifest.v15.schema.json");
    let schema: Value = serde_json::from_slice(&std::fs::read(schema).unwrap()).unwrap();
    assert!(jsonschema::draft7::new(&schema)
        .unwrap()
        .is_valid(&after.manifest));
    let mut invalid = after.hands.clone();
    let review = invalid.get_mut("review").unwrap();
    review.egress.as_mut().unwrap().rules[0].host = "*.test".into();
    let cause = assemble::pin_hands(&mut json!({}), &invalid, Boundary::Namespace).unwrap_err();
    assert!(matches!(cause, CompileError::Invalid(_)));
    assert_eq!(
        cause.to_string(),
        "bundle: egress rule host must not contain wildcards"
    );
    let mut unsafe_name = config.clone();
    unsafe_name["seats"]["review"]["hands"]["egress"]["rules"][0]["credential"] =
        json!({"header_name":"X-Key","secret_name":"PATH"});
    assert_eq!(
        outcome(fixture.compile(unsafe_name)),
        format!(
            "bundle: {}",
            brokkr_hands::secret::validate_name("PATH").unwrap_err()
        )
    );
    assert_eq!(
        outcome(fixture.compile_under(config, Boundary::Container)),
        "bundle: seat 'review' hands.egress requires the namespace boundary"
    );
}
