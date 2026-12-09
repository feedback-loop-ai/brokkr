//! CLI flags for `brokkr runs operator approve` and `brokkr runs operator reject`
//! (also reachable via the moved alias `brokkr operator approve|reject`;
//! proposed decision 0147, #1608).

#[derive(clap::Args, Default)]
#[group(skip)]
pub(crate) struct ApprovalOperatorArgs {
    /// approve or reject only: action scope (ship, gate-clearance, or capability-activation). Defaults to the parked approval gate, the single pinned manifest gate action, or ship when no gates are pinned.
    #[arg(long)]
    pub(crate) action: Option<String>,
    /// approve or reject only: risk tier (low, medium, or high). Defaults to the parked approval gate, the single pinned manifest gate risk tier for the action, or high when no gates are pinned.
    #[arg(long)]
    pub(crate) risk_tier: Option<String>,
    /// approve or reject only: assert the run's current candidate commit OID before writing.
    #[arg(long)]
    pub(crate) commit: Option<String>,
    /// approve or reject only: assert the run's current candidate tree OID before writing.
    #[arg(long)]
    pub(crate) tree: Option<String>,
    /// approve or reject only: assert the run's pinned bundle manifest digest before writing.
    #[arg(long)]
    pub(crate) bundle_digest: Option<String>,
    /// approve or reject only: assert the run's pinned policy digest before writing.
    #[arg(long)]
    pub(crate) policy_digest: Option<String>,
    /// approve only: RFC 3339 expiry timestamp; the approval is refused at or after this instant.
    #[arg(long)]
    pub(crate) expires_at: Option<String>,
    /// approve or reject only: explicit approval id to record (approve) or revoke (reject).
    #[arg(long)]
    pub(crate) approval_id: Option<String>,
    /// approve or reject only: approver identity recorded on the approval (defaults to $USER).
    #[arg(long)]
    pub(crate) approver: Option<String>,
}

impl ApprovalOperatorArgs {
    /// Whether any approval-specific option was supplied on the command line.
    pub(crate) fn any_set(&self) -> bool {
        [
            self.action.is_some(),
            self.risk_tier.is_some(),
            self.commit.is_some(),
            self.tree.is_some(),
            self.bundle_digest.is_some(),
            self.policy_digest.is_some(),
            self.expires_at.is_some(),
            self.approval_id.is_some(),
            self.approver.is_some(),
        ]
        .contains(&true)
    }
}
