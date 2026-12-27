//! Why a stdout row could not be read, in the driver's own words.

use super::Error;

/// The check a stdout row failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(super) enum Check {
    #[error("not one JSON object")]
    Json,
    #[error("does not decode")]
    Decode,
    #[error("missing")]
    Missing,
    #[error("wrong JSON type")]
    Type,
    #[error("not a measured value")]
    Value,
    #[error("given more than once")]
    Repeated,
    #[error("stdout broke off")]
    Unread,
}

/// Where a stdout row was refused, and the check it failed. The row type and
/// the member path are `'static`: they come from the driver's own schema and
/// never from the row, so a refusal cannot print anything the row held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RowFault {
    row: Option<&'static str>,
    path: Vec<&'static str>,
    check: Check,
}

impl std::fmt::Display for RowFault {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(row) = self.row {
            write!(formatter, "{row}: ")?;
        }
        if !self.path.is_empty() {
            write!(formatter, "{}: ", self.path.join("."))?;
        }
        write!(formatter, "{}", self.check)
    }
}

impl Error {
    pub(super) fn row(check: Check) -> Self {
        Self::Row(RowFault {
            row: None,
            path: Vec::new(),
            check,
        })
    }

    /// Name the member that holds the fault. Each caller adds its own member
    /// on the way out, so the path reads from the envelope inwards.
    pub(super) fn within(mut self, member: &'static str) -> Self {
        if let Self::Row(fault) = &mut self {
            fault.path.insert(0, member);
        }
        self
    }

    /// Name the row's type, where the schema lists it.
    pub(super) fn in_row(mut self, tag: Option<&'static str>) -> Self {
        if let Self::Row(fault) = &mut self {
            fault.row = Some(tag.unwrap_or("unlisted payload_type"));
        }
        self
    }
}
