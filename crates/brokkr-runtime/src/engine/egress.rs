//! One host listener per composed site, shared only by clones of its
//! launch (e.g. the verify TMPDIR overlay). The engine joins it after the
//! driver settles, even on timeout. Dropping an unlaunched site stops it too.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use brokkr_core::egress::EgressDenyReason;
use brokkr_core::findings::EngineMarker;
use brokkr_core::fold::{fold, Cursor, Run};
use brokkr_core::EventType;
use brokkr_hands::egress::{EgressProxy, WorkspaceProxyError};
use brokkr_hands::hands::{HandsSpec, Sealed};

use super::{payloads, Engine, EngineError, SiteSpawn};

#[derive(Debug, Clone)]
pub(crate) struct Launch(Arc<Running>);

#[derive(Debug)]
struct Running {
    sealed: Sealed,
    proxy: Mutex<Option<EgressProxy>>,
}

impl PartialEq for Launch {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Launch {}

impl Launch {
    pub(super) fn prepare(
        hands: Option<&HandsSpec>,
        reach: Option<&Sealed>,
    ) -> Result<Option<Self>, WorkspaceProxyError> {
        let Some(policy) = hands.and_then(|spec| spec.egress.as_ref()) else {
            return Ok(None);
        };
        let reach = reach.ok_or(WorkspaceProxyError::Unsealed)?;
        let (proxy, sealed) = EgressProxy::start_workspace(policy, reach)?;
        Ok(Some(Self(Arc::new(Running {
            sealed,
            proxy: Mutex::new(Some(proxy)),
        }))))
    }

    pub(super) fn sealed(&self) -> &Sealed {
        &self.0.sealed
    }

    pub(super) fn shadows(&self, name: &str) -> bool {
        self.sealed()
            .egress()
            .is_some_and(|mount| mount.placeholders.contains_key(name))
    }

    pub(super) fn attach(self, spawn: &mut SiteSpawn) {
        // Namespace::egress sets the socket and placeholders inside bwrap.
        // The host driver only needs the sealed reach and listener lifetime.
        spawn.egress = Some(self);
    }
}

pub(super) type Counts = BTreeMap<EgressDenyReason, u64>;

impl SiteSpawn {
    /// Called by the thread that ran the driver, including panel members.
    /// Only the redacted counts go back to the journal writer.
    pub(super) fn shutdown_egress(&self) -> Counts {
        let Some(launch) = &self.egress else {
            return Counts::new();
        };
        let proxy = launch
            .0
            .proxy
            .lock()
            .unwrap()
            .take()
            .expect("one settlement per launch");
        proxy.shutdown().denials
    }
}

/// Keep the closed seat record intact. Only the engine writes the sibling
/// egress evidence on the event payload. No client-controlled text enters it.
#[derive(serde::Serialize)]
struct EgressPayload<'a> {
    #[serde(flatten)]
    event: payloads::EffectCheckpointedPayload<'a>,
    egress: Denials<'a>,
}

#[derive(serde::Serialize)]
struct Denials<'a> {
    site: &'a str,
    denied: Counts,
}

impl Engine {
    pub(super) fn finish_egress(
        &mut self,
        [effect, attempt, site]: [&str; 3],
        denied: Counts,
    ) -> Result<(), EngineError> {
        if denied.is_empty() {
            return Ok(());
        }
        let egress = Denials { site, denied };
        // Probes run between attempts. Only a matching open attempt can
        // take a checkpoint, even if an earlier attempt already failed.
        let state = fold(&self.store.load(&self.run_id)?)?;
        if matches!(state.run, Run::Running(Cursor::EffectInFlight { effect_id, attempt_id, .. })
            if (effect_id.as_str(), attempt_id.as_str()) == (effect, attempt))
        {
            let marker = EngineMarker::EgressDenied.record(serde_json::json!({}));
            let payload = payloads::into_value(&EgressPayload {
                event: payloads::EffectCheckpointedPayload {
                    effect_id: effect,
                    attempt_id: attempt,
                    checkpoint: &marker,
                },
                egress,
            });
            self.append(
                EventType::EffectCheckpointed,
                payload,
                Some(attempt.to_string()),
            )?;
        } else {
            let _ = writeln!(
                self.told,
                "egress denied: {}",
                payloads::into_value(&egress)
            );
        }
        Ok(())
    }
}
