use std::path::Path;

#[expect(
    clippy::disallowed_methods,
    reason = "decision 0089 slice 4, #753: a test reads the repository recording it names"
)]
pub(crate) fn read(directory: &str, name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(directory)
            .join(name),
    )
    .expect("a transcript recording")
}
