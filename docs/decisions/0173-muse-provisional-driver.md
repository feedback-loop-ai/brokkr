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

## Addendum — 2026-12-23, proposed: a failed tool call is a result

A live 1.4.28 review turn called a tool on a bad path. Muse reported `tool
failed: Not a directory (os error 20)`, failed the task, handed the text to the
model and went on, and the driver refused the whole turn. The rulings continue
the main list
([what is recorded](../evidence/adapters/muse-code-1-4.md#failed-tool-calls)).

7. A call whose result is `tool failed: <reason>` ran and failed, and the turn
   goes on. Every source must agree on the failure: a success, an exit code of
   zero or a completed task beside it refuses the turn, and so does a failed
   tool task without its result. `tool failed: environment failure:` still
   ends the turn, because no later call can run either.
8. A failed task that belongs to no tool call is the turn's own failure, even
   when `run.terminal.completed` follows it. `run.terminal.failed` and a
   nonzero exit refuse as before.
9. The session log and export forms of a failed call are not recorded. The
   durable `task` row is taken to carry the recorded stream event, as every
   other task row does. A `tool_batch.effect.terminal` outcome, or the task
   completion inside it, whose `kind` is `failed` is read as that failure
   alone, and may name no call or task. The first capture must replace both.
10. `search` stays denied under ruling 4. It is offered to the model but was
    never recorded running, so its result text, its effect rows and its
    artifacts are unknown. A denied call costs the model one call; an admitted
    call whose rows the audit cannot read would cost the whole turn. Its
    `paths` and `glob` lists also need an argument type the gate does not have.
    Admitting it needs one seat-shaped turn in which `search` ran, kept as hook
    event, stream, session log and export.

## Addendum — 2026-12-24, proposed: the todo tool, and results matched to their task

Live 1.4.28 reviews were reported to call `write_todos`, and to run two
`read_file` tasks that both ended before either `tool.result` arrived. The
driver refused both turns. The rulings continue the main list ([what was
reported](../evidence/adapters/muse-code-1-4.md#todo-calls-and-interleaved-tasks)).

11. `write_todos` is admitted under ruling 4 on the reported rows, with its one
    recorded argument, `todos`. Its answer, `{"items", "ok", "revision"}`, must
    say `ok: true` and count the todos the call sent. The
    `todo.snapshot.updated` row is read on stdout in the reported shape alone,
    and any other shape under that name refuses the turn. No capture shows its
    form in the session log or the export, so there it is an unknown row like
    any other: passed over unless it names a call or a task. The first capture
    must replace this. `muse.write_todos` stays denied.
12. A `write_todos` call may have run without the engine's hook. The reported
    call succeeded while the gate denied every name outside its table, so the
    hook did not stop it. The audit accepts the call when the session log shows
    no hook run for it and the gate logged no decision. If either is there,
    both must be, and must allow the call. This holds for `write_todos` alone,
    because the call opens no file and runs no program. For every other tool a
    missing hook still refuses the turn, since a missing hook fails open.
13. In stdout, the session log and the export, each result of a call that ran
    must be the same text as the output of the task bound to that call. A
    result that differs, or whose task or output is missing from that source,
    refuses the turn. The order in which tasks end and results arrive decides
    nothing. In every recording that has both texts they are equal.

## Addendum — 2026-12-24, proposed: stored outputs without a patch, and refusals that name their place

Live 1.4.28 reviews were reported to store a large `bash` output as a file, in
a `task.lifecycle.tool_output_ref` row whose `output_ref` has no
`patch_summary`. The driver refused every such turn, and its error did not say
which row it met. The rulings continue the main list ([what was
reported](../evidence/adapters/muse-code-1-4.md#stored-outputs)).

14. `patch_summary` is required of a `tool_patch` artifact, as every recording
    has it, and optional for any other kind. Where it is present its shape is
    held. An artifact's ID is read as `<kind>-<task>-<call>` for any kind, and
    must open with the artifact's own `kind`. The rest stands: the ID, the URI
    and the row's task must name one call, the path must end in the file the
    URI names, and an unknown member or a wrong type refuses the turn. The
    session log and the export are taken to carry the same `output_ref`, as
    they do for a recorded patch, and a `read_file` artifact to be named as a
    `bash` one is. The first capture must replace both.
15. The refusal of an unreadable stdout row names the row's type, the path of
    the member at fault and the check it failed, as in
    `task.lifecycle.tool_output_ref: payload.event.output_ref.byte_len: wrong
    JSON type`. Row types and members are printed from the driver's own schema
    and never from the row, so no value can reach the error. A row type the
    schema does not list is called `unlisted payload_type`. The refusals of
    the session log, the export and the decision log are unchanged.
