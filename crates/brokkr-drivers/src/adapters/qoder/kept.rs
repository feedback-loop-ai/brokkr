//! Qoder's kept, provider-confirmed session identity (decision 0075 level 2):
//! the kept config root, its durable identity/turn marker and the transcript
//! locator beside it.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use brokkr_protocol::adapter_data::AdapterKind;
use brokkr_protocol::DeclaredTranscriptKind;
use serde_json::{Map, Value};

use crate::adapters::step::Emitted;
use crate::adapters::{LaunchHold, LaunchPlan, RootSession};
use crate::drivers::kept_rejoin::{checked_retraction, masks, Decline, Rule};
use crate::secret::BoundSecret;
use crate::transcript::{Kind as TranscriptKind, Locator, Transcript};

pub(crate) const VERSION: &str = "1.2.1";
pub(crate) const REJOIN: Rule = Rule::kept(
    AdapterKind::Qoder,
    DeclaredTranscriptKind::QoderSession,
    VERSION,
);
pub(crate) const MARKER_FILE: &str = ".brokkr-kept-session.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Cold,
    Warm,
}

/// One qoder launch that keeps its session under the engine-owned config root.
#[derive(Debug)]
pub(crate) struct KeptTurn {
    pub(crate) config_dir: PathBuf,
    pub(crate) workdir: String,
    pub(crate) id: String,
    pub(crate) cold_id: String,
    pub(crate) mode: Mode,
    pub(crate) decline: Option<&'static str>,
    pub(crate) qualify: bool,
    pub(crate) version: Option<String>,
}

impl KeptTurn {
    pub(crate) fn is_warm(&self) -> bool {
        self.mode == Mode::Warm
    }

    /// The offered rejoin unqualified before spawn: run the cold replacement
    /// on the engine's fresh id, recording why the offer was declined.
    pub(crate) fn switch_cold(&mut self, reason: Decline) {
        self.mode = Mode::Cold;
        self.id = self.cold_id.clone();
        self.decline = Some(reason.token());
        self.version = None;
    }

    /// The version the installed CLI was observed to be, when it matches the
    /// measured one exactly. Anything else leaves no root to offer next time.
    pub(crate) fn record_version(&mut self, version: String) {
        self.version = Some(version);
    }

    pub(crate) fn decline_token(&self) -> Option<&'static str> {
        self.decline
    }

    pub(crate) fn transcript_locator(&self) -> String {
        transcript_locator(&self.workdir, &self.id)
    }
}

/// Qoder's project directory name for `workdir`: each character outside
/// ASCII alphanumerics becomes `-`, as the CLI writes
/// `<config-dir>/projects/<cwd-slug>/<UUID>.jsonl`.
pub(crate) fn cwd_slug(workdir: &str) -> String {
    let path = if workdir.is_empty() {
        ".".to_string()
    } else {
        workdir.to_string()
    };
    let canonical = Path::new(&path)
        .canonicalize()
        .ok()
        .and_then(|path| path.to_str().map(str::to_string))
        .unwrap_or(path);
    canonical
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect()
}

pub(crate) fn transcript_locator(workdir: &str, id: &str) -> String {
    format!("projects/{}/{id}.jsonl", cwd_slug(workdir))
}

pub(crate) fn marker_path(config_dir: &Path) -> PathBuf {
    config_dir.join(MARKER_FILE)
}

#[derive(Debug, Deserialize, Serialize)]
struct Marker {
    schema: String,
    session_id: String,
    model: String,
    version: Option<String>,
    transcript: String,
    turns: u64,
}

/// Typed failures while publishing, retracting or declining a kept Qoder turn.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum KeptError {
    #[error("qoder cannot publish its kept session address losslessly")]
    MaskedAddress,
    #[error("qoder cannot publish its kept session decline losslessly")]
    MaskedDecline,
    #[error("qoder cannot publish its kept session retraction losslessly")]
    MaskedRetraction,
    #[error("qoder could not persist its kept session marker: {0}")]
    Marker(io::ErrorKind),
}

/// Persist the kept session identity and turn marker under `config_dir`,
/// syncing the file before rename and syncing the parent directory after
/// rename. `turns` advances from a valid marker of the same session, and
/// starts at 1.
pub(crate) fn write_marker(
    config_dir: &Path,
    id: &str,
    model: &str,
    version: Option<&str>,
    transcript: &str,
) -> io::Result<()> {
    write_marker_with(config_dir, id, model, version, transcript, sync_dir)
}

/// [`write_marker`] with a substitutable directory-sync seam so durability
/// failure propagation is tested directly.
pub(super) fn write_marker_with(
    config_dir: &Path,
    id: &str,
    model: &str,
    version: Option<&str>,
    transcript: &str,
    sync_parent: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let marker = Marker {
        schema: "brokkr.qoder-kept-session/v1".to_string(),
        session_id: id.to_string(),
        model: model.to_string(),
        version: version.map(str::to_string),
        transcript: transcript.to_string(),
        turns: previous_turns(config_dir, id).saturating_add(1),
    };
    let bytes = serde_json::to_vec(&marker)?;
    let mut file = tempfile::Builder::new()
        .prefix(".brokkr-kept-marker-")
        .permissions(fs::Permissions::from_mode(0o600))
        .tempfile_in(config_dir)?;
    file.write_all(&bytes)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    file.as_file().sync_all()?;
    file.persist(marker_path(config_dir))
        .map_err(|error| error.error)?;
    sync_parent(config_dir)?;
    Ok(())
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

fn previous_turns(config_dir: &Path, id: &str) -> u64 {
    fs::read(marker_path(config_dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Marker>(&bytes).ok())
        .filter(|marker| marker.session_id == id)
        .map_or(0, |marker| marker.turns)
}

/// The kept session's launch publication, transcript address and marker.
pub(crate) struct KeptRun {
    pub(crate) turn: KeptTurn,
    hold: LaunchHold,
    transcript: Transcript,
    locator: String,
    pub(crate) published: bool,
}

impl KeptRun {
    pub(crate) fn new(turn: KeptTurn) -> Self {
        let locator = turn.transcript_locator();
        let transcript = Transcript::retained(
            TranscriptKind::QoderSession,
            turn.config_dir.clone(),
            &locator,
        );
        let mut plan = LaunchPlan::cold(
            Vec::new(),
            brokkr_core::seat::QODER_TRANSCRIPT_KIND,
            turn.decline_token(),
        );
        plan.rejoining = turn.is_warm().then(|| turn.id.clone());
        plan.harness_version = turn.version.clone();
        let mut hold = LaunchHold::new("qoder", plan);
        let _ = hold.confirm_deferred(&crate::adapters::row::Ident::from_offered(&turn.id));
        Self {
            turn,
            hold,
            transcript,
            locator,
            published: false,
        }
    }

    pub(crate) fn publish(
        &mut self,
        session_meta: &mut Map<String, Value>,
        emit: &mut dyn FnMut(&Emitted),
        bindings: &[BoundSecret],
        model: &str,
    ) -> Result<(), KeptError> {
        if self.published {
            return Ok(());
        }
        let resumed = self.turn.is_warm();
        let root = self
            .turn
            .version
            .as_deref()
            .filter(|version| crate::adapter_data::recordable_version(version))
            .map(|version| {
                RootSession::new(
                    brokkr_core::seat::QODER_TRANSCRIPT_KIND,
                    self.turn.id.clone(),
                    version.to_string(),
                    true,
                )
            });
        let address = self.transcript.value();
        let launch = self
            .hold
            .build_launch_row(resumed, root.as_ref(), Some(&address));
        if masks(AdapterKind::Qoder, &launch, bindings) {
            return Err(KeptError::MaskedAddress);
        }
        write_marker(
            &self.turn.config_dir,
            &self.turn.id,
            model,
            self.turn.version.as_deref(),
            &self.locator,
        )
        .map_err(|error| KeptError::Marker(error.kind()))?;
        self.transcript
            .record(Locator::Retained(&self.locator), session_meta, emit);
        self.hold
            .publish_settled(root, Some(address), &mut |row| emit(row));
        self.published = true;
        Ok(())
    }

    /// Emit a non-persistent `root-retracted` record for the offered warm
    /// root so the next authorized retry starts cold instead of repeating
    /// exit 42 (decision 0161 ruling 5).
    pub(crate) fn retract(
        &self,
        emit: &mut dyn FnMut(&Emitted),
        bindings: &[BoundSecret],
    ) -> Result<(), KeptError> {
        let Some(version) = self
            .turn
            .version
            .as_deref()
            .filter(|version| crate::adapter_data::recordable_version(version))
        else {
            return Ok(());
        };
        let row = checked_retraction(
            AdapterKind::Qoder,
            brokkr_core::seat::QODER_TRANSCRIPT_KIND,
            &self.turn.id,
            version,
            bindings,
            KeptError::MaskedRetraction,
        )?;
        emit(&row);
        Ok(())
    }
}

/// Publish a kept cold launch's decline row when the turn failed before
/// init published a launch, so a missing or unsupported kept root is named
/// on the launch row whatever the stream did.
pub(crate) fn publish_decline(
    token: Option<&'static str>,
    bindings: &[BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<(), KeptError> {
    let Some(token) = token else {
        return Ok(());
    };
    let plan = LaunchPlan::cold(
        Vec::new(),
        brokkr_core::seat::QODER_TRANSCRIPT_KIND,
        Some(token),
    );
    let hold = LaunchHold::new("qoder", plan);
    let row = hold.build_launch_row(false, None, None);
    if masks(AdapterKind::Qoder, &row, bindings) {
        return Err(KeptError::MaskedDecline);
    }
    emit(&row);
    Ok(())
}
