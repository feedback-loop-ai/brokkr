//! Decision 0161. Only XDG data survives a turn. The login lock covers
//! qualification, the last existence check, both children and publication.

use std::{collections::BTreeMap, ffi::OsString, os::fd::BorrowedFd, path::Path};

use brokkr_core::seat::{is_clean_transcript_path, MUSE_TRANSCRIPT_KIND};
use brokkr_protocol::{
    adapter_data::{AdapterKind, KEPT_SESSION_HOME},
    DeclaredTranscriptKind,
};
use uuid::Uuid;

use super::{launch::Plan, proof::Receipt, Error, LaunchContext};
use crate::adapters::{row::Ident, step::Emitted, Invocation, LaunchHold, LaunchPlan, RootSession};
use crate::drivers::{
    durable_home::DurableHome,
    kept_rejoin::{self, Decline, Rule},
    DriverRun,
};
use crate::secret::BoundSecret;
use crate::transcript::{Kind, Transcript};

mod store;
pub(super) use store::read_data;
use store::Store;

const DRIVER: AdapterKind = AdapterKind::Muse;
const PROVIDER: &str = "muse";
pub(super) const REJOIN: Rule = Rule::kept(DRIVER, DeclaredTranscriptKind::MuseSession, "1.4.28");

pub(super) struct Prepared<'a> {
    pub(super) plan: &'a Plan,
    pub(super) argv: Vec<String>,
    pub(super) env: BTreeMap<String, OsString>,
    store: Option<Store>,
    version: Option<String>,
    decline: Option<Decline>,
}

impl<'a> Prepared<'a> {
    pub(super) fn plain(plan: &'a Plan) -> Self {
        Self {
            plan,
            argv: plan.argv.clone(),
            env: plan.env.clone(),
            store: None,
            version: None,
            decline: None,
        }
    }

    pub(super) fn new(
        plan: &'a Plan,
        ctx: &LaunchContext<'_>,
        probe: bool,
        observed: Option<String>,
    ) -> Result<Self, Error> {
        let mut prepared = Self::plain(plan);
        if probe {
            return Ok(prepared);
        }
        let input = ctx.input;
        let transcript = DeclaredTranscriptKind::read_from(input)
            .map_err(|_| Error::Declaration)?
            == Some(REJOIN.kind);
        let home = input
            .get(KEPT_SESSION_HOME)
            .filter(|_| transcript)
            .map(open_home)
            .transpose()?;
        let assessment = REJOIN
            .assess(input, transcript, plan.resume_isolated, home.as_ref())
            .map_err(|_| Error::Declaration)?;
        let version = REJOIN.observed(assessment.is_ok(), observed);
        let offer = ctx.session.map(|id| {
            let home = REJOIN.offer(input, assessment)?;
            version.as_ref().map_err(|_| Decline::Version)?;
            Store::reopen(home, id, input, &plan.workdir, plan.server.is_some())
        });
        prepared.version = version.ok();
        let store = match offer.transpose() {
            Ok(Some(store)) => store,
            declined => {
                prepared.decline = declined.err();
                let Some(home) = home else {
                    return Ok(prepared);
                };
                Store::cold(&home, plan.server.is_some())?
            }
        };
        prepared
            .env
            .insert("XDG_DATA_HOME".into(), store.path.clone().into_os_string());
        if plan.server.is_none() {
            prepared
                .argv
                .extend(["--session-id".into(), store.id.to_string()]);
        }
        prepared.store = Some(store);
        Ok(prepared)
    }

    #[cfg(test)]
    pub(super) fn decline_token(&self) -> Option<&'static str> {
        self.decline.as_ref().map(Decline::token)
    }

    pub(super) fn kept(&self) -> bool {
        self.store.is_some()
    }

    pub(super) fn prior(&self) -> Option<&Receipt> {
        self.store.as_ref()?.prior.as_ref()
    }

    pub(super) fn stored_id(&self) -> Option<Uuid> {
        self.store.as_ref().map(|store| store.id)
    }

    pub(super) fn check_session(&self, id: Uuid) -> Result<(), Error> {
        if self.store.as_ref().is_some_and(|store| store.id != id) {
            return Err(Error::Session);
        }
        Ok(())
    }

    pub(super) fn run(
        &self,
        run: &mut DriverRun<'_>,
        bindings: &[BoundSecret],
        login: BorrowedFd<'_>,
    ) -> Result<Invocation, Error> {
        let decline = self
            .decline
            .as_ref()
            .map(|reason| {
                kept_rejoin::checked_decline(
                    DRIVER,
                    MUSE_TRANSCRIPT_KIND,
                    reason,
                    bindings,
                    Error::MaskedAddress,
                )
            })
            .transpose()?;
        if !self.kept() {
            if let Some(row) = decline {
                (run.emit)(&row);
            }
            return super::turn(self, run, bindings, login);
        }
        let (outcome, started) = kept_rejoin::track_launch(run.emit, |emit| {
            let mut tracked = DriverRun::new(run.probe, emit, run.stage);
            super::turn(self, &mut tracked, bindings, login)
        });
        if let Some(row) = decline.filter(|_| !started) {
            (run.emit)(&row);
        }
        outcome
    }

    pub(super) fn publish(
        &self,
        session: Uuid,
        receipt: Option<Receipt>,
        invocation: &mut Invocation,
        bindings: &[BoundSecret],
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<(), Error> {
        let (Some(store), Some(receipt)) = (&self.store, receipt) else {
            return Ok(());
        };
        let id = session.to_string();
        let mut plan = LaunchPlan::cold(
            Vec::new(),
            MUSE_TRANSCRIPT_KIND,
            self.decline.as_ref().map(Decline::token),
        );
        plan.rejoining = self.prior().map(|_| id.clone());
        let mut hold = LaunchHold::new(PROVIDER, plan);
        hold.confirm_deferred(&Ident::from_offered(&id));
        let root = self
            .version
            .as_ref()
            .map(|version| RootSession::new(MUSE_TRANSCRIPT_KIND, id, version.clone(), true));
        let mut transcript =
            Transcript::retained(Kind::MuseSession, store.path.clone(), &receipt.locator);
        let launch = hold.settle(root, Some(transcript.value()));
        if kept_rejoin::masks(DRIVER, &transcript.emitted(), bindings)
            || kept_rejoin::masks(DRIVER, &launch, bindings)
        {
            return Err(Error::MaskedAddress);
        }
        store.save(&receipt)?;
        kept_rejoin::settle_launch(&launch, &mut transcript, &mut invocation.session_meta, emit);
        invocation.launch = hold.terminal();
        Ok(())
    }
}

fn open_home(value: &serde_json::Value) -> Result<DurableHome, Error> {
    let path = value
        .as_str()
        .filter(|text| is_clean_transcript_path(text))
        .ok_or(Error::Target)?;
    let home = DurableHome::open_for_launch(Path::new(path), Error::Target)?;
    home.check_site_for_launch(Error::Store)?;
    Ok(home)
}
