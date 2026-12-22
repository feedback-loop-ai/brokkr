//! `own_home!`, the opening of a test in the `it` binary that drives an
//! engine. It is apart from `own_home.rs`, which other test binaries compile
//! too and call directly.

/// Opens a test that drives an engine: the rest of its body runs only in a
/// child process whose HOME is its own (`support/own_home.rs`). One process
/// holds one attempt registry and one HOME's coordination root. Beside the
/// binary's other engines, a dispatch could wait on them past its 30-second
/// startup deadline and fail before its driver started (#1088).
macro_rules! own_home {
    () => {
        fn test_marker() {}
        let test = std::any::type_name_of_val(&test_marker)
            .strip_prefix(concat!(env!("CARGO_CRATE_NAME"), "::"))
            .unwrap()
            .strip_suffix("::test_marker")
            .unwrap();
        if !crate::own_home::in_own_home(test) {
            return;
        }
    };
}

pub(crate) use own_home;
