# 0075 — Harness onboarding in a day: a harness is a spec, a probe measures it, a new seat starts provisional, and evidence promotes it

Status: accepted — operator ruled in chat 2026-10-12
Date: 2026-09-28
Built: partial (#485) — the conformance probe (#500) and the provisional tier (#526) are built; the epic tracks the rest
Amends: 0032, 0056
Amended by: 0107

## Context

The agent space moves weekly. A vendor ships a new CLI (Gemini's, Grok's,
the next one), or a much better model lands on a provider Brokkr already
reaches, and the operator wants it seated the same week, ideally the same
day. The operator raised the question on 2026-09-28: "it could be gemini,
could be grok, it is a dynamic space". What would it take to add one?

Today the answer is about a week, spread over three separate costs.

**The code.** #347 measured about 20 edits across 6 crates to add a
harness:
- an `AdapterKind` variant, whose `supports()` default claims resume nobody
  decided;
- a launch builder and argument splitters;
- an invoke arm, an event folder and a refusal classifier;
- a `BROKKR_<H>_BIN` override;
- transcript kind and home resolution;
- the runtime's `built_in_model_driver` match, without which the new
  harness's model pins go unpoliced;
- the CLI's known list, `doctor` and the UI's discovery;
- the view's transcript projector;
- and a **new seat-record contract version**, because `transcript.kind` is
  a closed enum.

Only the model catalogue and the permission flags are data. #264 is the
same failure class: harness facts that live as Rust constants.

**The facts.** Every adapter field is a dated, measured claim. For a new
CLI they are found by a hand spike, and review rounds then find the ones
that were guessed:
- how it reports usage (#402 found Claude's counts double-counted per
  stream event);
- whether it can switch off its own tools and take an MCP server;
- what native egress it carries (#462 found dsh's web tools on in every
  realm);
- whether it inherits the operator's personal configuration (#467 found
  every unboxed Claude seat and every Codex seat starting the operator's
  MCP servers, with their credentials).

**The seat.** A new harness enters the roster the way Astra did: a
measurement, a decision (0045), and a recipe edit. It is promoted, or not,
on impression.

**The fast lane.** For a new *model*, rather than a new harness, it exists
already: a model reachable through OpenRouter or an OpenAI-compatible
endpoint becomes a dsh route in hours. But dsh declares
`hands: unsupported`, so such a seat records the `not applicable`
boundary and cannot hold a boxed office (#290).

**Alternatives weighed:**
- *Keep adding harnesses by hand.* This is proven, and it costs a week and
  a review arms race each time. It scales with the space's pace only if
  the operator stops wanting new things.
- *Route every new model through one multi-provider harness only.* This is
  the fastest, but it forgoes a vendor CLI that is materially better than
  the generic loop, and the space's best agents have so far been vendor
  CLIs.
- *Make a harness data, measure it with a probe, and seat it provisionally
  until evidence promotes it.* This is the one ruled here. It costs a
  refactor on the critical path (#226 → #348 → #347) and one new tool (the
  probe, #484), and it turns each later harness into a day's work.

Since it was drafted (refreshed 2026-10-12):
- The conformance probe is built: `brokkr probe harness` measures an
  agent CLI and writes the facts its adapter must declare (#500, which
  closed #484 on 2026-10-06).
- Ruling 5's provisional tier is built (#526, 2026-10-04, ported onto
  decision 0065). An adapter's model declares its tier, `forge.realms/v7`
  lists the offices a provisional model may hold, the compile refuses one
  anywhere else and never seats one as a gate, and `brokkr doctor` names
  each provisional model.
- Decision 0077, accepted on 2026-10-03, makes the capability broker the
  harness's child and measures a harness to exclude ambient MCP
  configuration. That is the mechanism for #467's isolation.
- Decision 0072, accepted on 2026-10-12, lets a harness hold full access
  inside a seat box: an engine-owned boundary around the harness process,
  with its credential outside. Whether a harness can stand in one is an
  adapter fact (`hands.seat`), measured like the rest.
- The contract lifecycle #361 asks for is decision 0082 (#643).
  Ruling 2's mint goes through it.
- The fast lane is proven. New models have entered as dsh routes within
  hours: a locally served GLM model, DeepSeek Flash, and Muse through
  OpenRouter. dsh's hands (#290) are still open.
- The critical path for rulings 1 and 2 is unchanged and still open:
  #226, #348, #347.

## Rulings

1. **A harness is a declarative spec plus at most one module.** The adapter
   file declares everything today's code restates per harness: the launch
   grammar, the mapping from the CLI's events to the journal, its refusal
   classes, effort, the tool-restriction and MCP mechanism, the transcript
   location and kind, and the resume shape. Code is allowed only where data
   cannot express the harness, and then in one module under the harness's
   name, with no edit elsewhere. A default that claims a capability (resume,
   hands, effort) is refused: every capability is declared.
   *Binding:* #347's acceptance. A test enumerates every `AdapterKind` and
   refuses a harness fact kept as a Rust constant outside its module (#264's
   class). The adapter loader refuses a harness missing a spec field.

2. **The transcript kind is open.** A seat record names its transcript kind
   from the harness's adapter, validated against the adapters loaded, not
   against a closed enum in a frozen contract. So a new harness needs no
   contract version. The change is minted through the contract lifecycle
   (#361, which decision 0082 rules), once.
   *Binding:* the seat-record schema accepts a declared kind; a test seats a
   fixture harness unknown to the schema's author and its record verifies.

3. **Every adapter fact is measured by the conformance probe.** The probe
   (#484) runs a CLI against a scratch repository and records each fact the
   spec declares, with the CLI's version, the host, the date and the
   evidence. A fact the probe cannot measure is `unmeasured`, as dsh's
   native capabilities are today, never assumed. The probe is proven against
   the three shipped harnesses, reproducing their adapters' measured fields,
   before it is trusted on a new one. Live probing needs real credentials,
   bound through decision 0012. It is an operator host step, never CI, and
   the no-real-providers gate still holds for the repository. The probe
   itself is built (`brokkr probe harness`, #500); what remains of this
   ruling is tracked under #485.
   *Binding:* a test that every adapter field carries a measurement reference
   to a committed probe report. Re-running the probe on a new CLI version
   reports drift against that report.

4. **Eligibility is derived, not argued.** From the probe's measured facts:
   - a harness that can stand in a seat box (`hands.seat` measured, decision
     0072) may hold full access inside it, at work sites, as that decision
     rules, and only after its own slice is measured and merged;
   - a harness whose own tools can be switched off and which takes an MCP
     server may hold boxed offices (decisions 0043 and 0046);
   - one that cannot may hold unboxed or tool-less offices only;
   - one whose native egress has no measured off switch is refused in every
     realm that has not granted that capability (decision 0065 ruling 4,
     restated here for new harnesses);
   - one whose user-scope configuration cannot be isolated (#467) is
     refused. Decision 0077 measures a harness to exclude ambient MCP
     configuration.
   *Binding:* the existing boundary and capability compile refusals consume
   the adapter's measured fields; a fixture harness of each kind is refused
   or admitted exactly as stated.

5. **A new harness, or a new model on an existing one, starts provisional.**
   A provisional seat may hold only the offices the operator lists for
   provisional seats, for example review-panel positions, research, and
   wager arms. It never holds a gate (a review chief) or the sole implementer
   of main-bound work until promoted. Its per-token price rows exist before
   its first seat, so its cost is visible from the first run.
   *Binding:* an adapter or route field `tier: provisional | promoted`; a
   compile refusal for a provisional seat in a gate or sole-implementer
   office; LaneTally's unpriced audit shows no provisional route unpriced.

6. **Promotion is on evidence, by the operator.** A provisional seat is
   promoted after a wager (#237) on real stories. The wager compares it with
   the incumbent on cost per accepted change (#224) and on review holds and
   rounds (#436). The promotion is a roster addendum, not a new decision per
   harness.
   *Judgment-guidance:* the operator's ruling, recorded in the roster
   addendum with the wager's run ids. No mechanism promotes automatically.

7. **The fast lane stays fast, and gains hands.** A new model reachable
   through an existing multi-provider harness is added as a route:
   - its alias and effort table;
   - one `BROKKR_BLESS=1` re-pin (#358);
   - its price rows;
   - a probe run;
   - and the provisional tier.

   The target is hours. dsh gains hands (#290), so that this lane can reach
   boxed offices.
   *Binding:* #290's acceptance, and ruling 4's eligibility applied to dsh's
   measured facts.

## Consequences

- **Targets:**
  - A new model on an existing harness is seatable, provisionally, in
    **hours**.
  - A new CLI whose shape matches one already supported is seatable,
    provisionally, in **one day**. The probe writes its facts, and no crate
    changes beyond its one module.
  - A new shape takes longer, and pays for that shape once.
- **Critical path:** #226 (safe resumption across harnesses) → #348 (split
  brokkr-protocol) → #347 (a harness is one module). Rulings 1 and 2 wait on
  it. Rulings 3 to 7 do not: the probe (#484, built by #500), config isolation (#467),
  native-capability declarations (#319, #462), dsh's hands (#290) and the
  provisional tier can start now.
- **What it costs:**
  - one new compile concept (the tier);
  - a probe that needs live credentials on the operator's host;
  - a contract version for the open transcript kind, minted once.
- **What it changes for existing seats:** nothing until each ruling lands.
  claude, codex and dsh are promoted today by their current rosters.
- **Tracking:** epic #485.
- **Related decisions:** 0012 (secret bindings), 0036 (egress is a property
  of the route), 0043 and 0046 (hands and the boundary), 0045 (the Astra
  roster, whose pattern this decision generalises), 0065 (capabilities are
  the realm's to grant), 0071 (the architectural principles), 0072 (full
  access inside a seat box), 0077 (the broker as the harness's child), and
  0082 (the contract lifecycle).

## Addendum — 2026-11-21, operator ruled: a provisional harness's stream confirms its served model

Accepted by the operator on 2026-11-21 (#1178, ruling "1").

A provisional seat is priced and judged on the model it was pinned to,
so its stream must prove that model served it. Qoder CLI is the first
case (#1178; `docs/evidence/adapters/qoder-cli-1-1.md`). Four rounds of
review found a value escaping a mask or a rendering in a new place each
time, because the pin and the served model ran as free text through
masks, `Debug` renderings and error words. These rulings close that
class:

1. **The pin is a plain id.** It is 1 to 80 characters. The first is an
   ASCII letter or a digit, so no pin reads as a flag, and each other is
   an ASCII letter, a digit, `.`, `_` or `-`. It is checked once, at launch,
   before spawn, and a pin that fails is refused in fixed words naming
   no value. A plain id has no escaped form. It also holds no character
   of the mask's replacement text, so no mask can turn another model
   into the pin.
2. **Exactly one identity row names it.** The driver's own rules read
   each row as the harness wrote it. The shared fold reads only a copy
   the seat's bindings masked, so its classifier, the session record and
   every row emitted read masked text alone. One identity row
   naming exactly the pin confirms the model. One naming another model,
   a second identity row, or a turn before any confirmation refuses the
   seat.
3. **Any shape no measured stream carries refuses.** For Qoder, that
   is a stdout line that is not UTF-8 or not a JSON object, an empty
   line included. No line ends the read early, and none is skipped.
4. **A fallback notice is a substitution wherever the stream stops.**
   The harness's own notice that it served another model refuses the
   seat as substituted, whatever the identity row said. A refusal
   before the seat's first turn and before any delivery (item 8) is a
   refusal to start. After a turn, or after delivery, the seat ends with
   no result, and its error keeps the refusal's words.
5. **Refusal words name only plain ids.** Words name an id by
   `Display`, in single quotes. They name the served model only when it
   is a plain id, and otherwise say "a model that is not a plain id". No
   other value from the stream, its stderr, the environment or a path
   appears in them. Every word the driver returns passes the seat's
   bindings once, last. The shared driver's own pass over every
   adapter's refusal stays.

Amended on 2026-11-21 under the same ruling, and still accepted:

6. **A classified provider refusal is named by its class.** A refusal
   the shared classifier reads is named in fixed words for its class.
   Today there are two classes: a rate limit, and any other refusal,
   an API error or an authentication failure included. The words carry
   none of the provider's text and no other value from the row. The
   HTTP status and the retry-after stay as the refusal's
   fields. The driver's own words pass no clipping step, so an id of 80
   characters is named whole.
7. **A fallback notice wins every stop.** Where the harness's fallback
   notice is on the stderr captured by then, every stop refuses as
   substituted, in the reported-on-stderr words. That includes a second
   identity row and a line no measured stream carries. Otherwise each
   stop keeps its own words.
8. **A stop after work or delivery is lost (decision 0006).** Delivery
   is read from the harness's real exit: it exited 0 on its own and its
   result file exists. After a turn, or after delivery, a stop or an
   identity refusal ends the attempt with no result of its own. The
   driver prints its words for the operator and sends no wire result, so
   no provider chain advances past delivered work.

The order of masking and folding, for every adapter, is tracked as #1242.

## Addendum — 2026-11-21, operator ruled: seat-record v8 opens the transcript kind and the root session kind

The operator ruled on
[#1227](https://github.com/feedback-loop-ai/brokkr/issues/1227) that day:
"v8 in its own story, and yes open root_session.kind". Seat-record v8
opens the transcript kind as ruling 2 ordered, and the same version
opens `root_session.kind` on the same rule, amending the closed `kind`
of decision 0056 ruling 3 and nothing else of that object.

Each kind is one lowercase word of letters, digits and single inner
hyphens, at most 40 characters, declared by the harness's adapter in its
optional `record_kinds` member. The built-in drivers declare the kinds
they write. `none` stays a transcript's empty locator and is never a
root session kind. The engine refuses at append, wherever a record
names a kind, one the seat's own harness does not declare — its
adapter's, or the kind of the built-in driver its own command runs —
naming the kind and the seat; no other adapter's declaration counts,
and an adapter adds kinds and a resume, never a driver. A seat answers
to its selected candidate's adapter, or, inline, to the adapter the
compile pins for its model-bearing built-in driver; an adapter that
declares no kinds grants only its driver's and `none`. A site that
answers to no adapter, an inline raw command, an inline exec site or a
site no plan covers, keeps v7's three kinds and `none`: no adapter
exists to hold a declaration for it, and v8 neither opens nor narrows
what it may write. A root of a kind no built-in driver writes is
offered for a rejoin only where the seat's adapter declares it and the
one shape its `record_kinds.resume_shape` names is `supported` and
covers the site: class `work`, the site's boundary among its
`boundaries`, and its `hands` the site's, the words the engine writes
into the driver's input, so the engine offers no wider than the
driver's resume gate, asked about that shape, rejoins (decision 0056
ruling 5: an unmeasured shape is `unsupported-resume` there too). A
harness that declares its kinds is never offered decision 0030's flat
session id. An adapter declaring a root session kind must declare
`resume` and name in `resume_shape` one of its shapes, and declares no
`resume_shape` without a root session kind. Wherever a record names a
kind, anything there but a declared kind is refused, on every road,
whether or not a schema judges it after, an unresolved cleanup's
evidence and a panel member's result included, and the refusal never
echoes a value outside the grammar. A record refused for its kind is a
failed attempt and is never bound as a word.

The rule this protects is one: nothing acts on a kind that the harness
which wrote it did not declare. It is enforced from both sides:

1. What a driver hands the engine is judged before any of it is
   appended: a checkpoint, a result, a panel member's result, an
   unresolved cleanup's received outcome. What it refuses is appended
   nowhere, in no field. Decision 0109's refusals keep their precedence:
   a checkpoint that claims a record only the engine authors, or a work
   site's result that reports findings, is refused by 0109 in 0109's
   words before its kinds are judged, and the kind check runs before
   anything else is appended.
2. What the engine reads back from its own journal is already journaled.
   Copying it into a later event (decide's `raw_result`, a poisoned
   aggregate's `notes.members`, a refused carry's evidence) adds no
   record and no kind place: the value stands in the journal either way,
   and refusing the copy would remove nothing. Such a copy is evidence,
   and no reader acts on a kind inside evidence. A partial panel retry's
   carried member is more than a copy, since the carry makes it a
   contribution to a new verdict: a carried result whose kind place
   names an undeclared or out-of-grammar kind of the seat that wrote it
   is not carried, and one that is not an object has no kind place and
   carries for the join to poison.
3. A reader acts on a kind only at a seat-record place, the three v8
   defines (a checkpoint's `transcript` and `root_session`, and a
   result's `transcript`, standing alone or nested in an engine-authored
   checkpoint), and only on a kind that was judged. A verifier judges a
   record by the schema alone, so an exported journal verifies without
   the adapters that wrote it; acting on a kind is a reader's, not a
   verifier's.
   A reader that takes a kind from an earlier event to act on it, where
   an earlier engine may have written that event, judges the kind itself
   before acting, as the resume offer does. The resume offer forwards a
   transcript's locator and home only where a write of that row at that
   seat would pass the writer's kind check, a built-in kind included,
   which changes no offer a real journal can produce, since no built-in
   driver writes another driver's transcript kind and a site with no
   adapter admits all three. A reader meeting a kind it
   does not know reads the record as holding no transcript or no root of
   a kind it can use: it never guesses, never falls back to another
   kind, and never fails the read of the rest.

v8 is minted under this decision, which is accepted,
through decision 0082's lifecycle, and stands at v7's engine line, so
dispatch never chooses v7.

**Enforcement binding:** `contracts/seat-record.v8.schema.json` and its
embedded copy; `seat_record::v8_tests` in brokkr-store; the writer's
check in `crates/brokkr-runtime/src/agents/kinds.rs` and
`engine::kinds_tests`, whose fixture harness no code names seats,
records, verifies, exports and renders, and whose undeclared kind is
refused at append.

## Addendum — 2026-11-24, Antigravity CLI level 2 kept transcripts

Addendum status: proposed

Keeping a turn's transcript file in the operator's state directory after an
Antigravity CLI seat ends is a new effect on disk (`#1227`, decision 0075
level 2).

- **What is kept and where.** When a seat's loaded adapter declares
  `record_kinds.transcript: "agy-conversation"` (carried from the engine in
  `resume_context.declared_transcript_kind` through one shared type in
  `brokkr-protocol`, `DeclaredTranscriptKind`, using the one declared-kind
  grammar in `brokkr-core` shared with the adapter loader and runtime and
  refusing `"none"`, over-long words and invalid spellings; an unreadable or
  refused value refuses the launch naming
  `resume_context.declared_transcript_kind` rather than recording `none`),
  `brokkr driver agy` copies one file —
  `<engine HOME>/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`
  — out of the engine's temporary HOME after `agy` exits and before the engine
  HOME is removed, into
  `<operator HOME>/.local/state/brokkr/agy-conversations/<id>/transcript.jsonl`
  (beside `~/.local/state/brokkr/dsh-homes/`). The conversation database,
  `transcript_full.jsonl`, `chunks/` and `steps/` are not kept.
- **Modes, bounds and untrusted-source checks.** `<id>` must be a single
  exact 36-byte lowercase UUID (`8-4-4-4-12`, one shared helper in
  `brokkr-core`) read beside the fold without changing the fold's `init` type
  (absent, non-string, repeated, or non-UUID values yield `InvalidId` and
  `none` while leaving model confirmation and the turn's verdict unchanged).
  Before publishing, the driver validates the reference it will record against
  the same home and path rule the run view uses (`is_valid_transcript_home`,
  `is_native_transcript_home`, and `is_clean_transcript_path` in
  `brokkr-core`), so a relative operator `HOME`, a non-native drive or UNC
  spelling, or one carrying a control character such as a newline keeps
  nothing with a typed notice (`KeepNotice::InvalidReference`). Every component under
  the engine HOME is opened with `O_NOFOLLOW`, the leaf must be a regular
  file, and the copy is bounded at the shared 32 MiB source cap
  (`TRANSCRIPT_SOURCE_CAP`). Ancestors above `agy-conversations`
  (`~/.local/state/brokkr` and up) are traversed and, if missing, created with
  `create_dir_all`, asking nothing of an existing ancestor that the operating
  system does not ask to traverse it and create an entry in it (an existing
  ancestor of mode 0300 succeeds). No mode is changed by pathname:
  `agy-conversations` and each conversation directory that the keeper creates
  is created with `mkdirat` at mode 0700, opened with `O_NOFOLLOW`, verified by
  `(st_dev, st_ino)` against the `statat` taken right after `mkdirat`, and set
  to mode 0700 through that verified handle with `fchmod`, while an existing
  directory's mode is never changed. When the umask makes a directory the
  keeper has just created impossible for its owner to open, no transcript is
  kept and removal of that directory through `unlink_if_same` is attempted (an
  unlink I/O error is reported in the keep notice and can leave the staged
  directory after persistence is refused;
  a umask that leaves a newly created directory openable, such
  as 0100 leaving mode 0600, is opened, set to 0700 through the verified
  handle, and keeps the transcript); a replaced entry is left untouched
  (`KeepNotice::ReplacedDirectory`) with nothing kept. The `agy-conversations` parent is checked to be a real directory
  (never a symlink) owned by the effective UID with no group or other access
  (`mode & 0o077 == 0`); if an existing owner-only parent is not writable by
  the owner (for example mode 0500), creating the conversation directory fails
  with a typed keep notice (`KeepNotice::Io`, recording `none`) and leaves the
  turn unchanged. The kept file is set to mode 0600 through `fchmod`, tightening agy's
  measured 0644 mode.
- **Only copy and kept-file rule.** The kept `transcript.jsonl` is the only
  copy that survives removal of the engine HOME. The driver and the engine are
  two processes, so the driver can only keep nothing in the cases it can see.
  Those are: a probe (unchanged from main: nothing kept, no notice, answer
  untouched); a refusal to start (judged by the one pure `refusal_to_start`
  predicate over a single observation of `result_path` made in `agy::concluded`
  immediately after `agy` exits and passed along on `Invocation` to
  `run_seat_with`); no `init` with a conversation; an id that is not a UUID; a
  source that is not a regular file reached without a symbolic link; a file
  over the bound; a reference the reader's rule rejects; a row the turn's
  masking would change (checked by building the exact `Emitted::transcript`
  row and passing it through the shared path's `probe::seat_row`, keeping
  nothing with a typed notice naming no value if any byte differs from the
  unmasked row); and an undeclared kind. What the driver cannot see is the
  engine refusing the row after the driver has returned. Then a kept file with
  no record can remain; it is readable only by the operator, and the reaper of
  issue `#1323` removes kept files that no journal names.
- **Same-user directory limit.** The stated limit is the class of processes
  running as the operator's own user that create, rename, move, replace or
  remove entries under the operator's `agy-conversations` directory while a
  keep is in progress (operator ruling of 2026-11-25 on `#1227`). The keeper
  runs as that same user: everything such a process can make the keeper do —
  write a file into a directory it controls, set a directory it owns to mode
  0700, remove an entry it owns — that process can already do itself with the
  same system calls, crossing no privilege boundary and reaching nothing of
  another user's. Against that class the keeper promises no outcome (for
  example, not where the transcript ends up if that process moves the
  directory, not which entry is removed if that process swaps one in between
  `statat` and `unlinkat`, and not what the record's home names if that
  process renames a parent). What the code holds are four testable mechanisms:
  (m1) every open for the kept place is an `openat` relative to a held handle
  with `O_NOFOLLOW` on the final component, so it never traverses a symbolic
  link placed at a name it opens; (m2) no system call changes a mode by
  pathname, only `fchmod` on a handle; (m3) the transcript file is created
  with `O_CREAT | O_EXCL | O_NOFOLLOW` relative to the conversation
  directory's handle, so an existing entry at that name is never opened or
  truncated; (m4) every `unlinkat` is preceded by a `statat` through the same
  parent handle whose `(st_dev, st_ino)` equals the recorded identity, and is
  skipped when they differ. When no such process acts on the tree during a
  keep, the kept place, modes, refusals and rollback guarantees above hold.
- **Reaping.** Nothing reaps `~/.local/state/brokkr/agy-conversations/` in
  this story, as nothing reaps `~/.local/state/brokkr/dsh-homes/`; a shared
  reaper is tracked as `#1323`.
- **At-rest secrecy and masking.** As measured in
  `l2b-printed-value.transcript.ndjson`, a bound secret printed by a tool lands
  in `transcript.jsonl` in clear. Like Claude Code's session files, the kept
  file at rest is **not** masked; only the operator's UID can read it (private
  owner-only parent, 0700 conversation directory, 0600 file). Every run-view
  surface (`brokkr runs transcript`, the TUI and the browser) reads the kept
  file through the shared `read_local` and `mask_secrets` path against
  `secrets.env` beside the journal; `mask_secrets` visits `Turn.ts` as well as
  every block's text, for every transcript kind. The agy reader never re-parses
  and never re-serializes what a row holds as a string: each member of
  `tool_calls[].args` is rendered as `name=value` with string values verbatim
  (already JSON-encoded once by agy, matching claude and codex) and non-string
  values as compact JSON, so `mask_secrets` covers every raw or once-escaped
  bound value including bound JSON text. `created_at` admits only exact
  20-byte `YYYY-MM-DDTHH:MM:SSZ` timestamps; any other present value
  (including JSON `null`) becomes an empty timestamp and is counted in a
  notice while keeping the row shown, while only an absent member is not
  counted.
- **Follow-ups.** Rejoin (`--conversation`, serialized per conversation) is the
  next story; applied effort from per-row model slugs is `#1324`; the shared
  reaper is `#1323`.

## Addendum — 2026-11-26, Antigravity CLI level 2 kept rejoin state and root session

Addendum status: proposed

Keeping the conversation files a later Antigravity CLI turn needs to rejoin
and recording the turn's `root_session` extend the 2026-11-24 kept-transcript
addendum (`#1227`, decision 0075 level 2, slice 1 of 2; launch is slice 2).

- **One kept place, one rule.** After a work turn whose loaded adapter declares
  `record_kinds.root_session: "agy-conversation"` (carried from the engine for
  work seats alone in `resume_context.declared_root_session_kind` through the
  shared `DeclaredTranscriptKind` carrier and validated under the same
  `brokkr-core` kind grammar), `brokkr driver agy` keeps the two conversation
  parts measured as sufficient for a rejoin in a fresh HOME
  (`l2-07-rejoin-moved-files`, `l2-10-box-cold`, `l2-11-box-rejoin`,
  `l2b-01-iso-cold` through `l2b-03-iso-rejoin-same-home-empty-set` on
  Antigravity CLI 1.5.14):
  `<engine HOME>/.gemini/antigravity-cli/conversations/<id>.db` as
  `<operator HOME>/.local/state/brokkr/agy-conversations/<id>/rejoin/conversation.db`
  and `<engine HOME>/.gemini/antigravity-cli/brain/<id>/` as
  `<operator HOME>/.local/state/brokkr/agy-conversations/<id>/rejoin/brain/`.
  The engine HOME is still removed when the turn ends. The keeper's existing
  guarantees and four testable mechanisms (m1)–(m4) from the 2026-11-24
  addendum apply unchanged by reference, with no second kept place and no
  second set of guarantees.
- **Same-user limit on both sides (operator rulings 2026-11-25 and
  2026-11-26).** Ruling "A" of 2026-11-25 holds for the source engine HOME as
  it does for the kept tree: against a process of the operator's own user that
  changes the engine's HOME for the turn, or the kept tree, during a keep, the
  keeper promises no outcome. No privilege boundary is crossed: the engine HOME
  is a mode `0700` directory the driver made, owned by the operator; the turn's
  `agy` process has exited when the keep begins; and a boxed seat's tools ran
  in the box and cannot reach it. Examples of that stated limit on the source
  side include a source directory detached by a replaced parent before the
  final check, a database or subtree changed after its own final check and
  before publication, and a same-length in-place rewrite that restores the
  recorded modification time (changing bytes while leaving every compared stat
  field equal), as well as any change undone before the final check. The
  keeper's promises are against accidents: a turn still writing when it was
  killed, a partial tree, a symbolic link, something that is not a regular file
  or a directory, a tree over its bounds, a bound value in a file or a name, or
  a turn whose model pin was not confirmed. Its mechanisms (no following of
  links, reading from the handle that was classified, the final check at the
  end of the walk, name screening, pin confirmation, bounded descriptors, and
  (m1)–(m4) on the kept side) make accidents visible; they are not claimed to
  defeat a same-user process or to prove the kept state unchanged.
- **Operator-only modes.** Every directory created under `rejoin/` is mode
  `0700` and every file is mode `0600` through `fchmod`, tightening the `0644`
  mode agy writes on brain files.
- **Bound values exclude rejoin.** As measured in `l2b-09-printed-value-allowed`,
  values printed by tools land in clear in both `conversations/<id>.db` and
  `brain/<id>/`. Because the SQLite database cannot be masked and still be read
  by `agy`, a conversation in which any bound secret value appears (checked
  across every copied byte and every file and directory name under `brain/<id>/`
  using the shared projected masker encodings across chunk boundaries, and on
  the emitted `root_session` row through `probe::seat_row`) refuses rejoin
  persistence (`persistent: true` is never recorded) and rollback attempts to
  remove what it staged while the kept transcript's own rule stays unaffected;
  an unlink I/O failure during removal can leave a partial `rejoin/` directory
  on disk even as persistence is refused.
- **Bounded, with attempted rollback.** Rejoin keeping is bounded at 128 MiB total
  bytes (4× `TRANSCRIPT_SOURCE_CAP`, fitting `transcript.jsonl`,
  `transcript_full.jsonl`, `chunks/`, `steps/`, and `conversations/<id>.db`
  while capping per-turn disk growth well above the 384–672 KiB database and
  3–48 KiB brain sizes measured across 113 short lab turns), 4,096 total
  entries (charging `conversation.db`, the `brain/<id>/` root, and each brain
  entry as it is met during traversal), and 16 directory levels under
  `brain/<id>/` (4× the measured lab depth of 4). During the copy walk, every
  source path component is opened once from its parent handle with `O_NOFOLLOW`
  and classified by `fstat` on that handle rather than by name; only
  directories and regular files are copied, each regular file is read from the
  handle that was classified, and after the last entry is copied (before
  publishing) one final check re-stats the database and reopens the brain root
  and its subdirectories to compare every directory's membership and every
  entry's type, size, `(st_dev, st_ino)`, and modification time to the depth
  walked. Over any bound, or if the brain is
  empty or any part is missing, unreadable, not a regular file, or fails that
  check, persistence is refused (`persistent: true` is never recorded) and
  rollback attempts to remove every created rejoin file and directory in
  reverse order through `unlink_if_same`, leaving any kept `transcript.jsonl`
  untouched. Because drop rollback ignores unlink errors, an I/O failure
  during removal can leave a partial `rejoin/` directory on disk even as
  persistence is refused (as can a same-user process under the stated limit
  above).
- **Root session and `persistent`.** For a declaring work turn that did not
  refuse to start, whose `init` row confirmed the seat's pinned model, and that
  named a lowercase UUID conversation id, the driver asks
  the launched binary for its version via `agy --version` under the engine HOME
  and `AGY_CLI_DISABLE_AUTO_UPDATE=true` (decision 0124), parsing stdout with
  the same version-token rule the other built-in drivers share. When a
  recordable version is observed and masking does not rewrite the row, the
  driver publishes a `harness-started` checkpoint with `harness: "agy"`,
  `launch: "cold"`, and `root_session: {"kind": "agy-conversation", "id":
  "<uuid>", "harness_version": "<observed>", "persistent": <bool>}`, where
  `persistent` is `true` only when rejoin state was kept whole (carrying the
  kept `transcript` coordinates on the same row when `transcript.jsonl` was
  also kept) and `false` on every rejoin keep failure. When `agy --version`
  yields no recordable version or masking would rewrite the row, no
  `root_session` is recorded and no rejoin state is kept, matching the other
  built-in drivers' rule.
- **Unchanged non-keeping seats and still no rejoin offer.** Probes, gate
  seats, adapterless or undeclared seats, turns whose `init` row did not
  confirm the seat's pinned model, turns with no conversation id, and turns with
  a non-UUID id keep no rejoin state and emit no `root_session`,
  recording what they recorded before. `docs/examples/adapters/agy.json`
  declares `record_kinds.root_session: "agy-conversation"` and
  `resume_shape: "stream-work-site"` while keeping `stream-work-site` at
  `status: "unsupported"`, so the engine offers an agy seat no session and an
  offered session is still refused before any process starts.
- **Not built in this slice.** The `--conversation` launch, restoring kept
  state into an engine HOME, confirming the returned conversation id and
  handling an unknown id, serializing concurrent turns on one conversation, an
  MCP isolation row for rejoin, flipping `stream-work-site` to `supported`, and
  the shared reaper of `#1323` (which now also has `rejoin/` beside
  `transcript.jsonl` to reap).
- **Not measured.** Real work-seat database and brain sizes (the 113 measured
  conversations were short lab turns); macOS; and any Antigravity CLI version
  other than 1.5.14 for rejoin.

## Addendum — 2026-11-27, Antigravity CLI level 2 rejoin launch

Addendum status: proposed

Launching an Antigravity CLI work seat to rejoin a kept conversation with
`--conversation <id>` extends the 2026-11-26 kept-rejoin-state addendum
(`#1227`, decision 0075 level 2, slice 2 of 3; enabling `stream-work-site` is
slice 3). The facts below come from the ninth measurement on Antigravity CLI
1.5.18 (`docs/evidence/adapters/agy-cli-1-5.md`, `l2c-01` through `l2c-22`)
and the seventh measurement on 1.5.14 (`l2-*`, `l2b-*`).

- **Shared resume machinery, fail-closed target coordinates, and restore whole.**
  `brokkr driver agy` declares `resume` offer receipt in its capabilities and
  decides every offered conversation through the shared machinery
  (`resume_gate`, `agy_resumes` over `Isolated::resumes`, `LaunchPlan`, `LaunchHold`,
  `Confirmation`, `LaunchTerminal`, `originating_harness_version`, the shared
  `version_qualifies` predicate used by `qualify`, and `agy --version` probed
  once per invocation under the engine HOME with
  `AGY_CLI_DISABLE_AUTO_UPDATE=true`, decision 0124). Restrictions (engine
  HOME, login link, gate hook, MCP set, `--mode`, `--model`, `--effort`, and
  `--settings`) are always composed fresh for the launch before any kept
  conversation is read, matching `l2c-08`, `l2c-10`, `l2c-11`, and `l2c-17`
  through `l2c-22`; a rejoin's launch differs from a cold launch only by the
  restored state and `--conversation <id>`. On a rejoin, as on a cold launch,
  the final workspace admission check (`unconfigured`) runs immediately before
  spawning `agy`, after the restore has completed.
  - **Root address and `persistent: true`.** An agy root's address is the kept
    `transcript` object published on the same `harness-started` checkpoint row
    as `root_session`: `{"kind": "agy-conversation", "locator": "<uuid>",
    "home": "<operator HOME>/.local/state/brokkr/agy-conversations"}` — the
    exact coordinates `eligible_offer` reads to build `owned_target`. A
    `root_session` is recorded with `persistent: true` only when both rejoin
    state was kept whole and that transcript address is published beside it;
    whenever the address cannot be published (for instance, `transcript` kind
    is undeclared or `transcript.jsonl` was not kept), rejoin state is not
    kept and `root_session` carries `persistent: false` with a typed
    `RejoinNotice::AddressUnavailable` notice.
  - **Fail-closed `owned_target` verification.** The agy reader admits
    strictly the three members the engine writes under
    `resume_context.owned_target` (`provider_id`, `persistence_locator`,
    `persistence_home`): any unknown member, or anything absent, null, empty,
    of the wrong type, unreadable, or naming a `provider_id` or
    `persistence_locator` other than the offered UUID declines cold with
    `unverified-harness` before locking or restoring, and a canonicalized
    `persistence_home` that differs from the operator's `agy-conversations`
    parent declines cold with `instance-changed`.
  - **Whole-state restore or cold decline.** Before spawn, the driver copies
    the kept `conversation.db` and `brain/` from
    `<operator HOME>/.local/state/brokkr/agy-conversations/<id>/rejoin/` into
    `<engine HOME>/.gemini/antigravity-cli/conversations/<id>.db` and
    `<engine HOME>/.gemini/antigravity-cli/brain/<id>/` with operator-only
    modes (`0700`/`0600` through `fchmod`), reusing slice 1's bounds (128 MiB,
    4,096 entries, 16 levels), no-symlink traversal, and
    regular-file/directory checks. If the shape is not enabled
    (`unsupported-resume`), boundary/hands or MCP isolation does not cover it —
    on the agy path, because Antigravity CLI has never rejoined before and has
    no pre-fence "as before" rejoin behaviour, a rejoin is taken only when the
    start input carries no sealed intent at all (a driver run by hand) or when
    the sealed isolation was built and admits the resume of agy's shape, so a
    sealed intent the standing fence let through unbuilt declines cold before
    the lock (`restrictions-unavailable`), the offered id is not a lowercase UUID
    (`invalid-session-id`), `owned_target` fails as above
    (`unverified-harness` or `instance-changed`), the installed version is
    unreadable, `resume_context.originating_harness_version` is absent, null,
    non-string, or empty (every `agy-conversation` root carries its
    `harness_version`, so an absent or unreadable originating version declines
    before locking or restoring without altering the shared reader for other
    harnesses), `version_qualifies` fails (`unverified-harness`), bindings
    would rewrite either confirmed-rejoin launch row form (see below), or the
    lock is held or any kept part is absent, non-regular, linked, empty
    (including a zero-byte `conversation.db`, which keeping also refuses with
    `persistent: false` on any emitted `root_session` and a typed notice so
    nothing un-restorable is ever recorded as rejoinable), over a bound, or unreadable (`unverified-harness`,
    matching DSH's retained-store rule in decision 0056, with a typed
    non-echoing `RestoreNotice` on stderr), anything partly written to the engine HOME is removed, the lock
    is released, no `--conversation` reaches `agy`, and the seat runs cold,
    recording `launch: "cold"` and the bounded `resume_refusal` token whenever
    the cold turn is not refused before work (a cold turn refused before work,
    such as when cold `init` names a substitute model, emits no
    `harness-started` checkpoint).
- **Same-user stated limit carried by reference.** Restoring kept state and
  holding the advisory lock operate under the same stated limit as the
  2026-11-24 and 2026-11-26 addenda (operator rulings of 2026-11-25 and
  2026-11-26 on `#1227`) and share mechanisms (m1)–(m4): a process of the
  operator's own user modifying the kept tree or engine HOME during a turn, or
  ignoring the advisory lock, is a stated limit, not a defect to close.
  Masking checks judge the exact `harness-started` row the hold is about to
  publish through one shared builder (including `resume_refusal` on declined
  offers, withholding `root_session` and `transcript` and keeping nothing
  rejoinable when a binding would rewrite that cold row); what becomes of a
  launch row whose own fixed words (`agy`, `cold`, or a refusal token) equal a
  bound value is the same question across every adapter and is tracked on its
  own (`#1242`).
- **One turn at a time on a conversation.** Before restoring, the driver takes
  one non-blocking exclusive advisory `flock` on
  `<operator HOME>/.local/state/brokkr/agy-conversations/<id>/.rejoin.lock`
  (opened with `O_NOFOLLOW | O_CLOEXEC`, mode `0600` on create, regular-file
  verified, created only when `rejoin/` exists) and holds it across restore,
  take-out, turn, post-turn keep, and put-back or set-aside cleanup, releasing
  every `flock` by an explicit unlock (`LOCK_UN`) before closing the descriptor
  on every path out via RAII drop so a forked child holding a pre-exec copy of
  the descriptor cannot keep the lock held past the lease. A refusal that
  depends only on the offer and the seat (the shape assessment,
  `declared_root_session_kind`, boundary/hands or MCP isolation, the offered
  id, `owned_target`, the installed and originating versions, and the
  launch-row masking check) is decided before the lock is opened or created. A
  refusal that depends on what the kept state holds (such as an empty or
  missing database, a missing `brain/`, an unsafe entry, or an over-bound tree)
  is decided under the conversation's lock, because only the lock makes the
  kept state one turn's to read; it writes nothing to the engine's HOME
  (rolling back anything partly written) and releases the lock on the way out.
  Because `agy` does not keep concurrent rejoins apart (`l2c-14`, `l2c-15`), a
  launch that finds the lock held declines cold (`unverified-harness` with
  `RestoreNotice::LockHeld`).
- **Confirmation from `init`, and a stray or unconfirmable first line is
  stopped.** Because `agy` exits 0 with `SUCCESS` under a new conversation id
  when given an unknown id, a malformed id, or a HOME without the database
  (`l2c-04`, `l2c-05`, `l2c-07`), stderr warnings never decide. On a rejoin,
  until the offered conversation's `init` has confirmed it, that confirmation
  is the only stdout line that is read: a rejoin is confirmed only when the
  first stdout line is a well-typed `init` row whose `conversation_id` equals
  the offered UUID (`LaunchHold` returns `Confirmation::Resumed`). Any other
  first line — not UTF-8, not JSON, a row of a known event that does not read
  as its type or names `event` twice, a row of any other event, a `result`, or
  an `init` naming another or no conversation however malformed the rest of it
  is — leaves the launch unsettled and stops `agy` immediately at that line on
  the same path a mismatched `init` takes, emitting no `harness-started` and
  no `root_session`, keeping nothing, putting the set-aside `rejoin/` back at
  the live path by one `renameat`, and ending unsettled (`lost`, no result
  sent) through `run_seat`'s shared path. All twenty-two recorded streams of
  the ninth measurement begin with `init`, and a shape is pinned to its
  measured version, so this refuses nothing that was measured; a cold launch
  folds unchanged.
- **Crash-safe live-path invariant: no restorable older copy exists at the
  live path once `agy` starts.** From the moment a rejoin's `agy` process is
  started until the keep after it has published, no restorable copy of the
  conversation's older state exists at the live `rejoin/` path. A `rejoin/` at
  the live path is only ever put there by one `renameat` of a complete staged
  copy (`.rejoin.next.<pid>.<seq>`), and only ever taken away by one
  `renameat` to a non-live sibling name (`.rejoin.aside.<pid>.<seq>`) that
  restore never reads:
  - Before starting `agy` on a rejoin (after restoring into the engine HOME),
    the driver renames the live `rejoin/` aside to `.rejoin.aside.<pid>.<seq>`.
  - It puts that copy back at `rejoin/` by one `renameat` only when the rejoin
    was never confirmed (`agy` was not started — including workspace admission
    failing after restore or spawn failing — or exited `Unconfirmed` or
    `Mismatch`).
  - Once `init.conversation_id` confirms the offered UUID, put-back is
    permanently disarmed. After a confirmed rejoin, whatever the turn's
    outcome (passed, failed with `ERROR`/non-zero exit/malformed row, killed,
    pin not confirmed including `model_substituted` or `model_unconfirmed`,
    transcript address unavailable, keep failure, or masked root), the live
    path holds either the turn's end state staged whole under slice 1's rules
    and published by one `renameat` (with `transcript.jsonl` atomically
    replaced), or nothing. A crash at any point leaves the live path whole or
    empty, never torn and never old.
  - Copies set aside under `.rejoin.aside.*` (and any rolled-back staging
    names) are removed best-effort via `openat` + `O_NOFOLLOW` +
    `unlink_if_same` while the lock is still held on drop, and are otherwise
    left under those non-live names for the shared reaper of `#1323`.
  - Wherever the tree's rules allow publishing a root after a confirmed rejoin
    that kept nothing (any non-refused-to-start, unmasked turn whose pin was
    not confirmed, whose transcript address was unavailable, or whose rejoin
    keep failed), the driver publishes `root_session` with `persistent: false`
    (and no `transcript` address) on the `launch: "resumed"` checkpoint so the
    journal's newest root tells the truth and `eligible_offer` stops at it
    without searching behind it. Everything a confirmed rejoin's launch row
    carries is known before `agy` starts: the harness word, `resumed`, the
    offered id, the kind, the observed version, and the transcript address.
    Before the lock and the restore, the driver builds the row a confirmed
    rejoin would have to publish in each form it can take (the root with
    `persistent: true` and its address; the root with `persistent: false` and
    no address) with the same builder that publishes it; if the seat's
    bindings would rewrite any byte of either, the offer declines cold with
    `unverified-harness`, because a root that cannot be recorded as observed
    is not one to rejoin. No confirmed rejoin can therefore meet a masked row
    or emit a stamped `launch: "resumed"` row without `root_session` (keeping
    every emitted resumed row valid under frozen
    `contracts/seat-record.v8.schema.json`).
- **Rejoined turns count their own use only (decision 0056 ruling 9), and cold
  folding is unchanged.** On a confirmed rejoin, `result.usage`,
  `result.num_turns`, and `result.duration_seconds` are conversation running
  totals (`l2c-02`, `l2c-03`, `l2c-11`, `l2c-13`), so nothing is taken from
  them: the turn's token counts are the sum of its own `step_update` rows'
  `usage` (adding `cache_read_tokens` back into inclusive `input_tokens`,
  matching cold turns), and `num_turns` is omitted from the seat record
  because `result.num_turns` counts cumulative user prompts with no
  per-invocation delta field (while each completed `agent_response` step still
  emits its own `seat-turn` checkpoint). Cold turns keep the pre-slice
  `step_update` decoder that ignores `step_update.usage` (so a step row with
  malformed `usage` does not fail a cold turn; its figures come from
  `result.usage` as before, `l2c-01`, `l2c-10`). On a rejoin, where
  `step_update.usage` is the only source of the turn's use, `step_update.usage`
  is a field the fold reads, so under the fold's standing row-integrity rule an
  unreadable or duplicate-key `step_update.usage` fails the turn with
  `Failure::Unread(Event::StepUpdate)`, matching how `result.usage` behaves on
  a cold turn. The `result` row is read whole as its measured type on a cold
  turn and on a rejoin alike: a `result` whose members (including
  `result.usage` and `result.num_turns`) do not read as that type is a
  malformed row and fails the turn, whether or not this launch takes a figure
  from the member. Alongside the duplicate-key row-integrity rule, every typed
  JSON object struct read by the agy driver's own modules — the rows `agy`
  writes on stdout on a cold turn and on a rejoin alike (`init`, `step_update`
  and its `usage`, `result` and its `usage` and `denied_actions`), the hook
  calls on `gate`'s stdin, any state kept on disk, and the offer coordinates in
  `resume_context` that agy's module reads itself (`owned_target` and
  `originating_harness_version`) — is held strictly to a JSON object at every
  depth of the struct, so an array in the place of that object is never read
  by position; every recorded stream writes objects, so this refuses nothing
  measured. Likewise, every name the agy driver reads (`event`,
  `step_update.step_type`, `step_update.state`, and `result.status`) is held
  strictly to a JSON string, never a one-key object or any other JSON type: for
  `event`, any non-string names no event the fold knows and is treated as any
  other line naming none (so it never confirms a rejoin); for `step_type`,
  `state`, and `status`, any non-string leaves the row unreadable and fails the
  turn as an unread row of its event, on a cold turn and on a rejoin alike;
  every recorded stream writes strings, so this refuses nothing measured. Where
  a stdout member's absence is admitted (`init.model`, `result.num_turns`, and
  `result.error`), an explicit `null` reads as absence and yields the same
  verdict (so on a rejoin, a first `init` line naming the offered conversation
  with `init.model: null` confirms the conversation and leaves the model pin
  unconfirmed just as an omitted `model` does, and the live-path rule's "pin not
  confirmed" case applies); by contrast, an
  explicit `null` in the place of `step_update.usage` on a rejoin (the turn's
  sole source of use) or in the place of a defaulted member (`result.response`,
  `result.usage`, `result.denied_actions`, or a token count in `usage`) leaves
  the row unreadable and fails the turn. The shared start-input readers
  (`serving_inputs`, the sealed reach, `capability_servers`, and the other
  records every harness reads) are held to JSON objects at every depth by
  main's shared object reader (`crate::object`, `#1448`), and agy's own
  readers — its stdout rows, hook calls, and `resume_context.owned_target` —
  read through that same module.
- **Built, not switched on.** `docs/examples/adapters/agy.json` keeps
  `resume.stream-work-site.status: "unsupported"` (recording the 1.5.14 and
  1.5.18 measurements and that the launch awaits a live measurement through
  the driver), and the engine's offer rules (`keeps_v7_rejoin`) are unchanged,
  so no agy seat is offered a session by any shipped data.
- **Not built in this slice.** Flipping `stream-work-site` to `supported` and
  naming its four evidence references (slice 3, waiting on a live rejoin
  measured through `brokkr driver agy`), an MCP isolation row for rejoin in
  `agy.json`, opening engine offers for agy seats, and the shared reaper of
  `#1323`.
- **Not measured.** A rejoin launched through `brokkr driver agy` itself; a
  turn killed mid-command and its rejoin on 1.5.18 (measured on 1.5.14 only in
  the seventh measurement); the Claude slugs; and macOS.

## Addendum — 2026-11-29, Antigravity CLI level 2 rejoin switched on (slice 3)

Addendum status: proposed

Enabling Antigravity CLI work-seat rejoin completes the level 2 slice series
(`#1227`, decision 0075 level 2, slice 3 of 3), building on the 2026-11-26
kept-state addendum and the 2026-11-27 rejoin-launch addendum. The enabling
evidence is the tenth measurement on Antigravity CLI 1.5.19 on Linux
(`docs/evidence/adapters/agy-cli-1-5.md`, `l3-01` through `l3-06`), alongside
the seventh (`1.5.14`) and ninth (`1.5.18`) measurements.

- **Engine offer rule: declared root under a `supported` covering shape only.**
  `SeatKinds` separates the two rejoin questions rather than reopening
  `keeps_v7_rejoin` for `agy`:
  - `keeps_v7_rejoin` stays `false` for `agy` and `qoder`. An agy seat is never
    offered decision 0030's flat session id (`rejoins_by_legacy`) and never
    offered a root of a kind a built-in driver writes (`claude-session`,
    `codex-thread`, `dsh-session`), even if an adapter were to name one in
    `record_kinds`.
  - `rejoins_declared_root` holds the measured unboxed standing (`boundary:
    "not applicable"`, `hands: "none"`) for `agy` (stays `false` for `qoder`,
    which stays closed on every road, and keeps main's behaviour for every
    other driver). An agy work seat is offered a root only when the site stands
    at that unboxed standing, its kind matches `record_kinds.root_session` on
    the seat's own adapter, and the shape named in `record_kinds.resume_shape`
    has status `supported` and covers the site's class (`work`), boundary, and
    hands. The unboxed standing limit is held by the engine at the offer (and
    by the `agy` driver at the launch, rule R6): an
    adapter's declaration can narrow what an agy seat is offered and does not
    lift it.
  - An agy adapter with no `record_kinds`, an inline adapterless agy seat, or a
    shape that is not `supported` loads and compiles as it would, is offered
    nothing, and launches cold with no notice. So is a boxed agy seat (or any
    agy site standing outside `boundary: "not applicable"` and `hands:
    "none"`, whatever its adapter declares) whose command the engine reads as
    the `agy` driver; one reached by another command can be offered a session,
    which the driver declines cold with `resume_refusal:
    "restrictions-unavailable"` (rule R6).
- **Example adapter.** `docs/examples/adapters/agy.json` sets
  `resume.stream-work-site.status` to `supported` with identity
  `{"version": "1.5.19", "applies_to": "1.5.19"}` for `classes: ["work"]`,
  `boundaries: ["not applicable"]`, `hands: "none"`, names all four evidence
  references (`interface`, `restrictions`, `root`, `accounting`) and its
  `limitations`, and adds the Linux MCP isolation row for
  `{"resume": "stream-work-site"}` with `hands: "none"` (recording `l3-04`'s
  empty MCP set in the driver's fresh HOME and noting that planted user servers
  were measured only on rejoins without the driver in `l2b-02` and `l2b-03` on
  1.5.14 and `l2c-11` on 1.5.18; `native_write`, `store_read`, and
  `process_read` remain `unmeasured` for the same reasons as the cold rows).
- **Controller's rules for the operator.**
  - **R1.** The tenth measurement was taken on `main` at `b99a96d5e` with
    `l3-lab.patch`, because no engine without a change offers an agy seat a
    session. It stands as the measurement for `supported`; the controller
    repeats the live measurement on the judged head with the shipped example
    adapter and no lab patch before opening a pull request, and does not open
    one if it fails.
  - **R2.** `supported` covers the unboxed work seat (`boundary: "not
    applicable"`, `hands: "none"`) on Linux alone. A boxed agy rejoin was
    recorded without the driver on `1.5.18` (`l2c-12`, `l2c-13`), while a boxed
    rejoin through the driver is not measured and is not switched on; a boxed
    agy seat does not rejoin (and no harness has a supported boxed rejoin
    today).
  - **R3.** The version is matched exactly to `1.5.19`. When `agy` updates
    itself, the driver's gate declines rejoin cold with `unverified-harness`
    until the new version is measured and the shape is updated.
  - **R4.** An agy seat's only road to an offer is its declared root under a
    `supported` covering shape.
  - **R5.** The standing in R2 (`boundary: "not applicable"`, `hands: "none"`)
    is held by the engine for the `agy` driver. An adapter's declaration can
    narrow what an agy seat is offered and does not lift or widen it. Opening a
    boxed agy rejoin takes a measurement through the driver and a change of the
    engine's rule, in a slice of its own.
  - **R6.** The same standing is held by the `agy` driver at the launch:
    offered a conversation, it rejoins only if the input's own `boundary` is
    `not applicable` and its `hands` is `none`; at any other standing, or with
    either marker absent, it declines cold, by whatever command and under
    whatever adapter text it was reached, whatever assessment the input
    declares. Where the assessment itself would have enabled the rejoin, the
    refusal is `resume_refusal: "restrictions-unavailable"`; an assessment that
    does not enable it is refused first by the shared gate with that gate's own
    token. The engine
    holds the standing at the offer (R5) and the driver at the launch, so a
    command the engine does not read as the `agy` driver (a wrapper script, or
    the spelling `driver -- agy`, which the CLI also accepts) can be offered a
    session and the driver still declines it. What R6 forbids is a launch of
    the `agy` driver that rejoins outside the measured standing. Its limit: the
    driver believes the `boundary` and `hands` the engine wrote into its input;
    a program that stands between the engine and the driver and rewrites that
    input is a custom harness that owns its own contract, and is outside R6.
- **Standing limits and out of scope.** The same-user limit of the 2026-11-26
  and 2026-11-27 addenda stands. Boxed agy rejoin through the driver (recorded
  without the driver on `1.5.18` in `l2c-12` and `l2c-13`, not measured through
  the driver and not switched on; the unboxed standing limit is held by the
  engine at the offer and by the `agy` driver at the launch, and an adapter's
  declaration does not lift it),
  version-matching policy beyond exact match or a pinned `agy` binary, `#1323`,
  `#1324`, `#1245`, the Claude slugs, and macOS are not part of this slice.

## Addendum — 2026-12-01, the Antigravity CLI example moves to 1.5.20

Addendum status: proposed

On 2026-11-30, the day after the tenth measurement, `agy` updated itself on the
measuring host from 1.5.19 to 1.5.20. That is what the exact rule costs: under
R3 the example's rejoin was declined on that host (`unverified-harness`) until
this move. The rule says so; no declined turn was recorded.

The operator ruled on 2026-12-01, by question dialog:

- "Exact, move to 1.5.20": the version rule stays exact, and the example moves
  to 1.5.20.
- "Small PR first": the move lands on its own, ahead of the boxed rejoin
  (`#1492`), which is no part of it.

So:

- **R3 stands.** The version is matched exactly, and the example's version is
  now `1.5.20`, in place of the `1.5.19` the addendum of 2026-11-29 names.
- **The evidence is the eleventh measurement**
  (`docs/evidence/adapters/agy-cli-1-5.md`, `l4-01`, `l4-02`, `l4-11` and
  `l4-12`), taken on `main` at `7137e21a3` as it is, unboxed, on
  `gemini-4-neon` at `low`, on Linux. The example's `stream-work-site` identity,
  its evidence members, the limitation that names the version and the MCP row
  for a resume of that shape move with it.
- **R1 holds for this move:** the controller repeats the rejoin on the judged
  head with the tree's own example adapter before opening a pull request.
- Nothing else of the addendum of 2026-11-29 changes: the standing is the
  unboxed one, and a boxed agy seat does not rejoin.

## Addendum — 2026-12-01, the boxed standing

Addendum status: proposed

Slice 3 (addendum of 2026-11-29) switched Antigravity CLI rejoin on at one
standing only, the unboxed work seat (`boundary: "not applicable"`,
`hands: "none"`), while boxed work seats — which story lanes run — still
started a new conversation on every return. `#1492` (slice 4 of `#1227`) opens
rejoin for the boxed work seat beside the unboxed one on Antigravity CLI
`1.5.20`, on the twelfth measurement (`docs/evidence/adapters/agy-cli-1-5.md`,
turns `l4-03` to `l4-10`, `l4-13` and `l4-14`).

The operator ruled on 2026-12-01, by question dialog:

- **"Both"**: the boxed and the unboxed standing both rejoin, and the contract
  changes so that an adapter can name more than one resume shape.
- **"Replace it"**: one plural public constant
  (`brokkr_protocol::adapter_data::AGY_REJOIN_STANDINGS`, re-exported by
  `brokkr_drivers::adapters`) replaces `AGY_REJOIN_STANDING` at both paths; the
  singular constant is removed, not kept beside it (it has shipped in no
  release).
- **"Exact, move to 1.5.20"**: the version rule stays exact, per shape.
- **"Small PR first"**: the 1.5.20 move for the unboxed standing landed first
  in its own addendum above.

What changes:

- **Contract (`record_kinds.resume_shape`).** `record_kinds.resume_shape` is
  either one shape name (as before) or a non-empty list of distinct shape
  names; every name must be declared in the adapter's `resume`. A single name
  written as a string and the same name written as a one-member list parse to
  the same declaration and behave the same in the loader, the offer, the
  compile, and the driver; however, an adapter's digest is of its source bytes
  (the witness rule), so the two spellings pin differently and a run started
  under one does not get its offer under the other. The loader refuses an empty
  list, a repeated name, an undeclared name, a `root_session` with no
  `resume_shape`, and a `resume_shape` with no `root_session`. `resume_shape`
  is still never serialized: no wire, journal, export, or contract-schema
  change.
- **One constant, two shapes.** `brokkr_protocol::adapter_data::AGY_REJOIN_STANDINGS`
  is the one home of both measured standings and their paired shape names:
  `("not applicable", "none")` with `stream-work-site`, and
  `("namespace", "boxed")` with `stream-work-site-boxed`. Each shape carries
  its own identity, evidence, boundaries, hands, limitations, and MCP isolation
  row; nothing is shared between them by inheritance or default.
- **R1 (live repeat before PR).** The twelfth measurement's four lab pairs ran
  on `main` at `7137e21a3` with `l4-lab.patch`. Before opening any pull
  request, the controller repeats both rejoins live on the judged head with the
  tree's own example adapter and no lab patch — unboxed and boxed — and does
  not open one if either fails.
- **R2 (two measured standings).** `supported` now covers two Linux work-seat
  standings on Antigravity CLI `1.5.20`: the unboxed work seat
  (`boundary: "not applicable"`, `hands: "none"`, shape `stream-work-site`) and
  the boxed work seat (`boundary: "namespace"`, `hands: "boxed"`, shape
  `stream-work-site-boxed`). The boxed standing does not read network or binds
  — the box's reach is the engine's and is rebuilt on every visit from the site
  — while the twelfth measurement ran with no network and no binds, so a boxed
  rejoin with either is not measured. No third standing is covered.
- **R3 (exact version, per shape).** Exact version matching holds per shape, so
  one shape can be declined by version (`unverified-harness`) while the other
  rejoins if its version matches.
- **R4 and R5 (engine offer).** An agy seat's only road to an offer remains
  its declared `agy-conversation` root (never decision 0030's flat session id
  or a built-in driver's root kind; Qoder stays closed on every road). The
  engine offers an agy seat its declared root only when all four hold: the
  site's standing is listed in `AGY_REJOIN_STANDINGS`; the adapter's
  `record_kinds.resume_shape` names the shape paired with that standing; that
  shape is `supported`; and that shape covers the site (`class: "work"`, the
  standing's boundary and hands). A declaration can narrow this (for example,
  naming only one of the two shapes) and cannot widen it: a shape of another
  name that covers a standing buys nothing, and a third standing is never
  offered whatever is declared. For an adapter that declares
  `record_kinds.resume_shape`, a shape of its `resume` that `resume_shape` does
  not name does not exist for rejoin downstream of the loader — neither at a
  declared-root offer nor in the assessment the engine hands a driver, enforced
  in one place from the same rejoin set (named and `supported`), whatever its
  driver. For a built-in driver (`claude`, `codex`, `dsh`, `lanetally`) whose
  adapter declares `record_kinds` with `resume_shape` and also declares that
  driver's own shape without naming it, the engine's v7 rule still offers its
  built-in root while the narrowed assessment omits that unnamed shape, so the
  driver declines cold with `unsupported-resume` (failing closed: an adapter
  that names its rejoin shapes rejoins by the named ones only, whatever its
  driver; no shipped adapter is such an adapter). An adapter that declares no
  `record_kinds` (every shipped built-in) is handed its full assessment
  unchanged.
- **R6 (driver launch).** If the `agy` driver rejoins, then an engine that read
  the seat's command as the `agy` driver would have offered that root. Offered
  a conversation, `brokkr driver agy` looks up the standing the input states in
  `AGY_REJOIN_STANDINGS` and asks every launch question — the shared
  `resume_gate` (status, accounting evidence, covering of `class: "work"`,
  boundary and hands through the shared
  `brokkr_protocol::adapter_data::resume_shape_covers` check the engine's offer
  also calls, and exact version), the declared root, and the measured resume MCP
  row — about that paired shape and no other. The driver also binds the stated
  standing to the hands the launch will actually run with: the boxed shape is
  rejoined only by a launch whose hands are the engine's box built from a
  sealed serving intent for that boundary (no `--mode`, workspace tool alone on
  the gate), and the unboxed shape only by a launch with no box; either
  mismatch declines cold with `restrictions-unavailable` and runs whatever cold
  launch the input would have had. Because the standing decides which shape is
  asked about, it is read ahead of `resume_gate` once a non-empty assessment is
  confirmed — a change from slice 3: every input that states no listed standing
  (or omits either marker) and carries a non-empty assessment declines cold
  before the version is read with `restrictions-unavailable` (including when
  that assessment holds `stream-work-site` at a status other than `supported`,
  where slice 3 journaled `unsupported-resume`), while `unsupported-resume`
  remains the token for an absent or empty assessment and for a listed standing
  whose paired shape is absent or not `supported`. The driver never rejoins on
  the strength of any shape other than the one paired with the stated standing;
  a call made by hand outside the engine can still hand the driver any
  assessment, and the driver judges that assessment against the paired shape
  alone.
- **Out of scope.** The same-user limit of earlier addenda stands. macOS; any
  model other than `gemini-4-neon` (including the Claude slugs); a boxed seat
  with network or extra binds; any third standing; a second rejoin of one
  conversation or a driver-declined boxed rejoin on a live turn; tee'd stream
  capture of a boxed rejoin; a sealed/unsealed store-read control pair on a
  rejoin; version-matching policy beyond exact match; `#1323`; `#1324`; and
  `#1245` remain out of scope of this slice.

## Addendum — 2026-12-03, `driver -- agy` no longer runs the `agy` driver (#1481)

Addendum status: proposed

In the 2026-11-29 addendum's rule R6 note, two paths were named by which a
command the engine does not read as the `agy` driver could reach the `agy`
driver and be offered a session outside R5: a wrapper script, and the CLI
spelling `driver -- agy`. With `#1481`, `brokkr driver` reads its own process
arguments through the engine's reader (`brokkr_runtime::argv::driver_dispatch`,
the public entry into `Dispatch::of`) and refuses any spelling whose kind or
tail differs — including `driver -- agy` — before any harness starts, file is
written, or protocol line is emitted. That spelling therefore no longer runs
the `agy` driver. The wrapped-seat case (a custom command or wrapper script
that itself invokes `brokkr driver agy`) remains unchanged under R6.
Bundle compilation likewise refuses any seat whose composed command reads as
a different driver dispatch than its adapter's declared `driver` (for
example, when `model_flag` or expansion supplies the kind token behind a
`Raw` declaration), and refuses an inline seat dispatching a built-in driver
when a loaded library adapter of that kind's name declares a `driver` that
reads differently, so neither composition nor an inline borrow can pair a
built-in driver with an adapter declaring another dispatch.

## Addendum — 2026-12-23, the boxed rejoin admits later 1.x releases (#1240)

Addendum status: proposed

R3 of the addenda of 2026-11-29 and 2026-12-01 matches the `agy` version
exactly, per shape. The operator's ruling in `#1240` amends it for the boxed
shape. The rule, its evidence and its limits are the addendum of the same date
to [decision 0056](0056-same-instance-session-resumption.md).

- **R3, `stream-work-site-boxed`.** The shape declares
  `identity.semver_compatible: true` at `applies_to: "1.5.20"`. The driver
  rejoins on 1.5.20 and on any later 1.x release, if the version the
  conversation was opened under is in that range too. An older release, a
  prerelease, another major version and a missing version are declined with
  `unverified-harness`, before the conversation is locked or restored.
- **R3, `stream-work-site`.** Unchanged: exactly `1.5.20`. On 1.5.25 unboxed
  cold turns failed (Fifteenth measurement), and no later release has been
  measured unboxed.
- **R3 stays per shape.** One shape's declaration says nothing about the other.
- **Restrictions.** Every visit writes the gate hook, `mcp_config.json`,
  `--settings` and a fresh HOME, whatever the version, so a rejoin on a later
  release passes what one on 1.5.20 passes. The masking check of the launch row
  covers the note the row then carries.
- **Out of scope lists.** The "version-matching policy beyond exact match" that
  both earlier addenda leave out is settled by this one.
