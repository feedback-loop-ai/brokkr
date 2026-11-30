//! #1239: a real workspace box starts with its soft open-file limit raised
//! to the stated bound, within the hard limit, whatever lower soft limit
//! its engine inherited; the engine's own limit is left as it was.

use rustix::process::{getrlimit, setrlimit, Resource};

use super::*;

/// The part marker of the open-file role: its presence plays the part, its
/// value names the file the role records what it saw in.
const OPEN_FILES_RECORD: &str = "BROKKR_HANDS_TEST_OPEN_FILES_RECORD";

/// The part this test binary plays when the open-file proof re-executes
/// it: it lowers its own soft open-file limit to 1024 (never above its
/// hard limit), runs `ulimit -Sn` in a real box, and records what the box
/// printed, then its own soft limit and its hard limit after the box,
/// `None` being infinite. Run on its own, it plays none.
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn open_files_role() {
    let Some(record) = std::env::var_os(OPEN_FILES_RECORD) else {
        return;
    };
    let mut limit = getrlimit(Resource::Nofile);
    limit.current = Some(limit.maximum.map_or(1024, |hard| hard.min(1024)));
    setrlimit(Resource::Nofile, limit).unwrap();
    let Some(ran) = super::tmpdir::ran_in(None, "sh -c 'ulimit -Sn'") else {
        return;
    };
    assert_eq!(ran.exit_code, 0, "{}", ran.render());
    let own = getrlimit(Resource::Nofile);
    let seen = format!("{}{:?} {:?}", ran.stdout, own.current, own.maximum);
    std::fs::write(record, seen).unwrap();
}

/// #1239: the box a 1024-soft engine makes prints the lower of its hard
/// limit and 65536, and the engine's own soft limit stays 1024. The limit
/// is lowered only in the child that plays [`open_files_role`], never in
/// this process, where parallel tests share it.
#[test]
fn a_box_starts_with_its_soft_open_file_limit_raised_to_the_bound() {
    if !can_create_namespace() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("record");
    let role = "hands::tests::open_files::open_files_role";
    let played = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", role, "--ignored"])
        .env(OPEN_FILES_RECORD, &record)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&played.stderr);
    assert!(played.status.success(), "{said}");
    let hard = getrlimit(Resource::Nofile).maximum;
    let lowered = hard.map_or(1024, |hard| hard.min(1024));
    let raised = hard.map_or(65_536, |hard| hard.min(65_536));
    assert_eq!(
        std::fs::read_to_string(&record).unwrap(),
        format!("{raised}\n{:?} {hard:?}", Some(lowered)),
        "the child said: {said}"
    );
}
