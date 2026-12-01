//! The open-file limit a namespace box starts with (#1239): a box inherits
//! the user manager's soft limit, often 1024, and a verifier's `cargo test`
//! inside it ran out of descriptors under load. Every box raises its soft
//! limit, within the hard limit it inherited, to [`BOX_OPEN_FILES`] as it
//! is made ([`raise_open_files`], run by `entry::inherit`, which both of a
//! box's launch paths run between fork and exec). Any unprivileged process
//! may raise its own soft limit up to its hard limit, so the box gains no
//! capability it lacked; the hard limit is never touched and no limit is
//! ever lowered. Linux only, as the boxes are; macOS boxes are not built.

use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};

/// The soft open-file limit a box asks for, within its hard limit: the
/// limit #1239's workaround (`LimitNOFILE=65536:524288`) proved under the
/// load that failed at 1024.
const BOX_OPEN_FILES: u64 = 65_536;

/// The soft open-file limit a box starts with, from the `soft` and `hard`
/// limits it inherited, `None` being infinite: the higher of `soft` and
/// the lower of `hard` and [`BOX_OPEN_FILES`]. It never lowers a soft
/// limit and never asks past the hard one; an infinite hard limit stands
/// above the bound, and an infinite soft limit stays infinite.
fn box_soft_limit(soft: Option<u64>, hard: Option<u64>) -> Option<u64> {
    let bound = hard.map_or(BOX_OPEN_FILES, |hard| hard.min(BOX_OPEN_FILES));
    soft.map(|soft| soft.max(bound))
}

/// The open-file limits read, and the soft one set by [`box_soft_limit`]
/// only where that raises it, the hard limit set as it was read.
/// Async-signal-safe: one `getrlimit` and at most one `setrlimit` on a
/// stack value, allocating nothing. A failure to set is ignored, so the
/// box starts with the limits it inherited, as it did before #1239:
/// raising is never a refusal.
pub(super) fn raise_open_files() {
    let inherited = getrlimit(Resource::Nofile);
    let current = box_soft_limit(inherited.current, inherited.maximum);
    if current != inherited.current {
        let raised = Rlimit {
            current,
            maximum: inherited.maximum,
        };
        setrlimit(Resource::Nofile, raised).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1239: the rule over its cases, the inherited `(soft, hard)` first.
    #[test]
    fn a_box_soft_limit_is_raised_to_the_bound_within_the_hard_limit() {
        let cases = [
            ((Some(1024), Some(524_288)), Some(65_536)),
            ((Some(1024), Some(4096)), Some(4096)),
            ((Some(100_000), Some(524_288)), Some(100_000)),
            ((Some(1024), None), Some(65_536)),
            ((Some(65_536), Some(65_536)), Some(65_536)),
            ((None, None), None),
        ];
        for ((soft, hard), started) in cases {
            assert_eq!(box_soft_limit(soft, hard), started, "{soft:?} {hard:?}");
        }
    }
}
