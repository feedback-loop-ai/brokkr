//! The messages of `forge-driver/v1`, defined once (decision 0132 ruling 2).
//!
//! The ten message types of the frozen contract
//! `contracts/driver-protocol.v1.schema.json` are one table, in the macro
//! call below, and three types are generated from it: [`Body`], the whole
//! message a driver process, which reads the engine's half and writes its
//! own, handles and the tests build; [`EngineMessage`], what the engine
//! writes to a driver's stdin; and [`DriverMessage`], what a driver writes
//! to its stdout. Each half keeps the `type` tag, the field names and the
//! field attributes of its [`Body`] twin, because they are the same text, so
//! a line one writes is a line the other reads and the wire does not move.
//! The engine's process layer sends an `EngineMessage` and admits a
//! `DriverMessage`: an engine message on a driver's stdout is out of turn by
//! its type, and is named by its wire type alone.
//!
//! `Cancel` stays an engine message and `accepted.session_ref` stays on the
//! wire (the operator's ruling of 2026-09-27 on #348).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{PreSessionRefusal, Probe, ResultStatus};

/// Read `Body::Result`'s optional `refusal` field whenever the key is
/// present. Handing every present value to [`PreSessionRefusal::deserialize`]
/// keeps `null` and every other non-object a named refusal instead of
/// letting serde's `Option` read them as absent (decision 0103 ruling
/// 1(a)). A missing key still takes the field's `default`. The impl is the
/// one reader, so this field never restates its body (#430 L4; decision
/// 0071 rulings 5 and 6).
fn read_present_refusal<'de, D>(deserializer: D) -> Result<Option<PreSessionRefusal>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    PreSessionRefusal::deserialize(deserializer).map(Some)
}

/// Generate [`Body`], [`EngineMessage`] and [`DriverMessage`] from one list
/// of variants, and the conversions between them. A variant is a name and,
/// unless it carries nothing, its fields in braces; attributes on a variant
/// or a field are carried to every type it appears in.
macro_rules! messages {
    (
        engine {
            $( $(#[$em:meta])* $ev:ident $({ $( $(#[$efm:meta])* $ef:ident : $et:ty ),* $(,)? })? ),* $(,)?
        }
        driver {
            $( $(#[$dm:meta])* $dv:ident $({ $( $(#[$dfm:meta])* $df:ident : $dt:ty ),* $(,)? })? ),* $(,)?
        }
    ) => {
        /// One message of either direction, whole: what a driver process,
        /// which reads the engine's half and writes its own, handles, and
        /// what the tests build. The engine's own process layer sends an
        /// `EngineMessage` and admits a `DriverMessage`, the typed
        /// halves of this enum, generated with it from one table with the
        /// same tags and fields (decision 0132 ruling 2).
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "lowercase")]
        pub enum Body {
            $( $(#[$em])* $ev $({ $( $(#[$efm])* $ef : $et ),* })?, )*
            $( $(#[$dm])* $dv $({ $( $(#[$dfm])* $df : $dt ),* })?, )*
        }

        /// A message the engine sends: `hello`, `start`, `resume`, `cancel`
        /// and `shutdown`.
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "lowercase")]
        pub enum EngineMessage {
            $( $(#[$em])* $ev $({ $( $(#[$efm])* $ef : $et ),* })?, )*
        }

        /// A message a driver sends: `capabilities`, `accepted`,
        /// `checkpoint`, `result` and `cancelled`.
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(tag = "type", rename_all = "lowercase")]
        pub enum DriverMessage {
            $( $(#[$dm])* $dv $({ $( $(#[$dfm])* $df : $dt ),* })?, )*
        }

        impl From<EngineMessage> for Body {
            fn from(message: EngineMessage) -> Body {
                match message {
                    $( EngineMessage::$ev $({ $($ef),* })? => Body::$ev $({ $($ef),* })?, )*
                }
            }
        }

        impl From<DriverMessage> for Body {
            fn from(message: DriverMessage) -> Body {
                match message {
                    $( DriverMessage::$dv $({ $($df),* })? => Body::$dv $({ $($df),* })?, )*
                }
            }
        }

        /// A driver's message from a [`Body`], or the engine message that
        /// came instead, handed back whole so the reader can name its type.
        impl TryFrom<Body> for DriverMessage {
            type Error = Body;

            fn try_from(body: Body) -> Result<DriverMessage, Body> {
                match body {
                    $( Body::$dv $({ $($df),* })? => Ok(DriverMessage::$dv $({ $($df),* })?), )*
                    engine @ ( $( Body::$ev $({ $($ef : _),* })? )|* ) => Err(engine),
                }
            }
        }
    };
}

messages! {
    engine {
        Hello {
            engine_version: String,
        },
        Start {
            effect_id: String,
            attempt_id: String,
            seat: String,
            input: Value,
            /// Decision 0103 ruling 4(a): this invocation is a one-turn probe,
            /// present and `true` only under `driver-refusal/v1`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            probe: Option<Probe>,
            /// Decision 0006's 2026-10-11 addendum, ruling 4 (`driver-replay/v1`):
            /// the effect's stable identity, carried across retries while
            /// `attempt_id` stays distinct per attempt.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            idempotency_key: Option<String>,
        },
        Resume {
            effect_id: String,
            attempt_id: String,
            session_ref: String,
            /// Decision 0006's 2026-10-11 addendum, ruling 4 (`driver-replay/v1`):
            /// the effect's stable identity, carried on resume alongside `start`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            idempotency_key: Option<String>,
        },
        Cancel {
            effect_id: String,
        },
        Shutdown,
    }
    driver {
        Capabilities {
            driver: String,
            version: String,
            supports: Vec<String>,
            /// Decision 0103 ruling 4(a): the driver can run a one-turn probe,
            /// present and `true` only under `driver-refusal/v1`. It is never
            /// a `supports` entry: that list is closed by the frozen v1
            /// schema to `resume`, `checkpoint` and `cancel`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            probe: Option<Probe>,
        },
        Accepted {
            effect_id: String,
            attempt_id: String,
            #[serde(default)]
            session_ref: Option<String>,
            /// Decision 0006's 2026-10-11 addendum, ruling 4 (`driver-replay/v1`):
            /// the driver's byte-exact echo of the `idempotency_key` delivered
            /// in `start`, proving delivery. Absent for v1 drivers.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            idempotency_key: Option<String>,
        },
        Checkpoint {
            effect_id: String,
            attempt_id: String,
            data: Value,
        },
        Result {
            effect_id: String,
            attempt_id: String,
            status: ResultStatus,
            #[serde(default)]
            result: Option<Value>,
            #[serde(default)]
            error: Option<String>,
            /// Decision 0103 ruling 1(a): the one typed provider refusal this
            /// invocation classified before its first turn, present only under
            /// `driver-refusal/v1`. Absent reads as no typed refusal and the
            /// engine keeps today's path; a present value that cannot be read
            /// is refused by name, `null` included.
            #[serde(
                default,
                skip_serializing_if = "Option::is_none",
                deserialize_with = "read_present_refusal"
            )]
            refusal: Option<PreSessionRefusal>,
        },
        Cancelled {
            effect_id: String,
        },
    }
}

#[cfg(test)]
mod tests;
