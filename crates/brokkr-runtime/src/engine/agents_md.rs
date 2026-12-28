//! Operated-repository `AGENTS.md` loading, fail-closed validation, driver
//! input threading, and `effect/started` journaling (decision 0187).
//!
//! Reads ONLY `<workdir>/AGENTS.md` — never walks parent directories, never
//! reads operator/installation paths (`HOME`, `XDG_CONFIG_HOME`, environment
//! variables), never falls back to harness-native filenames (`CLAUDE.md`, etc.),
//! and refuses symlinks (`O_NOFOLLOW`), non-regular files, files over 64 KiB,
//! NUL bytes, and invalid UTF-8 fail-closed before any driver spawns.
//!
//! Pure-`exec` and dialect-only attempts never receive repository `AGENTS.md`:
//! they skip loading `<workdir>/AGENTS.md` (so an invalid file never blocks
//! exec-only seats) and omit `agents_md` on `effect/started`. Mixed panels and
//! sequences record `agents_md_sites` naming only the receiving sites.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use brokkr_core::agents_md::{
    validate_bytes, AgentsMdContentError, AgentsMdDocument, AgentsMdRecord, FILENAME, MAX_BYTES,
    SITES_FIELD,
};
use brokkr_protocol::adapter_data::AGENTS_MD_TEXT;
use rustix::fs::{fstat, open, FileType, Mode, OFlags};
use rustix::io::Errno;
use serde_json::{json, Value};
use thiserror::Error;

use super::dispatch::Dispatch;
use super::selection::{argv_for, Selection};
use super::{Engine, EngineError};
use crate::bundle::{ExecutableBody, Invocation, PanelMember, SequenceStep, StepBody};

/// Outcome of loading `<workdir>/AGENTS.md` for one seat attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LoadedAgentsMd {
    Present(AgentsMdDocument),
    Absent,
}

impl LoadedAgentsMd {
    /// The typed journal record written to `effect/started.agents_md`.
    pub(super) fn record(&self) -> AgentsMdRecord {
        match self {
            Self::Present(doc) => doc.record(),
            Self::Absent => AgentsMdRecord::Absent,
        }
    }
}

/// Which executing sites of an attempt receive `<workdir>/AGENTS.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DeliveryPlan {
    /// No executing site receives `AGENTS.md` (pure `exec` or dialect-only).
    None,
    /// Every executing site receives `AGENTS.md`.
    All,
    /// Mixed panel/sequence: only these site tags receive `AGENTS.md`.
    Sites(Vec<String>),
}

impl DeliveryPlan {
    pub(super) fn of(body: ExecutableBody<'_>, selection: &Selection) -> Self {
        match body {
            ExecutableBody::Invocation(Invocation::Single { command, .. }) => {
                if command_receives_agents_md(argv_for(selection, &None, command)) {
                    Self::All
                } else {
                    Self::None
                }
            }
            ExecutableBody::Invocation(Invocation::Panel { members, .. }) => {
                let mut receiving = Vec::new();
                let mut suppressed = false;
                collect_panel_sites(members, None, selection, &mut receiving, &mut suppressed);
                Self::from_partition(receiving, suppressed)
            }
            ExecutableBody::Sequence { steps } => {
                let mut receiving = Vec::new();
                let mut suppressed = false;
                for step in steps {
                    collect_step_sites(step, selection, &mut receiving, &mut suppressed);
                }
                Self::from_partition(receiving, suppressed)
            }
        }
    }

    fn from_partition(receiving: Vec<String>, suppressed: bool) -> Self {
        if receiving.is_empty() {
            Self::None
        } else if suppressed {
            Self::Sites(receiving)
        } else {
            Self::All
        }
    }
}

fn collect_step_sites(
    step: &SequenceStep,
    selection: &Selection,
    receiving: &mut Vec<String>,
    suppressed: &mut bool,
) {
    match &step.body {
        StepBody::Dialect { .. } => *suppressed = true,
        StepBody::Invocation(Invocation::Single { command, .. }) => {
            let site = Some(step.name.clone());
            if command_receives_agents_md(argv_for(selection, &site, command)) {
                receiving.push(step.name.clone());
            } else {
                *suppressed = true;
            }
        }
        StepBody::Invocation(Invocation::Panel { members, .. }) => {
            collect_panel_sites(members, Some(&step.name), selection, receiving, suppressed);
        }
    }
}

fn command_receives_agents_md(command: &[String]) -> bool {
    !crate::argv::Dispatch::of(command).is_exec()
}

fn collect_panel_sites(
    members: &[PanelMember],
    prefix: Option<&str>,
    selection: &Selection,
    receiving: &mut Vec<String>,
    suppressed: &mut bool,
) {
    for member in members {
        let tag = match prefix {
            Some(step) => format!("{step}:{}", member.name),
            None => member.name.clone(),
        };
        let site = Some(tag.clone());
        let command = argv_for(selection, &site, &member.command);
        if command_receives_agents_md(command) {
            receiving.push(tag);
        } else {
            *suppressed = true;
        }
    }
}

/// Prepared `AGENTS.md` state for one attempt or cool-down probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PreparedAgentsMd {
    delivery: DeliveryPlan,
    loaded: Option<LoadedAgentsMd>,
}

impl PreparedAgentsMd {
    /// Prepare `<workdir>/AGENTS.md` for `body` under `selection`, always
    /// removing any pre-existing private key from `input` first.
    pub(super) fn prepare(
        workdir: &Path,
        body: ExecutableBody<'_>,
        selection: &Selection,
        input: &mut Value,
    ) -> Result<Self, AgentsMdLoadError> {
        clear_input(input);
        let delivery = DeliveryPlan::of(body, selection);
        if delivery == DeliveryPlan::None {
            return Ok(Self {
                delivery,
                loaded: None,
            });
        }
        let loaded = load(workdir)?;
        stamp_input(&loaded, input);
        Ok(Self {
            delivery,
            loaded: Some(loaded),
        })
    }

    /// Stamp typed `agents_md` (and `agents_md_sites` when mixed) onto an
    /// `effect/started` payload (decision 0187 ruling 4).
    pub(super) fn stamp_started(&self, started: &mut Value) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        started["agents_md"] =
            serde_json::to_value(loaded.record()).expect("AgentsMdRecord serializes to JSON");
        if let DeliveryPlan::Sites(sites) = &self.delivery {
            started[SITES_FIELD] = json!(sites);
        }
    }
}

/// Prepare `<workdir>/AGENTS.md` for a dispatched attempt, journaling a
/// fail-closed dispatch precondition refusal when the file is invalid.
pub(super) fn prepare_dispatch(
    engine: &mut Engine,
    at: &Dispatch<'_>,
    selection: &Selection,
    input: &mut Value,
) -> Result<Option<PreparedAgentsMd>, EngineError> {
    match PreparedAgentsMd::prepare(&engine.repo, at.body, selection, input) {
        Ok(prepared) => Ok(Some(prepared)),
        Err(refusal) => {
            engine.refuse_dispatch_precondition(at.effect_id, &refusal.to_string())?;
            Ok(None)
        }
    }
}

/// Why `<workdir>/AGENTS.md` could not be loaded safely before dispatch.
#[derive(Debug, Error)]
pub(super) enum AgentsMdLoadError {
    #[error("refusing AGENTS.md: symbolic links are not followed")]
    Symlink,
    #[error("refusing AGENTS.md: expected a regular file")]
    NotRegularFile,
    #[error("could not read AGENTS.md: {0}")]
    Read(#[source] io::Error),
    #[error("refusing {0}")]
    Content(#[from] AgentsMdContentError),
}

/// Load `<workdir>/AGENTS.md` fail-closed with `O_NOFOLLOW | O_NONBLOCK`.
pub(super) fn load(workdir: &Path) -> Result<LoadedAgentsMd, AgentsMdLoadError> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match open(workdir.join(FILENAME), flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(LoadedAgentsMd::Absent),
        Err(Errno::LOOP) => return Err(AgentsMdLoadError::Symlink),
        Err(err) => return Err(AgentsMdLoadError::Read(io::Error::from(err))),
    };
    let stat = fstat(&fd).expect("opened AGENTS.md descriptor is valid");
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(AgentsMdLoadError::NotRegularFile);
    }
    load_reader(File::from(fd))
}

fn load_reader(reader: impl Read) -> Result<LoadedAgentsMd, AgentsMdLoadError> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_BYTES as u64) + 1)
        .read_to_end(&mut bytes)
        .map_err(AgentsMdLoadError::Read)?;
    let doc = validate_bytes(&bytes)?;
    Ok(LoadedAgentsMd::Present(doc))
}

fn clear_input(input: &mut Value) {
    if let Some(object) = input.as_object_mut() {
        object.remove(AGENTS_MD_TEXT);
    }
}

/// Stamp the engine-verified `AGENTS.md` text onto a driver input (outside
/// `input_digest`), always removing any pre-existing key first.
pub(super) fn stamp_input(loaded: &LoadedAgentsMd, input: &mut Value) {
    clear_input(input);
    if let (LoadedAgentsMd::Present(doc), Some(object)) = (loaded, input.as_object_mut()) {
        object.insert(AGENTS_MD_TEXT.to_string(), json!(doc.text()));
    }
}

/// Forward engine-stamped `AGENTS_MD_TEXT` from a seat input onto a model step
/// or panel member input.
pub(super) fn forward_input(target: &mut Value, seat_input: &Value) {
    if let Some(text) = seat_input.get(AGENTS_MD_TEXT) {
        target[AGENTS_MD_TEXT] = text.clone();
    }
}

/// Forward engine-stamped `AGENTS_MD_TEXT` only when `command` is not an
/// `exec` dispatch (decision 0187 ruling 3).
pub(super) fn forward_if_receiving(target: &mut Value, seat_input: &Value, command: &[String]) {
    if command_receives_agents_md(command) {
        forward_input(target, seat_input);
    }
}

/// Remove `AGENTS_MD_TEXT` from a step input when its resolved command is an
/// `exec` dispatch.
pub(super) fn strip_if_exec(input: &mut Value, command: &[String]) {
    if !command_receives_agents_md(command) {
        clear_input(input);
    }
}

#[cfg(test)]
mod tests;
