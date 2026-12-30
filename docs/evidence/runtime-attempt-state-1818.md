# Runtime attempt ownership

Evidence for [#288](https://github.com/feedback-loop-ai/brokkr/issues/288) from
[#1818](https://github.com/feedback-loop-ai/brokkr/issues/1818).

## Lifetime

`sed -n '194,306p;590,638p' crates/brokkr-runtime/src/engine.rs` shows the
two owners and the order in `drive_once_racing`. A turn can dispatch or
recover one attempt. On error the engine first tries to settle journal
contention. It then replaces the entire attempt before returning the turn's
result, including an error from settlement (decision 0071, ruling 5).

| Responsibility | Moved into `AttemptState` | Retained across turns |
| --- | --- | --- |
| Driver handoff | Approved target, probe answers, refused routes, active idempotency key | Approval policy and hooks, cooldown clock, holds, charges and fenced routes. The journal stores the requested effect and key. |
| Observations | Spans, covering and active gate read | HEAD and tree readers |
| Admission | In-memory writer lease, sealed reach, staged private Git store | Run lock, store location, boundary, container configuration and site composer |
| Settlement | Executed sites, held outcome, pending usage, active and contended stderr | Journal store, replay, causation and head fence, queued stderr and its writer |
| Run configuration | None | Entry, bundle, run ID, feature, repository, world, secrets path and state directory |

## Lifecycle checks

The following selection returned `206 passed; 0 failed` including the
pre-launch approval refusal, stopped gate, driver deadline, held composite
outcome, broker restart and retry tests.

```sh
cargo test --locked -p brokkr-runtime --lib -- \
  engine::tests::attempt_correlation engine::fence::tests engine::gate_head_tests \
  engine::effect_replay::tests engine::contention_tests engine::tests::driver_stderr \
  engine::cooldown::tests::held_launch engine::dispatch::deadline_tests::approval_handoff \
  engine::dispatch::deadline_tests::provisioning_receives engine::broker::fold::tests::restart \
  engine::private_git::tests::settle engine::cooldown::tests::rows engine::verdict::covered_tests \
  engine::broker::admission::tests::reach engine::operator_tests::release_tests \
  engine::dispatch::deadline_tests::a_fake_driver_that_outlives --test-threads=2
```

With `self.attempt = AttemptState::default();` removed from
`drive_once_racing`, the following command compiled and returned
`0 passed; 2 failed` (decision 0071, ruling 9). Both passed after restoration.

```sh
cargo test --locked -p brokkr-runtime --lib -- \
  retry_after_failed_spawn_starts_clean_and_replays_the_same_bytes \
  a_stop_that_takes_the_start_head_discards_the_armed_gate --test-threads=1
```

* The failed spawn left `Some("feature-exact-b6e1c1a5:3")` where the test
  expected `None`. The test retries on the same engine and across resume.
  It checks the driver's start message against the requested effect and key,
  requires a distinct attempt ID, compares the resumed prefix byte for byte
  and checks that replay of the completed run preserves the full serialized
  journal and folded state.
* When an operator stop moved the journal head before launch,
  `engine.attempt.active_gate_read.is_none()` failed. The test checks the
  fence refusal and that the next drive stops without starting the effect.

The integration selection below returned `31 passed; 0 failed`, including
`deduplicated_gate_retry_publishes_fresh_delta_without_overwriting_prior_patch`
for an operator retry with the original effect ID and key.

```sh
scripts/run-it-tests.sh cargo test --locked -p brokkr-runtime --test it -- gate_read_delta::deduplicated_gate_retry effect_replay_safety:: recovery:: approval_gate:: --test-threads=2
```
