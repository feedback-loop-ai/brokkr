//! Closed words shared by the wire model and its renderers.

use serde::Serialize;

macro_rules! words {
    (all; $(#[$attribute:meta])* pub enum $name:ident { $($variant:ident => $word:literal),+ $(,)? }) => {
        words! { $(#[$attribute])* pub enum $name { $($variant => $word),+ } }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
        }
    };
    ($(#[$attribute:meta])* pub enum $name:ident { $($variant:ident => $word:literal),+ $(,)? }) => {
        $(#[$attribute])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
        pub enum $name {
            $(#[serde(rename = $word)] $variant),+
        }

        impl $name {
            /// The spelling on the wire and in text readouts.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }
        }
    };
}

words! {
    /// The status displayed for a participant.
    pub enum SeatStatus {
        Working => "working",
        Succeeded => "succeeded",
        Failed => "failed",
        Indeterminate => "indeterminate",
        Carried => "carried",
    }
}

impl SeatStatus {
    pub(crate) const fn class(self) -> StatusClass {
        match self {
            Self::Working => StatusClass::Running,
            Self::Succeeded | Self::Carried => StatusClass::Completed,
            Self::Failed => StatusClass::Stopped,
            Self::Indeterminate => StatusClass::AwaitingOperator,
        }
    }
}

words! {
    all;
    /// The class of a status or ruling badge.
    pub enum StatusClass {
        Neutral => "",
        Running => "running",
        Completed => "completed",
        Stopped => "stopped",
        AwaitingOperator => "awaiting_operator",
    }
}

words! {
    all;
    /// The state of a rail node, ordered worst first for collapsed columns.
    #[derive(Ord, PartialOrd)]
    pub enum NodeState {
        Failed => "failed",
        Indeterminate => "indeterminate",
        Unknown => "",
        Active => "active",
        Finished => "finished",
    }
}

impl Serialize for crate::Node {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // View versions before typed states sent both the state word and
        // a CSS key. Keep that key at the wire boundary for existing clients.
        #[derive(Serialize)]
        struct Wire<'a> {
            label: &'a str,
            key: &'a str,
            state: NodeState,
            state_class: &'static str,
            #[serde(flatten)]
            served: &'a crate::ModelAtBoundary,
        }
        let state_class = match self.state {
            NodeState::Failed => "on-halt",
            NodeState::Indeterminate => "on-park",
            NodeState::Unknown => "",
            NodeState::Active => "in-active",
            NodeState::Finished => "on-phosphor",
        };
        Wire {
            label: &self.label,
            key: &self.key,
            state: self.state,
            state_class,
            served: &self.served,
        }
        .serialize(serializer)
    }
}

words! {
    /// Why the view calls attention to a run-level fact.
    pub enum NoticeKind {
        CapabilityGap => "capability-gap",
        Fallback => "fallback",
    }
}

#[cfg(test)]
mod tests;
