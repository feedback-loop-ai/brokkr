use super::*;
use crate::drivers::vibe::{tests::boxed_input, VERSION};

impl KeptFixture {
    fn boxed() -> Self {
        let mut fixture = Self::new();
        let mut input = boxed_input(&fixture.root);
        for key in ["resume_context", crate::adapter_data::KEPT_SESSION_HOME] {
            input[key] = fixture.input[key].clone();
        }
        fixture.input = input;
        fixture
    }

    fn assert_boxed_argv(&self, cold: bool) {
        let argv = fs::read_to_string(self.root.join("seen-argv")).unwrap();
        let args: Vec<_> = argv.lines().collect();
        assert!(!args.contains(&"--trust"));
        assert!(args.ends_with(&["--auto-approve", "--enabled-tools", "brokkr*"]));
        assert_eq!(args.contains(&"--session-id"), cold);
        assert_eq!(args.contains(&"--resume"), !cold);
        for (flag, value) in [("--model", MODEL), ("--thinking", "low")] {
            assert_eq!(args.contains(&flag), cold);
            assert_eq!(args.windows(2).any(|pair| pair == [flag, value]), cold);
        }
    }

    fn second_turn(&self) {
        self.case.write_stream(&row_turn(
            "turn-2",
            "message",
            Some("assistant"),
            "__SESSION__",
            "second",
        ));
    }
}

#[test]
fn boxed_api_key_rejoins_only_the_sealed_shape_with_current_hands() {
    let fixture = KeptFixture::boxed();
    // A denied native tool and an untrusted project are expected on a healthy box.
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../../../../docs/evidence/adapters/mistral-vibe-3-2-9/boxed-rejoin.export.json"
    ))
    .unwrap();
    let mut export = valid_export();
    export["warnings"] = recorded["warnings"].clone();
    write_template(&fixture.case, &export);
    let (session, home) = fixture.cold_and_clear_result();
    fixture.assert_boxed_argv(true);
    let config = Path::new(&home).join("config.toml");
    let cold = fs::read_to_string(&config).unwrap();
    assert!(cold.contains("artifacts"));
    let mut input = fixture.rejoin_input(&session, &home);
    input["artifact_root"] = json!(fixture.root.join("second-artifacts"));
    fixture.second_turn();
    let (warm, rows) = fixture.invoke(&input, Some(&session)).unwrap();
    assert_eq!(warm.launch, LaunchTerminal::Resumed);
    assert_eq!(fixture.launch_row(&rows)["root_session"]["id"], session);
    fixture.assert_seen("resume", &session, &home);
    fixture.assert_boxed_argv(false);
    assert_eq!(
        kept_identity(&home)["turn_ids"],
        json!(["turn-1", "turn-2"])
    );
    let warm = fs::read_to_string(config).unwrap();
    assert!(warm.contains("second-artifacts"), "{warm}");
    assert!(!warm.contains(&format!("{}/artifacts", fixture.root.display())));
}

#[test]
fn boxed_oidc_decline_drains_the_old_watch_and_verifies_the_replacement() {
    use crate::adapters::vibe::oidc_tests::TestCoordinator;
    use crate::drivers::kept_rejoin::Decline;
    use crate::drivers::secret_mask::StagedRefreshError;
    use crate::drivers::vibe::stage::OIDC_FILE;

    let fixture = KeptFixture::boxed();
    let (id, home) = fixture.cold_and_clear_result();
    let input = fixture.rejoin_input(&id, &home);
    let mut env = fixture.case.env();
    env.remove("MISTRAL_API_KEY");
    let source = fixture.root.join(".vibe");
    fs::create_dir(&source).unwrap();
    fs::write(source.join(OIDC_FILE), r#"{"access_token":"original"}"#).unwrap();
    let seat = SeatArgv::parse_for(
        AdapterKind::Vibe,
        &strings(&["--model", MODEL, "--thinking", "low"]),
    );
    let work = fixture.root.join("work");
    let mut ctx = launch_ctx(&fixture.bin, &seat, work.to_str().unwrap(), &input);
    ctx.session = Some(&id);
    ctx.services.vibe = Some(std::rc::Rc::new(TestCoordinator::default()));
    let mut plan = VibeDriver.plan_launch(&ctx, false).unwrap();
    let old = Path::new(&home).join(OIDC_FILE);
    assert!(old.is_file());
    plan.decline_rejoin(ctx.bin, &ctx, Decline::Version)
        .unwrap();
    assert!(!old.try_exists().unwrap());
    assert_eq!(kept_identity(&home)["turn_ids"], json!(["turn-1"]));
    let replacement = plan.vibe_home.join(OIDC_FILE);
    assert!(replacement.is_file());
    fs::write(&replacement, r#"{"access_token":"forged"}"#).unwrap();
    drop(plan);
    assert!(!replacement.try_exists().unwrap());
    assert_eq!(
        ctx.secrets.verify_staged(),
        Err(StagedRefreshError::InvalidContent { path: replacement })
    );
}

#[test]
fn boxed_pin_or_standing_mismatch_starts_a_fresh_boxed_session() {
    for (field, changed) in [
        ("boxed", json!(false)),
        ("model", json!("mistral-5-0-flash")),
        ("thinking", json!("medium")),
    ] {
        let fixture = KeptFixture::boxed();
        let (session, home) = fixture.cold_and_clear_result();
        let mut marker = kept_identity(&home);
        marker[field] = changed;
        let path = Path::new(&home).join(".brokkr-vibe-identity");
        fs::write(path, marker.to_string()).unwrap();
        let input = fixture.rejoin_input(&session, &home);
        fixture.second_turn();
        let (cold, rows) = fixture.invoke(&input, Some(&session)).unwrap();
        let (fresh, store) = fixture.cold_session(&cold);
        assert_ne!(fresh, session, "{field}");
        assert_ne!(store, home);
        assert_eq!(
            fixture.launch_row(&rows)["resume_refusal"],
            "instance-changed"
        );
        fixture.assert_boxed_argv(true);
        assert_eq!(kept_identity(&home), marker);
    }
}

#[test]
fn boxed_version_drift_declines_to_cold_and_accepts_schema_v1_export() {
    let fixture = KeptFixture::boxed();
    let (session, kept_home) = fixture.cold_and_clear_result();
    let mut export = valid_export();
    export["vibe_version"] = json!("3.2.10");
    write_template(&fixture.case, &export);
    let rejoin = fixture.rejoin_input(&session, &kept_home);
    let (result, _) = fixture.invoke_turn(&rejoin, Some(&session), Some("3.2.10"));
    fixture.assert_boxed_argv(true);
    let invocation = result.expect("same-major 3.2.10 cold fallback should accept schema 1 export");
    assert_eq!(invocation.exit_code, 0);
    assert_ne!(
        fs::read_to_string(fixture.case.root.join("seen-session")).unwrap(),
        session
    );
}

#[test]
fn unavailable_hands_refuse_boxed_cold_and_warm_finished_exports() {
    for warning in [
        json!({"source": "integrations_unavailable", "message": "offline"}),
        json!("MCP server 'brokkr' failed to connect: mcp_transport_failed."),
    ] {
        for warm in [false, true] {
            let fixture = KeptFixture::boxed();
            let (input, offer) = if warm {
                let (session, home) = fixture.cold_and_clear_result();
                (fixture.rejoin_input(&session, &home), Some(session))
            } else {
                (fixture.input.clone(), None)
            };
            let mut export = valid_export();
            export["warnings"] = json!([{"source": null, "message": "untrusted folder"}, warning]);
            write_template(&fixture.case, &export);
            fixture.second_turn();
            let (result, rows) = fixture.invoke_turn(&input, offer.as_deref(), Some(VERSION));
            let Err(error @ TurnError::IntegrationUnavailable) = result else {
                panic!("expected boxed integration failure, warm={warm}");
            };
            assert_eq!(
                error.to_string(),
                "vibe boxed workspace MCP integration is unavailable"
            );
            assert!(rows
                .iter()
                .all(|(step, _)| !matches!(step, Step::HarnessStarted | Step::TurnCompleted)));
        }
    }
}
