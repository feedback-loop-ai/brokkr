# Commission

Choose `commission` for intent that needs a reviewed specification before
code. It extends [triage](../triage/README.md) and uses the same offices,
dialect gates and delivery policy.

| Triage class | Before approval | Review |
|---|---|---|
| `chore` | specify | correctness, security and spec compliance |
| `feature` | specify → clarify | correctness, security and spec compliance |
| `design` | specify → clarify → design → tasks → analyze | feature panel, then chief |
| `engine` | specify → clarify → design → tasks → analyze | feature panel plus adversarial review, then chief |
| `escalate` | park for the operator | — |

On the chore and feature routes the implementer works directly from the
approved specification. On a return, the implementer reopens an archived
change with `git mv` before amending it and runs the dialect's archive
operation last when supported.

The chief commits the specification and the dialect validates it. Use a
namespace realm with a dialect that supplies the required validations.
The shipped OpenSpec dialect supplies them. The shipped spec-kit dialect
declares specify validation unsupported, so the compiler refuses it here
as it does for triage.

## At the approval park

Use `brokkr runs inspect --run <id>` to identify the change and the candidate
commit and tree in the approval evidence. Read the committed artifacts at
that commit. The tree covers the whole candidate, including any work from
a previous implementation. Use `brokkr stats costs --run <id>` to inspect
the seat charges reported so far. The same report includes review attempts
and subsequent specification visits.

After reviewing the candidate, substitute the run and the two observed
object IDs in these commands.

```sh
brokkr runs operator approve --run <id> --commit <commit> --tree <tree> --reason "Specification reviewed"
brokkr runs operator retry --run <id> --reason "Approval recorded"
brokkr resume --run <id> --recipe commission
```

One medium-risk gate-clearance grant authorizes one implement attempt.
Changing the commit, tree, bundle or policy invalidates the grant. Every
retry needs a fresh grant. Implementation proceeds to verify and review.
A clean or residual review with `spec_defect: true` returns to specify
for the same class. At three specify visits the defect parks for judgment.
A `security-hold` stops the run in every class, even with a spec defect.
