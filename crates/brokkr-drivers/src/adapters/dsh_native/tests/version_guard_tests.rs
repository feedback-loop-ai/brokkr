use super::*;

#[test]
fn native_dsh_resume_refuses_another_major_after_one_version_child() {
    use crate::adapter_data::AdapterKind;
    use crate::drivers::tests::helpers::{invoke_kind, launch_ctx};
    use crate::drivers::{DriverError, LaunchContext, SeatArgv};

    let world = NativeWorld::new();
    let (home, _) = world.plant("major", &[(26, 100, 10, 0)]);
    let probes = world.dir.path().join("version-probes");
    let session = world.dir.path().join("session-spawned");
    let shim = executable(
        world.dir.path(),
        "dsh-major",
        &format!(
            "#!/bin/sh\nif [ \"$1\" = --version ]; then echo probe >> '{}'; echo '{}'; exit 0; fi\ntouch '{}'\n",
            probes.display(), RELEASE, session.display(),
        ),
    );
    let extra = model_pin();
    let mut input = dsh_sealed_input(warm_input(&world.workdir, WORK, &home), &extra, false);
    input[SERVING_INPUTS]["isolation"]["measured_versions"] = json!(["1.0.0"]);
    let seat = SeatArgv::parse_for(AdapterKind::Dsh, &extra);
    let ctx = LaunchContext {
        session: Some(SESSION),
        ..launch_ctx(
            shim.to_str().unwrap(),
            &seat,
            world.workdir.to_str().unwrap(),
            &input,
        )
    };
    let refusal = invoke_kind(AdapterKind::Dsh, &ctx, false)
        .err()
        .expect("another major must refuse warm resume");
    assert!(matches!(
        refusal,
        DriverError::IncompatibleHarnessVersion {
            harness: "dsh", ref observed, ref measured
        } if observed == RELEASE && measured == "1.0.0"
    ));
    assert_eq!(std::fs::read_to_string(probes).unwrap(), "probe\n");
    assert!(!session.exists());
}
