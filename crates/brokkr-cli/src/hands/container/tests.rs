use super::*;

#[test]
fn container_args_validate_for_boundary_refuses_container_only_flags_in_namespace() {
    let default_ns = ContainerArgs::default();
    assert!(default_ns.validate_for_boundary().unwrap().is_empty());

    let with_env = ContainerArgs {
        allow_env: Some("HTTPS_PROXY".to_string()),
        ..ContainerArgs::default()
    };
    assert!(with_env
        .validate_for_boundary()
        .unwrap_err()
        .to_string()
        .contains("--allow-env"));

    for bad in [
        ContainerArgs {
            attest_host: true,
            ..ContainerArgs::default()
        },
        ContainerArgs {
            allow_unisolated_binds: true,
            ..ContainerArgs::default()
        },
        ContainerArgs {
            isolation: ContainerIsolationArgs {
                network_isolated: true,
                allow_shared_store: false,
            },
            ..ContainerArgs::default()
        },
        ContainerArgs {
            isolation: ContainerIsolationArgs {
                network_isolated: false,
                allow_shared_store: true,
            },
            ..ContainerArgs::default()
        },
    ] {
        assert!(bad
            .validate_for_boundary()
            .unwrap_err()
            .to_string()
            .contains("container attestation flags"));
    }

    let ct_empty = ContainerArgs {
        boundary: HandsBoundary::Container,
        ..ContainerArgs::default()
    };
    assert!(ct_empty.validate_for_boundary().unwrap().is_empty());

    let ct_ok = ContainerArgs {
        boundary: HandsBoundary::Container,
        allow_env: Some("HTTPS_PROXY,CODEX_HOME".to_string()),
        attest_host: true,
        allow_unisolated_binds: true,
        isolation: ContainerIsolationArgs {
            network_isolated: true,
            allow_shared_store: true,
        },
        ..ContainerArgs::default()
    };
    let parsed = ct_ok.validate_for_boundary().unwrap();
    assert_eq!(parsed.proxy, vec!["HTTPS_PROXY"]);
    assert_eq!(parsed.harness_homes, vec!["CODEX_HOME"]);
    let policy = ct_ok.policy();
    assert!(policy.attest_outer_container);
    assert!(policy.allow_unisolated_binds);
    assert!(policy.network.is_isolated());
    assert!(policy.allow_shared_store_reach);

    let ct_bad = ContainerArgs {
        boundary: HandsBoundary::Container,
        allow_env: Some("GH_TOKEN".to_string()),
        ..ContainerArgs::default()
    };
    assert!(ct_bad
        .validate_for_boundary()
        .unwrap_err()
        .to_string()
        .contains("GH_TOKEN"));
}

#[test]
fn session_dir_creates_under_scratch_or_temp_and_fails_on_non_directory_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let scratch = dir.path().join("nested/sessions");
    let made = session_dir("test-ct-", Some(&scratch)).unwrap();
    assert!(made.path().starts_with(&scratch));

    let temp_made = session_dir("test-ct-", None).unwrap();
    assert!(temp_made.path().is_dir());

    let blocker = dir.path().join("regular-file");
    std::fs::write(&blocker, "not a dir").unwrap();
    let err = session_dir("test-ct-", Some(&blocker)).unwrap_err();
    assert!(err.to_string().contains("hands container scratch"), "{err}");
}
