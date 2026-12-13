//! Non-Linux gate ordering and symlink-aliased DSH home proofs (#1659).

use serde_json::{json, Value};

use crate::adapter_data::DshRejoinStanding;
use crate::adapters::mcp::DshIsolation;
use crate::adapters::resume_gate::ResumeGate;
use crate::adapters::tests::{
    dsh_enabled_input, dsh_version_shim, enabled_input, plant_dsh_session, synthetic_dsh_composite,
};
use crate::adapters::{dsh_launch_with_gate, dsh_session_file};
use crate::drivers::dsh::DSH_SHAPE;
use crate::env_guard::EnvGuard;

use super::{owned_dsh_root, pre_version_gate};

/// On macOS, a closed adapter gate (`unmeasured`, `no-identity`) keeps its
/// adapter refusal token, and an operator-home launch without a declared
/// `wrapper_digest` declines as `unverified-harness` before probing — matching
/// Linux — while `DshIsolation::Engine` native resume still declines as
/// `restrictions-unavailable`.
#[cfg(unix)]
#[test]
fn non_linux_preserves_closed_gate_and_operator_unverified_refusals() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    env.set("DSH_HOME", dir.path());
    let workdir = dir.path().to_str().unwrap();
    let shim = dsh_version_shim(dir.path(), "dsh-mac-order", "0.1.5-rc.1");
    let shim_text = shim.to_string_lossy().into_owned();
    let mac_gate =
        |input: &Value, isolation, hands| pre_version_gate(input, isolation, hands, "macos");

    let unmeasured = json!({
        "workdir": dir.path(),
        "boundary": "not applicable",
        "hands": "none",
        "resume_context": {"assessment": {DSH_SHAPE: {"status": "unmeasured"}}},
    });
    let (standing, gate) = mac_gate(&unmeasured, DshIsolation::Operator, false);
    assert_eq!(standing, Some(DshRejoinStanding::HeadlessWork));
    assert!(matches!(gate, ResumeGate::Disabled("unsupported-resume")));

    let no_digest = enabled_input(DSH_SHAPE, "0.1.5-rc.1", dir.path());
    let launch = dsh_launch_with_gate(
        &shim_text,
        &[],
        workdir,
        Some("session-1"),
        &no_digest,
        |_| panic!("operator home without wrapper_digest must not compute composite"),
        mac_gate,
    )
    .unwrap();
    assert_eq!(launch.refusal, Some("unverified-harness"));
    assert!(launch.stream_mode.is_none());
    assert!(launch.rejoining.is_none());
}

/// Under a symlinked temporary root (reproducing macOS `/var` -> `/private/var`),
/// `owned_dsh_root` and warm planning resolve the canonical root and keep the
/// relative locator unchanged.
#[cfg(unix)]
#[test]
fn symlinked_dsh_home_resolves_canonical_root_in_owned_root_and_warm_plan() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let real_home = dir.path().join("real-home");
    let link_home = dir.path().join("link-home");
    std::fs::create_dir(&real_home).unwrap();
    std::os::unix::fs::symlink(&real_home, &link_home).unwrap();
    env.set("DSH_HOME", &link_home);

    let locator = "sessions/brokkr/seat";
    plant_dsh_session(&link_home, locator, "--w--", "session-1", 12);
    let expected_root = std::fs::canonicalize(link_home.join(locator)).unwrap();

    let offered = json!({
        "resume_context": {"owned_target": {
            "provider_id": "session-1",
            "persistence_locator": locator,
            "persistence_home": link_home.to_str().unwrap(),
        }}
    });
    let (rejoined, boundary) = owned_dsh_root(&link_home, &offered, "session-1", &dsh_session_file)
        .expect("symlinked home resolves its own retained root");
    assert_eq!(rejoined, expected_root);
    assert_eq!(boundary, 12);

    let digest = "b".repeat(64);
    let shim = dsh_version_shim(&real_home, "dsh-symlink", "0.1.5-rc.1");
    let mut input = dsh_enabled_input("0.1.5-rc.1", &digest, &link_home);
    input["resume_context"]["originating_harness_version"] = json!("0.1.5-rc.1");
    input["resume_context"]["originating_wrapper_digest"] = json!(digest);
    input["resume_context"]["owned_target"] = offered["resume_context"]["owned_target"].clone();
    let launch = dsh_launch_with_gate(
        shim.to_str().unwrap(),
        &[],
        link_home.to_str().unwrap(),
        Some("session-1"),
        &input,
        |_| Ok(synthetic_dsh_composite(&digest)),
        |input, isolation, hands| pre_version_gate(input, isolation, hands, "linux"),
    )
    .unwrap();
    assert_eq!(launch.root, expected_root);
    assert_eq!(launch.locator, locator);
}
