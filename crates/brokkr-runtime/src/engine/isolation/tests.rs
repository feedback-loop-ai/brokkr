use std::path::PathBuf;

use super::*;
use brokkr_hands::hands::{ContainerProfile, EnvAllowlist, HandsSpec, Sealed};
use brokkr_protocol::native_controls::{
    Origin, SealedBoundary, SealedBroker, SealedDialect, SealedIsolation, SealedServing, Segment,
    Transport,
};

#[test]
fn container_serve_options_stay_identical_across_boxed_and_brokered_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path();
    let artifacts = dir.path().join(".forge/artifacts");
    let exe = Executable(Some(PathBuf::from("/bin/brokkr")));
    let spec = HandsSpec::default();
    let worktree = brokkr_protocol::hands_data::Source::new(workdir.to_path_buf(), None);
    let reach = Sealed::new(workdir.to_path_buf(), worktree, None, Vec::new(), None);
    let container = crate::container::ContainerState {
        profile: ContainerProfile {
            env_allowlist: EnvAllowlist::parse_csv("HTTPS_PROXY,CODEX_HOME").unwrap(),
            workspace_scratch: Some(true),
            attest_outer_container: Some(true),
            allow_unisolated_binds: None,
            network_isolated: Some(true),
            allow_shared_store_reach: None,
        },
    };
    let sealed_ct = container
        .sealed_container(Boundary::Container, workdir)
        .expect("container options");
    let options =
        crate::container::ContainerState::serve_options(Boundary::Container, Some(&sealed_ct));
    let fragment = vec![
        "--strict-mcp-config".to_string(),
        "--mcp-config".to_string(),
        "{hands_mcp_json}".to_string(),
        "--allowedTools".to_string(),
        "mcp__brokkr__workspace".to_string(),
    ];
    let transport = Transport {
        brokkr: exe.or_empty(),
        workdir,
        artifacts: &artifacts,
        sealed: &reach,
        spec: &spec,
    };
    let initial = transport
        .expand_beside_with(&fragment, &[], options)
        .expect("initial expansion");
    let mut spawn = SiteSpawn {
        argv: initial.clone(),
        segments: vec![Segment {
            origin: Origin::Hands,
            argv: initial,
        }],
        env: brokkr_protocol::process::SpawnEnv::Inherit,
        refusal: None,
        class: Some(SeatClass::Work),
        record: None,
        serving: None,
        rewalk: None,
        charter: None,
        egress_reach: None,
        egress_site_count: None,
    };
    let serving = SealedServing {
        dialect: SealedDialect {
            permissions: None,
            sandbox: Vec::new(),
            hands: fragment,
            boundary: Vec::new(),
            stands: Some(SealedBoundary::Container),
        },
        pins: Vec::new(),
        spec: Some(spec),
        isolation: SealedIsolation::default(),
    };
    let brokers = vec![SealedBroker {
        capability: "gh-pr-view".into(),
        plan: "/plan.json".into(),
        plan_digest: "a".repeat(64),
        removals: Vec::new(),
    }];
    beside(
        &mut spawn,
        &serving,
        (&exe, workdir, &artifacts, Some(&reach)),
        &brokers,
        &container,
    )
    .expect("isolation::beside must preserve container --allow-env and --scratch-root");
    let joined = spawn.argv.join(" ");
    assert!(joined.contains("--boundary"), "{joined}");
    assert!(joined.contains("--allow-env"), "{joined}");
    assert!(joined.contains("CODEX_HOME,HTTPS_PROXY"), "{joined}");
    assert!(joined.contains("--scratch-root"), "{joined}");
    assert!(joined.contains("--attest-host"), "{joined}");
    assert!(joined.contains("cap-gh-pr-view"), "{joined}");
}
