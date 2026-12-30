//! A start's door (#288): the run id [`Engine::start_in_world`] names, and
//! every fence it runs before `create_run`, in the order it runs them.
//! What [`door`] returns is what the start journals; a refusal here
//! journals nothing and spawns no seat. Each start journals its run's row
//! and `run/started` in the store's one start transaction (decision 0095
//! ruling 4): [`journaled`] a new run's, fenced and pinned by a
//! dispatcher's queue claim where it starts one (ruling 5), and
//! [`dispatched`] a Looper-bound run's.
//!
//! [`Engine::start_in_world`]: super::Engine::start_in_world

use std::path::{Path, PathBuf};

use brokkr_core::dispatch::{build_run_manifest_v2, DispatchEnvelopeV2, DispatchError};
use brokkr_core::entry::RunEntry;
use brokkr_hands::turn::TurnExecutor;
use brokkr_store::{Claim, EntryId, Generation};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::journal::{EngineStore, StartClaim};
use super::{
    moved_capability_input, operated_repo, refuse_moved_charter, refuse_unbuilt, shell, Engine,
    EngineError,
};

use crate::bundle::{Bundle, SeatBody, StepBody};
use crate::realms::World;
use crate::run_lock::{self, RunLock};

/// What a start admitted at its door: the run's id, the repository it
/// operates, the charter bindings it checked, and the manifest it pins.
pub(super) struct Admitted {
    pub(super) run_id: String,
    pub(super) operated: PathBuf,
    pub(super) charters: Value,
    pub(super) manifest: Value,
    /// The run's lock, taken before its first append (decision 0108
    /// ruling 1).
    pub(super) lock: Option<RunLock>,
}

/// The door [`Engine::start_in_world`] runs before `create_run`: the run
/// id, then the unbuilt fence and the entry's own check, then the
/// boundary, capability and charter fences, then the manifest pin.
///
/// [`Engine::start_in_world`]: super::Engine::start_in_world
pub(super) fn door(
    store: &EngineStore,
    bundle: &Bundle,
    feature: &str,
    repo: Option<PathBuf>,
    (world, entry): (Option<&World>, Option<&RunEntry>),
    preassigned_run_id: Option<String>,
    executor: Option<&dyn TurnExecutor>,
) -> Result<Admitted, EngineError> {
    let run_id = preassigned_run_id.unwrap_or_else(|| run_id_for(feature));
    // Decision 0046 ruling 1 at the door, before `create_run` and
    // before any row: the world this run is started with must resolve
    // the word the bundle was compiled under for the operated
    // repository — and no world resolves `namespace`, which is what
    // every run meant before the word existed (design DD3).
    super::error::refuse_unbuilt_with(bundle, executor)?;
    entry.map_or(Ok(()), RunEntry::check)?;
    // The operated repository is what `workdir()` will answer: the
    // named one, else the directory the engine stands in.
    let operated = operated_repo(repo);
    boundary_fence(bundle, world, &operated, store)?;
    capability_fence(bundle, world, &operated, store)?;
    // And every charter the bundle bound, where its owner stands now
    // (rebuild unit 19): no run is journaled over one that moved. The
    // bindings checked are recorded with the run, so its resume, over a
    // bundle compiled again, is held to them (review return F1).
    let charters = refuse_moved_charter(bundle)?;
    // Pinned for the same operated repository the fence judged, so a
    // run started from a mapped workspace with no `--repo` still
    // names its realm — and resumes under the word it was started
    // with, which `compile_from_manifest` reads off that pin.
    let manifest = match world {
        Some(world) => world.pinned_in(&bundle.manifest, Some(&operated), store.as_sqlite())?,
        None => bundle.manifest.clone(),
    };
    Ok(Admitted {
        run_id,
        operated,
        charters,
        manifest,
        lock: None,
    })
}

/// Optional queue-claim identity carried into [`journaled`].
pub(crate) enum QueueStartClaim<'a> {
    Sqlite(Claim, Generation),
    Port {
        entry: EntryId,
        worker: &'a str,
        generation: Generation,
    },
}

/// A new run's start: its [`door`], then its row and its `run/started` in
/// the store's one start transaction. A dispatcher's start under `claim`
/// pins it into the manifest as `queue_entry`, beside the realms pin
/// (run-manifest/v14), and is fenced by the queue's [`claim_stands`] (or the
/// port claim lease on decoupled backends), held to the digest of the bundle
/// started, so a claim that no longer stands writes no run; a direct start
/// pins none and runs no fence.
pub(super) fn journaled(
    store: &mut EngineStore,
    bundle: &Bundle,
    feature: &str,
    repo: Option<PathBuf>,
    (world, entry): (Option<&World>, Option<&RunEntry>),
    (claim, secrets_store, preassigned_run_id): (
        Option<QueueStartClaim<'_>>,
        Option<&str>,
        Option<String>,
    ),
    executor: Option<&dyn TurnExecutor>,
) -> Result<Admitted, EngineError> {
    let mut admitted = door(
        store,
        bundle,
        feature,
        repo,
        (world, entry),
        preassigned_run_id,
        executor,
    )?;
    admitted.lock = Some(run_lock::take_for_store(store, &admitted.run_id)?);
    let digest = bundle.manifest_digest();
    let claimed = match claim {
        Some(QueueStartClaim::Sqlite(claim, generation)) => {
            let (queued, seq) = claim.parts();
            admitted.manifest["queue_entry"] = json!({"entry": queued.0, "claim": seq});
            Some(StartClaim::Sqlite(claim, generation, digest.as_str()))
        }
        Some(QueueStartClaim::Port {
            entry,
            worker,
            generation,
        }) => {
            admitted.manifest["queue_entry"] = json!({"entry": entry.0, "claim": generation.0});
            Some(StartClaim::Port {
                entry,
                worker,
                generation,
            })
        }
        None => None,
    };
    let charters = std::mem::take(&mut admitted.charters);
    let checkout = claimed.as_ref().map(|_| admitted.operated.as_path());
    let started = bundle.run_started(
        feature,
        &admitted.manifest,
        charters,
        entry,
        (secrets_store, checkout),
    );
    let (run_id, manifest) = (&admitted.run_id, &admitted.manifest);
    store.start_run(run_id, feature, &bundle.name, manifest, started, claimed)?;
    Ok(admitted)
}

/// A Looper-bound run's start under the envelope's own run id: the
/// bundle verified against the envelope, then a run-manifest/v2 row and
/// its `run/started` in the store's one start transaction, unfenced.
pub(super) fn dispatched(
    store: &mut EngineStore,
    bundle: &Bundle,
    feature: &str,
    dispatch: DispatchEnvelopeV2,
    secrets_store: Option<&str>,
) -> Result<(String, Option<RunLock>), EngineError> {
    let run_id = dispatch.forge_run_id.clone();
    refuse_unbuilt(bundle)?;
    dispatch.verify(time::OffsetDateTime::now_utc(), &bundle.manifest_digest())?;
    verify_dispatch_bundle_bounds(&dispatch, bundle)?;
    let charters = refuse_moved_charter(bundle)?;
    let manifest = build_run_manifest_v2(&bundle.manifest, dispatch)?;
    let started = bundle.run_started(feature, &manifest, charters, None, (secrets_store, None));
    let lock = Some(run_lock::take_for_store(store, &run_id)?);
    store.start_run(&run_id, feature, &bundle.name, &manifest, started, None)?;
    Ok((run_id, lock))
}

/// The feature's slug — lowercased, every run of non-alphanumerics one
/// `-`, at most 32 characters — and 8 characters of a fresh uuid.
pub(crate) fn run_id_for(feature: &str) -> String {
    let slug: String = feature
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let slug = slug.chars().take(32).collect::<String>();
    format!("{slug}-{}", &Uuid::new_v4().to_string()[..8])
}

/// The boundary the world resolves for the operated repository, else
/// `namespace`, must be the one the bundle was compiled under.
fn boundary_fence(
    bundle: &Bundle,
    world: Option<&World>,
    operated: &Path,
    store: &EngineStore,
) -> Result<(), EngineError> {
    let resolved = crate::boundary::try_resolved_in(world, operated, store.as_sqlite())?;
    if resolved != bundle.boundary {
        return Err(EngineError::BoundaryMismatch {
            compiled: bundle.boundary,
            world: resolved,
        });
    }
    Ok(())
}

/// The realm and grants the bundle was compiled under must be the ones
/// the world declares for the operated repository today, and the bytes
/// they were judged against must not have moved.
fn capability_fence(
    bundle: &Bundle,
    world: Option<&World>,
    operated: &Path,
    store: &EngineStore,
) -> Result<(), EngineError> {
    // Decision 0065 ruling 3, fenced the same way and for the same
    // reason: the grants the operated realm declares TODAY are what
    // this run may hold, and a bundle compiled under any other grant
    // context — a neighbouring realm's, an edited map's, none at all
    // — is refused before `create_run`, so nothing is journaled and no
    // seat spawns.
    let operated_realm = world
        .map(|world| match store.as_sqlite() {
            Some(sqlite) => world.try_realm_for_in(operated, sqlite),
            None => world.try_realm_for(operated),
        })
        .transpose()?
        .flatten();
    let world_realm = operated_realm.map_or(crate::capabilities::UNMAPPED, |realm| &realm.name);
    let world_grants: Map<String, Value> = operated_realm
        .into_iter()
        .flat_map(|realm| &realm.grants)
        .map(|(capability, grant)| (capability.clone(), grant.value()))
        .collect();
    // What is compared is the realm and its GRANTS, which is the
    // authority: a bundle that records none was compiled under none,
    // and a neighbouring realm granting the very same map is still a
    // different office-holder's permission, not this one's.
    let compiled = &bundle.manifest["capabilities"];
    let compiled_grants = compiled.get("grants").cloned().unwrap_or_else(|| json!({}));
    let compiled_realm = compiled["realm"]
        .as_str()
        .unwrap_or(crate::capabilities::UNMAPPED);
    if compiled_grants != json!(world_grants) || compiled_realm != world_realm {
        return Err(EngineError::CapabilityMismatch {
            compiled_realm: compiled_realm.to_string(),
            compiled: compiled_grants.to_string(),
            world_realm: world_realm.to_string(),
            world: Value::Object(world_grants).to_string(),
        });
    }
    // And the bytes those grants were judged against, read where the
    // compile read them: beside the map, else under the operated
    // repository (design D2).
    let operator_root = match world {
        Some(world) => world.source.parent().map(PathBuf::from).unwrap_or_default(),
        None => operated.to_path_buf(),
    };
    if let Some((input, problem)) = moved_capability_input(compiled, &operator_root) {
        return Err(EngineError::CapabilityInputMoved { input, problem });
    }
    Ok(())
}

pub(crate) fn verify_dispatch_bundle_bounds(
    dispatch: &DispatchEnvelopeV2,
    bundle: &Bundle,
) -> Result<(), DispatchError> {
    let max_attempts = bundle
        .seats
        .values()
        .map(|seat| seat.limits.max_attempts)
        .max()
        .unwrap_or(1);
    fn body_parallel(body: &SeatBody) -> usize {
        match body {
            SeatBody::Invocation(invocation) => invocation.parallel(),
            SeatBody::Sequence { steps } => steps
                .iter()
                .map(|step| match &step.body {
                    StepBody::Invocation(invocation) => invocation.parallel(),
                    StepBody::Dialect { .. } => 1,
                })
                .max()
                .unwrap_or(1),
            SeatBody::Select { cases, default, .. } => cases
                .values()
                .chain(default.iter().map(Box::as_ref))
                .map(body_parallel)
                .max()
                .unwrap_or(1),
        }
    }
    let max_parallel = bundle
        .seats
        .values()
        .map(|seat| body_parallel(&seat.body))
        .max()
        .unwrap_or(1);
    if max_attempts > u64::from(dispatch.bounds.max_attempts)
        || max_parallel > dispatch.bounds.max_parallel_effects as usize
    {
        return Err(DispatchError::UnsafeBounds);
    }
    Ok(())
}

pub(super) type StartContext = (
    Option<crate::realms::World>,
    Option<brokkr_core::entry::RunEntry>,
);
pub(super) type StartArgs<'a> = (Option<QueueStartClaim<'a>>, Option<&'a str>, Option<String>);

impl Engine {
    pub(super) fn start_with_executor(
        mut store: EngineStore,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
        (world, entry): StartContext,
        started: StartArgs<'_>,
        executor: Option<Box<dyn TurnExecutor>>,
    ) -> Result<Engine, EngineError> {
        let begun = (world.as_ref(), entry.as_ref());
        let admitted = journaled(
            &mut store,
            &bundle,
            feature,
            repo,
            begun,
            started,
            executor.as_deref(),
        )?;
        let Admitted {
            run_id,
            operated,
            lock,
            ..
        } = admitted;
        let mut engine = shell(store, bundle, run_id, feature.to_string(), operated);
        engine.run_lock = lock;
        engine.entry = entry;
        engine.world = world;
        engine.executor = executor;
        Ok(engine)
    }
}
