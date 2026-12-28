//! Loading crew files and building [`ResolvedCrew`] (decision 0136 rulings 3-7).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::canonical::{sha256_bytes, sha256_hex};
use brokkr_core::crew::{
    CrewBindingOrigin, CrewBindingRecord, CrewFileKind, CrewFileOrigin, CrewManifestRecord,
};
use serde::Serialize;
use serde_json::Value;

use super::parse;
use super::{CrewError, CrewRequest, CrewSeatSpec, CrewSource, DEFAULT_CREWS_DIR};
use crate::agents::crew::CrewAgentOverlay;
use crate::agents::{valid_name, NAME_GRAMMAR};

/// What a resolved seat binding applies: a full crew spec or a bounded
/// declared-model pin (decision 0136; decision 0181).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SeatBindingKind {
    Crew(CrewSeatSpec),
    DeclaredModel(String),
}

/// One merged binding ready for `SiteCompiler`, carrying its origin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ResolvedSeatBinding {
    pub(crate) origin: CrewBindingOrigin,
    pub(crate) kind: SeatBindingKind,
}

impl ResolvedSeatBinding {
    pub(crate) fn binds_execution(&self) -> bool {
        match &self.kind {
            SeatBindingKind::Crew(spec) => spec.binds_execution(),
            SeatBindingKind::DeclaredModel(_) => true,
        }
    }

    pub(crate) fn agent(&self) -> Option<&str> {
        match &self.kind {
            SeatBindingKind::Crew(spec) => spec.agent.as_deref(),
            SeatBindingKind::DeclaredModel(_) => None,
        }
    }

    pub(crate) fn agent_overlay(&self) -> CrewAgentOverlay {
        match &self.kind {
            SeatBindingKind::Crew(spec) => CrewAgentOverlay::CrewReplace {
                models: spec.models.clone(),
                efforts: spec.efforts.clone(),
                uniform_effort: spec.uniform_effort.clone(),
            },
            SeatBindingKind::DeclaredModel(model) => CrewAgentOverlay::DeclaredModel(model.clone()),
        }
    }

    pub(crate) fn limits(&self) -> Option<brokkr_core::crew::CrewLimits> {
        match &self.kind {
            SeatBindingKind::Crew(spec) => spec.limits,
            SeatBindingKind::DeclaredModel(_) => None,
        }
    }

    fn to_record(&self, resolved_efforts: Option<&BTreeMap<String, String>>) -> CrewBindingRecord {
        match &self.kind {
            SeatBindingKind::Crew(spec) => {
                let efforts = match (&spec.efforts, &spec.uniform_effort) {
                    (Some(map), _) => Some(map.clone()),
                    (None, Some(_)) => resolved_efforts.cloned(),
                    (None, None) => None,
                };
                CrewBindingRecord {
                    origin: self.origin,
                    agent: spec.agent.clone(),
                    models: spec.models.clone(),
                    efforts,
                    limits: spec.limits,
                }
            }
            SeatBindingKind::DeclaredModel(model) => CrewBindingRecord {
                origin: self.origin,
                agent: None,
                models: Some(vec![model.clone()]),
                efforts: resolved_efforts.filter(|m| !m.is_empty()).cloned(),
                limits: None,
            },
        }
    }
}

/// The loaded and precedence-merged crew for one compilation.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedCrew {
    name: Option<String>,
    source: Option<CrewFileOrigin>,
    bindings: BTreeMap<String, ResolvedSeatBinding>,
    resolved_records: BTreeMap<String, CrewBindingRecord>,
    known_sites: Vec<String>,
}

impl ResolvedCrew {
    /// Load `--crew` (if any) and merge `--seat` CLI flags on top (whole-seat
    /// replacement: `extends < --crew < --seat`, decision 0136 ruling 5).
    pub(crate) fn load(
        request: &CrewRequest,
        crews_dir: &Path,
        workdir: &Path,
    ) -> Result<ResolvedCrew, CrewError> {
        let mut name = None;
        let mut source = None;
        let mut bindings = BTreeMap::new();

        if let Some(crew_source) = &request.crew {
            let loaded = load_crew_file(crew_source, crews_dir, workdir)?;
            name = Some(loaded.name);
            source = Some(loaded.origin);
            for (site, spec) in loaded.seats {
                bindings.insert(
                    site,
                    ResolvedSeatBinding {
                        origin: CrewBindingOrigin::CrewFile,
                        kind: SeatBindingKind::Crew(spec),
                    },
                );
            }
        }

        for (site, spec) in &request.seats {
            parse::validate_site_address(site, site)?;
            spec.validate(site, "CLI --seat flag")?;
            // Whole-seat replacement: CLI --seat replaces any --crew binding
            // for this site without implicit field-by-field merge surprises.
            bindings.insert(
                site.clone(),
                ResolvedSeatBinding {
                    origin: CrewBindingOrigin::CliFlag,
                    kind: SeatBindingKind::Crew(spec.clone()),
                },
            );
        }

        for (site, model) in &request.models {
            if request.seats.contains_key(site) {
                return Err(CrewError::ConflictingModelAndSeatFlag { seat: site.clone() });
            }
            if bindings.contains_key(site) {
                return Err(CrewError::ConflictingModelAndCrew { seat: site.clone() });
            }
            parse::validate_model_site_address(site, site)?;
            parse::validate_model_name(model, model)?;
            bindings.insert(
                site.clone(),
                ResolvedSeatBinding {
                    origin: CrewBindingOrigin::ModelFlag,
                    kind: SeatBindingKind::DeclaredModel(model.clone()),
                },
            );
        }

        Ok(ResolvedCrew {
            name,
            source,
            bindings,
            resolved_records: BTreeMap::new(),
            known_sites: Vec::new(),
        })
    }

    pub(crate) fn record_known(&mut self, site: &str) {
        self.known_sites.push(site.to_string());
    }

    pub(crate) fn binding_for(&self, site: &str) -> Option<&ResolvedSeatBinding> {
        self.bindings.get(site)
    }

    pub(crate) fn mark_matched(
        &mut self,
        site: &str,
        resolved_efforts: Option<&BTreeMap<String, String>>,
    ) {
        if let Some(binding) = self.bindings.get(site) {
            self.resolved_records
                .insert(site.to_string(), binding.to_record(resolved_efforts));
        }
    }

    /// Refuse any crew/CLI seat binding that did not match a declared site in
    /// the recipe (fail-closed, decision 0136 ruling 3).
    pub(crate) fn refuse_unmatched(&self) -> Result<(), CrewError> {
        let unknown: Vec<String> = self
            .bindings
            .keys()
            .filter(|site| !self.resolved_records.contains_key(*site))
            .cloned()
            .collect();
        if unknown.is_empty() {
            return Ok(());
        }
        let mut known = self.known_sites.clone();
        known.sort();
        known.dedup();
        Err(CrewError::UnknownSeats { unknown, known })
    }

    /// Build the manifest pin record once compilation has bound every site.
    pub(crate) fn pin(&self, base_recipe_digest: String) -> CrewManifestRecord {
        CrewManifestRecord {
            base_recipe_digest,
            name: self.name.clone(),
            source: self.source.clone(),
            bindings: self.resolved_records.clone(),
        }
    }

    /// Construct a [`ResolvedCrew`] from already-loaded parts (used when
    /// merging a chain stage's declared crew with top-level overrides).
    pub(in crate::bundle) fn from_parts(
        name: Option<String>,
        source: Option<CrewFileOrigin>,
        bindings: BTreeMap<String, ResolvedSeatBinding>,
    ) -> Self {
        Self {
            name,
            source,
            bindings,
            resolved_records: BTreeMap::new(),
            known_sites: Vec::new(),
        }
    }

    pub(in crate::bundle) fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub(in crate::bundle) fn source(&self) -> Option<&CrewFileOrigin> {
        self.source.as_ref()
    }

    pub(in crate::bundle) fn bindings(&self) -> &BTreeMap<String, ResolvedSeatBinding> {
        &self.bindings
    }

    /// Canonical SHA-256 key over this crew's resolved name, file origin, and
    /// effective seat bindings (used to deduplicate junction arm crews against
    /// target defaults after precedence resolution).
    pub(in crate::bundle) fn canonical_key(&self) -> String {
        #[derive(Serialize)]
        struct CanonicalCrewKey<'a> {
            name: Option<&'a str>,
            source: Option<&'a CrewFileOrigin>,
            bindings: &'a BTreeMap<String, ResolvedSeatBinding>,
        }
        let val = serde_json::to_value(CanonicalCrewKey {
            name: self.name.as_deref(),
            source: self.source.as_ref(),
            bindings: &self.bindings,
        })
        .expect("canonical crew key serializes");
        sha256_hex(&val)
    }
}

/// Either a raw CLI/launch [`CrewRequest`] or an already-loaded [`ResolvedCrew`]
/// (e.g., a chain stage's merged crew, decision 0136 Slice 2).
pub(in crate::bundle) enum CrewInput<'a> {
    Request(&'a CrewRequest),
    Resolved(ResolvedCrew),
}

impl CrewInput<'_> {
    pub(in crate::bundle) fn into_resolved(
        self,
        crews_dir: &Path,
        workdir: &Path,
    ) -> Result<Option<ResolvedCrew>, CrewError> {
        match self {
            CrewInput::Request(req) if req.is_empty() => Ok(None),
            CrewInput::Request(req) => ResolvedCrew::load(req, crews_dir, workdir).map(Some),
            CrewInput::Resolved(resolved) if resolved.bindings.is_empty() => Ok(None),
            CrewInput::Resolved(resolved) => Ok(Some(resolved)),
        }
    }
}

struct LoadedCrewFile {
    name: String,
    origin: CrewFileOrigin,
    seats: BTreeMap<String, CrewSeatSpec>,
}

fn load_crew_file(
    source: &CrewSource,
    crews_dir: &Path,
    workdir: &Path,
) -> Result<LoadedCrewFile, CrewError> {
    let (kind, path, reference, expected_name) = match source {
        CrewSource::Name(name) => (
            CrewFileKind::Library,
            crews_dir.join(format!("{name}.json")),
            name.clone(),
            Some(name.as_str()),
        ),
        CrewSource::Path(raw_path) => (
            CrewFileKind::Path,
            workdir.join(raw_path),
            raw_path.display().to_string(),
            None,
        ),
    };
    let bytes = crate::admission::read_regular_file(&path).map_err(|source| {
        if source.kind() == std::io::ErrorKind::NotFound {
            CrewError::MissingCrewFile { path: path.clone() }
        } else {
            CrewError::ReadCrewFile {
                path: path.clone(),
                source,
            }
        }
    })?;
    let digest = sha256_bytes(&bytes);
    let parsed = parse::crew_file(&bytes, &path)?;
    let resolved_name = resolve_crew_name(&path, parsed.name, expected_name)?;
    let _ = parsed.description;
    if parsed.seats.is_empty() {
        return Err(CrewError::EmptySeats { path });
    }
    let mut seats = BTreeMap::new();
    for (site, raw_spec) in parsed.seats {
        parse::validate_site_address(&site, &site)?;
        let spec = raw_spec.into_spec();
        spec.validate(&site, "crew file")?;
        seats.insert(site, spec);
    }
    Ok(LoadedCrewFile {
        name: resolved_name,
        origin: CrewFileOrigin {
            kind,
            reference,
            sha256: digest,
        },
        seats,
    })
}

fn resolve_crew_name(
    path: &Path,
    declared: Option<String>,
    expected: Option<&str>,
) -> Result<String, CrewError> {
    if let Some(expected) = expected {
        if let Some(declared) = declared {
            if declared != expected {
                return Err(CrewError::NameMismatch {
                    path: path.to_path_buf(),
                    declared,
                    expected: expected.to_string(),
                });
            }
        }
        return Ok(expected.to_string());
    }
    if let Some(declared) = declared {
        if !valid_name(&declared) {
            return Err(CrewError::ParseCrewFile {
                path: path.to_path_buf(),
                reason: format!("'name' '{declared}' does not match {NAME_GRAMMAR}"),
            });
        }
        return Ok(declared);
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| CrewError::ParseCrewFile {
            path: path.to_path_buf(),
            reason: "crew file declares no 'name' and its filename stem is empty or contains \
                     control characters"
                .to_string(),
        })?;
    Ok(stem.to_string())
}

/// Default `crews/` directory beside the library's `agents/` root.
pub(crate) fn crews_dir_for(library_root: &Path) -> PathBuf {
    library_root
        .parent()
        .unwrap_or(Path::new(""))
        .join(DEFAULT_CREWS_DIR)
}

/// Crew-specific diff diagnostic for `Engine::resumed` when a run's pinned
/// manifest and the recompiled bundle differ (decision 0136 ruling 7).
pub(crate) fn manifest_diff(pinned: &Value, current: &Value) -> Option<String> {
    let describe = |val: &Value| {
        serde_json::from_value::<CrewManifestRecord>(val.clone())
            .map(|record| record.label())
            .unwrap_or_else(|_| val.to_string())
    };
    match (pinned.get("crew"), current.get("crew")) {
        (Some(was), None) => Some(format!(
            "crew differs: the run pinned crew '{}' and the bundle compiled with no crew — \
             resume with the same --crew/--seat/--model flags the run started with",
            describe(was)
        )),
        (None, Some(now)) => Some(format!(
            "crew differs: the run pinned no crew and the bundle compiled with crew '{}'",
            describe(now)
        )),
        (Some(was), Some(now)) if was != now => Some(format!(
            "crew differs: the run pinned crew '{}' and the bundle compiled with crew '{}' \
             (bindings, crew file digest, or binding origin changed)",
            describe(was),
            describe(now)
        )),
        _ => None,
    }
}
