//! Which boundaries this machine offers (decision 0046 ruling 2,
//! generalising decision 0043 ruling 7): one probe table, read by the
//! launch every run starts or continues through ([`crate::launch`]) and
//! by `doctor`'s one `boundaries` line, so the refusal and the diagnosis
//! cannot disagree (design DD17).
//!
//! A boundary is never simulated. `namespace` needs bubblewrap on the
//! search path (and 0.11 or newer for a spec with overlay binds, as
//! decision 0043 read); `seatbelt` needs `sandbox-exec` and `container`
//! a container engine, and both refuse on every machine until decision
//! 0046 ruling 6's slices (ii) and (iii) build them — their tool is
//! reported as a readiness fact; `harness` and `open` ask nothing of the
//! machine and are always offered.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::PathBuf;

use brokkr_core::realms::{Boundary, BOUNDARIES};
use brokkr_hands::hands::HandsSpec;
use brokkr_hands::turn::{self, TurnExecutor, Unavailable};
use thiserror::Error;

use crate::Bundle;

/// What this machine says about one boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// A run may start under it; the detail names what was found
    /// (`bwrap`'s path or version) or that nothing was needed.
    Offered(String),
    Executor(Unavailable),
    /// The tool the boundary needs is not on the search path.
    MissingTool(&'static str),
    /// Named, pinned and admitted at compile, built by a later slice:
    /// the tool it will need, and what the search path holds today.
    Unbuilt {
        slice: &'static str,
        needs: &'static str,
        found: Option<String>,
    },
}

/// Why a bundle whose seats box their hands cannot start on this machine
/// (decision 0046 ruling 2).
#[derive(Debug, Error)]
pub enum Unboxable {
    #[error(transparent)]
    Executor(#[from] Unavailable),
    /// The boundary's tool is not on the search path.
    #[error(
        "the `{boundary}` boundary needs `{tool}` on PATH and none was found; the seats \
         {seats:?} declare hands and cannot run on this machine — the boundary is never \
         simulated (decision 0046 ruling 2)"
    )]
    MissingTool {
        boundary: Boundary,
        tool: &'static str,
        seats: Vec<String>,
    },
    /// The boundary is built by a later slice of decision 0046 ruling 6.
    #[error(
        "the `{boundary}` boundary is built by slice ({slice}) of decision 0046 ruling 6, \
         not by this engine ({readiness}); the seats {seats:?} declare hands and cannot run \
         under it here — a realm may declare `harness` today (decision 0046 ruling 2)"
    )]
    Unbuilt {
        boundary: Boundary,
        slice: &'static str,
        readiness: String,
        seats: Vec<String>,
    },
    /// A seat's overlay bind asks more of bubblewrap than the one found.
    #[error("seat '{site}': {reason}")]
    Overlay { site: String, reason: String },
    /// `boundary: container` refused on an unverified non-container host
    /// (decision 0142 ruling 2).
    #[error(
        "the `container` boundary requires running inside a detected outer container \
         (or explicit \"attest_outer_container\": true in container.json); the seats {seats:?} \
         declare hands and cannot run on an unverified host — the boundary is never simulated \
         (decision 0142 ruling 2)"
    )]
    UnverifiedContainerHost { seats: Vec<String> },
    /// `boundary: container` refused seats requesting `hands.network: false`
    /// without explicit outer-container network-isolation attestation
    /// (decision 0142 ruling 3).
    #[error(
        "the `container` boundary builds no network namespace and cannot enforce \
         `hands.network: false` for seats {seats:?} from container presence alone; \
         declare \"network_isolated\": true in container.json only when the outer \
         container isolates outbound network egress (decision 0142 ruling 3)"
    )]
    ContainerNetwork { seats: Vec<String> },
    /// `boundary: container` refused seats declaring extra `hands.binds`
    /// mounts/masks without explicit operator attestation (decision
    /// 0142 ruling 3).
    #[error(
        "the `container` boundary builds no mount namespace and cannot enforce extra \
         `hands.binds` mounts or masks for seats {seats:?}; declare \
         \"allow_unisolated_binds\": true in container.json only when the outer container \
         isolates and masks those paths (decision 0142 ruling 3)"
    )]
    ContainerBinds { seats: Vec<String> },
    /// `boundary: container` refused a concurrent panel mixing read-only and
    /// writable members in one shared checkout (decision 0142 ruling 4).
    #[error(
        "{}",
        crate::container::format_mixed_container_panel(site, read_only, writable)
    )]
    ContainerMixedPanel {
        site: String,
        read_only: Vec<String>,
        writable: Vec<String>,
    },
}

/// The boundary the engine runs `operated` under (decision 0046 ruling 1):
/// the realm's declared boundary when a realms map is loaded, else `namespace`.
/// One resolver read by the engine's entry fence and by `brokkr doctor`.
pub fn resolved(world: Option<&crate::realms::World>, operated: &std::path::Path) -> Boundary {
    match world {
        Some(world) => world.boundary_for(operated),
        None => Boundary::Namespace,
    }
}

/// Fallible [`resolved`] consulting an optional active `store` so an override
/// `--db` worktree record governs boundary resolution and unreadable journals
/// fail closed (decision 0138 ruling 4).
pub(crate) fn try_resolved_in(
    world: Option<&crate::realms::World>,
    operated: &std::path::Path,
    store: Option<&brokkr_store::Store>,
) -> Result<Boundary, crate::realms::WorldError> {
    match world {
        Some(world) => world.try_boundary_for_in(operated, store),
        None => Ok(Boundary::Namespace),
    }
}

/// The table, from one lookup: `look(tool)` answers with a detail when
/// the tool is available (its path on a search path, its version under
/// `doctor`'s probe) and `None` when it is not.
pub fn offered(look: &dyn Fn(&str) -> Option<String>) -> BTreeMap<Boundary, Offer> {
    offered_with(look, None)
}

/// Only a bound service can offer microvm. Neither PATH nor the reported
/// outer wall supplies one (decision 0186).
pub(crate) fn offered_with(
    look: &dyn Fn(&str) -> Option<String>,
    executor: Option<&dyn TurnExecutor>,
) -> BTreeMap<Boundary, Offer> {
    BOUNDARIES
        .into_iter()
        .map(|boundary| {
            let offer = match boundary {
                Boundary::Namespace => match look("bwrap") {
                    Some(detail) => Offer::Offered(detail),
                    None => Offer::MissingTool("bwrap"),
                },
                Boundary::Seatbelt => Offer::Unbuilt {
                    slice: "ii",
                    needs: "sandbox-exec",
                    found: look("sandbox-exec").map(|detail| format!("sandbox-exec {detail}")),
                },
                Boundary::MicroVm => match turn::probe(executor) {
                    Err(reason) => Offer::Executor(reason),
                    Ok(()) => Offer::Offered("ephemeral turn executor".into()),
                },
                Boundary::Container => {
                    Offer::Offered("outer container boundary (no nested bwrap)".to_string())
                }
                Boundary::Harness | Boundary::Open => {
                    Offer::Offered("nothing of Brokkr's stands".to_string())
                }
            };
            (boundary, offer)
        })
        .collect()
}

/// A lookup over one search path: the tool's path when a regular file of
/// that name is on it.
pub fn on_path(path: &OsStr) -> impl Fn(&str) -> Option<String> + '_ {
    move |tool: &str| {
        std::env::split_paths(path)
            .map(|dir| dir.join(tool))
            .find(|candidate| candidate.is_file())
            .map(|found| found.display().to_string())
    }
}

/// Decision 0046 ruling 2: a bundle whose seats box their hands refuses
/// to start under a boundary this machine cannot build, naming the
/// boundary, what it needs and what was found, and the seats — before
/// any journal row is written or a seat spawned. A bundle that boxes
/// nothing asks nothing of the machine, except for a remote turn which
/// always needs its own executor.
pub fn refuse_unboxable(bundle: &Bundle, path: &OsStr) -> Result<(), Unboxable> {
    refuse_unboxable_with(
        bundle,
        path,
        brokkr_hands::hands::detect_outer_container().is_some(),
    )
}

/// [`refuse_unboxable`] with an explicit `outer_container_detected` seam so
/// tests can verify bare-metal refusal and outer-container admission without
/// mutating host files or environment (decision 0142 ruling 2).
pub fn refuse_unboxable_with(
    bundle: &Bundle,
    path: &OsStr,
    outer_container_detected: bool,
) -> Result<(), Unboxable> {
    if bundle.boundary == Boundary::Container {
        if let Some(mixed) = crate::container::find_mixed_container_panel(bundle) {
            return Err(Unboxable::ContainerMixedPanel {
                site: mixed.site,
                read_only: mixed.read_only,
                writable: mixed.writable,
            });
        }
    }
    if bundle.hands.is_empty() && bundle.boundary != Boundary::MicroVm {
        return Ok(());
    }
    let seats: Vec<String> = bundle.hands.keys().cloned().collect();
    let boundary = bundle.boundary;
    let offers = offered(&on_path(path));
    match &offers[&boundary] {
        Offer::Executor(reason) => Err((*reason).into()),
        Offer::Offered(found) if boundary == Boundary::Namespace => {
            let bwrap = PathBuf::from(found);
            overlays_buildable(&bundle.hands, |spec| {
                brokkr_hands::hands::overlay_supported(spec, &bwrap)
            })
        }
        Offer::Offered(_) if boundary == Boundary::Container => {
            refuse_container_boundary(bundle, seats, outer_container_detected)
        }
        Offer::Offered(_) => Ok(()),
        Offer::MissingTool(tool) => Err(Unboxable::MissingTool {
            boundary,
            tool,
            seats,
        }),
        Offer::Unbuilt {
            slice,
            needs,
            found,
        } => Err(Unboxable::Unbuilt {
            boundary,
            slice,
            readiness: readiness(needs, found.as_deref()),
            seats,
        }),
    }
}

fn refuse_container_boundary(
    bundle: &Bundle,
    seats: Vec<String>,
    outer_container_detected: bool,
) -> Result<(), Unboxable> {
    let profile = bundle.container_profile.as_ref();
    let attested =
        profile.is_some_and(brokkr_hands::hands::ContainerProfile::attest_outer_container);
    if !outer_container_detected && !attested {
        return Err(Unboxable::UnverifiedContainerHost { seats });
    }
    let network_isolated =
        profile.is_some_and(brokkr_hands::hands::ContainerProfile::network_isolated);
    let net_seats: Vec<String> = bundle
        .hands
        .iter()
        .filter(|(_, spec)| !spec.network)
        .map(|(site, _)| site.clone())
        .collect();
    if !net_seats.is_empty() && !network_isolated {
        return Err(Unboxable::ContainerNetwork { seats: net_seats });
    }
    let allow_binds =
        profile.is_some_and(brokkr_hands::hands::ContainerProfile::allow_unisolated_binds);
    let bound_seats: Vec<String> = bundle
        .hands
        .iter()
        .filter(|(_, spec)| !spec.binds.is_empty())
        .map(|(site, _)| site.clone())
        .collect();
    if !bound_seats.is_empty() && !allow_binds {
        return Err(Unboxable::ContainerBinds { seats: bound_seats });
    }
    Ok(())
}

/// Decision 0043's overlay floor over every boxed seat, read by the
/// launch's refusal and by `doctor`'s `hands` line alike: the first seat
/// whose overlay binds the bubblewrap found cannot build. `check` is the
/// rule on one spec, with the version asked of the binary at launch and
/// read from the probe under `doctor`.
pub fn overlays_buildable(
    hands: &BTreeMap<String, HandsSpec>,
    check: impl Fn(&HandsSpec) -> Result<(), String>,
) -> Result<(), Unboxable> {
    for (site, spec) in hands {
        check(spec).map_err(|reason| Unboxable::Overlay {
            site: site.clone(),
            reason,
        })?;
    }
    Ok(())
}

/// The readiness fact beside an unbuilt boundary: the tool the slice
/// will need, and whether it is here already.
pub fn readiness(needs: &str, found: Option<&str>) -> String {
    match found {
        Some(found) => format!("{found} found"),
        None => format!("{needs} not on PATH"),
    }
}
