//! What the capability grammar and the adapter data read of the hands, as
//! pure data (decision 0132 ruling 9, #348 slice 3A): the boxed tool's
//! names, a site's `hands` spec and its refusals, the sealed reach record,
//! the `brokkr hands serve` argument vectors and the secret name grammar.
//!
//! It is `brokkr-protocol`'s, below `brokkr-hands`, and reads nothing of the
//! hands: it observes no path, builds no box and runs no process. What a box
//! does with a spec or a reach is the hands', whose `hands` and `secret`
//! re-export each public name here under the name it always had.

mod bind_refusal;
mod container;
mod sealed;
mod serve_args;
mod spec;
mod spec_refusal;
mod state_key;

pub use bind_refusal::BindRefusal;
pub use container::{
    is_harness_home_env, is_proxy_env, is_valid_harness_home_value, is_valid_proxy_value,
    ContainerProfile, ContainerProfileError, EnvAllowlist, HandsBoundary, HandsBoundaryError,
    NetworkIsolation, SealedContainer, ServeOptions, ALLOW_ENV_OPTION, ALLOW_SHARED_STORE_OPTION,
    ALLOW_UNISOLATED_BINDS_OPTION, ATTEST_HOST_OPTION, BOUNDARY_OPTION, CONTAINER_PROFILE_FILE,
    CONTAINER_SERVE, HARNESS_HOME_ENV_NAMES, NETWORK_ISOLATED_OPTION, PROXY_ENV_NAMES,
    SCRATCH_ROOT_OPTION,
};
pub use sealed::{Git, PrivateCommon, Sealed, Source, Store};
pub use serve_args::{
    serve_args, serve_args_encoded, serve_args_encoded_with, serve_args_with,
    REACH_BASE64URL_OPTION, REACH_OPTION, SPEC_BASE64URL_OPTION, SPEC_OPTION,
};
pub use spec::{Bind, BindMode, HandsSpec, BOUNDARY_IS_THE_REALMS};
pub use spec_refusal::SpecRefusal;
pub use state_key::{layout_of, StateKey, Unkeyed, RUN_STATE_ANCHORS};

/// The boxed tool Brokkr serves. Claude Code names it `mcp__brokkr__workspace`.
pub const SERVER_NAME: &str = "brokkr";
pub const TOOL_NAME: &str = "workspace";

/// The name grammar of a bound secret (decision 0012): `[A-Z][A-Z0-9_]*`.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_uppercase() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}
