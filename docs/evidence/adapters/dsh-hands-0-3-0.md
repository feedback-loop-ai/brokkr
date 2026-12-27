# dsh hands on 0.3.0-rc.4: a measured release with its own composed set (#1052)

Commission `dsh030rc4a`. npm's `latest` and `next` are 0.3.0-rc.4, and Brokkr
admits it as a measured hands release. This record backs the
`Release::V0_3_0Rc4` tables in
`crates/brokkr-drivers/src/adapters/dsh_hands.rs` and its `composition` child.
It extends [the 0.2.2 record](dsh-hands-0-2-2.md), whose figures and
[re-measure procedure](dsh-hands-0-2-2.md#re-measuring-a-new-dsh-release)
stand unchanged.

## Provenance

The implementing seat has no dsh and no network. **No dsh figure below was
re-run by that seat.** Every live figure is the controller's measurement of
2026-12-23 on Linux, quoted from the commission.

| Figure | Source |
| --- | --- |
| The plain dump's 106 rows, the eight added and three removed rows and their `disabled` states | controller, 2026-12-23, `@deepseek-ai/dsh@0.3.0-rc.4`, `DSH_HOME=<empty> dsh --profile headless --dump-config` |
| The 107 rows of a seat's tree | arithmetic: the 106 and the seat overlay's `brokkr-hands` insert |
| The release tables, the overlay bytes and the judge's refusals | offline tests, this change |

## The composition diff

| Change | Row | Package | State |
| --- | --- | --- | --- |
| new | `agent-preset-registry` | `@deepseek-ai/dsh-agent-preset-registry` | `disabled: false` |
| new | `cli-account` | `@deepseek-ai/dsh-cli-account` | enabled |
| new | `deepseek-auth` | `@deepseek-ai/dsh-deepseek-auth` | enabled |
| new | `session-data-persisted` | `@deepseek-ai/dsh-session-data-persisted` | enabled |
| new | `tool-registry-native` | `@deepseek-ai/dsh-tool-registry-native` | enabled; replaces `tool-executor-native` |
| new | `tool-registry-ptc` | `@deepseek-ai/dsh-tool-registry-ptc` | `disabled: true`; replaces `tool-executor-ptc` |
| new | `upstream-skills` | `@deepseek-ai/dsh-upstream-skills` | enabled |
| new | `working-directory-context` | `@deepseek-ai/dsh-working-directory-context` | enabled; replaces `tool-working-directory` |
| gone | `tool-executor-native` | `@deepseek-ai/dsh-tool-executor-native` | absent |
| gone | `tool-executor-ptc` | `@deepseek-ai/dsh-tool-executor-ptc` | absent |
| gone | `tool-working-directory` | `@deepseek-ai/dsh-tool-working-directory` | absent |

`agent-team`, `tool-agent-team` and `deepseek-account` (`disabled: true`) are
kept from 0.2.2-rc.5.

Two counts measure different things. A plain dump carries no `brokkr-hands`:
0.2.2-rc.5's has 101 rows, and 101 less three plus eight is the 106 measured
here. A seat's composed tree adds that one row, so it has 107 rows, against
0.2.2-rc.5's 102. The judge reads the seat's tree, so 107 is the set it
admits.

## The overlay

After the ten common rows and the sandbox row, the 0.3.0-rc.4 overlay
disables three more. The overlays of the other releases are unchanged.

```yaml
- id: tool-registry-ptc
  disabled: true
- id: tool-agent-team
  disabled: true
- id: upstream-skills
  disabled: true
```

- `tool-registry-ptc` stands where `tool-executor-ptc` did, and is pinned for
  the same reason: a profile that enables it must not give a hands seat a
  code-running executor.
- `tool-agent-team` is pinned as on 0.2.2-rc.5.
- `upstream-skills` is pinned because nobody measured which skills it brings
  or whether it serves the model a tool. A tree that enables it is refused
  `Composition::Enabled`.
- `tool-registry-native` stays enabled. It replaces `tool-executor-native`,
  which runs the tool calls the model is still offered, Brokkr's own server
  among them. That it adds no tool of its own is inferred from that role and
  is not measured: see Pending.

## Offline bindings

In `dsh_hands/tests/releases.rs`:

- `a_0_3_0_rc4_tree_is_admitted`: both delta tables are pinned literally and
  the 107-row tree is admitted.
- `a_0_3_0_rc4_tree_and_a_0_2_2_rc5_tree_refuse_each_others_rows`: each row
  0.3.0-rc.4 removed is refused in its tree, and each row it added is refused
  in a 0.2.2-rc.5 tree, by the release judged.
- `a_0_3_0_rc4_tree_with_any_pinned_row_enabled_is_refused`: each of the
  thirteen disabled rows, enabled alone, is refused by its id.
- `only_0_3_0_rc4_whole_is_that_release`: `0.3.0-rc.3`, `0.3.0-rc.5`,
  `0.3.0-rc.40`, `0.3.0` and `0.3.1` are refused.
- `the_0_3_0_rc4_overlay_is_pinned`: the overlay's bytes, and the bounded
  reader's refusal of a block that lacks any of the three rows above.

## Pending

Each of these is owed to the controller, on 0.3.0-rc.4:

- The model's tool list, with and without the hands rows. Until it exists, no
  tool surface of `tool-registry-native`, `agent-preset-registry`,
  `cli-account`, `deepseek-auth`, `session-data-persisted` or
  `working-directory-context` has been ruled out by measurement.
- A `--dump-config` under the seat's own overlay, and a first live seat turn
  with a `mcp__brokkr__workspace` call. Either would also show that dsh
  starts with `upstream-skills` disabled, and that the unchanged row grammar
  reads this release's dump.
- Session resume. `adapters/dsh.json` qualifies it on 0.2.2-rc.5 alone, so a
  rejoin on 0.3.0-rc.4 is declined with `unverified-harness`.
- macOS, on every figure.
