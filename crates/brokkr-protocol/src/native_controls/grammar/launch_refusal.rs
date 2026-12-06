//! Why an inline Codex `--config` launch setting was refused (#353): one
//! variant per check, whose `Display` reproduces today's text byte for byte.

use super::config::AssignmentFault;

fn map_assignment<T>(
    fault: AssignmentFault,
    not_assignment: T,
    malformed_key: T,
    no_value: T,
) -> T {
    match fault {
        AssignmentFault::NotAssignment => not_assignment,
        AssignmentFault::MalformedKey => malformed_key,
        AssignmentFault::NoValue => no_value,
    }
}

macro_rules! assignment_refusal_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $(
                $(#[$vmeta:meta])*
                $variant:ident $({ $($field:ident: $ty:ty),* $(,)? })?,
            )*
        }
    ) => {
        $(#[$meta])*
        pub enum $name {
            /// The token carries no `=` outside a quoted key part.
            #[error("{}", AssignmentFault::NotAssignment.message())]
            NotAssignment,
            /// The key is unreadable (empty part, escape, control byte, or over bounds).
            #[error("{}", AssignmentFault::MalformedKey.message())]
            MalformedKey,
            /// The assignment has no non-blank value after `=`.
            #[error("{}", AssignmentFault::NoValue.message())]
            NoValue,
            $(
                $(#[$vmeta])*
                $variant $({ $($field: $ty),* })?,
            )*
        }

        impl $name {
            pub(super) fn from_assignment(fault: AssignmentFault) -> Self {
                map_assignment(fault, Self::NotAssignment, Self::MalformedKey, Self::NoValue)
            }
        }
    };
}

assignment_refusal_enum! {
    /// Why a `--config` assignment is not an admitted inline Codex launch setting.
    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    pub enum LaunchSettingRefusal {
        /// The key is not spelled canonically or carries padding around `=`.
        #[error(
            "assigns through a key not spelled canonically: the harness splits an \
             assignment at its first '=', trims it and splits the key at every \
             '.', reading a quote or an escape as part of the name (codex-cli \
             rust-v0.154.0, codex-rs/utils/cli/src/config_override.rs and \
             codex-rs/config/src/overrides.rs), so only dot-separated bare names \
             of ASCII letters, digits, '_' and '-', with nothing around the '=', \
             are read as the key they spell"
        )]
        NonCanonical,
        /// The key targets a known capability table outside the closed allowlist.
        #[error(
            "assigns into the '{table}' configuration, which is outside the closed set of \
             keys an inline Codex launch admits"
        )]
        CapabilityTable { table: &'static str },
        /// The key is outside the closed allowlist and not a capability table.
        #[error("assigns a key outside the closed set an inline Codex launch admits")]
        UnknownKey,
        /// The key is admitted, but its value is outside its bounded declaration.
        #[error("assigns '{key}' a value outside the bounded ones its declaration admits")]
        OutOfBounds { key: &'static str },
    }
}

assignment_refusal_enum! {
    /// Why a `--config` assignment has no bounded classification under
    /// [`super::setting`] (#353): one variant per check, whose `Display`
    /// reproduces today's text byte for byte.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
    pub enum SettingRefusal {
        /// The key is outside both capability tables and modelled inert keys.
        #[error(
            "assigns a key no bounded meaning is modelled for, so it is refused \
             rather than passed through as opaque configuration"
        )]
        Unclassified,
        /// `model_reasoning_effort` carries a value outside its bounded levels.
        #[error(
            "assigns 'model_reasoning_effort' a value outside its bounded levels \
             (none, minimal, low, medium, high, xhigh, max)"
        )]
        EffortOutOfBounds,
    }
}

#[cfg(test)]
mod tests;
