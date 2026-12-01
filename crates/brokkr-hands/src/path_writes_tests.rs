//! The hands' process-wide PATH writes, held to none (#1368), beside the
//! protocol's suite and the drivers', each of which holds its own.

// The walk, shared with the protocol's suite and the drivers'.
#[path = "../../../tests/support/path_writes.rs"]
mod path_writes;

/// Every process-wide PATH write must happen in a rerun so sibling tests
/// and the children they spawn keep the parent test binary's PATH (#1368).
/// This crate's library tests write none.
#[test]
fn every_lib_test_that_writes_path_runs_in_an_engine_of_its_own() {
    let writes = path_writes::walk(env!("CARGO_MANIFEST_DIR"), "lib.rs");
    assert_eq!(writes, Vec::<(String, bool)>::new());
}
