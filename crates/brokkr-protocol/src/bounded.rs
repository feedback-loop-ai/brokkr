//! The one bounded refusal line (rebuild unit 12-fix-e; design D6), held
//! below every module that renders one so the secret handoff and the
//! capability grammar read the same sink without either importing the
//! other (decision 0132, slice one).

/// The scalar values a whole refusal line takes at most, as it leaves the
/// engine with every prefix and note (design D6).
pub const LINE: usize = 512;

/// The ONE sink of a capability refusal line (rebuild unit 12-fix-e;
/// design D6), applied where the line leaves the engine: the driver's
/// `Refusal::at_launch`, `conflict_refusal`, `managed` and
/// `launch_arguments`, and the runtime's `CompileError::Capability` with
/// its `bundle: ` and any composition-chain note. Every control character
/// is escaped as Rust's debug escape spells it, so the line stays one line,
/// and the escaped line is cut to [`LINE`] scalar values, its last `…`.
pub fn bounded_line(line: &str) -> String {
    let mut escaped = String::with_capacity(line.len());
    for c in line.chars() {
        match c.is_control() {
            true => escaped.extend(c.escape_debug()),
            false => escaped.push(c),
        }
    }
    shortened(&escaped, LINE)
}

/// `name` whole where it has at most `keep` scalar values, and otherwise
/// its first `keep - 1` and `…`.
pub(crate) fn shortened(name: &str, keep: usize) -> String {
    match name.chars().count() <= keep {
        true => name.to_string(),
        false => name.chars().take(keep - 1).chain(['…']).collect(),
    }
}
