//! Recipe outlines and ordered multi-stage chains (decision 0136, Slice 2):
//! strict fail-closed parsing (`parse_strict`, `deny_unknown_fields`), cycle
//! and depth refusal, compile-time inter-stage outline verification,
//! hierarchical chain-in-chain flattening into one pinned [`Bundle`], per-stage
//! crew binding + namespaced top-level `--crew`/`--seat` overrides, and
//! `resume` drift diagnostics.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brokkr_core::canonical::{parse_strict, sha256_bytes};
use brokkr_core::chain::{ChainManifestRecord, JunctionSelection, RecipeOutline, StageIndex};
use brokkr_core::crew::CrewBindingOrigin;
use brokkr_core::policy::STAGE_SEPARATOR;
use serde::Deserialize;
use serde_json::Value;

use super::crew::{
    CrewError, CrewInput, CrewRequest, CrewSource, ResolvedCrew, ResolvedSeatBinding,
};
use super::{bound_input_under, BoundInput, Bundle, CompileError, Held, RealmLaw};
use crate::agents::valid_name;
use crate::argv::Executable;
use crate::capabilities::CapabilityContext;
use crate::dialect::Dialect;
use crate::places::{Origin, Shelves};

pub(in crate::bundle) mod diff;
mod error;
pub(in crate::bundle) mod flatten;
pub(in crate::bundle) mod junction;
pub(in crate::bundle) mod outline;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use diff::manifest_diff;
pub use error::{ChainError, StageJointMismatch};

/// Deepest chain nesting allowed, outer chain included (mirrors `compose::MAX_LAYERS`).
const MAX_CHAIN_DEPTH: usize = 8;

/// One constituent leaf stage's entry and protected phases, carried across
/// nested chain flattening so protected-phase enforcement validates each leaf
/// stage strictly on paths leaving that stage (decision 0005; decision 0136).
#[derive(Debug, Clone)]
pub(crate) struct LeafStageGuard {
    pub(crate) stage: String,
    pub(crate) entry: String,
    pub(crate) protected_phases: Vec<String>,
}

/// Flattened chain runtime metadata carried on a compiled [`Bundle`] (empty for
/// standalone recipes).
#[derive(Debug, Clone, Default)]
pub struct ChainState {
    /// Typed chain manifest record when this bundle is a compiled chain.
    pub(crate) record: Option<ChainManifestRecord>,
    /// Typed phase -> leaf-stage lookup (`is_empty()` for standalone recipes).
    pub(crate) index: StageIndex,
    /// Pinned file maps for every stage layer (including stage `extends`
    /// ancestors, folder layers, and nested chain stages).
    pub(crate) layers: Vec<super::compose::Ancestor>,
    /// Constituent leaf-stage protected-phase guards for nested flattening.
    pub(crate) leaf_guards: Vec<LeafStageGuard>,
    /// Map from flattened `rule_id` to its closed junction arm metadata in
    /// inner-to-outer firing order, populated only for rules crossing one or
    /// more declared stage junctions.
    pub(crate) junction_rules: BTreeMap<String, Vec<JunctionSelection>>,
}

/// Reject explicit JSON `null` on optional authoring fields while still
/// permitting the key to be omitted via `#[serde(default)]` (decision 0071
/// ruling 3; decision 0136 ruling 11).
pub(super) fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// One stage entry inside a chain `bundle.json`'s `stages` array.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::bundle) struct StageSpec {
    pub(in crate::bundle) id: String,
    pub(in crate::bundle) recipe: String,
    #[serde(default)]
    pub(in crate::bundle) crew: Option<String>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub(in crate::bundle) continue_on: Option<String>,
    #[serde(default, deserialize_with = "deserialize_some")]
    pub(in crate::bundle) junction: Option<junction::StageJunctionSpec>,
}

/// Closed top-level schema of a chain recipe's `bundle.json`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::bundle) struct ChainRecipeDoc {
    pub(in crate::bundle) name: String,
    #[serde(default)]
    pub(in crate::bundle) description: String,
    #[serde(default)]
    pub(in crate::bundle) cost: String,
    #[serde(default)]
    pub(in crate::bundle) outline: Option<RecipeOutline>,
    pub(in crate::bundle) stages: Vec<StageSpec>,
}

/// One compiled stage ready to be flattened into the outer chain bundle.
pub(in crate::bundle) struct CompiledStage {
    pub(in crate::bundle) id: String,
    pub(in crate::bundle) recipe: String,
    pub(in crate::bundle) continue_on: Option<String>,
    pub(in crate::bundle) bundle: Bundle,
    /// Keys from the outer chain's top-level `--crew`/`--seat` routed here.
    pub(in crate::bundle) top_level_sites: BTreeSet<String>,
}

/// Bound read of a chain recipe's own `bundle.json` carried to manifest sealing.
pub(in crate::bundle) struct BoundChainDoc {
    pub(in crate::bundle) held: Held,
    pub(in crate::bundle) digest: String,
    pub(in crate::bundle) bytes: u64,
}

/// Parameter object shared across recursive chain compilation steps.
pub(in crate::bundle) struct ChainCompileCtx<'a> {
    pub(in crate::bundle) engine: &'a Executable,
    pub(in crate::bundle) shelves: &'a Shelves,
    pub(in crate::bundle) roots: (&'a Path, &'a Path),
    pub(in crate::bundle) realm: (Option<&'a str>, Option<&'a Dialect>, RealmLaw),
    pub(in crate::bundle) capabilities: &'a CapabilityContext,
    pub(in crate::bundle) workdir: &'a Path,
}

/// Unified compile entry point for standalone recipes and ordered chains.
/// Performs ONE bound read of `bundle.json` (design D7) and passes that read
/// forward to either chain or standalone compilation so the file cannot be
/// swapped between classification and sealing.
pub(in crate::bundle) fn compile_entry(
    engine: &Executable,
    (dir, shelves): (&Path, &Shelves),
    roots: (&Path, &Path),
    realm: (Option<&str>, Option<&Dialect>, RealmLaw),
    capabilities: &CapabilityContext,
    (workdir, crew): (&Path, Option<CrewInput<'_>>),
    visited: &[PathBuf],
) -> Result<Bundle, CompileError> {
    let canonical = dir
        .canonicalize()
        .map_err(|e| CompileError::Invalid(format!("bundle dir {}: {e}", dir.display())))?;
    let boundary = crate::container::hands_boundary(realm.2.boundary);
    let leaf_read = match bound_input_under(&canonical, "bundle.json", boundary) {
        Ok(bound) => {
            if let Some(parsed) = take_chain_doc(&bound) {
                let ctx = ChainCompileCtx {
                    engine,
                    shelves,
                    roots,
                    realm,
                    capabilities,
                    workdir,
                };
                return compile_chain(&ctx, &canonical, (bound, parsed), crew, visited);
            }
            Ok(bound)
        }
        Err(fault) => Err(fault),
    };
    Bundle::compile_standalone(
        engine,
        (&canonical, shelves, leaf_read),
        roots,
        realm,
        capabilities,
        (workdir, crew),
    )
}

/// Strict in-memory peek: returns `Some(value)` iff `bound` parses strictly as
/// a JSON object declaring `"stages"`.
fn take_chain_doc(bound: &BoundInput) -> Option<Value> {
    let text = std::str::from_utf8(&bound.bytes).ok()?;
    let value = parse_strict(text).ok()?;
    value.as_object()?.contains_key("stages").then_some(value)
}

fn compile_chain(
    ctx: &ChainCompileCtx<'_>,
    dir: &Path,
    (bound, parsed): (BoundInput, Value),
    crew_input: Option<CrewInput<'_>>,
    visited: &[PathBuf],
) -> Result<Bundle, CompileError> {
    check_cycle_and_depth(dir, visited)?;
    let mut stack = visited.to_vec();
    stack.push(dir.to_path_buf());

    let (doc, bound_doc) = parse_chain_doc(dir, bound, parsed)?;
    validate_chain_doc(&doc, &dir.join("bundle.json"))?;

    let crews_dir = super::crew::crews_dir_for(ctx.roots.0);
    let top_crew = crew_input
        .map(|input| input.into_resolved(&crews_dir, ctx.workdir))
        .transpose()?
        .flatten();
    let origin = ctx.shelves.origin(dir)?;
    if doc.stages.iter().any(|stage| stage.junction.is_some()) {
        return junction::compile_junction_chain(
            ctx,
            dir,
            origin,
            doc,
            bound_doc,
            top_crew.as_ref(),
            &stack,
        );
    }
    let (stage_overlays, unmatched_top) = partition_top_crew(&doc.stages, top_crew.as_ref());
    let mut compiled = Vec::with_capacity(doc.stages.len());
    for (idx, stage) in doc.stages.iter().enumerate() {
        let stage_dir = resolve_stage_dir(dir, origin, ctx.shelves, &doc.name, stage)?;
        let overlay = stage_overlays.get(&stage.id);
        let stage_crew = build_stage_crew(stage, overlay, &crews_dir, ctx.workdir)?;
        let top_level_sites = overlay
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let bundle = compile_entry(
            ctx.engine,
            (&stage_dir, ctx.shelves),
            ctx.roots,
            ctx.realm.clone(),
            ctx.capabilities,
            (ctx.workdir, stage_crew.map(CrewInput::Resolved)),
            &stack,
        )?;
        let continue_on = if idx + 1 < doc.stages.len() {
            Some(
                stage
                    .continue_on
                    .clone()
                    .unwrap_or_else(|| "done".to_string()),
            )
        } else {
            None
        };
        compiled.push(CompiledStage {
            id: stage.id.clone(),
            recipe: stage.recipe.clone(),
            continue_on,
            bundle,
            top_level_sites,
        });
    }

    refuse_unmatched_top_crew(&unmatched_top, &compiled)?;
    outline::verify_stage_joints(&doc.name, &compiled)?;
    flatten::flatten_chain(
        ctx,
        dir,
        origin,
        doc,
        bound_doc,
        compiled,
        top_crew.as_ref(),
    )
}

fn check_cycle_and_depth(dir: &Path, visited: &[PathBuf]) -> Result<(), CompileError> {
    if let Some(pos) = visited.iter().position(|p| p == dir) {
        let mut names: Vec<String> = visited[pos..].iter().map(|p| dir_label(p)).collect();
        names.push(dir_label(dir));
        return Err(ChainError::Cycle {
            cycle: names.join(" -> "),
        }
        .into());
    }
    if visited.len() >= MAX_CHAIN_DEPTH {
        let mut names: Vec<String> = visited.iter().map(|p| dir_label(p)).collect();
        names.push(dir_label(dir));
        return Err(ChainError::MaxDepth {
            max: MAX_CHAIN_DEPTH,
            path: names.join(" -> "),
        }
        .into());
    }
    Ok(())
}

fn dir_label(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.display().to_string())
}

fn parse_chain_doc(
    dir: &Path,
    bound: BoundInput,
    parsed: Value,
) -> Result<(ChainRecipeDoc, BoundChainDoc), CompileError> {
    let file = dir.join("bundle.json");
    let digest = sha256_bytes(&bound.bytes);
    let bytes = bound.bytes.len() as u64;
    junction::validate_raw_junction_objects(&parsed, &file)?;
    let doc: ChainRecipeDoc =
        serde_json::from_value(parsed).map_err(|error| ChainError::ParseChainDoc {
            path: file,
            reason: error.to_string(),
        })?;
    Ok((
        doc,
        BoundChainDoc {
            held: bound.held,
            digest,
            bytes,
        },
    ))
}

fn validate_chain_doc(doc: &ChainRecipeDoc, file: &Path) -> Result<(), CompileError> {
    if doc.name.trim().is_empty() {
        return Err(ChainError::EmptyName {
            path: file.to_path_buf(),
        }
        .into());
    }
    if doc.stages.len() < 2 {
        return Err(ChainError::TooFewStages {
            chain: doc.name.clone(),
            count: doc.stages.len(),
        }
        .into());
    }
    let mut seen_ids = BTreeSet::new();
    let last_idx = doc.stages.len() - 1;
    for (index, stage) in doc.stages.iter().enumerate() {
        validate_stage_spec(&doc.name, index, index == last_idx, stage, &mut seen_ids)?;
    }
    if let Some(outline) = &doc.outline {
        outline::validate_outline_syntax(&doc.name, outline)?;
    }
    Ok(())
}

fn validate_stage_spec(
    chain: &str,
    index: usize,
    is_final: bool,
    stage: &StageSpec,
    seen_ids: &mut BTreeSet<String>,
) -> Result<(), CompileError> {
    if !valid_name(&stage.id) {
        return Err(ChainError::InvalidStageId {
            chain: chain.to_string(),
            index,
            id: stage.id.clone(),
        }
        .into());
    }
    if !seen_ids.insert(stage.id.clone()) {
        return Err(ChainError::DuplicateStageId {
            chain: chain.to_string(),
            id: stage.id.clone(),
        }
        .into());
    }
    validate_recipe_name(chain, &stage.id, &stage.recipe)?;
    if let Some(ending) = &stage.continue_on {
        if is_final {
            return Err(ChainError::FinalStageContinueOn {
                chain: chain.to_string(),
                stage: stage.id.clone(),
                ending: ending.clone(),
            }
            .into());
        }
        if ending == "stop" {
            return Err(ChainError::ContinueOnStop {
                chain: chain.to_string(),
                stage: stage.id.clone(),
            }
            .into());
        }
    }
    Ok(())
}

fn validate_recipe_name(chain: &str, stage: &str, recipe: &str) -> Result<(), CompileError> {
    if recipe.is_empty()
        || recipe == "."
        || recipe == ".."
        || recipe.contains('/')
        || recipe.contains('\\')
        || recipe.contains('\0')
    {
        return Err(ChainError::InvalidStageRecipe {
            chain: chain.to_string(),
            stage: stage.to_string(),
            recipe: recipe.to_string(),
            reason: "must be a single recipe directory name without path separators".to_string(),
        }
        .into());
    }
    Ok(())
}

pub(super) fn resolve_stage_dir(
    chain_dir: &Path,
    origin: Origin,
    shelves: &Shelves,
    chain_name: &str,
    stage: &StageSpec,
) -> Result<PathBuf, CompileError> {
    let library = match origin {
        Origin::Personal => shelves.personal_library(chain_dir, &stage.recipe)?,
        Origin::Project | Origin::Folder | Origin::Library => {
            crate::places::base_library(chain_dir)?
        }
    };
    let candidate = library.join(&stage.recipe);
    if !candidate.is_dir() {
        shelves.refuse_personal(origin, chain_dir, &stage.recipe)?;
        return Err(ChainError::UnknownStageRecipe {
            chain: chain_name.to_string(),
            stage: stage.id.clone(),
            recipe: stage.recipe.clone(),
            library,
        }
        .into());
    }
    let resolved = candidate.canonicalize()?;
    if resolved.parent() != Some(library.as_path()) {
        return Err(ChainError::StageRecipeOutsideLibrary {
            chain: chain_name.to_string(),
            stage: stage.id.clone(),
            recipe: stage.recipe.clone(),
            resolved,
            library,
        }
        .into());
    }
    Ok(resolved)
}

type StageOverlays = BTreeMap<String, BTreeMap<String, ResolvedSeatBinding>>;

pub(super) fn partition_top_crew(
    stages: &[StageSpec],
    top_crew: Option<&ResolvedCrew>,
) -> (StageOverlays, Vec<String>) {
    let mut overlays: StageOverlays = BTreeMap::new();
    let mut unmatched = Vec::new();
    let Some(top_crew) = top_crew else {
        return (overlays, unmatched);
    };
    let stage_ids: BTreeSet<&str> = stages.iter().map(|s| s.id.as_str()).collect();
    for (site, binding) in top_crew.bindings() {
        match site.split_once(STAGE_SEPARATOR) {
            Some((stage_id, local)) if stage_ids.contains(stage_id) && !local.is_empty() => {
                overlays
                    .entry(stage_id.to_string())
                    .or_default()
                    .insert(local.to_string(), binding.clone());
            }
            _ => unmatched.push(site.clone()),
        }
    }
    (overlays, unmatched)
}

pub(super) fn load_crew_source(
    raw: &str,
    crews_dir: &Path,
    workdir: &Path,
) -> Result<ResolvedCrew, CompileError> {
    let source = CrewSource::parse(raw)?;
    let req = CrewRequest {
        crew: Some(source),
        ..CrewRequest::default()
    };
    Ok(ResolvedCrew::load(&req, crews_dir, workdir)?)
}

pub(super) fn merge_crew_overlay(
    stage_id: &str,
    base: Option<ResolvedCrew>,
    overlay: Option<&BTreeMap<String, ResolvedSeatBinding>>,
) -> Result<Option<ResolvedCrew>, CrewError> {
    let overlay_empty = overlay.is_none_or(BTreeMap::is_empty);
    if base.is_none() && overlay_empty {
        return Ok(None);
    }
    let mut merged = base
        .as_ref()
        .map(|b| b.bindings().clone())
        .unwrap_or_default();
    if let Some(overlay) = overlay {
        for (site, binding) in overlay {
            if binding.origin == CrewBindingOrigin::ModelFlag && merged.contains_key(site) {
                return Err(CrewError::ConflictingModelAndCrew {
                    seat: brokkr_core::policy::stage_prefixed(stage_id, site),
                });
            }
            merged.insert(site.clone(), binding.clone());
        }
    }
    let name = base.as_ref().and_then(|b| b.name().map(str::to_string));
    let source = base.as_ref().and_then(|b| b.source().cloned());
    Ok(Some(ResolvedCrew::from_parts(name, source, merged)))
}

pub(super) fn build_stage_crew(
    stage: &StageSpec,
    overlay: Option<&BTreeMap<String, ResolvedSeatBinding>>,
    crews_dir: &Path,
    workdir: &Path,
) -> Result<Option<ResolvedCrew>, CompileError> {
    let base = stage
        .crew
        .as_deref()
        .map(|raw| load_crew_source(raw, crews_dir, workdir))
        .transpose()?;
    Ok(merge_crew_overlay(&stage.id, base, overlay)?)
}

fn refuse_unmatched_top_crew(
    unmatched: &[String],
    compiled: &[CompiledStage],
) -> Result<(), CompileError> {
    if unmatched.is_empty() {
        return Ok(());
    }
    let mut known = Vec::new();
    for stage in compiled {
        for site in stage.bundle.seats.keys() {
            known.push(brokkr_core::policy::stage_prefixed(&stage.id, site));
        }
    }
    Err(CrewError::UnknownSeats {
        unknown: unmatched.to_vec(),
        known,
    }
    .into())
}
