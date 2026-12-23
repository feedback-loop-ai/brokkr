//! Publish the exact retained transcript beside the confirmed root.

use std::path::Path;

use brokkr_core::seat::PI_TRANSCRIPT_KIND;

use super::session::{Header, Session, Start};
use super::{Decline, DriverError, Invocation, LaunchError, PROVIDER};
use crate::adapters::row::Ident;
use crate::adapters::step::Emitted;
use crate::adapters::{AdapterKind, LaunchHold, LaunchPlan, RootSession};
use crate::drivers::kept_rejoin::masks;
use crate::drivers::secret_mask::AttemptSecrets;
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
        secrets: &AttemptSecrets,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<Option<Published>, LaunchError> {
        let session = Session::locate(home, header)?;
        if !self.transcript {
            return Ok(None);
        }
        let published = {
            let bindings = secrets.current();
            self.prepared(&session, None, &bindings)?
        };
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
        secrets: &AttemptSecrets,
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
            (Start::Cold { home, .. }, None) => self.cold(home, header, secrets, emit)?,
            (Start::Rejoin(session), None) => {
                let ready = {
                    let bindings = secrets.current();
                    self.prepared(session, start.rejoining(), &bindings)?
                };
                Some(ready.send(None, emit))
            }
        };
        if let Some(published) = published {
            published.record(&mut invocation);
        }
        Ok(invocation)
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
        if masks(AdapterKind::Pi, &launch, bindings)
            || masks(AdapterKind::Pi, &transcript.emitted(), bindings)
        {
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
