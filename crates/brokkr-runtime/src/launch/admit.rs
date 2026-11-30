//! Pre-journal admission helpers for [`super::start_with_host`]: entry-request
//! admission and Looper dispatch envelope verification.

use std::path::Path;

use brokkr_core::dispatch::DispatchEnvelopeV2;

use super::{LaunchError, NewRun};
use crate::engine::verify_dispatch_bundle_bounds;
use crate::realms::World;
use crate::{Bundle, EngineError};

/// Admit a new run's entry request and read, parse and verify any Looper
/// dispatch envelope before the journal is opened.
pub(super) fn admit_entry_and_dispatch(
    run: &NewRun,
    bundle: &Bundle,
    notice: &mut dyn FnMut(&str),
) -> Result<Option<DispatchEnvelopeV2>, LaunchError> {
    if let Some(entry) = &run.entry {
        entry.admit(bundle)?;
    }
    match &run.dispatch {
        Some(path) => Ok(Some(read_dispatch(path, run.map.world(), bundle, notice)?)),
        None => Ok(None),
    }
}

/// A Looper-bound run's envelope, read, parsed, verified against the
/// compiled bundle and held to bound every seat it can run, all before a
/// journal is opened. So an envelope that cannot stand is refused ahead
/// of a peer's lock on the journal, which is never waited on for it.
/// The bounds refusal is the engine's error, as it always read; the
/// engine keeps both checks as its own constructor's guard.
fn read_dispatch(
    path: &Path,
    world: Option<&World>,
    bundle: &Bundle,
    notice: &mut dyn FnMut(&str),
) -> Result<DispatchEnvelopeV2, LaunchError> {
    // A map merely lying in the workspace still names the journal this
    // world's fleet writes, so the run goes there — but it is not
    // pinned, and a dropped pin is said out loud rather than left to be
    // discovered in the manifest.
    if let Some(world) = world {
        notice(&format!(
            "note: {} is not pinned into this run: --dispatch writes a \
             run-manifest/v2, which carries no world",
            world.source.display()
        ));
    }
    let raw = std::fs::read_to_string(path).map_err(|source| LaunchError::ReadDispatch {
        path: path.to_path_buf(),
        source,
    })?;
    let envelope: DispatchEnvelopeV2 =
        serde_json::from_str(&raw).map_err(LaunchError::ParseDispatch)?;
    envelope.verify(time::OffsetDateTime::now_utc(), &bundle.manifest_digest())?;
    verify_dispatch_bundle_bounds(&envelope, bundle).map_err(EngineError::from)?;
    Ok(envelope)
}
