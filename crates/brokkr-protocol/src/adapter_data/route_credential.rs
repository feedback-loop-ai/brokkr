//! The route-credential delivery rule (decision 0012's 2026-11-30 addendum,
//! #1461 item 5, R4): whether a launch receives its adapter-declared route
//! credential, read from the sealed serving inputs alone, and the server set
//! those inputs declare. Pure data the engine and `brokkr doctor` read beside
//! the driver that delivers it (decision 0132 ruling 8); `brokkr-drivers`'
//! `adapters` reads these and re-exports the public names.

use super::AdapterKind;
use crate::native_controls::{SealedBoundary, SealedServers, SealedServing};

/// Why a `dsh` candidate's launch does not receive its adapter-declared route
/// credential.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotDeliveredReason {
    /// The site has no Brokkr hands (dsh's own tools are live).
    NoHands,
    /// The site declares hands, but its boundary builds no Brokkr box
    /// (`harness` or `open`), so the engine seals no boxed hands into the
    /// launch.
    UnboxedBoundary(SealedBoundary),
    /// The launch is not proven to carry engine-sealed boxed hands (for
    /// example, unsealed driver inputs or a boundary not built or proven on
    /// this host).
    UnsealedLaunch,
}

/// Whether a candidate's launch receives its adapter-declared route credential
/// from the run's kept store (decision 0012 proposed 2026-11-30 addendum,
/// decision 0040 ruling 4 proposed addendum, #1461 item 5).
///
/// Decided by one shared rule ([`route_credential_delivery`]), called by both
/// the driver at spawn and `brokkr doctor` from the compiled bundle and its
/// boundary (decision 0071 ruling 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteCredentialDelivery {
    /// A `dsh` launch carrying Brokkr's sealed boxed hands: the driver
    /// resolves and injects the credential into the harness environment.
    Delivered,
    /// The candidate's harness is not `dsh` (only `dsh` hands launches
    /// participate in route-credential delivery).
    NotDsh,
    /// The adapter declares a credential for this `dsh` route, but this launch
    /// will not receive it (or delivery is not proven).
    DeclaredNotDelivered(NotDeliveredReason),
}

/// The one rule deciding whether a launch receives its adapter-declared route
/// credential: `Delivered` if and only if `kind == Some(AdapterKind::Dsh)` and
/// `sealed`, the serving inputs the engine seals beside the launch, declare
/// the server set of the box's hands. That answer is [`sealed_servers`],
/// the one the engine's seal and the drivers' `mcp::dsh_hands` read. `None` is a launch not
/// proven engine-sealed: a driver run by hand, sealed inputs that cannot be
/// read, or a site under a boundary no engine builds.
///
/// Called by both the driver at spawn (reading `mcp::Edge::sealed`) and
/// `brokkr doctor` (from the compiled site's hands and the bundle's boundary).
pub fn route_credential_delivery(
    kind: Option<AdapterKind>,
    sealed: Option<&SealedServing>,
) -> RouteCredentialDelivery {
    if kind != Some(AdapterKind::Dsh) {
        return RouteCredentialDelivery::NotDsh;
    }
    let Some(sealed) = sealed else {
        return RouteCredentialDelivery::DeclaredNotDelivered(NotDeliveredReason::UnsealedLaunch);
    };
    if sealed_servers(sealed) == SealedServers::Hands {
        return RouteCredentialDelivery::Delivered;
    }
    RouteCredentialDelivery::DeclaredNotDelivered(withheld(sealed))
}

/// Why inputs that declare no server set of the box's hands deliver nothing,
/// in the words an operator acts on. Hands under a boundary that boxes never
/// reach here, since [`sealed_servers`] declares them, so a boundary
/// named here builds no box
/// (`driver_delivery_follows_the_sealed_servers_over_every_input`).
fn withheld(sealed: &SealedServing) -> NotDeliveredReason {
    match (&sealed.spec, sealed.dialect.stands) {
        (None, _) => NotDeliveredReason::NoHands,
        (Some(_), Some(boundary)) => NotDeliveredReason::UnboxedBoundary(boundary),
        (Some(_), None) => NotDeliveredReason::UnsealedLaunch,
    }
}

/// The driver-input key carrying a candidate's adapter-declared route
/// credential variable name (R2).
pub const ROUTE_CREDENTIAL: &str = "route_credential";

/// The server set `sealed` inputs declare (U1g2): the box's hands server
/// where they seal typed hands under a boundary that boxes them, and the
/// empty set otherwise. Under `harness` the harness's own sandbox carries an
/// office's hands and under `open` nothing does, so hands sealed under
/// either are served the empty set, as the compile intended it.
pub fn sealed_servers(sealed: &SealedServing) -> SealedServers {
    let boxed = sealed.dialect.stands.is_some_and(SealedBoundary::boxes);
    match sealed.spec.is_some() && boxed {
        true => SealedServers::Hands,
        false => SealedServers::Empty,
    }
}
