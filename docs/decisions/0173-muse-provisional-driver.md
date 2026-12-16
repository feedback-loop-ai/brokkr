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

[Controller's Muse Code 1.4.28 record](../evidence/adapters/muse-code-1-4.md)
