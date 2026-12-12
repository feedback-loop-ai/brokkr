//! Publish the exact retained transcript beside the confirmed root.

use std::path::Path;

use brokkr_core::seat::PI_TRANSCRIPT_KIND;
use serde_json::Value;

use super::session::{Header, Session, Start};
use super::{Decline, DriverError, Invocation, LaunchError, PROVIDER};
use crate::adapters::row::Ident;
use crate::adapters::step::Emitted;
use crate::adapters::{probe, AdapterKind, LaunchHold, LaunchPlan, RootSession};
use crate::secret::BoundSecret;
use crate::transcript::{Kind, Transcript};

pub(super) struct Publication {
    pub(super) transcript: bool,
    pub(super) version: Option<String>,
    pub(super) refusal: Option<Decline>,
}

pub(super) struct Published {
    cold: Option<Session>,
    hold: LaunchHold,
    transcript: Transcript,
}

impl Published {
    pub(super) fn invalidate(&mut self, emit: &mut dyn FnMut(&Emitted)) {
        self.hold.invalidate_rejoin(&mut |row| emit(row));
    }

    fn validate_cold(&self) -> Result<(), super::session::StoreError> {
        self.cold.as_ref().map_or(Ok(()), Session::verify_unique)
    }

    fn record(self, invocation: &mut Invocation) {
        invocation
            .session_meta
            .insert("transcript".into(), self.transcript.value());
        invocation.launch = self.hold.terminal();
    }
}

impl Publication {
    pub(super) fn cold(
        &self,
        home: &Path,
        header: &Header,
        bindings: &[BoundSecret],
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<Option<Published>, LaunchError> {
        let session = Session::locate(home, header)?;
        if !self.transcript {
            return Ok(None);
        }
        let published = self.prepared(&session, None, bindings)?;
        if self.version.is_some() {
            session.keep_identity()?;
        }
        Ok(Some(published.send(Some(session), emit)))
    }

    pub(super) fn settle(
        &self,
        start: &Start,
        header: Option<&Header>,
        early: Option<Published>,
        mut invocation: Invocation,
        bindings: &[BoundSecret],
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<Invocation, DriverError> {
        let Some(header) = header.filter(|_| invocation.refusal.is_none()) else {
            return Ok(invocation);
        };
        let published = match (start, early) {
            (_, Some(mut published)) => {
                if let Err(error) = published.validate_cold() {
                    published.invalidate(emit);
                    return Err(LaunchError::Session(error).into());
                }
                Some(published)
            }
            (Start::Cold { home, .. }, None) => self.cold(home, header, bindings, emit)?,
            (Start::Rejoin(session), None) => {
                let ready = self.prepared(session, start.rejoining(), bindings)?;
                Some(ready.send(None, emit))
            }
        };
        if let Some(published) = published {
            published.record(&mut invocation);
        }
        Ok(invocation)
    }

    /// The shared version guard and rejoin qualification run before spawn.
    /// Preflight the retraction before the provider can append a turn:
    /// recorded_cold_root_rejoins_by_exact_path_and_checks_the_whole_header
    /// rejects a version mismatch or a masked retraction before spawn.
    pub(super) fn retraction(
        start: &Start,
        bindings: &[BoundSecret],
    ) -> Result<Option<Emitted>, LaunchError> {
        let Start::Rejoin(session) = start else {
            return Ok(None);
        };
        let row = Self::confirmed_root(session, super::VERSION.to_owned()).retract();
        if masks(&row, bindings) {
            return Err(LaunchError::MaskedAddress);
        }
        Ok(Some(row))
    }

    fn confirmed_root(session: &Session, version: String) -> RootSession {
        RootSession::new(PI_TRANSCRIPT_KIND, session.header.id.clone(), version, true)
    }

    fn prepared(
        &self,
        session: &Session,
        offered: Option<&str>,
        bindings: &[BoundSecret],
    ) -> Result<Prepared, LaunchError> {
        let file = &session.path;
        let home = file.parent().expect("located under a store").to_path_buf();
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .expect("validated session filename");
        let transcript = Transcript::retained(Kind::PiSession, home, name);
        let address = transcript.value();
        let mut plan = LaunchPlan::cold(
            Vec::new(),
            PI_TRANSCRIPT_KIND,
            self.refusal.as_ref().map(Decline::token),
        );
        plan.rejoining = offered.map(str::to_owned);
        let mut hold = LaunchHold::new(PROVIDER, plan);
        let id = &session.header.id;
        hold.confirm_deferred(&Ident::from_offered(id));
        let root = self
            .version
            .clone()
            .map(|version| Self::confirmed_root(session, version));
        let launch = hold.build_launch_row(offered.is_some(), root.as_ref(), Some(&address));
        if masks(&launch, bindings) || masks(&transcript.emitted(), bindings) {
            return Err(LaunchError::MaskedAddress);
        }
        Ok(Prepared {
            hold,
            transcript,
            root,
        })
    }
}

struct Prepared {
    hold: LaunchHold,
    transcript: Transcript,
    root: Option<RootSession>,
}

impl Prepared {
    fn send(mut self, cold: Option<Session>, emit: &mut dyn FnMut(&Emitted)) -> Published {
        emit(&self.transcript.emitted());
        self.hold
            .publish_settled(self.root, Some(self.transcript.value()), &mut |row| {
                emit(row)
            });
        Published {
            cold,
            hold: self.hold,
            transcript: self.transcript,
        }
    }
}

pub(super) fn publish_decline(
    reason: &Decline,
    bindings: &[BoundSecret],
    mut emit: impl FnMut(&Emitted),
) -> Result<(), LaunchError> {
    let plan = LaunchPlan::cold(Vec::new(), PI_TRANSCRIPT_KIND, Some(reason.token()));
    let mut hold = LaunchHold::new(PROVIDER, plan);
    if masks(&hold.build_launch_row(false, None, None), bindings) {
        return Err(LaunchError::MaskedAddress);
    }
    hold.finish(&mut emit);
    Ok(())
}

fn masks(row: &Emitted, bindings: &[BoundSecret]) -> bool {
    let seat_row = |bindings| -> Value { probe::seat_row(AdapterKind::Pi, bindings, &row.row) };
    seat_row(bindings) != seat_row(&[])
}
