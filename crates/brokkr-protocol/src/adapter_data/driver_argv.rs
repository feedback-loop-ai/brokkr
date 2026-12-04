//! Decision 0009's `<engine> driver <kind> [--] ...` command-line convention,
//! parsed once for every crate that reads it (#1481, #1540):
//! `brokkr-protocol` (`harness_arguments` and pin validation),
//! `brokkr-runtime` (`argv::Dispatch::of`), and `brokkr-cli` (`brokkr driver`).
//!
//! The engine token (`argv[0]`) is never matched on: a bundle may spell it
//! `{brokkr}` or an absolute binary path, and both are the same dispatch.
//! `<kind>` must immediately follow `driver`, be non-empty, and must not
//! start with `-` — rejecting both the escape token `--`
//! (`<engine> driver -- <kind> ...`) and option tokens (`-h`, `--help`,
//! `--flag`, `-`) — so neither an escape nor an option preceding `<kind>`
//! ever parses as a driver dispatch. At most one `--` directly behind
//! `<kind>` is consumed as the convention's separator; any further `--`
//! belongs to `tail`.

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
    /// Any other argv — a raw process, an empty or short argv missing
    /// `<kind>`, an empty `<kind>`, or `--` or any option token starting
    /// with `-` in the `<kind>` slot — dispatches no built-in driver.
    Raw,
}

impl<'a> DriverDispatch<'a> {
    /// Parse `argv` under decision 0009's `<engine> driver <kind> [--] ...`
    /// convention.
    pub fn parse(argv: &'a [String]) -> DriverDispatch<'a> {
        match argv {
            [_, marker, kind, rest @ ..]
                if marker == DRIVER_VERB && !kind.is_empty() && !kind.starts_with('-') =>
            {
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
}

#[cfg(test)]
mod tests;
