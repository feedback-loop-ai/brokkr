//! Host control of the disposable runner (decision 0186).
use brokkr_protocol::turn::{Fault, Reply, Returned, Turn};
use brokkr_protocol::{Body, Message, PROTO};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Unavailable {
    #[error("microvm turn executor unconfigured")]
    Unconfigured,
    #[error("microvm backing runtime missing")]
    Missing,
}

/// The host-side control service for one remote runner. Probe, allocation,
/// exchange and disposal must refer to the same service. The attempt is the
/// host's allocation key even if boot loses its reply. Inspection queries
/// the control plane independently of both guest and destroy acknowledgement.
pub trait TurnExecutor: Send {
    fn probe(&self) -> Result<(), Unavailable>;
    fn boot(&mut self, attempt: &str, hello: Message, budget: Duration) -> Result<Message, Fault>;
    fn execute(&mut self, start: Message) -> Result<Reply, Fault>;
    fn destroy(&mut self, attempt: &str) -> Result<(), Fault>;
    fn inspect(&self, attempt: &str) -> Result<Resources, Fault>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resources {
    Present,
    Absent,
}

pub fn probe(executor: Option<&dyn TurnExecutor>) -> Result<(), Unavailable> {
    executor.ok_or(Unavailable::Unconfigured)?.probe()
}

/// Always destroy and inspect, including after a partial boot or a lost
/// result. Nothing returned by the guest can certify its own cleanup.
pub fn dispatch(
    executor: &mut dyn TurnExecutor,
    turn: &Turn<'_>,
    budget: Duration,
) -> Result<Returned, Fault> {
    let hello = Message::new(Body::Hello {
        engine_version: env!("CARGO_PKG_VERSION").into(),
    });
    let outcome = executor.boot(turn.attempt, hello, budget).and_then(|cap| {
        if cap.proto != PROTO || !matches!(cap.body, Body::Capabilities { .. }) {
            return Err(Fault::Protocol);
        }
        turn.admit(executor.execute(turn.start())?)
    });
    let destroyed = executor.destroy(turn.attempt);
    let observed = executor.inspect(turn.attempt);
    match (destroyed, observed) {
        // Only this host observation can report a teardown fault. A
        // service returning Cleanup during boot or exchange lost the turn.
        (Ok(()), Ok(Resources::Absent)) => outcome.map_err(|fault| match fault {
            Fault::Cleanup => Fault::Transport,
            Fault::Transport | Fault::Protocol | Fault::Result => fault,
        }),
        _ => Err(Fault::Cleanup),
    }
}
