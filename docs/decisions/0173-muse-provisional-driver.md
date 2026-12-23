# 0173 — Muse Code is a provisional level-one harness

Status: proposed
Date: 2026-12-12
Built: built

1. O1 holds level 3 until an engine MCP server can be admitted in an untrusted
   workspace. This level-one slice serves the five provisional models under
   decision 0075. Listed work and review offices run unboxed. A gate cannot hire
   a provisional model. The driver uses the existing driver and seat-record
   contracts, with transcript kind `none` and no resume receipt.
2. O2 uses the operator's login and serializes turns against it with an advisory
   lock beside the canonical credential, inherited by the Muse child so it
   outlives a killed driver until the child tree exits, and bounded by the
   attempt deadline (or immediate refusal when none is given).
3. The per-harness driver under decision 0133 stages a fresh HOME inside the
   seat's `scratch_dir`, excludes workspace trust and pins a measured model and
   effort before launch. The launch disables the sandbox, web tools, the
   approval judge, reminders and contributor mode.
4. The engine's `PreToolUse` hook admits only the tools measured running
   in an untrusted seat (`bash`, `muse.bash`, `read_file`, and `write_file`),
   replies with `updatedInput` on allow and `deny` on any error,
   and records its decisions. A closed table checks call evidence in stdout,
   the session log, the export and the gate log. Stdout supplies the result
   IDs, and the session log and export supply the committed arguments. The
   provider response IDs in `model_response_created` and producer status
   identify the steps in the recorded export. Each completed step must
   report the pinned model. The driver also verifies display labels and
   admits only live-only tool-output delta gaps. It delivers pre-turn HTTP
   refusals as typed provider refusals and records reported tokens without
   price. An adapter that declares standard models or judges receives a
   typed provisional admission refusal.
5. The static driver and descriptor dispatch follow decision 0071 rulings 2
   and 10. Stream, export and hook input are typed at their edges under ruling
   3. Refusals use the driver's masked error path under ruling 8.

## Addendum — 2026-12-23, proposed: reminder children stay refused

Live 1.4.28 turns were reported with `skipped_untrusted` branch rows, a
`run.usage` allowance whose `tier` is null, and `reminder.agent.goal-reminder`
task rows. The schema already holds all of them.

6. A turn that reports a reminder child is still refused as a hidden model
   call. `run.usage` leaves the child's tokens out, and the recorded child
   ran on another model than the turn's. The launch of ruling 3 passes
   `--disable-reminders`, so a seat that sees such a row did not get the launch
   it asked for.

[Controller's Muse Code 1.4.28 record](../evidence/adapters/muse-code-1-4.md)

## Addendum — 2026-12-22, a private HOME outside the worktree when no scratch is supplied

Addendum status: proposed

Ruling 3 stages the HOME inside the seat's `scratch_dir`. The runtime supplies
one only when the container profile enables `workspace_scratch`, and
`.brokkr/container.json` is not read under `boundary: namespace`. The driver
refused an absent `scratch_dir`, so no Muse seat could launch under that
boundary.

1. A supplied `scratch_dir` keeps ruling 3 and its containment checks. An
   empty, relative or non-string value still refuses: only an absent key
   selects ruling 2 below.
2. With no `scratch_dir`, the driver stages the HOME in a fresh `0700`
   directory under the host's temporary root, the root other harnesses'
   private stages use. It refuses when that root lies inside the seat's own
   paths. The pre-spawn identity check walks from that root, and the
   identity-checked cleanup is the same one. Nothing is staged in the
   worktree, so a gate that compares the tree sees no change from it.
3. The runtime is unchanged. Under `boundary: container`, `scratch_dir` is
   still supplied only with `workspace_scratch`, and without it
   `.brokkr/work/scratch` is not touched.
