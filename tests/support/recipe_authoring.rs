//! Test support for holding `docs/guides/recipe-authoring.md` to
//! `brokkr-core`'s internal policy vocabularies without adding a new `pub`
//! item (decision 0071 rulings 6 and 9) or including files from outside the
//! crate root inside `crates/brokkr-core/src/`.

/// The living recipe-authoring guide, embedded at compile time because
/// `brokkr-core` tests forbid filesystem I/O (decision 0071 ruling 1).
pub(crate) const GUIDE_TEXT: &str = include_str!("../../docs/guides/recipe-authoring.md");
