//! A seat's requested input: the one document the effect's digest covers
//! and recovery rebuilds, composed from the journal, the pinned bundle and
//! the feature alone (#288).
//!
//! The typed seat input composes the context the seat reads, the shape its
//! body runs in, the site marks, the sealed secret bindings, the house rules
//! and the gate-read plan for seats that opt in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use brokkr_core::fold::RunState;
use brokkr_protocol::seat_input::{
    Arrival, MemberPaths, ReturnedFrom, SeatBody, SeatContext, SeatInput, SecretBinding, SiteBody,
    StepBody as StepSite, StepDialect, StepInput,
};
use serde_json::Value;

use super::gate_read::GateReadRequest;
use super::sequence::nearest_change;
use super::{Engine, EngineError};
use crate::agents::Candidate;
use crate::argv::Dispatch;
use crate::bundle::{ExecutableBody, Invocation, PanelMember, SequenceStep, StepBody};
use crate::container::ResultPaths;
use crate::phase_name;

/// Each result file one effect's input names: `<effect><suffix>.json`
/// under the run's [`ResultPaths`], and a panel's members and a sequence's
/// steps each under theirs.
struct EffectResults<'a> {
    paths: ResultPaths,
    effect_id: &'a str,
}

impl EffectResults<'_> {
    fn result(&self, suffix: &str) -> String {
        self.paths.file(self.effect_id, suffix)
    }

    /// The seat's body in its input: one site, or every step in order.
    fn body(&self, body: ExecutableBody<'_>) -> SeatBody {
        match body {
            ExecutableBody::Invocation(invocation) => SeatBody::Site(self.site(invocation, "")),
            ExecutableBody::Sequence { steps } => SeatBody::Sequence {
                steps: steps.iter().map(|step| self.step(step)).collect(),
            },
        }
    }

    /// One invocation's paths, its result file and its members' named
    /// with `suffix` after the effect.
    fn site<C>(&self, invocation: &Invocation<C>, suffix: &str) -> SiteBody {
        match invocation {
            Invocation::Single { role_path, .. } => SiteBody::Single {
                role_path: role_path.to_string_lossy().into_owned(),
                result_path: self.result(suffix),
            },
            Invocation::Panel { members, aggregate } => SiteBody::Panel {
                aggregate: aggregate.input_word().to_string(),
                members: self.members(members, suffix),
            },
        }
    }

    fn members(&self, members: &[PanelMember], prefix: &str) -> BTreeMap<String, MemberPaths> {
        let entry = |member: &PanelMember| {
            let paths = MemberPaths {
                role_path: member.role_path.to_string_lossy().into_owned(),
                result_path: self.result(&format!("{prefix}-{}", member.name)),
            };
            (member.name.clone(), paths)
        };
        members.iter().map(entry).collect()
    }

    /// One sequence step's entry in the requested input, in its form.
    fn step(&self, step: &SequenceStep) -> StepInput {
        let suffix = format!("-{}", step.name);
        let body = match &step.body {
            StepBody::Invocation(invocation) => StepSite::Site(self.site(invocation, &suffix)),
            StepBody::Dialect { execution } => StepSite::Dialect {
                role_path: String::new(),
                result_path: self.result(&suffix),
                dialect: StepDialect {
                    argv: execution.argv.clone(),
                    state: execution.state.clone(),
                },
            },
        };
        StepInput {
            name: step.name.clone(),
            allowed_results: step.results.clone(),
            body,
        }
    }
}

impl Engine {
    /// Seat input is a pure function of (journal, pinned bundle, feature):
    /// recovery rebuilds it and the digest recorded at request time must
    /// match, or the run parks instead of running something else. Its
    /// canonical JSON is [`SeatInput`]'s serde form, so the digest covers
    /// exactly the typed document.
    #[cfg(test)]
    pub(super) fn seat_input(
        &self,
        state: &RunState,
        phase: &str,
        effect_id: &str,
    ) -> Result<Value, EngineError> {
        self.seat_input_with_gate_read(state, phase, effect_id, None)
    }

    /// Build the canonical JSON with the optional gate-read request recovered
    /// from the journal, or planned when the effect is first requested.
    pub(super) fn seat_input_with_gate_read(
        &self,
        state: &RunState,
        phase: &str,
        effect_id: &str,
        gate_read: Option<&GateReadRequest>,
    ) -> Result<Value, EngineError> {
        let input = self.requested_input(state, phase, effect_id, gate_read)?;
        Ok(serde_json::to_value(input).expect("a seat input serializes to a JSON object"))
    }

    fn requested_input(
        &self,
        state: &RunState,
        phase: &str,
        effect_id: &str,
        gate_read: Option<&GateReadRequest>,
    ) -> Result<SeatInput, EngineError> {
        let seat = self.bundle.seats.get(phase).ok_or_else(|| {
            let detail = format!("no seat for phase '{phase}' (compile enforces this)");
            EngineError::Invariant("phase has seat", detail)
        })?;
        let (body, _) = seat
            .body
            .selected(state.strategy_for(phase))
            .ok_or_else(|| {
                let detail = format!("seat '{phase}' selector has no resolved body");
                EngineError::Invariant("selector has body", detail)
            })?;
        let workdir = self.workdir();
        let codex = runs_driver(body, CODEX_DRIVER);
        // A Codex seat's profile is built from its workdir, so a workdir no
        // text can name refuses before any lossy spelling of it is written.
        if codex {
            spelled(&workdir, RunPath::Workdir)?;
        }
        let results = EffectResults {
            paths: self.result_paths(&workdir),
            effect_id,
        };
        let context = self.seat_context(state, phase);
        let read = serde_json::to_value(&context).expect("a seat context serializes");
        let has_change = nearest_change(&read, &self.bundle.chain_state.index, phase).is_some();
        // The mark is part of the requested input, so the digest covers it;
        // a panel or sequence seat has no hands of its own at this label.
        let standing = self.marks().standing(phase);
        let scratch = match self.scratch_dir(&workdir) {
            Some(scratch) => Some(spelled(&scratch, RunPath::Workdir)?.to_string()),
            None => None,
        };
        // Sealed secret bindings (decision 0012): the engine threads
        // exactly two facts to the driver — the declared NAMES and the
        // store PATH, both journal-safe. Values are resolved at spawn
        // time inside the exec driver; no store read exists anywhere in
        // brokkr-runtime. Absent when the seat binds nothing and runs no
        // Codex driver, so pre-0012 bundles rebuild byte-identical seat
        // inputs. A Codex seat is handed the store's path whatever it binds,
        // since its permission profile denies the store (decision 0065 slice
        // two, U9c2), and its names, none or more, carry both on to each
        // panel member and sequence step.
        let secrets = match !seat.secrets.is_empty() || codex {
            true => Some(SecretBinding {
                secrets: seat.secrets.clone(),
                secrets_file: spelled(&self.secrets_store_path(), RunPath::Store)?.to_string(),
            }),
            false => None,
        };
        let house_rules = self.house_rules()?;
        let gate_read = gate_read
            .map(|request| {
                let patch_path = request.patch_path(&self.run_local(), effect_id);
                super::gate_read::input_for_plan(&request.plan, &patch_path)
            })
            .transpose()?;
        Ok(SeatInput {
            feature: self.feature.clone(),
            phase: phase.to_string(),
            seat: phase.to_string(),
            workdir: workdir.to_string_lossy().into_owned(),
            body: results.body(body),
            allowed_results: seat.results.clone(),
            context,
            boundary: standing
                .as_ref()
                .map(|standing| standing.boundary.to_string()),
            hands: standing.as_ref().map(|standing| standing.hands.to_string()),
            scratch_dir: scratch,
            secrets,
            house_rules,
            spec_dialect: self
                .marks()
                .seat_dialect_text(phase, has_change)
                .map(str::to_string),
            gate_read,
        })
    }

    /// The realm's house rules this run's repository reads, if its realm
    /// has any.
    fn house_rules(&self) -> Result<Option<String>, EngineError> {
        let Some(world) = &self.world else {
            return Ok(None);
        };
        let house = match self.store.as_sqlite() {
            Some(sqlite) => world.house_for_in(&self.repo, sqlite),
            None => world.house_for(&self.repo),
        }?;
        Ok(house.map(str::to_string))
    }

    /// The context a seat reads: the run, the decision that brought it
    /// here, the results of the phases before it and, on a return, the
    /// result that sent it back.
    fn seat_context(&self, state: &RunState, phase: &str) -> SeatContext {
        // Triage is the fresh-and-blind chief's office (decision 0041
        // ruling 6). Even on the bounded oversized return or in a later
        // chain stage it receives the commission, current tree, and any
        // same-stage predecessor (such as `intake -> triage`), never
        // `last_decision`, `entry`, `returned_from`, or prior stages' results.
        let index = &self.bundle.chain_state.index;
        let is_triage = index.is_office(phase, phase_name::TRIAGE);
        let current = self
            .bundle
            .machine
            .phases
            .iter()
            .position(|known| known == phase)
            .unwrap_or_default();
        let current_stage = index.get(phase).map(|entry| entry.stage_id.as_str());
        let results = self.bundle.machine.phases[..current]
            .iter()
            .filter(|earlier| {
                !is_triage
                    || index.get(earlier).map(|entry| entry.stage_id.as_str()) == current_stage
            })
            .filter_map(|earlier| {
                (state.phase_results.get(earlier)).map(|result| (earlier.clone(), result.clone()))
            })
            .collect();
        SeatContext {
            run_id: self.run_id.clone(),
            arrival: (!is_triage).then(|| self.arrival(state, phase)),
            results,
        }
    }

    /// How a seat other than triage arrived. Reforging (decision 0022): a
    /// seat the run RETURNS to receives the result that sent it back — the
    /// review's findings, severities and notes reach the implementer who
    /// has to answer them, because a precise finding is only useful to
    /// whoever reads it. A seat on its FIRST visit of the run gets nothing
    /// new, so a run that never revisits builds the input, and the digest,
    /// it always built.
    fn arrival(&self, state: &RunState, phase: &str) -> Arrival {
        let returned = self.entry.is_some()
            && state.last_decision.as_ref().is_some_and(|decision| {
                brokkr_core::policy::Direction::of(
                    &self.bundle.machine.phases,
                    &decision.from,
                    phase,
                ) == Some(brokkr_core::policy::Direction::Return)
            });
        let revisited = state.visits.get(phase).copied().unwrap_or(0) > 1 || returned;
        Arrival {
            last_decision: state.last_decision.clone(),
            entry: self.entry.clone(),
            returned_from: revisited.then(|| ReturnedFrom {
                phase: state.last_decision.as_ref().map(|d| d.from.clone()),
                result: state.last_result.clone(),
            }),
        }
    }
}

/// A run path refused because it is not valid UTF-8 (decision 0065 slice
/// two, U9c2). A seat's input is JSON text, and a lossy spelling names
/// another file: a Codex profile denying it would leave the real store
/// readable. So the path is refused, never converted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "the {} '{}' is not valid UTF-8, so a seat's input could only name another path; the \
     seat is refused before it is requested (decision 0065 slice two, U9c2)",
    .which.named(),
    .path.display()
)]
pub struct Unspelled {
    pub(super) which: RunPath,
    pub(super) path: PathBuf,
}

/// Which run path a seat's input could not name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunPath {
    Workdir,
    Store,
    GateReadPatch,
}

impl RunPath {
    fn named(self) -> &'static str {
        match self {
            Self::Workdir => "seat's workdir",
            Self::Store => "secrets store's path",
            Self::GateReadPatch => "gate-read patch summary path",
        }
    }
}

/// `path` as the text a seat's input carries, or refused as `which`.
pub(super) fn spelled(path: &Path, which: RunPath) -> Result<&str, Unspelled> {
    path.to_str().ok_or_else(|| Unspelled {
        which,
        path: path.to_path_buf(),
    })
}

const CODEX_DRIVER: &str = "codex";

/// Whether the selected command dispatches the Codex driver.
pub(super) fn dispatches_codex(command: &[String]) -> bool {
    dispatches_driver(command, CODEX_DRIVER)
}

fn dispatches_driver(command: &[String], expected: &str) -> bool {
    matches!(
        Dispatch::of(command),
        Dispatch::Driver { kind, .. } if kind == expected
    )
}

/// Whether any site in the body can dispatch this driver.
fn runs_driver(body: ExecutableBody<'_>, kind: &str) -> bool {
    match body {
        ExecutableBody::Invocation(invocation) => invokes_driver(invocation, kind),
        ExecutableBody::Sequence { steps } => steps.iter().any(|step| match &step.body {
            StepBody::Invocation(invocation) => invokes_driver(invocation, kind),
            StepBody::Dialect { .. } => false,
        }),
    }
}

/// Whether `invocation` runs this driver at any site: an inline command,
/// or any agent candidate's, a fallback's included, that dispatches it. A
/// candidate's harness is the one its dispatched command runs, never its
/// provider's name (operator ruling of 2026-10-23).
fn invokes_driver<C>(invocation: &Invocation<C>, expected: &str) -> bool {
    let includes = |command: &[String], candidates: &[Candidate]| {
        dispatches_driver(command, expected)
            || candidates
                .iter()
                .any(|candidate| dispatches_driver(&candidate.argv, expected))
    };
    match invocation {
        Invocation::Single {
            command,
            candidates,
            ..
        } => includes(command, candidates),
        Invocation::Panel { members, .. } => members
            .iter()
            .any(|member| includes(&member.command, &member.candidates)),
    }
}

#[cfg(test)]
mod tests;
