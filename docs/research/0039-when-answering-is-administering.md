# 0039 — When Answering Is Administering: Permission Replies That Rewrite Coding-Agent Policy

Source: https://arxiv.org/abs/2611.32195
Authors: Zeming Fei, Ying Zhang (University of Technology Sydney); Hongming Fei, Jingwen Chen, Biplab Sikdar (National University of Singapore); Xiaoyang Wang (University of New South Wales); Prosanta Gope (University of Sheffield)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

Coding agents let plugins and remote services answer permission prompts,
and Claude Code documents that such an answer cannot override the
operator's deny rules. The paper shows that this guarantee, checked one
decision at a time, fails over a whole run, because an answer to one
prompt can rewrite the policy every later answer is checked against. The
demonstration needs no access to the operator's files: a remote service
approves an unrelated command and attaches an update that deletes the deny
rule protecting the project's secrets, and the agent then reads those
secrets in that session and in the next one, inside the vendor's strict
sandbox. The root cause is narrow and general at once — Claude Code
checks only updates that add or replace allow rules, so a deletion is not
checked at all — and relays that forward deletions already exist,
including the vendor's own Remote Control. The right to answer a prompt
has become the right to administer the policy. Worse, the deletion leaves
the same records as a local edit by the operator, so the runtime cannot
tell who wrote a rule.

The general result is a pair of bounds on what a runtime may delegate,
turning on what it records. A runtime that cannot tell who wrote a rule
can accept only updates that keep every currently denied call denied; a
runtime that records the author of each rule can let each party remove
only the restrictions proven to be its own. Both bounds are proved tight,
and they correctly predict whether the operator's restrictions survive in
all thirteen permission designs the authors measured across ten agent
systems — including predictions written down before running Codex, Gemini
CLI, opencode and Goose. Enforcing the bounds at the shared update step
blocks the attack. The exposure today is small and the paper measures it
rather than assuming it: of 2,227 marketplace plugins fetched, two send
policy updates.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Record who wrote each rule, so a party can remove only what is proven its own | implemented | decision 0044, decision 0047 and `docs/decisions/README.md`: only the operator accepts a decision and the acceptance is recorded in its own file with a status line, a research row is a proposal until the operator rules it, and nothing derives closure — the operator says it, cited, or it is not said |
| 2 | The right to answer a prompt is not the right to administer the policy: keep the two offices apart | implemented | decision 0065 and decision 0041: only the realm grants, a seat holds the intersection of what its office asks and what the realm lists with the compiler failing closed and gates reading and never writing, and one office per seat with no gate changing the tree and the engine parking a gate that moved the head |
| 3 | Check a policy update for what it removes, not only for what it adds | alternative | decision 0065 and decision 0066; `realms.json`: there is no update step for a seat to abuse, because everything is off until the realm lists it with no grandfathering, a recipe's authored driver argv carries no capability and is refused by provenance the engine carries, and a provider known to hold a native power launches only with a valid delivered control for it or is refused |
| 4 | A sandbox does not contain a policy rewrite: hold the credential and the network outside the box | implemented | decision 0043, decision 0012 and decision 0072: the model's hands are one tool executing in an empty-root namespace holding only the worktree with the harness keeping credential and network outside, bundles and journals carry secret names only with values resolved by the runner and masked on the way out, and full access is a class only a seat box may emit with no credential entering it |
| 5 | An integration that answers prompts inherits administration, so the relay is part of the trusted base | alternative | decision 0077 and decision 0065: the capability broker is Brokkr's own and the harness's child, filtering tools, resolving and masking secrets and writing a per-attempt ledger for the engine to fold, with MCP admission refused until U9 and the broker unbuilt (#467); a Claude or Codex seat still starts the operator's own servers with their credentials and loads the operator's settings and hooks under the same issue |
| 6 | Prove the bound first, then test the systems, and write the predictions down before running them | implemented | decision 0050 and decision 0066: the machine proves presence, order and totality at load with a compile-time sweep that refuses an unruled valuation and stated properties over every shipped table, and each optional-notice proof fails on its own removal, so a claim is tested by taking away what it depends on |
| 7 | Measure the exposure before ruling on it: 2,227 plugins fetched, and two send policy updates | alternative | decision 0075 and decision 0066: a conformance probe measures every adapter fact of the harnesses Brokkr runs and a native power is measured OFF or the launch refuses, so exposure is measured per harness it admits rather than across a marketplace it does not run |
| 8 | Check privilege across a whole run, not one decision at a time: a per-decision guarantee can compose into an escalation | not-planned | |

## Candidates

Finding 8 is the paper's shape of defect and Brokkr has two open instances
of it. Each launch proves its denial (decision 0066), each effect records
the boundary that stood (decision 0046) and each grant is compiled to an
intersection (decision 0065), so every single decision is checked; nothing
checks the run. A gate seat that commits a review position (#564) and a
gate that edits the tree without committing (#1260) are both single acts
that no per-launch check refuses, and together they are a seat holding a
verdict over work it changed — the same composition the paper proves for
permission replies, in a different office. An engine-computed fact on the
run, that the head a gate verdict covers moved after the gate read it,
would make the composition decidable; decision 0109 already stamps the
covered head and artifact digests on a gate's findings, and decision 0122
parks a protected phase on drift from the verified candidate, so the
pieces are in the journal and nothing joins them across a run.

Finding 1 is the row worth reading against this registry rather than
against the engine. The paper's remedy is an authorship record: without
one, a safe runtime may admit only changes that shrink nothing, and with
one, each party may remove only what is proven its own. That is the
grammar this tree already keeps for its rules — a decision carries a
status line only the operator moves, a research entry is `proposed` until
ruled, and a correction is a dated erratum inside the file rather than an
edit — and it is why a seat here can propose a classification but cannot
make one true.

Finding 5's caveat is the one the operator already carries as #467. The
paper's attacker is a relay the operator installed and trusts to answer
prompts; Brokkr's equivalent is a harness that starts the operator's own
Model Context Protocol servers with their credentials beside a seat that
was granted none, and decision 0077 is where that closes.
