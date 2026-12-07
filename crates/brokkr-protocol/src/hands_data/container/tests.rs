use std::path::Path;

use super::*;

#[test]
fn hands_boundary_parses_closed_vocabulary() {
    assert_eq!(HandsBoundary::default(), HandsBoundary::Namespace);
    assert_eq!(
        "namespace".parse::<HandsBoundary>(),
        Ok(HandsBoundary::Namespace)
    );
    assert_eq!(
        "container".parse::<HandsBoundary>(),
        Ok(HandsBoundary::Container)
    );
    assert_eq!(HandsBoundary::Namespace.to_string(), "namespace");
    assert_eq!(HandsBoundary::Container.to_string(), "container");
    assert_eq!(
        "open".parse::<HandsBoundary>(),
        Err(HandsBoundaryError("open".to_string()))
    );
}

#[test]
fn container_profile_defaults_to_empty_allowlist_and_workspace_scratch_off() {
    let profile = ContainerProfile::parse("container.json", "{}").unwrap();
    assert!(profile.env_allowlist.is_empty());
    assert!(!profile.workspace_scratch());
    assert_eq!(profile.env_allowlist.all_names(), Vec::<String>::new());
}

#[test]
fn container_profile_admits_bounded_proxy_and_harness_homes() {
    let text = r#"{
        "env_allowlist": {
            "proxy": ["HTTPS_PROXY", "HTTP_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy"],
            "harness_homes": ["CODEX_HOME", "CLAUDE_CONFIG_DIR"]
        },
        "workspace_scratch": true
    }"#;
    let profile = ContainerProfile::parse("container.json", text).unwrap();
    assert!(profile.workspace_scratch());
    assert_eq!(
        profile.env_allowlist.to_csv(),
        "CLAUDE_CONFIG_DIR,CODEX_HOME,HTTPS_PROXY,HTTP_PROXY,NO_PROXY,http_proxy,https_proxy,no_proxy"
    );
}

#[test]
fn container_profile_refuses_unknown_fields_and_disallowed_env_names() {
    let unknown = ContainerProfile::parse("c.json", r#"{"unknown": true}"#).unwrap_err();
    assert!(matches!(unknown, ContainerProfileError::Malformed { .. }));

    for forbidden in [
        "GH_TOKEN",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "BROKKR_CODEX_BIN",
        "PATH",
        "BASH_ENV",
        "NODE_OPTIONS",
        "CODEX_HOME",
    ] {
        let json = format!(r#"{{"env_allowlist":{{"proxy":["{forbidden}"]}}}}"#);
        let err = ContainerProfile::parse("c.json", &json).unwrap_err();
        assert_eq!(
            err,
            ContainerProfileError::DisallowedProxyVar {
                name: forbidden.to_string()
            }
        );
    }

    for forbidden in [
        "GH_TOKEN",
        "HTTP_PROXY",
        "LD_PRELOAD",
        "HOME",
        "SSH_AUTH_SOCK",
    ] {
        let json = format!(r#"{{"env_allowlist":{{"harness_homes":["{forbidden}"]}}}}"#);
        let err = ContainerProfile::parse("c.json", &json).unwrap_err();
        assert_eq!(
            err,
            ContainerProfileError::DisallowedHarnessHomeVar {
                name: forbidden.to_string()
            }
        );
    }
}

#[test]
fn container_profile_refuses_duplicate_entries_and_duplicate_json_keys() {
    let dup = ContainerProfile::parse(
        "c.json",
        r#"{"env_allowlist":{"proxy":["HTTP_PROXY","HTTP_PROXY"]}}"#,
    )
    .unwrap_err();
    assert_eq!(
        dup,
        ContainerProfileError::DuplicateVar {
            name: "HTTP_PROXY".to_string()
        }
    );
    let dup_home = ContainerProfile::parse(
        "c.json",
        r#"{"env_allowlist":{"harness_homes":["CODEX_HOME","CODEX_HOME"]}}"#,
    )
    .unwrap_err();
    assert_eq!(
        dup_home,
        ContainerProfileError::DuplicateVar {
            name: "CODEX_HOME".to_string()
        }
    );

    let dup_key = ContainerProfile::parse(
        "c.json",
        r#"{"workspace_scratch":false,"workspace_scratch":true}"#,
    )
    .unwrap_err();
    assert!(matches!(dup_key, ContainerProfileError::Malformed { .. }));
}

#[test]
fn env_allowlist_csv_roundtrips_and_refuses_disallowed_or_duplicates() {
    let parsed = EnvAllowlist::parse_csv("HTTPS_PROXY,CODEX_HOME,no_proxy").unwrap();
    assert_eq!(parsed.proxy, vec!["HTTPS_PROXY", "no_proxy"]);
    assert_eq!(parsed.harness_homes, vec!["CODEX_HOME"]);
    assert_eq!(parsed.to_csv(), "CODEX_HOME,HTTPS_PROXY,no_proxy");

    assert_eq!(
        EnvAllowlist::parse_csv("GH_TOKEN"),
        Err(ContainerProfileError::DisallowedEnvName {
            name: "GH_TOKEN".to_string()
        })
    );
    assert_eq!(
        EnvAllowlist::parse_csv("HTTP_PROXY,HTTP_PROXY"),
        Err(ContainerProfileError::DuplicateVar {
            name: "HTTP_PROXY".to_string()
        })
    );
    assert_eq!(
        EnvAllowlist::parse_csv("HTTP_PROXY,"),
        Err(ContainerProfileError::DisallowedEnvName {
            name: String::new()
        })
    );
}

#[test]
fn container_profile_merge_unions_allowlists_and_lets_realm_override_scratch() {
    let host = ContainerProfile::parse(
        "host.json",
        r#"{"env_allowlist":{"proxy":["HTTPS_PROXY"]},"workspace_scratch":true}"#,
    )
    .unwrap();
    let realm = ContainerProfile::parse(
        "realm.json",
        r#"{"env_allowlist":{"harness_homes":["CODEX_HOME"]},"workspace_scratch":false}"#,
    )
    .unwrap();
    let merged = host.merge(&realm);
    assert_eq!(merged.env_allowlist.proxy, vec!["HTTPS_PROXY"]);
    assert_eq!(merged.env_allowlist.harness_homes, vec!["CODEX_HOME"]);
    assert!(!merged.workspace_scratch());

    let realm_unspecified = ContainerProfile::default();
    assert!(host.merge(&realm_unspecified).workspace_scratch());
}

#[test]
fn value_validators_reject_control_characters_and_relative_or_traversing_homes() {
    assert!(is_valid_proxy_value("http://proxy.internal:8080"));
    assert!(is_valid_proxy_value("localhost,127.0.0.1,.internal"));
    assert!(!is_valid_proxy_value(""));
    assert!(!is_valid_proxy_value("http://proxy\nX-Injected: 1"));
    assert!(!is_valid_proxy_value("http://proxy\r\n"));
    assert!(!is_valid_proxy_value("http://proxy\0"));

    assert!(is_valid_harness_home_value("/home/runner/.codex"));
    assert!(!is_valid_harness_home_value(""));
    assert!(!is_valid_harness_home_value("relative/codex"));
    assert!(!is_valid_harness_home_value("/home/runner/../etc"));
    assert!(!is_valid_harness_home_value("/home/runner/.codex\n"));

    let opts = ServeOptions {
        boundary: HandsBoundary::Container,
        scratch_root: Some(Path::new("/work/.brokkr/work/sessions")),
        ..ServeOptions::default()
    };
    assert_eq!(opts.boundary, HandsBoundary::Container);
}

#[test]
fn container_profile_attestations_and_sealed_serve_options_round_trip() {
    let host = ContainerProfile::parse(
        "host.json",
        r#"{"attest_outer_container":true,"allow_unisolated_binds":false,"network_isolated":false,"allow_shared_store_reach":true}"#,
    )
    .unwrap();
    let realm = ContainerProfile::parse(
        "realm.json",
        r#"{"env_allowlist":{"proxy":["HTTPS_PROXY"]},"allow_unisolated_binds":true,"network_isolated":true}"#,
    )
    .unwrap();
    let merged = host.merge(&realm);
    assert!(merged.attest_outer_container());
    assert!(merged.allow_unisolated_binds());
    assert!(merged.network_isolated());
    assert!(merged.allow_shared_store_reach());

    let default_sealed = ContainerProfile::default().sealed_serve(None);
    assert_eq!(
        serde_json::to_string(&default_sealed).unwrap(),
        r#"{"allow_env":{"proxy":[],"harness_homes":[]}}"#
    );
    assert!(!default_sealed.network.is_isolated());

    let sealed = merged.sealed_serve(Some(PathBuf::from("/work/.brokkr/work/sessions")));
    sealed.validate().unwrap();
    assert!(sealed.network.is_isolated());
    let wire = serde_json::to_string(&sealed).unwrap();
    let decoded: SealedContainer = serde_json::from_str(&wire).unwrap();
    assert_eq!(decoded, sealed);

    let ns = ServeOptions::for_container(HandsBoundary::Namespace, Some(&sealed));
    assert!(ns.cli_args().is_empty());
    assert!(ns.matches_tail(&[]));
    assert!(!ns.matches_tail(&["--boundary", "container"]));

    let bare = ServeOptions::for_container(HandsBoundary::Container, None);
    assert_eq!(bare.cli_args(), vec!["--boundary", "container"]);

    let opts = ServeOptions::for_container(HandsBoundary::Container, Some(&sealed));
    let expected = vec![
        "--boundary",
        "container",
        "--allow-env",
        "HTTPS_PROXY",
        "--scratch-root",
        "/work/.brokkr/work/sessions",
        "--attest-host",
        "--allow-unisolated-binds",
        "--network-isolated",
        "--allow-shared-store",
    ];
    assert_eq!(opts.cli_args(), expected);
    assert!(opts.matches_tail(&expected));
    assert!(!opts.matches_tail(&["--boundary", "container"]));
}
