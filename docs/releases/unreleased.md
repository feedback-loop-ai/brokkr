# Unreleased

Changes merged since v0.17.0 that the next release's notes carry.

## Added

## Changed

## Fixed

- A built-in driver now runs only under the one spelling the engine's
  reader reads as that same driver (`{brokkr} driver <kind>`, with an
  optional `--` directly behind `<kind>`, and the same tail on both
  sides); any other spelling of the `driver` verb — such as
  `{brokkr} driver -- <kind>` or two leading `--` escapes on an adapter
  whose payload drops the second — is refused on standard error with a
  non-zero exit when the seat starts, before any harness process is
  launched, file is written, or protocol line is emitted
  ([#1481](https://github.com/feedback-loop-ai/brokkr/issues/1481)).
  The adapter loader is unchanged: there is no load-time check for
  alternate `driver` spellings because the engine token is never matched
  on.
