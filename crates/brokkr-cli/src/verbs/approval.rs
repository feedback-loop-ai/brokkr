//! CLI handlers for `brokkr runs operator approve` and `brokkr runs operator reject`
//! (proposed decision 0147, #1608).

use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use brokkr_core::approval::{read_event, ApprovalAction, RiskTier};
use brokkr_runtime::{operator_approve, operator_reject, ApproveAsk, RejectAsk};

use crate::cli_args::{ApprovalOperatorArgs, JournalArgs};
use crate::exit::Exit;
use crate::{now_rfc3339, open_journal, selector, Access};

use super::delivery::operator_name;

/// Operator command word for recording an approval grant.
pub(crate) const APPROVE: &str = "approve";
/// Operator command word for recording an approval rejection or revocation.
pub(crate) const REJECT: &str = "reject";

/// Refuse approval-only flags on non-approval operator subcommands.
pub(crate) fn validate(command: &str, args: &ApprovalOperatorArgs) -> Result<()> {
    anyhow::ensure!(
        is_approval(command) || !args.any_set(),
        "--action, --risk-tier, --commit, --tree, --bundle-digest, --policy-digest, \
         --expires-at, --approval-id and --approver belong to 'approve' and 'reject' alone"
    );
    Ok(())
}

/// Whether `command` is an approval operator subcommand (`approve` or `reject`).
pub(crate) fn is_approval(command: &str) -> bool {
    matches!(command, APPROVE | REJECT)
}

/// Dispatch `approve` or `reject` (caller checks [`is_approval`] first).
pub(crate) fn dispatch(
    command: &str,
    workspace: &Path,
    run: &str,
    reason: &str,
    args: ApprovalOperatorArgs,
    journal: JournalArgs,
) -> Result<ExitCode> {
    if command == REJECT {
        anyhow::ensure!(
            args.expires_at.is_none(),
            "--expires-at belongs to 'approve' alone"
        );
    }
    let action = parse_action(args.action.as_deref())?;
    let risk_tier = parse_risk_tier(args.risk_tier.as_deref())?;
    let mut store = open_journal(&journal.journal(workspace)?, Access::Append)?;
    let run = selector::resolve_run(&store, run)?;
    let approver_id = args.approver.unwrap_or_else(operator_name);
    macro_rules! ask {
        ($kind:ident { $($specific:tt)* }) => {
            $kind {
                approver_id: &approver_id,
                source: Some("local-cli"),
                approval_id: args.approval_id.as_deref(),
                action,
                risk_tier,
                expected_commit: args.commit.as_deref(),
                expected_tree: args.tree.as_deref(),
                expected_bundle_digest: args.bundle_digest.as_deref(),
                expected_policy_digest: args.policy_digest.as_deref(),
                $($specific)*
            }
        };
    }
    let (written, label) = if command == APPROVE {
        let ask = ask!(ApproveAsk {
            note: reason,
            expires_at: args.expires_at.as_deref(),
        });
        (
            operator_approve(&mut store, &run, &ask, &now_rfc3339())?,
            "approval",
        )
    } else {
        let ask = ask!(RejectAsk { reason });
        let label = if ask.approval_id.is_some() {
            "approval revocation"
        } else {
            "approval rejection"
        };
        (operator_reject(&mut store, &run, &ask)?, label)
    };
    let record = read_event(&written)
        .expect("written approval event")
        .expect("written approval record is valid");
    println!(
        "recorded {label} {} at seq {} on {run}",
        record.approval_id(),
        written.seq
    );
    Ok(Exit::Completed.into())
}

fn parse_action(raw: Option<&str>) -> Result<Option<ApprovalAction>> {
    let Some(word) = raw else {
        return Ok(None);
    };
    ApprovalAction::parse(word).map(Some).ok_or_else(|| {
        anyhow::anyhow!(
            "--action must be 'ship', 'gate-clearance' or 'capability-activation', found '{word}'"
        )
    })
}

fn parse_risk_tier(raw: Option<&str>) -> Result<Option<RiskTier>> {
    let Some(word) = raw else {
        return Ok(None);
    };
    RiskTier::parse(word).map(Some).ok_or_else(|| {
        anyhow::anyhow!("--risk-tier must be 'low', 'medium' or 'high', found '{word}'")
    })
}
