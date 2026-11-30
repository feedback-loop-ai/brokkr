//! The drivers' process-wide PATH writes, each held to a rerun of its own
//! (#1368), beside the protocol's suite, which holds its own to none.

// The walk, shared with the protocol's suite.
#[path = "../../../tests/support/path_writes.rs"]
mod path_writes;

/// Every process-wide PATH write must happen in a rerun so sibling tests
/// and the children they spawn keep the parent test binary's PATH (#1368).
#[test]
fn every_lib_test_that_writes_path_runs_in_an_engine_of_its_own() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let walked = path_writes::walk(&src);
    assert!(
        walked.read.iter().any(|file| file == "lib.rs"),
        "lib.rs unread"
    );
    assert_eq!(
        walked.writes,
        [
            ("adapters/agy/tests.rs:1120", true),
            ("adapters/dsh_hands/tests.rs:1444", true),
            ("probe/tests.rs:950", true),
            ("probe/tests.rs:953", true),
        ]
        .map(|(at, isolated)| (at.to_string(), isolated)),
        "the walk must name every PATH write, each in an engine of its own"
    );
}
