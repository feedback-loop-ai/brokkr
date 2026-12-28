# 0172 — Grok Build is a provisional level-one harness

Status: proposed
Date: 2026-12-12
Built: built
Amended by: 0184, 0187

## Context

The [Grok Build 1.0.106 record](../evidence/adapters/grok-build-1-0.md)
shows unfinished streams that exit zero, a distinct served model id and
an engine-owned hook that can refuse a terminal command without ending
the turn.

## Rulings

1. Under decision 0075, the example adapter and driver qualify at level 1.
   All four models are provisional. The operator lists eligible offices.
   An inline launch has no office. The adapter loader requires provisional
   model declarations and an empty judges list for this driver.
   The seat is unboxed, has transcript kind none and keeps no rejoin root.
2. Under decision 0133 and decision 0071 rulings 2, 3 and 10, one driver
   owns the typed fold and the staged launch. It supplies the account link,
   prompt file and rules in a private environment, and validates the pin
   before spawning.
3. The fail-closed PreToolUse hook invokes the engine binary and answers
   `deny` with a reason on every unreadable or malformed event. The hook
   and the stream decoder share one admitted-tool table containing only
   the tools whose level 1 seat-shape `stream-json` call shape is recorded
   (`run_terminal_command`, `read_file`, `write` and `search_replace`).
   The hook validates each tool's `toolInput` against its recorded schema,
   judges `run_terminal_command` against literal grant prefixes without
   shell operators, and denies every other tool by name (including `grep`
   and `list_dir`, which have no recorded seat-shape call) and any unrecorded
   input key (including `command` on a native tool). A hook denial is a
   tool error that the provider can continue past.
4. A whole turn accepts only the level 1 `stream-json` format and the
   level 1 `error` envelope (requiring `cwd`), refusing other output
   formats. It requires a final success result, one consistent session id
   across every row that carries one, no unadmitted tool call (refused at
   its start or completion row before emitting any checkpoint), and
   matching model evidence in `system/init` (request echo) and every
   assistant item of that session's private history (mapped served id).
   Effort is checked at launch. Tool checkpoints are published as admitted
   tool calls start and complete, so a turn that fails after tool work
   stays post-session work with its checkpoints. A refusal keeps the
   child's real exit code and passes through the shared delivery wall, so
   a refusal on exit zero behind a delivered result file parks as lost
   rather than falling back as pre-session. The `stream-json` result row
   supplies non-negative integer token counts: input tokens inclusive of
   cache reads, and cache writes on their own axis.
5. The stream, session history and hook use one object-only schema reader.
   They validate every recorded envelope (required keys, tool-name-dispatched
   inputs and results, and serialized function arguments) across its whole
   tree before interpreting fields. Classification from stderr requires valid UTF-8.
   Text carried by a refusal is masked after classification.

## Addendum — 2026-12-22, proposed: what live 1.0.106 turns need

### Context

On real multi-tool turns no Grok Build seat finished. The driver looked
`grok` up on the child's own PATH, which holds no per-user install, and the
stream schema of ruling 5 refused three standard shapes as malformed
([live rows](../evidence/adapters/grok-build-1-0.md#live-tool-rows-2026-12-22)).

### Rulings

6. A bare binary name is resolved against the absolute entries of the host's
   PATH before the spawn. A relative entry is skipped, because it could name
   a file in the workdir. A name found nowhere is spawned as given. The
   child's PATH stays `/usr/bin:/bin`.
7. `read_file` takes an optional `offset` and `limit`, unsigned integers, in
   the hook input, the stream and the session history. The history check of
   ruling 4 compares them like every other argument.
8. Every admitted tool may complete with `error`, as an object holding only
   `errorMessage` or as a string. A shell success may omit `stdout` and may
   carry `stderr` and `exitCode`. Every other key and shape is still refused,
   and the admitted-tool table is unchanged.

## Addendum — 2026-12-23, proposed: search and list tools

### Context

A review turn calls `grep` and `list_dir`, which ruling 3 denied for want of a
recorded call. Both calls are now recorded
([live rows](../evidence/adapters/grok-build-1-0.md#live-tool-rows-2026-12-22)).

### Rulings

9. The admitted-tool table gains `grep` and `list_dir`, in the hook, the stream
   and the session history. This supersedes ruling 3 where it names those two.
   Both only read, and `read_file` can already read any path they can.
   `grep` takes the parameters of Grok's recorded tool definition and
   `list_dir` takes `target_directory`; the history check of ruling 4 compares
   all of them.
10. Every other `function` name is still an unadmitted tool, `glob` and
    `write_file` included: Grok 1.0.106 offers no tool of either name, and no
    call of one is recorded. An unknown wrapper key is still refused.
11. The one recorded `grep` result matched nothing, so it shows no
    `file_matches` entry. The entries are admitted unread, and the driver uses
    no part of a tool result. A capture that holds one must replace this with
    its shape.

## Addendum — 2026-12-23, proposed: the hook envelope and denied calls

### Context

A live review turn's `list_dir` call was denied with "unreadable hook event",
and the row that completed the denied call was then refused as malformed. The
hook held each event to the four members `.gate.txt` shows. The lab hook that
wrote that file logged those four and dropped the rest, so it never showed the
whole envelope
([the hook's event](../evidence/adapters/grok-build-1-0.md#the-hooks-event-and-a-denied-calls-error)).

### Rulings

12. The hook leaves an event member it does not know unread. It still denies
    an event that is not one JSON object, repeats a member, or lacks a readable
    `toolName` or `permissionMode`, a `toolInputTruncated` other than `false`,
    a tool outside the table, and any argument its table does not hold. That
    the unknown members caused the denial is inferred: no whole live event is
    recorded. The first one must replace this ruling with the envelope's shape.
13. Every admitted tool may also complete with `error` as a list of content
    blocks, each holding only `type: "content"` and a `content` of `type:
    "text"` and `text`. This adds to ruling 8. Any other block is refused.
