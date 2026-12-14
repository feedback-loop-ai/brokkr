# 0170 — A provider refusal after start advances the chain

Status: accepted — operator ruled in chat 2026-12-14, "Accept 0170, launch"
Date: 2026-12-14

Built: partial (#481) — Codex
Amends: 0016, 0053

## Context

Runs retried a model after its provider had already refused it. A
started attempt follows the same failure matrix when the harness knows
the provider refused that candidate. [Issue #481](https://github.com/feedback-loop-ai/brokkr/issues/481)

## Rulings

1. A driver may type a refusal from the harness's own terminal record
   after the session opened. This ends the model's candidacy. If
   the retry matrix (0140) permits another attempt under the existing
   cap (0006), the engine
   selects the next link of the site's chain, with no session from the
   refused link. At the last link the existing clamp applies.
2. An untyped end follows the existing retry rules with the same model.
3. An `effect/failed` event carries qualifying refusals in the optional
   `refused_after_start` array under `effect-refused-after-start/v1`.
   Each entry names the site as `start_failure_sites` does and records
   the provider, route, class, bounded words, and HTTP status when given.
   Entries follow declared site order. Candidate selection reads the
   extension and refuses malformed entries by name. The fold ignores it.
4. A refusal after start never enters the provider cool-down path.
5. The existing `driver-refusal/v1` object can cross on a failed result
   that follows `accepted`. Its published bytes stand. Read its
   pre-session wording as before the first turn, or after it where this
   decision admits the refusal.
6. Each adapter's admitted kinds are measured facts in its driver. Codex
   is first. Its driver uses the announced rollout, correlates the id,
   working directory and session start, and requires a current final
   `task_complete` with a null last agent message and an admitted
   `codex_error_info` token. The exit must be nonzero and the launch
   settled. A rejoined rollout's original start predates the invocation.

## Evidence

The Codex 0.160.0 unknown-model capture for #481 shows an error notice and
then a counted turn on stdout. Its terminal stdout error has only a
message. The rollout's final `task_complete` carries machine error
information. Codex 0.166.0 through 0.174.0 rollouts showed that same
terminal shape for `cyber_policy` after 26 to 102 work rows, and for
`model_not_found`, `unauthorized` and `usage_limit_exceeded` without
work rows. The driver also admits `rate_limit_exceeded` using Codex's
rate-limit class. The same terminal envelope can carry
`server_overloaded` and `other`, so the envelope alone does not classify
a refusal.

## Open questions

- Should the driver wire and journal add a typed kind in a new
  driver-refusal version?
- Should a refusal at the last link park immediately?
- Should the allowed refusal kinds live in adapter declarations?
- Which terminal records can support this rule for Agy and Claude?
