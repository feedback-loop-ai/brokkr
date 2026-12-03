# Unreleased

Changes merged since v0.17.0 that the next release's notes carry.

## Added

## Changed

## Fixed

- A built-in driver now runs only under the one spelling the engine's
  reader reads as that same driver (`{brokkr} driver <kind>`, with an
  optional `--` directly behind `<kind>`, and the same tail on both
  sides); any other spelling of the `driver` verb — such as
  `{brokkr} driver -- <kind>`, two leading `--` escapes on an adapter
  whose payload drops the second, or a dialect or tail beginning with
  `--` behind the escape — is refused on standard error with a non-zero
  exit when the seat starts, before any harness process is launched,
  file is written, or protocol line is emitted
  ([#1481](https://github.com/feedback-loop-ai/brokkr/issues/1481)).
  An adapter author must also declare the driver kind directly in the
  adapter's `driver` array rather than supplying or altering it during
  composition (such as via `model_flag`, placeholder expansion, or hands
  transport expansion): `library compile` refuses a bundle in which an
  adapter's declared `driver` and a seat's composed command read as
  different dispatches, naming the adapter, the seat, both readings, and
  the step that changed it, and likewise refuses an inline seat
  dispatching a built-in driver when a loaded library adapter of that
  kind's name declares a `driver` that reads differently. A two-token
  custom adapter whose second token is the literal `driver` (reading as
  a raw command on its own, then as a built-in dispatch once composition
  appends token 2) now meets that compile refusal unless its `driver`
  array carries an additional token or wrapper so declaration and
  composition read the same. The adapter loader is unchanged: there is no
  load-time check for alternate `driver` spellings because the engine
  token is never matched on.
