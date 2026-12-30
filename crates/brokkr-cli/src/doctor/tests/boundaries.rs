use super::*;

/// Decision 0046 ruling 1 makes the boundary the REALM's own, so one map
/// may stand `app` behind a namespace and `docs` in the open. Each
/// dialect line must be answered on the surface ITS realm's gate will run
/// on: doctor judging every realm by the boundary of whichever realm
/// holds the current directory is issue #218's defect moved from the
/// host/box axis to the realm axis — a box built for a realm whose
/// dialect gate is refused at compile, or the host read for a realm that
/// will run boxed.
#[test]
fn each_realm_is_probed_under_its_own_boundary() {
    let dir = tempfile::tempdir().unwrap();
    dialect_realm(dir.path(), "app");
    dialect_realm(dir.path(), "docs");
    let world = world_of(
        dir.path(),
        vec![
            realm_json("app", true, Some(Boundary::Namespace)),
            realm_json("docs", true, Some(Boundary::Open)),
        ],
    );
    let report = dialects(&world, openspec_present, box_openspec);
    let rendered = report.render();
    assert!(
        rendered.contains(
            "ok       dialect app: openspec · tool 'openspec' OpenSpec 1.12.0 · \
             pinned 1.12.0 · probed inside the box"
        ),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "ok       dialect docs: openspec · tool 'openspec' OpenSpec 1.12.0 · \
             pinned 1.12.0 · probed on the host PATH (boundary `open` builds no box \
             of Brokkr's)"
        ),
        "{rendered}"
    );
    assert!(report.healthy, "{rendered}");
}

#[test]
fn doctor_refuses_microvm_dialects_without_a_local_probe() {
    let dir = tempfile::tempdir().unwrap();
    dialect_realm(dir.path(), "app");
    let world = dialect_world_under(dir.path(), Boundary::MicroVm);
    let report = dialects(&world, unexpected_probe, unexpected_box);
    assert!(!report.healthy);
    assert_eq!(
        report.lines[0],
        "MISSING  dialect app: openspec · microvm does not support dialect gates"
    );
}

#[test]
fn doctor_marks_microvm_hands_missing_when_no_executor_is_bound() {
    let dir = tempfile::tempdir().unwrap();
    let agents = dir.path().join("agents");
    let adapters = dir.path().join("adapters");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::create_dir_all(&adapters).unwrap();
    let report = doctor_in(
        None,
        &dir.path().join("forge.db"),
        &agents,
        &adapters,
        &dir.path().join("secrets.env"),
        always_present,
        never_ambient,
        Boundary::MicroVm,
        None,
        no_composite,
    );
    let rendered = report.render();
    assert!(!report.healthy, "{rendered}");
    assert!(
        rendered.contains("MISSING  hands: ") && rendered.contains("launch refused"),
        "{rendered}"
    );
}
