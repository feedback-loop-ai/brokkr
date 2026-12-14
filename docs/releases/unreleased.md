# Unreleased

Changes merged since v0.19.0 that the next release's notes carry.

## Added

- **OpenCode 2.5.1 sessions and transcripts** (#1654, #1704). Level 1, 2
  and 3 seats run OpenCode 2.5.1 with standalone invocations, a pinned
  model and effort, and fail-closed configuration checks (1.19.6 is
  refused as another major). Unboxed OpenCode work seats rejoin their
  confirmed session on the measured 2.5.1 shape only when the export
  contains its prior history. The local transcript reader shows
  messages, reasoning and tool state from the retained export.

- **Boxed hands for opencode** (#1655). Listed provisional work and
  review offices can use the engine's workspace tool with native
  opencode tools disabled. The driver refuses a reported hands-server
  startup failure before it accepts a turn.

- **Retained transcripts and confirmed rejoin for pi** ([#1650](https://github.com/feedback-loop-ai/brokkr/issues/1650)).
  `brokkr inspect` reads an unboxed pi seat's retained turns, tool results and
  recorded aborts. An eligible unboxed work seat on pi 1.9.0 rejoins by its
  exact file path when pi confirms the original ID, creation timestamp
  and working directory. Each unboxed visit passes the engine's session directory
  and reapplies the isolation flags.

- **Boxed hands for pi** ([#1651](https://github.com/feedback-loop-ai/brokkr/issues/1651)).
  A listed office at a boxing site uses the engine's workspace tool.
  The driver disables pi's built-in tools and refuses the turn unless
  pi declares exactly the engine workspace tool. Boxed turns use `--no-session`.

## Changed

- **Codex `astra` now maps to `gpt-6.3-astra`** (#1675).
  With a ChatGPT login, hosts need `codex-cli 0.177.1` or later to use it.

- **Typed seat input and checkpoint**
  ([#346](https://github.com/feedback-loop-ai/brokkr/issues/346), slice 1).
  The engine composes a seat's requested input through one typed document,
  whose canonical bytes, and so every input digest a run records, are the
  ones it wrote before. A driver reads each `start` once: a start whose
  correlation or input fields are not text is refused by name before
  anything launches, as
  `seat refused to start: its input is not the shape the driver protocol names`.
  The Looper bridge reads checkpoints
  through the typed seat record and now forwards `effort` and
  `reasoning_output_tokens`; `cache_write_5m_tokens`,
  `cache_write_1h_tokens` and the other fields outside the producer
  vocabulary stay withheld, each by name, and a checkpoint the typed record
  cannot read leaves nothing.

## Fixed
