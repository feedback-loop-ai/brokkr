//! Typed-tree crew binding helpers connecting [`ResolvedCrew`] to
//! [`SiteCompiler`], `resolve_reference`, `compile_seat`, and `Bundle::assemble`
//! (decision 0136 rulings 4-7, `#349` alignment).

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::canonical::sha256_hex;
use brokkr_core::chain::ChainManifestRecord;
use brokkr_core::crew::CrewManifestRecord;
use brokkr_core::realms::Boundary;
use serde_json::Value;

use super::{CrewError, ResolvedCrew};
use crate::agents::crew::{report_bound_in, BoundReportError, ReportContext};
use crate::agents::{Availability, LocalTools, Report};
use crate::bundle::parse::SiteCompiler;
use crate::bundle::reference::agent_name;
use crate::bundle::site_form::{CaseShape, MemberShape, SeatShape, StepShape};
use crate::bundle::{CompileError, Limits};

/// Check and apply any crew binding for a top-level seat `phase`, returning
/// the effective [`SeatShape`] (`Inline` promotes to `Agent` when the crew
/// swaps the seat to a named library agent).
pub(in crate::bundle) fn check_seat_binding(
    crew: Option<&mut ResolvedCrew>,
    phase: &str,
    shape: SeatShape,
) -> Result<SeatShape, CompileError> {
    let Some(crew) = crew else {
        return Ok(shape);
    };
    crew.record_known(phase);
    let Some(binding) = crew.binding_for(phase) else {
        return Ok(shape);
    };
    let binds_exec = binding.spec.binds_execution();
    let has_agent = binding.spec.agent.is_some();
    match shape {
        SeatShape::Agent => Ok(SeatShape::Agent),
        SeatShape::Inline => {
            if has_agent {
                Ok(SeatShape::Agent)
            } else if binds_exec {
                Err(CompileError::Crew(CrewError::InlineRequiresAgent {
                    site: phase.to_string(),
                }))
            } else {
                crew.mark_matched(phase, None);
                Ok(SeatShape::Inline)
            }
        }
        SeatShape::Panel => check_container_seat(crew, phase, shape, "panel", binds_exec),
        SeatShape::Sequence => check_container_seat(crew, phase, shape, "sequence", binds_exec),
        SeatShape::Select => check_container_seat(crew, phase, shape, "select", binds_exec),
    }
}

fn check_container_seat(
    crew: &mut ResolvedCrew,
    phase: &str,
    shape: SeatShape,
    kind: &'static str,
    binds_exec: bool,
) -> Result<SeatShape, CompileError> {
    if binds_exec {
        return Err(CompileError::Crew(CrewError::ContainerSite {
            site: phase.to_string(),
            shape: kind,
        }));
    }
    crew.mark_matched(phase, None);
    Ok(shape)
}

enum NestedKind {
    Agent,
    Inline,
    Container(&'static str),
}

/// Shared crew check for any nested site (select case, panel member, or
/// sequence step): refuses `limits`, refuses container targets, and promotes
/// an inline site to agent-backed when the crew supplies `agent`.
fn check_nested(
    crew: Option<&mut ResolvedCrew>,
    site: &str,
    kind: NestedKind,
) -> Result<bool, CompileError> {
    let Some(crew) = crew else {
        return Ok(false);
    };
    crew.record_known(site);
    let Some(binding) = crew.binding_for(site) else {
        return Ok(false);
    };
    if binding.spec.limits.is_some() {
        return Err(CompileError::Crew(CrewError::MemberLimits {
            site: site.to_string(),
        }));
    }
    match kind {
        NestedKind::Agent => Ok(false),
        NestedKind::Inline if binding.spec.agent.is_some() => Ok(true),
        NestedKind::Inline => Err(CompileError::Crew(CrewError::InlineRequiresAgent {
            site: site.to_string(),
        })),
        NestedKind::Container(shape) => Err(CompileError::Crew(CrewError::ContainerSite {
            site: site.to_string(),
            shape,
        })),
    }
}

/// Check any crew binding for a `select` case `<phase>:<case>`.
pub(in crate::bundle) fn check_case_binding(
    crew: Option<&mut ResolvedCrew>,
    what: &str,
    shape: CaseShape,
) -> Result<CaseShape, CompileError> {
    let kind = match shape {
        CaseShape::Agent => NestedKind::Agent,
        CaseShape::Inline => NestedKind::Inline,
        CaseShape::Panel => NestedKind::Container("panel"),
        CaseShape::Sequence => NestedKind::Container("sequence"),
    };
    Ok(if check_nested(crew, what, kind)? {
        CaseShape::Agent
    } else {
        shape
    })
}

/// Check any crew binding for a panel member `<what>:<member>`.
pub(in crate::bundle) fn check_member_binding(
    crew: Option<&mut ResolvedCrew>,
    site: &str,
    shape: MemberShape,
) -> Result<MemberShape, CompileError> {
    let kind = match shape {
        MemberShape::Agent => NestedKind::Agent,
        MemberShape::Inline => NestedKind::Inline,
    };
    Ok(if check_nested(crew, site, kind)? {
        MemberShape::Agent
    } else {
        shape
    })
}

/// Check any crew binding for a sequence step `<phase>:<step>`.
pub(in crate::bundle) fn check_step_binding(
    crew: Option<&mut ResolvedCrew>,
    what: &str,
    shape: StepShape,
) -> Result<StepShape, CompileError> {
    let kind = match shape {
        StepShape::Agent => NestedKind::Agent,
        StepShape::Inline => NestedKind::Inline,
        StepShape::Panel => NestedKind::Container("panel"),
        StepShape::Dialect => NestedKind::Container("dialect"),
    };
    Ok(if check_nested(crew, what, kind)? {
        StepShape::Agent
    } else {
        shape
    })
}

/// Resolve an agent reference for site `what`, applying any crew agent swap
/// and/or typed `models`/`efforts` overlay on a private clone of the agent.
pub(in crate::bundle) fn resolve_bound_report(
    compiler: &mut SiteCompiler<'_>,
    what: &str,
    raw: &Value,
    requested: &LocalTools,
) -> Result<(String, Report), CompileError> {
    let binding = compiler
        .crew
        .as_ref()
        .and_then(|crew| crew.binding_for(what))
        .cloned();
    let name = match binding.as_ref().and_then(|b| b.spec.agent.as_deref()) {
        Some(swapped) => swapped.to_string(),
        None => agent_name(what, raw)?.to_string(),
    };
    let overlay = binding.as_ref().map(|b| b.agent_overlay());
    let (library, adapters) = compiler.agents.agent_roots()?;
    let ctx = ReportContext {
        library,
        adapters,
        availability: &Availability::unspecified(),
        boundary: compiler.boundary,
        requested,
        workdir: compiler.workdir,
    };
    let report = report_bound_in(ctx, &name, overlay.as_ref()).map_err(|error| match error {
        BoundReportError::Resolve(error) => {
            CompileError::Invalid(format!("seat '{what}': {error}"))
        }
        BoundReportError::EffortModelMismatch { model, chain } => {
            CompileError::Crew(CrewError::UnmatchedEffortModel {
                site: what.to_string(),
                model,
                chain,
            })
        }
    })?;
    if let Some(crew) = &mut compiler.crew {
        crew.mark_matched(what, Some(&report.agent.efforts));
    }
    Ok((name, report))
}

/// Apply any crew-specified `limits` override on top of a top-level seat's limits.
pub(in crate::bundle) fn apply_seat_limits(
    base: Limits,
    crew: Option<&ResolvedCrew>,
    phase: &str,
) -> Limits {
    let Some(override_limits) = crew
        .and_then(|crew| crew.binding_for(phase))
        .and_then(|binding| binding.limits())
    else {
        return base;
    };
    Limits {
        max_attempts: override_limits.max_attempts.unwrap_or(base.max_attempts),
        timeout_seconds: override_limits
            .timeout_seconds
            .unwrap_or(base.timeout_seconds),
    }
}

/// Compute the base recipe structural digest (matching `compose/layers.rs`)
/// from the already-walked `manifest` fields (whose `files` map already
/// carries any pinned `@folder/<name>` digest) and attach `manifest["crew"]`
/// when a crew is active (decision 0136 ruling 7).
/// Compute the structural base recipe digest from an assembled manifest
/// (independent of bound launch crews). For chain manifests, includes each
/// stage's base identity so nested base edits move the digest.
pub(in crate::bundle) fn base_recipe_digest_of(
    manifest: &Value,
    chain: Option<&ChainManifestRecord>,
) -> String {
    let mut base = serde_json::json!({
        "engine": manifest["engine"],
        "event_schema": manifest["event_schema"],
        "database_schema": manifest["database_schema"],
        "driver_protocol": manifest["driver_protocol"],
        "bundle_name": manifest["bundle_name"],
        "files": manifest["files"],
    });
    if let Some(chain) = chain {
        let stages: Vec<Value> = chain
            .stages
            .iter()
            .map(|stage| {
                let mut entry = serde_json::json!({
                    "id": stage.id,
                    "recipe": stage.recipe,
                    "base_recipe_digest": stage.base_recipe_digest,
                    "continue_on": stage.continue_on,
                });
                if let Some(junction) = &stage.junction {
                    entry["junction"] = junction_base_structure(junction);
                }
                entry
            })
            .collect();
        base["chain_base"] = serde_json::json!({
            "stages": stages,
            "outline": chain.outline,
        });
    }
    sha256_hex(&base)
}

fn junction_base_structure(junction: &brokkr_core::chain::StageJunctionRecord) -> Value {
    let arms: BTreeMap<&str, Value> = junction
        .on_ending
        .iter()
        .map(|(ending, target)| (ending.as_str(), junction_target_base(target)))
        .collect();
    serde_json::json!({ "on_ending": arms })
}

fn junction_target_base(target: &brokkr_core::chain::JunctionTarget) -> Value {
    match target {
        brokkr_core::chain::JunctionTarget::Stage { stage, .. } => {
            serde_json::json!({"kind": "stage", "stage": stage})
        }
        brokkr_core::chain::JunctionTarget::End { terminal } => {
            serde_json::json!({"kind": "end", "terminal": terminal})
        }
    }
}

pub(in crate::bundle) fn pin_crew_manifest(
    crew: Option<&ResolvedCrew>,
    manifest: &mut Value,
) -> Option<CrewManifestRecord> {
    let crew = crew?;
    let base_recipe_digest = base_recipe_digest_of(manifest, None);
    let pin = crew.pin(base_recipe_digest);
    manifest["crew"] = serde_json::to_value(&pin).expect("crew manifest record serializes");
    Some(pin)
}

type RealmArgs<'a> = (
    Option<&'a str>,
    Option<&'a crate::dialect::Dialect>,
    crate::bundle::RealmLaw,
);

impl crate::bundle::Bundle {
    /// Compile a bundle with an optional launch crew request (decision 0136).
    pub fn compile_with_crew(
        dir: &Path,
        library_root: &Path,
        adapters_root: &Path,
        crew: Option<&super::CrewRequest>,
    ) -> Result<Self, CompileError> {
        let workdir = library_root.parent().unwrap_or(Path::new(""));
        let capabilities = crate::capabilities::CapabilityContext::no_grants(
            crate::capabilities::UNMAPPED,
            workdir,
        );
        Self::compile_as_with_crew(
            &crate::argv::Executable::current(),
            (dir, &crate::places::Shelves::default()),
            (library_root, adapters_root),
            (
                None,
                None,
                crate::bundle::RealmLaw::from(Boundary::Namespace),
            ),
            &capabilities,
            (workdir, crew),
        )
    }

    pub(crate) fn compile_as_with_crew(
        engine: &crate::argv::Executable,
        (dir, shelves): (&Path, &crate::places::Shelves),
        roots: (&Path, &Path),
        realm: RealmArgs<'_>,
        capabilities: &crate::capabilities::CapabilityContext,
        (workdir, crew): (&Path, Option<&super::CrewRequest>),
    ) -> Result<Self, CompileError> {
        // The run's working directory, canonical once here so a declared
        // route overlay's `--patch` value is spelled relative to the same
        // tree the driver resolves it in. An uncanonicalizable directory
        // composes the declaration's own spelling, which the driver's
        // binding check then refuses rather than binding something else.
        let workdir = workdir
            .canonicalize()
            .unwrap_or_else(|_| workdir.to_path_buf());
        let crew_input = crew.map(super::CrewInput::Request);
        crate::bundle::chain::compile_entry(
            engine,
            (dir, shelves),
            roots,
            realm,
            capabilities,
            (&workdir, crew_input),
            &[],
        )
    }

    pub(in crate::bundle) fn compile_standalone(
        engine: &crate::argv::Executable,
        (dir, shelves, leaf_read): (
            &Path,
            &crate::places::Shelves,
            Result<crate::bundle::BoundInput, crate::bundle::InputFault>,
        ),
        roots: (&Path, &Path),
        (realm_name, dialect, law): RealmArgs<'_>,
        capabilities: &crate::capabilities::CapabilityContext,
        (workdir, crew): (&Path, Option<super::CrewInput<'_>>),
    ) -> Result<Self, CompileError> {
        let resolved = crate::bundle::compose::resolve_unsealed_with_leaf_under(
            dir,
            shelves,
            Some(leaf_read),
            crate::container::hands_boundary(law.boundary),
        )?;
        let note = resolved.chain_note();
        let realm = crate::bundle::CompileRealm {
            name: realm_name,
            dialect,
            law,
            crew,
        };
        // A composed bundle's failure is wrapped ONCE with the chain: a
        // capability keeps its raw words, a policy refusal its type. A
        // folder, crew, or chain refusal rises unwrapped.
        Self::assemble(dir, resolved, roots, engine, realm, capabilities, workdir).map_err(
            |error| match (note, error) {
                (Some(note), CompileError::Capability(reason)) => {
                    CompileError::Capability(format!("bundle: {reason} ({note})"))
                }
                (Some(note), CompileError::Policy(error)) => {
                    CompileError::ComposedPolicy(Box::new(error), note)
                }
                (_, error @ CompileError::Folder(_))
                | (_, error @ CompileError::Crew(_))
                | (_, error @ CompileError::Chain(_))
                | (None, error) => error,
                (Some(note), error) => CompileError::Invalid(format!("{error} ({note})")),
            },
        )
    }
}
