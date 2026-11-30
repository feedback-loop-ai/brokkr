//! The standing words of admission, in their one home: what a verdict
//! says of an entry, and what a queue listing says of one that waits.

/// Where an entry stands at admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Nothing stops it starting now.
    Admissible,
    /// Every reason clears by itself.
    Waiting,
    /// A reason only the operator clears.
    Held,
}

impl Standing {
    pub fn word(self) -> &'static str {
        match self {
            Standing::Admissible => "admissible",
            Standing::Waiting => "waiting",
            Standing::Held => "held",
        }
    }
}

/// The admission standing a queue listing gives an entry that waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionStanding {
    /// Where a pass's verdict puts it.
    Judged(Standing),
    /// No pass judged it: it is listed from a storage backend, which
    /// admission does not read (decision 0130 ruling 5).
    Unjudged,
}

impl AdmissionStanding {
    pub fn word(self) -> &'static str {
        match self {
            AdmissionStanding::Judged(standing) => standing.word(),
            AdmissionStanding::Unjudged => "unjudged",
        }
    }
}
