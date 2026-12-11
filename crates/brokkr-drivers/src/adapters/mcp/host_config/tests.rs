use super::*;
use serde_json::json;
use std::os::unix::fs::symlink;

#[test]
fn host_staging_refuses_roots_reachable_through_seat_paths_and_links() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    let scratch = dir.path().join("scratch");
    let results = dir.path().join("results");
    let alias = dir.path().join("alias");
    for path in [&workdir, &scratch, &results] {
        std::fs::create_dir(path).unwrap();
    }
    symlink(&scratch, &alias).unwrap();
    let input = json!({"scratch_dir": alias, "result_path": results.join("result.json")});
    let cwd = workdir.to_str().unwrap();
    for reachable in [&workdir, &scratch, &results] {
        let error = outside_seat_paths(reachable, cwd, &input).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the host temporary directory is inside the seat's paths"
        );
    }
    assert_eq!(
        outside_seat_paths(&dir.path().join("missing"), cwd, &input)
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
}
