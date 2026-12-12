//! Decision 0009's `<engine> driver <kind> [--] ...` command-line convention,
//! parsed once for every crate that reads it (#1540):
//! `brokkr-protocol` (`harness_arguments` and pin validation),
//! `brokkr-runtime` (`argv::Dispatch::of`), and `brokkr-cli` (via
//! `brokkr_runtime::argv::driver_dispatch`).
//!
//! The engine token (`argv[0]`) is never matched on: a bundle may spell it
//! `{brokkr}` or an absolute binary path, and both are the same dispatch.
//! At most one `--` directly behind `<kind>` is consumed as the convention's
//! separator; any further `--` belongs to `tail`.

use super::{split_route, AdapterKind, PI_ULTRA_ROUTE};

/// The literal token behind the engine executable that marks a decision 0009
/// driver dispatch (`<engine> driver <kind> [--] ...`).
pub const DRIVER_VERB: &str = "driver";

/// The optional separator that may appear directly behind `<kind>` to delimit
/// arguments forwarded to the driver (`<engine> driver <kind> -- ...`).
pub const DRIVER_ESCAPE: &str = "--";

/// One command-line argv read under decision 0009's
/// `<engine> driver <kind> [--] ...` convention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverDispatch<'a> {
    /// `<engine> driver <kind> [--] <tail...>`: the driver kind and the
    /// arguments handed to it behind the verb, less at most one `--` directly
    /// behind `<kind>`.
    Driver { kind: &'a str, tail: &'a [String] },
    /// Any other argv — a raw process, an empty one, or one too short to
    /// name a kind — dispatches no built-in driver.
    Raw,
}

impl<'a> DriverDispatch<'a> {
    /// Parse `argv` under decision 0009's `<engine> driver <kind> [--] ...`
    /// convention.
    pub fn parse(argv: &'a [String]) -> DriverDispatch<'a> {
        match argv {
            [_, marker, kind, rest @ ..] if marker == DRIVER_VERB => {
                let tail = match rest {
                    [escape, tail @ ..] if escape == DRIVER_ESCAPE => tail,
                    _ => rest,
                };
                DriverDispatch::Driver {
                    kind: kind.as_str(),
                    tail,
                }
            }
            _ => DriverDispatch::Raw,
        }
    }

    /// Whether this launch requires the engine's workspace box (decision 0162).
    pub fn requires_boxed_hands(self, model_id: &str) -> bool {
        matches!(self, Self::Driver { kind, .. } if kind == AdapterKind::Pi.command_name())
            && split_route(model_id).0 == Some(PI_ULTRA_ROUTE)
    }
}

#[cfg(test)]
mod tests;
