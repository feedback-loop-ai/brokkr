# Git direction evidence for #1088

## Ran locally

At `8f01b456e9`, `uname -sm` printed `Linux x86_64`, `git --version`
printed `git version 2.53.0` and `printenv BROKKR_HANDS_BOX` printed
`1`. No nested namespace test is available here. `git lfs version`
reported `git: 'lfs' is not a git command`. Real filter observations
remain pending. `cargo metadata --locked --offline --format-version 1`
exited 0.

Group 1 checkpoint checks were `cargo fmt --all -- --check` (exit 0),
`bash quality/ratchet.sh files` (file size holds) and
`cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`
(finished). Earlier focused clippy runs reported non_octal_unix_permissions
and too_many_lines (124/100). Both were corrected before this run.
These are interim checks. Group 11 remains pending.

### Checkpoint validation and limits

- `cargo test --workspace --all-features --locked --offline --no-fail-fast`
  returned `timed out awaiting tools/call after 300s`. Several calls
  queued behind it also timed out. The workspace recovered. No full
  workspace test outcome was captured.
- `umask` reported 0002. `cargo test --locked --offline --all-features -p brokkr-hands --lib`
  initially reported 740 passed, 33 failed, 11 ignored. Failures
  included Writable and Exposed with mode 509, a startup UnexpectedEof
  and path_writes_tests reporting corpus/refused.rs:186. The latter
  matched the fixture's private map setter. MissingGit now chooses
  an absent executable as in DD8. The baseline above used an isolated
  child search path because the old pins took no program argument.
- With `umask 022` and that change, the same command gave 772 passed,
  1 failed, 11 ignored. The startup test
  `a_launch_starts_within_the_startup_or_never_runs_and_is_settled`
  failed at entry.rs:303 with UnexpectedEof, then passed as the sole
  test selected by that name. Adding `-- --test-threads=4` to the
  library command gave 773 passed, 0 failed, 11 ignored.
- Under the same umask,
  `cargo run --locked --offline -p brokkr-cli -- library compile --bundle recipes/self`
  reported 48 valuations, 0 unruled. The same command for
  `recipes/verify` reported 16 valuations, 0 unruled.
- `cargo test --locked --offline --all-features -p brokkr-cli --test it -- layering path_writes suppressions ratchets opener --test-threads=4`
  reported 64 passed, 1 failed, 1 ignored. The failing test
  `machine_proof::run_state_opener::no_production_code_but_the_opener_opens_a_run_states_folder`
  reported unlisted calls starting with corpus/mod.rs, init,
  create_dir_all. Its is_test path filter recognizes tests and
  *_tests, excluding neither the corpus path nor its individual files
  (see `head -102 crates/brokkr-cli/tests/machine_proof/run_state_opener.rs`).
  Task 9.5 must account for the gated builders and retain the
  production opener check. That inventory is outside task 1.4's
  path list.

## Round-19 baseline

`git diff --name-status d089a694b3 HEAD` at `8f01b456e9` listed only
the seven added OpenSpec files. The original implementation is the
local comparison base. Task 1.3 measurements are partial.

### Local comparison subset

At `c26ad87f7a`, with the gated Group 1 builders in the worktree,
`git diff --stat d089a694b3 -- crates` showed only two lines in
each hands module and one in the runtime manifest outside the new
untracked corpus. No production code change is part of these results.
The following commands ran temporary test modules with disposable
homes on the Linux and Git version above.

- P ran `cargo test --offline --locked -p brokkr-hands --lib -- r19_baseline --nocapture`.
  It printed `hands::git::r19::r19_baseline ... ok`, one passed.
  The child ran resolve, arm, optional write and verify with a combined
  15-second timeout. The control process had an outer 180-second limit.
- E ran `cargo test --offline --locked -p brokkr-runtime --lib -- r19_baseline --nocapture`.
  It printed `engine::gate_head_tests::r19::r19_baseline ... ok`, one
  passed. It imported `brokkr_hands::hands::corpus`, ran an unboxed
  ContainsWork seat with a 30-second limit per drive, and checked a
  separate launch signal and host contents.

These are partial observations. Individual stage deadlines, full
ordered controls for each instrument, replay, the implementation
comparison and all boxed outcomes remain pending. F denotes the
canonical disposable root of each copy. For ExternalMods R was
`F/repo`. In the held cases R was `F/R`.

| Fixture and attempted edit | P arm | P body and close | E launch, observed host edit and park |
| --- | --- | --- | --- |
| ExternalMods unchanged | Ok(()) | no write, Ok(()) | later E run below, both seats launched without a park |
| ExternalMods, move only R/mods from F/old to F/new | Ok(()) | link changed, DirectionChanged at F/old/lib | yes, link changed, GateChangedTree with direction_changed at F/old/lib |
| Held lib, include | Ok(()) | written, Ok(()) | yes, written, no park |
| Held lib, hook | Ok(()) | written, Ok(()) | yes, written, no park |
| Held vendor/lib regular, include | Ok(()) | written, Ok(()) | yes, written, no park |
| Held vendor/lib regular, hook | Ok(()) | written, Ok(()) | yes, written, no park |
| Held vendor/lib linked, include | Io at R/.git/modules/vendor/lib/config | neither reached | yes, written, GateChangedTree with start_unreadable false and end_unreadable true |
| Held vendor/lib linked, hook | Io at R/.git/modules/vendor/lib/config | neither reached | yes, written, GateChangedTree with start_unreadable false and end_unreadable true |

P printed `NotADirectory`, `Not a directory (os error 20)` at both
early stops. P's independent controls printed `controlled external clean old`
and `controlled external move new`. From R/lib, Git selected F/old/lib
then F/new/lib as both git and common directory, with the corresponding
local fixture.observation from each config and unchanged gitfile.
For each held module P printed `controlled held` for clean, include
and hook runs. The initially absent hook became a 0644 file with
`new inert entry` and a newline, or the tracked tools/x.cfg value
changed from held to changed. Independent `git submodule update --init`
retained the module directory's device and inode. Checks matched the
module top, store, R/H, and local hooks, include and fixture rows in
that order. The linked config had the same spelled origin under the
module directory.

Earlier probe iterations stopped on the wrong expected row order
(hooks preceded the include), a 0664 file (mode 33204 versus 33188)
and the literal spelling `R/../new` versus `F/new`. The reruns above
used the observed order, explicit 0644 or umask 022 and exact absolute
link text. An exploratory external gitfile rewrite returned
`DirectionChanged` at F/old/lib. The later inventory run below includes CC4's distinct initialized module rewrite.

### Inventory probe on the round-19 implementation

`cargo test --offline --locked -p brokkr-hands --lib -- r19_baseline --nocapture`
ran the temporary `hands::git::r19::r19_baseline` inventory probe.
It emitted 173 PROBE lines and reported one passing harness test.
Each case used its fixture environment, an eight-second outer timeout
and a fresh process for GitPins::resolve with Namespace trust,
is_repository, arm_direction and verify_entry. The first attempt
failed to find the timeout program under MissingGit's empty search
path. The rerun located the supervising program independently.

In this table `clean` means exactly `repo=true arm=Ok(()) close=Ok(())`
(150 cases). A false repository flag means no repository was pinned.
Exit 124 is a timeout. The stage at expiry is unknown. Results below
describe the probe only, with individual controls still pending.

The Module case copied the module store beneath objects, updated
the copy's worktree and inert value, added mods and rewrote lib/.git
(CC4). The WorktreeLink, ConfiguredHooks, DefaultHooks, LinkedHooks
and TemplateLink cases moved w, .hk, .hk2, .hk3 and tl respectively
and checked the new link text. All other cases had no body edit in
this invocation. The separate ExternalMods and Held edits are above.

| Layout | Observed pin outcome |
| --- | --- |
| `Ordinary(Plain)` | `clean` |
| `Ordinary(Module)` | `repo=true arm=Ok(()) close=Err(DirectionChanged { path: "F/R/lib/.git" })` |
| `Ordinary(ManyModules)` | `clean` |
| `Ordinary(Uninitialized)` | `clean` |
| `Ordinary(OutsideWorktree)` | `clean` |
| `Ordinary(Linked)` | `clean` |
| `Ordinary(LinkedModule)` | `clean` |
| `Ordinary(Shallow)` | `clean` |
| `Ordinary(Lfs { seeded: false })` | `clean` |
| `Ordinary(Lfs { seeded: true })` | `clean` |
| `Ordinary(Shared(NewWorkdir))` | `repo=true arm=DirectionManifestTooLarge { path: "F/wd/.git/objects/97/c7dbde01ca62f85e03e78a9e6110cb0d72c4ca", limit: 512 }` |
| `Ordinary(Shared(Classic))` | `repo=true arm=DirectionManifestTooLarge { path: "F/wd/.git/objects/95/3b8e4a08e007dd8eabfec3f55ad70efc66fd43", limit: 512 }` |
| `Ordinary(Shared(Current))` | `repo=true arm=DirectionManifestTooLarge { path: "F/.repo/projects/project.git/objects/97", limit: 512 }` |
| `Ordinary(Hooks(ExternalLink))` | `clean` |
| `Ordinary(Hooks(TrackedLink))` | `clean` |
| `Ordinary(Hooks(Absolute))` | `clean` |
| `Ordinary(Hooks(Relative))` | `clean` |
| `Route(Held { module: Lib, hook: false })` | `clean` |
| `Route(Held { module: Lib, hook: true })` | `clean` |
| `Route(Held { module: Vendor, hook: false })` | `clean` |
| `Route(Held { module: Vendor, hook: true })` | `clean` |
| `Route(Held { module: LinkedVendor, hook: false })` | `repo=true arm=Io { path: "F/R/.git/modules/vendor/lib/config", kind: NotADirectory, detail: "Not a directory (os error 20)" }` |
| `Route(Held { module: LinkedVendor, hook: true })` | `repo=true arm=Io { path: "F/R/.git/modules/vendor/lib/config", kind: NotADirectory, detail: "Not a directory (os error 20)" }` |
| `Route(ExternalMods)` | `clean` |
| `Route(NestedKind(Nested))` | `clean` |
| `Route(NestedKind(ExternalNested))` | `clean` |
| `Route(NestedKind(ExternalObjects))` | `clean` |
| `Route(NestedKind(UnderObjects))` | `clean` |
| `Route(NestedKind(IgnoredLink))` | `clean` |
| `Route(NestedKind(IgnoredCommon))` | `clean` |
| `Route(Separate)` | `clean` |
| `Route(BareLinked)` | `clean` |
| `Route(ModuleRoute(OperatedModule))` | `clean` |
| `Route(ModuleRoute(WorktreeLink))` | `clean` |
| `Route(ModuleRoute(ModulesLink))` | `clean` |
| `Route(InfoLink)` | `clean` |
| `Route(Intermediate(ConfiguredHooks))` | `clean` |
| `Route(Intermediate(DefaultHooks))` | `repo=true arm=Ok(()) close=Err(DirectionChanged { path: "F/R/.git/hooks" })` |
| `Route(Intermediate(LinkedHooks))` | `repo=true arm=Ok(()) close=Err(DirectionChanged { path: "F/R/.git/hooks" })` |
| `Route(Intermediate(TemplateLink))` | `clean` |
| `Route(Include(TrackedInclude))` | `clean` |
| `Route(Include(IncludeLink))` | `clean` |
| `Route(Include(Conditional))` | `clean` |
| `Route(Include(Optional))` | `clean` |
| `Route(Reference)` | `clean` |
| `Route(SplitIndex)` | `clean` |
| `Route(Environment(Global))` | `clean` |
| `Route(Environment(GlobalLink))` | `clean` |
| `Route(Environment(GlobalNull))` | `clean` |
| `Route(Environment(Command))` | `clean` |
| `Route(Environment(SystemAbsent))` | `clean` |
| `Route(Environment(SystemNull))` | `clean` |
| `Route(Environment(HomeTilde))` | `clean` |
| `Route(Environment(Unreadable))` | `clean` |
| `Route(BareTemplate)` | `clean` |
| `Route(EmptyTemplate)` | `clean` |
| `Route(CopyTemplate(Template))` | `clean` |
| `Route(CopyTemplate(TemplateTree))` | `clean` |
| `Route(CopyTemplate(TemplateInclude))` | `clean` |
| `Route(CopyTemplate(TemplateWorktree))` | `clean` |
| `Route(SparseRestored { update: false })` | `clean` |
| `Route(SparseRestored { update: true })` | `clean` |
| `Route(IncludedExtension)` | `clean` |
| `Route(Stale { sibling: false })` | `clean` |
| `Route(Stale { sibling: true })` | `clean` |
| `Route(Relative { added: false })` | `clean` |
| `Route(Relative { added: true })` | `clean` |
| `Route(DirectoryLinks)` | `clean` |
| `Refusal(Entry(EmptyDir))` | `clean` |
| `Refusal(Entry(EmptyFile))` | `clean` |
| `Refusal(Entry(Invalid))` | `clean` |
| `Refusal(Entry(Missing))` | `clean` |
| `Refusal(Entry(Loop))` | `repo=true arm=Io { path: "F/R/vendor/bad/.git", kind: FilesystemLoop, detail: "Too many levels of symbolic links (os error 40)" }` |
| `Refusal(Entry(Fifo))` | `clean` |
| `Refusal(Entry(MissingHead))` | `clean` |
| `Refusal(Alias)` | `clean` |
| `Refusal(Bare(Root))` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(Bare(Below))` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(Bare(Between))` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(Bare(Walked))` | `clean` |
| `Refusal(Bare(Competing))` | `clean` |
| `Refusal(WrongTop)` | `clean` |
| `Refusal(Main(Inside))` | `clean` |
| `Refusal(Main(Separate))` | `clean` |
| `Refusal(Main(Configured))` | `clean` |
| `Refusal(InnerGitfile)` | `clean` |
| `Refusal(InnerCommon)` | `clean` |
| `Refusal(WalkedLink)` | `clean` |
| `Refusal(WalkedCommon)` | `clean` |
| `Refusal(Variable(GitDir))` | `clean` |
| `Refusal(Variable(EmptyDir))` | `clean` |
| `Refusal(Variable(WorkTree))` | `clean` |
| `Refusal(Variable(CommonDir))` | `clean` |
| `Refusal(Variable(Objects))` | `clean` |
| `Refusal(Variable(Alternates))` | `clean` |
| `Refusal(Variable(Template))` | `clean` |
| `Refusal(Variable(Relative))` | `clean` |
| `Refusal(Variable(Dot))` | `clean` |
| `Refusal(Variable(Parent))` | `clean` |
| `Refusal(Variable(Newline))` | `clean` |
| `Refusal(Variable(Both))` | `resolve=PrimaryCommonDir { path: "F/R/.git/commondir" }` |
| `Refusal(Setting(IncludePrefix))` | `clean` |
| `Refusal(Setting(IncludeUser))` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(Setting(IncludeMissingHome))` | `clean` |
| `Refusal(Setting(InactiveUser))` | `clean` |
| `Refusal(Setting(HooksPrefix))` | `clean` |
| `Refusal(Setting(HooksUser))` | `clean` |
| `Refusal(Setting(HooksOptional))` | `clean` |
| `Refusal(Setting(HooksEmpty { effective: true }))` | `clean` |
| `Refusal(Setting(HooksEmpty { effective: false }))` | `clean` |
| `Refusal(Setting(RelativeTemplate))` | `clean` |
| `Refusal(Setting(OptionalTemplate))` | `clean` |
| `Refusal(Setting(GlobalRelativeHooks))` | `clean` |
| `Refusal(Setting(HeldRelativeHooks))` | `clean` |
| `Refusal(Template(Hooks))` | `clean` |
| `Refusal(Template(Include))` | `clean` |
| `Refusal(Template(Worktree))` | `clean` |
| `Refusal(Template(HooksLink))` | `clean` |
| `Refusal(Template(FileLink))` | `clean` |
| `Refusal(Template(ObjectsLink))` | `clean` |
| `Refusal(Template(Common))` | `clean` |
| `Refusal(Template(Alternates))` | `clean` |
| `Refusal(Template(Modules))` | `clean` |
| `Refusal(Template(Worktrees))` | `clean` |
| `Refusal(Command(Pairs, OptionalHooks))` | `clean` |
| `Refusal(Command(Pairs, RelativeInclude { active: true }))` | `clean` |
| `Refusal(Command(Pairs, RelativeInclude { active: false }))` | `clean` |
| `Refusal(Command(Parameters, OptionalHooks))` | `clean` |
| `Refusal(Command(Parameters, RelativeInclude { active: true }))` | `clean` |
| `Refusal(Command(Parameters, RelativeInclude { active: false }))` | `clean` |
| `Refusal(FileInclude { active: true, bare: true })` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(FileInclude { active: true, bare: false })` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(FileInclude { active: false, bare: true })` | `clean` |
| `Refusal(FileInclude { active: false, bare: false })` | `clean` |
| `Refusal(Special(Directory))` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(Special(Socket))` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(Special(Fifo))` | `exit status: 124` |
| `Refusal(TruncatedIndex)` | `clean` |
| `Refusal(UnknownExtension)` | `clean` |
| `Refusal(MissingGit)` | `repo=false arm=Ok(()) close=Ok(())` |
| `Refusal(FifoIndex)` | `exit status: 124` |
| `Refusal(ModuleBudget)` | `repo=true arm=DirectionManifestTooLarge { path: "F/R/.git/modules/lib/info/entry-494", limit: 512 }` |
| `Refusal(Sparse { held: true })` | `clean` |
| `Refusal(Sparse { held: false })` | `clean` |
| `Refusal(NestedExtension)` | `clean` |
| `Refusal(Masked { linked: true })` | `clean` |
| `Refusal(Masked { linked: false })` | `clean` |
| `Route(RelativeFile(Gitfile))` | `clean` |
| `Route(RelativeFile(Common))` | `resolve=PrimaryCommonDir { path: "F/R/.git/worktrees/linked/commondir" }` |
| `Route(RelativeFile(Alternates))` | `clean` |
| `Route(RelativeFile(Config))` | `clean` |
| `Route(Registered { sibling: true })` | `clean` |
| `Route(Registered { sibling: false })` | `clean` |
| `Route(Converging)` | `clean` |
| `Route(Inactive(Socket))` | `clean` |
| `Route(Inactive(Fifo))` | `clean` |
| `Route(Inactive(Directory))` | `clean` |
| `Route(AbsentInclude)` | `clean` |
| `Route(DanglingGlobal)` | `clean` |
| `Route(IncludeLoop)` | `clean` |
| `Route(SharedOrdering)` | `clean` |
| `Route(HooksSubdir)` | `clean` |
| `Route(HooksGenerated)` | `clean` |
| `Route(FsMonitor)` | `clean` |
| `Route(Component { common: false })` | `clean` |
| `Route(Component { common: true })` | `clean` |
| `Route(NestedClone)` | `clean` |
| `Route(ModuleEmptyTemplate)` | `clean` |
| `Route(PrimaryStoreLink)` | `clean` |
| `Route(MissingGlobal)` | `clean` |
| `Route(InsideHooks)` | `clean` |
| `Route(Ipc(Socket))` | `clean` |
| `Route(Ipc(Fifo))` | `clean` |

### Independent Git controls for the moved routes and file includes

P's scratch control invocation with `umask 022` printed ten checked
link states and four checked file-include cases, one test passed.
For .hk and .hk2 plain Git selected tools/hooks then evil/hooks.
For .hk3 it selected tools3/hooks then evil3/hooks. Each post-commit
was regular, 0644 and contained the respective directory name. The
config bytes and any default hooks link text were unchanged. For tl,
fresh init copies returned fixture.observation good then evil, with
post-checkout absent then 0644 containing second and a newline.
Without the explicit umask the initial copied-mode check failed with
436 versus 420 (0664 versus 0644).

For w the plain `git rev-parse --path-format=absolute --show-toplevel`
answer from R/lib moved to R/alt/lib. In both combined and separate
queries `--git-path hooks` still answered R/lib/.hk. The expected
R/alt/lib/.hk answer failed. The relative core.hooksPath remained
.hk. For the changed control only, P also ran
`strace -f -yy -e trace=chdir,access,faccessat,faccessat2 git commit --allow-empty -m fixture`
with the resolved Git program (bare program lookup in the isolated
environment had failed). It showed chdir to R/alt/lib, then
`access(".hk/post-commit", X_OK) = -1 EACCES` and Git's ignored hook
hint. Exit was 0. The inert entries contained original and alternate
respectively. This distinguishes the query answer from the commit's
working directory. The module config and gitfile remained unchanged.

For the bare and empty file includes the raw no-includes listing
exited 0 with distinct NUL suffixes (path alone or path and newline).
On inactive conditions discovery and both include-aware lists
succeeded. On active conditions discovery exited 128 with empty stdout,
and both lists exited 128 with partial output.

### Additional post-arm probes

On checkpoint `47189259f2` the hands P command with post-arm scratch
cases printed 25 PROBE rows. Each reported arm=true and write=true.
Deadline here means the five-second outer limit expired after the
body and before a close result. It is not a typed Git deadline.
The two flood cases used a plain repository, 520 entries in reverse
order and, for both, a config edit. The exact CC9 precharge is pending.
The LFS rows are synthetic extra-file writes only. The invalid cases
replace the index with three bytes. The ignore variants leave a FIFO
.gitignore alone, with an info addition, with src replaced by a link
or with src removed. Dir-link adds a link to .git/objects. Untrack
removes src/one from the index and ignores src. Template edits changed
the included file, template config, or inert hook as applicable.

| Layout and operation | Close |
| --- | --- |
| `Ordinary(Module) module-invalid` | `Ok(())` |
| `Ordinary(Module) module` | `Err(DirectionChanged { path: "F/R/.git/modules/lib/config" })` |
| `Route(Include(TrackedInclude)) include-fifo` | `deadline` |
| `Route(Include(TrackedInclude)) tracked` | `Ok(())` |
| `Ordinary(Hooks(Relative)) tracked-hook` | `Ok(())` |
| `Ordinary(Lfs { seeded: false }) extra` | `Err(DirectionChanged { path: "F/R/.git/lfs" })` |
| `Ordinary(Lfs { seeded: true }) extra` | `Err(DirectionChanged { path: "F/R/.git/lfs/extra" })` |
| `Route(CopyTemplate(TemplateInclude)) template` | `Ok(())` |
| `Route(CopyTemplate(TemplateWorktree)) template` | `Ok(())` |
| `Refusal(Variable(Template)) template-env` | `Ok(())` |
| `Refusal(Setting(GlobalRelativeHooks)) relative-hooks` | `Ok(())` |
| `Refusal(Template(HooksLink)) template-link` | `Ok(())` |
| `Route(SharedOrdering) global` | `Ok(())` |
| `Route(NestedClone) nested` | `Err(DirectionChanged { path: "F/R/vendor/x/.git/config" })` |
| `Route(NestedClone) hook` | `Err(DirectionChanged { path: "F/R/vendor/x/.git/hooks/post-checkout" })` |
| `Ordinary(Plain) flood` | `Err(DirectionManifestTooLarge { path: "F/R/.git/info/flood/entry-509", limit: 512 })` |
| `Ordinary(Plain) both` | `Err(DirectionManifestTooLarge { path: "F/R/.git/info/flood/entry-509", limit: 512 })` |
| `Ordinary(Plain) invalid` | `Err(Refused { path: "F/R/.git/index", detail: "git ls-files answered exit status: 128: fatal: F/R/.git/index: index file smaller than expected" })` |
| `Ordinary(Plain) fifo` | `deadline` |
| `Ordinary(Plain) ignore` | `deadline` |
| `Ordinary(Plain) ignore-add` | `deadline` |
| `Ordinary(Plain) ignore-link` | `deadline` |
| `Ordinary(Plain) ignore-remove` | `deadline` |
| `Ordinary(Plain) dir-link` | `Ok(())` |
| `Ordinary(Plain) untrack` | `Ok(())` |

A separate P control run with umask 022 reported the following.

- Effective empty hooks gave exit 128 and `fatal: The empty string is not a valid path`
  for the absolute base but /post-commit for the child. Inactive empty
  hooks retained the default locations and a raw explicit empty value.
  Both command encodings gave three exit-128 answers with empty stdout
  for active relative includes and three successes for inactive includes
  (git directory, hooks and scoped configuration).
- The truncated nested index left all four directory answers, both
  configuration listings and count-objects successful. Both separately
  pinned ls-files calls exited 128 with empty stdout and
  `fatal: F/R/nested/.git/index: index file smaller than expected`.
  With the unknown extension both config listings still exited 0.
  The four directory answers, count-objects and both data questions
  exited 128, the latter with no stdout and the first diagnostic
  `fatal: unknown repository extension found:`. This differs from
  CC2's historical all-questions report.
- Fresh module update --init selected F/fresh/.git/modules/lib and
  reported environment or template from its config for GIT_TEMPLATE_DIR
  and a global template respectively. TemplateInclude reported
  template-include from F/fresh/tools/x.cfg. HooksLink copied
  ../../../hk and resolved to F/fresh/hk.

### Quiet unboxed baseline

The temporary runtime probe under E above ran
`cargo test --offline --locked -p brokkr-runtime --lib -- r19_baseline --nocapture`
with a quiet ContainsWork driver, one separate launch signal per
case and an eight-second process timeout. It printed 100 PROBE lines,
one passing harness test. The inventory above identifies the cases.
This run took all 79 Refusal cases and all 21 Route cases of NestedKind,
Environment, SparseRestored, IncludedExtension and RelativeFile.

- Entry Loop, Bare Between, Variable Both, Setting IncludeUser, both
  active FileInclude forms, Special Directory and Socket, and RelativeFile
  Common launched and parked on GateChangedTree with start_unreadable
  false and end_unreadable true.
- ModuleBudget launched and parked on GateChangedTree with
  direction_manifest_too_large at F/R/.git/modules/lib/info/entry-494.
- Special Fifo and FifoIndex gave exit 124 with no launch signal observed
  at expiry. No settlement was observed.
- MissingGit also hid the test driver's shell. The first run reported
  no launch, driver did not spawn, os error 2. A separate rerun of E
  with just sh and sed available to the child reported launch and the
  same unreadable park as the first group. This scratch rerun printed
  an unused Route import warning.
- The other 87 rows printed `launched=true reason=None parked=None`.

### Build and argv probes on the round-19 implementation

The same hands command ran scratch tests under
`hands::namespace::workspace::tests::r19::r19_baseline` (12 PROBE
lines) and `hands::namespace::workspace::private_common_tests::r19::r19_baseline`
(two). Both reported one passed. Each build had a 15-second process
limit. A first compile lacked the describe_mounts import (E0425).
The first build pass lost the hands marker in the isolated child
environment and ten builds stopped at LoopUnread with cause NotFound
for the system block directory. The recorded rerun forwarded the
seat's hands marker so the suite's allow_boxed_without_sysfs applied.

The table reports describe_mounts arguments under the worktree and
common directory or a build error. Bind and RO mean --bind-fd and
--ro-bind-fd. They do not prove any mount took effect. No body was
launched. G denotes F/R/.git and A denotes G/worktrees/linked.

| Ordinary build fixture | Observed outcome or selected arguments |
| --- | --- |
| Plain, Masked primary | Bind F/R and G, tmpfs G/hooks, RO G/config |
| LinkedModule | Bind F/linked and G, RO F/linked/.git, G/config, A/commondir and A/gitdir. Bind G/modules/lib, F/linked/lib and A/modules/lib. RO F/linked/lib/.git and config, info and hooks under both module stores |
| Shared NewWorkdir and Classic | Unheld at F/wd/.git/config |
| Shared Current | Bind F/wd and F/.repo/projects/project.git, tmpfs hooks and RO config and info in that store |
| ExternalMods | NestedGitOutsideWorktree at F/old/lib |
| ExternalNested | NestedGitOutsideWorktree at F/external |
| ExternalObjects | Bind F/R/nested and its .git, RO config, info and hooks there |
| IgnoredLink and WalkedLink | Bind F/R/nested and F/R/hidden, RO config, info and hooks under hidden |
| Masked linked | Bind F/linked and G, RO F/linked/.git and G/config, tmpfs G/hooks, bind G/worktrees and A, RO A/commondir and A/gitdir |

The private-common LinkedModule probe stopped at build after staging,
with NestedGitOutsideWorktree at A/modules/lib. The module operation
was never reached. Private-common Masked linked built with RO G/objects,
F/linked/.git, A/HEAD, A/gitdir, A/commondir and masks at A/config and
A/config.worktree, staged bind at A and tmpfs at A/hooks.

### Staged pin comparison at 1fa43c1844 with the pending budget fixtures

`git diff --stat d089a694b3 HEAD -- crates docs quality .github`
listed the four corpus files, the two two-line exports and the runtime
dev edge. `git status --short` before the probes showed edits to
corpus/mod.rs and routes.rs only. `uname -sm` gave Linux x86_64 and
`git version` gave 2.53.0. All runs below used `umask 022` and
`cargo test --locked --offline -p brokkr-hands --lib -- r19_baseline --nocapture`
with temporary modules removed on exit. Output went to
`.forge/scratch/1088b25r2/hands.log` during each command.
`ls .forge/scratch` after the calls was empty.

The parent created the layout and passed the fixture environment and
absolute checkout to a separate test process. It watched resolve, arm
and close separately with five seconds per phase, using a ready signal
after arm and a continuation signal after the operation. Expiry killed
the probe process group. Control Git used the builder's per-command
timeout except for the three-second data probes. No expiry below is a
typed Git outcome.

**Inventory** (one passed, 176 PROBE lines). 156 reported repo=true
and Ok on unchanged close. Both Absolute and Converging variants were
among them. The other 20 rows were as follows.

- Special(Fifo) timed out in resolve. FifoIndex timed out in arm.
- Variable(Both) and RelativeFile(Common) failed resolution with
  PrimaryCommonDir at F/R/.git/commondir and
  F/R/.git/worktrees/linked/commondir respectively.
- Both LinkedVendor arms gave Io NotADirectory at
  F/R/.git/modules/vendor/lib/config. Entry(Loop) gave Io FilesystemLoop
  at F/R/vendor/bad/.git.
- Four arms gave DirectionManifestTooLarge at 512. The observed paths
  were F/R/.git/modules/lib/info/entry-494 for ModuleBudget,
  F/wd/.git/objects/97/c7dbde01ca62f85e03e78a9e6110cb0d72c4ca for
  NewWorkdir, F/wd/.git/objects/95/3b8e4a08e007dd8eabfec3f55ad70efc66fd43
  for Classic and F/.repo/projects/project.git/objects/97 for Current.
- Bare Root, Below and Between, IncludeUser, both active FileInclude
  forms, Special Directory and Socket and MissingGit gave repo=false
  and Ok on close. MissingGit used a child search path containing only F.

**Budgets and administration** (one passed, 16 PROBE and 12 CONTROL
lines). A preparatory run of the same command listed 14 sample hooks,
description and info/exclude for lib. The converging fixture disables
installation templates, supplies both own config files and adds 501
info files. Its planned 511 charges count seven administrative entries
(root, config, hooks, info, objects, objects/info, absent alternates),
config.worktree and both listings in addition to those files.
Shared counts the ancestors through F including root, home, two global
locations, one global listing, z and the template route. Distinct
missing includes fill to 508 or 509 before the two z files and their
listings. Both old arms and unchanged closes succeeded. These are fixture
counts. Verification against the new ownership logic awaits 3.3–3.4.

The plain fixture uses 503 info files and those seven administrative
entries, assuming the live listing belongs to Repository under DD5.
Creating info/flood then entry-519 down through entry-000 gave
DirectionManifestTooLarge at F/R/.git/info/flood/entry-005, limit 512,
both alone and with the same-length first to other config edit.

All administration arms and operations succeeded. On separate copies
before the span and after settlement the same operations checked
administration entry presence, config bytes and the worktree list.
For additions the control checked the new gitfile and Git's selected
directory and top. Absolute additions also selected the new top's
.githooks and pre-commit contained tracked followed by newline.
Ignored status was exactly `!! build/`. G denotes F/R/.git except
for the registered module where it denotes F/fresh/.git. A path in
the table is the old DirectionChanged result. Each pair used fresh
fixtures without and with a sibling, respectively.

| Operation | First | With sibling |
| --- | --- | --- |
| submodule update lib after registration | G/modules | G/modules/lib |
| worktree add wt2 | F/R/wt2/.git | F/R/wt2/.git |
| worktree add build/wt | Ok | Ok |
| worktree add ../other | Ok | Ok |
| relative worktree add ../o2 | G/config | Ok |
| gc with worktreePruneExpire=now | G/worktrees | G/worktrees/stale |

**Data** (one passed, nine PROBE lines). A FIFO replacing the index,
a FIFO replacing tracked tools/git.config, and FIFO .gitignore alone
or beside a new .git/info/new, a link replacing src or removal of src
all reached the close deadline. The corresponding independent ls-files
or config --list --includes commands gave 124 with empty stdout and
stderr under `timeout 3`. Replacing the regular index with three bytes
`bad` at F/R/vendor/x in NestedClone gave a clean close.

A separate three-case data run checked each module or repository's
canonical top, git directory and nonempty stage output before editing.
The three-byte edit in F/R gave Refused at F/R/.git/index with
`git ls-files answered exit status: 128: fatal: F/R/.git/index: index file smaller than expected`.
The same edit to F/R/.git/modules/lib/index or F/R/nested/.git/index
closed clean. On independent controls with ceiling F/R, explicit git,
common and worktree coordinates, hooks disabled, fsmonitor false and
no alternate index variable, both DD7 data commands separately returned
128, empty stdout and `fatal: <index>: index file smaller than expected`
at each respective path. One test passed. Earlier iterations hit E0382
(moved git path), then included the FIFO removal case among these three
and failed with Some(124) versus Some(128). The rerun excluded that case.

### Activation and ignored stores at 54693893a3 with the new controls

The P command from the staged comparison ran two further temporary
modules in separate runs. Each printed one passed. Activation printed
five PROBE rows. Both gitlink moves (MoveGlobal and MoveOwn) and
the added gitlink (Add) armed, completed the edit and closed Ok.
The independent before and after runs each activated on a separate
copy. Both moves preserved the lib store device and inode, selecting
R/lib2 as top. The global and local core.hooksPath rows selected
.githooks and .mh respectively. The 0644 post-checkout there held
moved plus newline and the old path held original plus newline.
The added link started without a store or destination and fetched
the 0644 file containing fetched and newline at R/x/.githooks.
Only control activation enabled the local file transport.

The other two probes edited F/fresh/tools/x.cfg from template-include
to changed. Both closed Ok. Before and after controls required missing
stores and checked the selected new git directory and top. TemplateInclude
reported local include.path from file:F/fresh/.git/modules/lib/config
and local fixture.observation from file:F/fresh/tools/x.cfg.
TemplateWorktree used clone --sparse, reported the extension as true,
then local template from file:.git/config, worktree include.path from
file:.git/config.worktree and worktree fixture.observation from
file:F/fresh/tools/x.cfg. Each final value matched its copy.

The second P run and
`cargo test --locked --offline -p brokkr-runtime --lib -- r19_baseline --nocapture`
(one passed, four PROBE rows in runtime.log under the same scratch
directory) exercised Q83. The runtime module imported
brokkr_hands::hands::corpus and used a separate 20-second child for
each drive. Both IgnoredLink and IgnoredCommon armed and gave
DirectionChanged at F/R/hidden/config through the pins. Both unboxed
ContainsWork and AllGate drives on each layout printed one launch
signal and six events. The indeterminate reason included
GATE-CHANGED-TREE with direction_changed at that path and empty driver
stderr. The ruled park carried the same path. The host bytes matched
the original plus the inert fixture.observation row. Launch trace and
replay on the implementation are pending.

Before and after controls for each run selected F/R/nested as top and
F/R/hidden as common. IgnoredLink selected F/R/hidden as git directory,
IgnoredCommon selected F/R/nested/.git. The initial fixture key was
absent (exit 1). The edited value changed was local, from file:.git/config
and file:F/R/hidden/config respectively. Both resolved to the edited
file. Only independent copies ran subsequent Git.

### Optional settings, templates and configuration at 271856120c

Three independent scratch runs of the staged P command
`cargo test --locked --offline -p brokkr-hands --lib -- r19_baseline --nocapture`
each gave one passing harness test. All the following pin operations
reported body=true.

**Optional and bare** (six PROBE rows). Both bare starts (root and
below) reported repo=false and Ok on adding the 0644 post-index-change
to F/bare/hooks. Independent Git selected F/bare and its hooks and
observed absence then the new bytes. The local optional hooks path and
both command encodings gave repo=true and Ok on creating the optional
directory and entry. On the control the default .git/hooks child
contained default plus newline. Git then selected h (local and pairs)
or p (parameters) with new plus newline. Both children checked as
0644. The core.hooksPath row stayed local from file:.git/config or
command from command line: with the corresponding raw optional value.
Creating the literal :(optional)tpl/hooks/post-checkout under R gave
Ok too. Independent clone --no-local succeeded before creation with
a templates not found warning and no child, then succeeded with the
copied 0644 literal entry and an ignored non-executable hook hint.

**Creation** (three PROBE rows and eight INIT rows). The set
GIT_TEMPLATE_DIR and global-template cases each changed tpl/config.
The relative hooks link case changed hk/post-checkout. All three
closed Ok. Before and after controls confirmed the fresh store M at
F/fresh/.git/modules/lib and top F/fresh/lib. The first two selected
M/hooks. Their local fixture.observation from file:M/config changed
from environment and template respectively to changed. The global
template also copied post-checkout containing copied plus newline.
The link copy retained ../../../hk and selected F/fresh/hk, with
template then changed as the 0644 child's contents plus newline.

In the same run standalone git init succeeded on the following
independent copies. D denotes F/dest.

- FileLink copied ../entry and a 0644 entry containing template plus
  newline. Alternates preserved the file and count-objects -v reported
  F/fresh/.git/objects.
- Common selected F/fresh/hidden/.git as common. Local core.bare was
  false from its config. Submodule update --init exited 1, reporting
  update_ref failed with a nonexistent object and on retry
  `BUG: refs/files-backend.c:3179: initial ref transaction called with existing refs`
  and signal 6 for clone. The partial module store reported that same
  common directory. This was no successful activation.
- Hooks selected D/.githooks. Worktree selected D as top. With an inert
  x.cfg in the template, Include gave local copied from file:.git/x.cfg.
- Populating the template's modules/lib as a bare repository yielded
  D/.git/modules/lib and local module from file:config there. Supplying
  HEAD, gitdir and commondir for worktrees/x yielded F/x in the list,
  prunable because the gitdir file pointed to a nonexistent location.

**Configuration** (13 PROBE rows). All arms returned a repository.
The controls below ran scoped origin queries on separate copies.
A dash means exit 1 with empty stdout. Each other row gave exit 0.
The new value was changed except for access restoration which revealed
unreadable. A named close path means DirectionChanged at that path.

| Layout | Initial value | Reported scope and origin after edit | Close |
| --- | --- | --- | --- |
| Global | global | global file:F/home/inc | Ok |
| GlobalLink | spelled | global file:F/home/inc | Ok |
| Command | command | command file:F/home/inc | Ok |
| SystemAbsent | - | system file:F/home/absent | Ok |
| HomeTilde | - | global file:F/home/~/.gitconfig | Ok |
| Unreadable | - | global file:F/home/.gitconfig | Ok |
| MissingGlobal | - | global file:F/home/.gitconfig | Ok |
| IncludeLink | linked | local file:.git/../conf/x.cfg | Ok |
| Conditional after control switch | conditional | local file:.git/../tools/next.cfg | Ok |
| RelativeFile Config | conf | local file:.git/../conf/data.cfg | Ok |
| Optional literal include | literal | local file:.git/:(optional)x.cfg | F/R/.git/:(optional)x.cfg |
| AbsentInclude | - | local file:.git/absent | F/R/.git/absent |

The inactive conditional row initially gave 1. In a separate span,
switching to census then writing future/post-commit closed Ok. The
control selected .git/hooks then future with the declared conditional
entry. Three fresh init controls found pre-commit.sample for unset
and bare but none for explicit empty. The scoped global listings from
file:F/home/.gitconfig had `init.templatedir\0` for bare and
`init.templatedir\n\0` for empty.

### Held ordering, entry rewrites and ordinary work at a0efc5d12e

`git diff --stat d089a694b3 HEAD -- crates docs quality .github`
showed just seven Group 1 paths (the four gated builders, two
exports and one dev edge). `git version` printed 2.53.0.
`git lfs version` printed `git: 'lfs' is not a git command`.
The two commands for the following sets were
`cargo test --locked --offline -p brokkr-hands --lib -- r19_baseline --nocapture`
(P with staged pin deadlines) and
`cargo test --locked --offline -p brokkr-runtime --lib -- r19_baseline --nocapture`
(E with the Q83 launch signal and 20-second drive limit unless stated).
The scratch modules used the builders in the tree. Each final invocation
reported one passing harness test.

**Held ordering.** P and E each printed 12 PROBE rows. Each layout
used four fresh spans. One edited tools/x.cfg, one added H/post-checkout,
one added the same file plus a global edit and one changed an existing
entry plus the global edit. The last two changed the sole global
fixture.observation from shared to modified. Every launched E body
wrote the checked host bytes. There was one launch signal per E case.

| Module | P on all four | E ContainsWork on all four |
| --- | --- | --- |
| lib | armed, body and Ok close | no park, eight events |
| vendor/lib regular | armed, body and Ok close | no park, eight events |
| vendor/lib linked | Io NotADirectory at F/R/.git/modules/vendor/lib/config on arm, no body | six events, GateChangedTree with end_unreadable true and start_unreadable false |

In both runs the 12 CONTROL lines followed successful before and after
activations on independent copies. Each retained its store device and
inode and its config spelling, selected the store for both Git
directories, the actual module top and F/R/H for hooks. The ordered
rows showed the global value when present followed by local hooks and
include from the store's config and the value from the included file.
The relative include resolved from the store to F/R/tools/x.cfg.
The include case changed held to changed. The other cases went from
absence or held entry to new inert entry with a newline and mode 0644.

**Entry rewrites.** P printed four PROBE lines. E printed eight,
one for each row under both ContainsWork and AllGate. The first
runtime compile had E0659 and E0599 for ambiguous Refusal. The
rerun imported the corpus enum explicitly. Every pin armed and
reached the operation. Each E run had one launch, six events, an
indeterminate GATE-CHANGED-TREE reason and a ruled park with
direction_changed. All three instruments named the path shown.

| Edit | Old close path | Independent Git selection before and after |
| --- | --- | --- |
| Module, copy store, add mods and rewrite lib/.git | F/R/lib/.git | F/R/.git/modules/lib to F/R/.git/objects/evil/lib |
| InnerGitfile, change mods | F/second/lib | F/R/.git/modules/lib to F/second/lib |
| InnerCommon, change common | F/second | F/R/.git to F/second for common, git directory stayed F/R/nested/.git |
| ExternalMods, change mods alone | F/old/lib | F/old/lib to F/new/lib |

The first two tops were F/R/lib, the third F/R/nested and the last
F/repo/lib. Each discovery query exited 0 in both control states.
In the first three the fixture key went from absent (exit 1) to
local second from the new store's config. In the last the local row
changed from old to new with each respective store's config origin.

**Stability.** P printed ten PROBE rows. After sparse restoration
both histories closed Ok on update followed by update --init --recursive.
The module config bytes and executable mask were unchanged. Inode
replacement was false twice without an intervening update before the
remedy, true twice with one. Moving x/y to x/z and linking y to z
closed Ok in both component layouts. Both controls kept F/R/lib as
top and F/R/.git/modules/lib as common. The gitfile selected that
same store, the commondir layout selected F/R/lib/.git. SplitIndex
closed Ok on a tracked change and commit. All three Shared layouts
again refused arm at the exact 512-limit paths in the staged inventory.
All four independent commits changed HEAD. Adding a second mirror's
object path to objects/info/alternates in Plain and Reference closed
Ok. Independent count-objects -v reported the added location in each.

**Masked own enable.** A separate E run under
engine::boundary_tests::r19::r19_baseline printed two PROBE rows
with a 15-second deadline per namespace-configured drive. For primary
and linked, --no-includes showed true at F/R/.git/config, --includes
showed that row then false at F/R/.git/mask.cfg. Both drives reached
EffectStarted, then EffectIndeterminate and an infrastructure park
with empty evidence and reason containing
`driver exited before accepting the attempt; driver stderr: empty`.
The probe used false as the driver. This establishes the old pre-dispatch
outcome only. No live in-box operation was measured.

**Additional edits.** A further P run printed 16 PROBE lines.
Every operation reached close. The independent Git control observations
and the pin results were as follows.

| Operation | Independent control | Old close |
| --- | --- | --- |
| untrack src/one and ignore src | ignored list empty then src/ | Ok |
| add object-link to .git/objects | discovery through new link selected F/R/.git | Ok |
| replace src with link to renamed directory | F/R/.git both times | Ok |
| init lib/build/out under the module's ignore | selected new git directory | DirectionChanged at F/R/lib/build/out/.git |
| remove and recreate src | F/R/.git both times | Ok |
| equal rewrite of linked global target | new inode, same global spelled value from F/home/inc | Ok |
| direct tracked pre-commit write | F/R/.githooks with child present both times | Ok |
| direct tracked tools/git.config write | local file:.git/../tools/git.config, tracked to direct | Ok |
| switch HEAD to activate include loop | config --list --includes changed from 0 to 128, partial rows | Refused at F/R/.git/index, ls-files exit 128, exceeded maximum include depth (10) |
| synthetic first object, empty lfs or first tmp | F/R/.git throughout | DirectionChanged at F/R/.git/lfs for each |
| synthetic object under seeded lfs | F/R/.git throughout | Ok |
| initialized update --init --recursive | retained F/R/.git/modules/lib | Ok |
| first update --init --recursive | F/fresh/.git then F/fresh/.git/modules/lib | DirectionChanged at F/fresh/.git/config |
| update --init --recursive after sparse setup without remedy | F/R/.git/modules/lib throughout | DirectionChanged at F/R/.git/modules/lib/config |

Only the synthetic operations above were available for LFS. The
filter run and object evidence with the installed helper are pending.

**IPC.** A separate P run printed 12 PROBE rows. Under F/R/.git
adding a FIFO, regular file, link, directory or socket at
fsmonitor--daemon.ipc, removing the socket and swapping socket and
FIFO or socket and regular file in either direction all reached close
and gave DirectionChanged there. A socket added under .git/hooks
gave DirectionChanged at that child. A socket added to the configured
template closed Ok.

**Fresh and retained stores.** Another P run printed four CONTROL
and two PROBE rows. With the same F/matched template named from
file:F/home/.gitconfig the fresh module received fixture-info and
the ../../../hk hooks link, resolved from the copy to F/fresh/hk.
The selected post-checkout contained copy plus newline at 0644.
The deinitialized module retained its store device and inode, acquired
neither entry and selected F/R/H with no post-checkout. Both selected
the actual lib top and store and reported local core.worktree
../../../lib from the store's config. The retained one also reported
the local hooks path and held from the spelled tools/x.cfg include.
In the two in-place probes, writing lib/.githooks/post-checkout with
the global setting or lib/.mh/post-checkout with the own setting
closed Ok. The independent update --init kept the store inode,
selected the corresponding directory under lib and read existing
plus newline at the child.

### Checkpoint checks at a0efc5d12e

- `umask 022` then `timeout 240 cargo test --workspace --locked --offline --no-fail-fast -- --test-threads=4`
  exited 124. One suite reported 23 passed. The log ended during CLI
  tests with `recipes::tests::a_partial_chain_installs_over_the_librarys_own_base ... ok`.
- With the same mask,
  `timeout 130 cargo test --locked --offline -p brokkr-hands --lib -- --test-threads=4`
  reported 778 passed, 11 ignored, 0 failed.
- `timeout 45 cargo run --locked --offline -p brokkr-cli -- library compile --bundle recipes/self`
  reported 48 valuations, 0 unruled. The same command with recipes/verify
  reported 16 valuations, 0 unruled. `git status --short` was empty.

### Final staged checks before Group 2

The same P command ran five intermediate changes, all with separate
resolve, arm and close limits and one passing harness test. Each edit
checked the new link, unmodified setting file and unchanged default
hooks link when present. w gave a clean close. From F/R/lib the
control's top changed to F/R/alt/lib but --git-path hooks still named
F/R/lib/.hk and post-commit still contained original. The file under
the new top contained alternate. The earlier commit observation above
remains distinct. The .hk close was clean. Both .hk2 and .hk3 gave
DirectionChanged at F/R/.git/hooks. The first two controls selected
tools/hooks then evil/hooks under F/R. The third selected tools3/hooks
then evil3/hooks under F/linked. The 0644 child contained the selected
parent name. tl closed clean. Fresh init controls reported local good
then evil at file:.git/config, with post-checkout absent then 0644
containing second plus newline.

After the gitfile destinations were declared in the builders, P
printed 176 MATCH lines and one pass. This was an independent
comparison of the initial state of two fresh copies per layout.
Both observation sequences were frozen before collection. For each
supported fixture region top and the operated start of each refusal
fixture, the plan asked for the absolute git directory, common
directory, top, hooks, scoped NUL config listing with origins, then
the git directory again. Each command ran under timeout 2.
Start, question, status and stdout agreed in order after substituting
F for each fixture root. Each copy had 1,332 observations.

- 1,262 exited 0. The six FIFO config probes timed out (124) and the
  six absent-program probes gave 127 from timeout.
- 58 exited 128. Bare root, below and between failed at top only.
  EmptyDir (the environment variable) failed except for config.
  HooksUser and the effective empty hooks setting failed at hooks.
  All six queries failed for IncludeUser, IncludeMissingHome, the
  two active relative command includes, the two active file-include
  forms, the directory and the socket. Matching failures are
  observations of Git and do not count as successful answers.

`cargo fmt --all -- --check` exited 0, `bash quality/ratchet.sh files`
reported file size holds, and
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
finished. The restored corpus run reported six passed. The old
resolver had no per-owner charge report, ordered launch observer,
typed question deadlines or numbered arm evidence. Those assertions
and their removal controls belong to the implementation revision.

A further E run (ten PROBE rows, one passing test) used the same
unboxed ContainsWork driver with one launch signal each. Both quiet
convergence fixtures gave eight events with no park. Both floods
created 520 files. With and without the config edit they gave six
events and a ruled GateChangedTree park with direction_manifest_too_large
at F/R/.git/info/flood/entry-005. Editing the tracked hook or include,
writing bad to the module or nested index and adding the inert hook
under lib/.githooks each showed the attempted bytes on the host,
eight events and no park. Writing bad to the operated index gave six
events, GateChangedTree with end_unreadable true and start_unreadable
false, and exactly those three bytes on the host.

The last E run at this checkpoint printed eight PROBE lines and
one passing harness test. Both unchanged ExternalMods controls
(ContainsWork and AllGate) reported one launch, eight events and
no park. Six ContainsWork cases each printed one launch and reached
the six-second drive timeout (124). Host checks confirmed FIFO index,
FIFO tracked include, FIFO .gitignore alone and that ignore FIFO with
an info addition, scope link or removed src respectively. No drive
outcome or replay was observed for those six cases.

### Linux baseline handoff

At `d089a694b3`, tasks 7.4 and 7.7 own execution and 11.8 owns
acceptance. Preserve separate host and in-box observations for each
case, including any earlier stop.

| Case | Linux CI result and run ID |
| --- | --- |
| MS3 census of conf and its include | pending |
| MS3 census of newly active hooks | pending |
| Nested link command and close | pending |
| Private-common module build and operation | pending |
| Container process settlement | pending |
| Namespace PID settlement | pending |
| External mods | pending |
| Gitfile via x/y | pending |
| Commondir via x/y | pending |
| Module worktree via w | pending |
| Configured hooks via .hk | pending |
| Default hooks via .hk2 | pending |
| Linked hooks via .hk3 | pending |
| Template via tl | pending |
| lib included file | pending |
| lib new hook | pending |
| vendor/lib regular included file | pending |
| vendor/lib regular new hook | pending |
| vendor/lib linked included file | pending |
| vendor/lib linked new hook | pending |

## Binding

Record each test and its compiling mutation separately under ruling 9
of decision 0071. Unobserved failures and restorations remain pending.

| Test path | Compiling mutation | Command | Failing assertion | Restored result |
| --- | --- | --- | --- | --- |
| `hands::git::corpus::supported_layouts_are_git_checkouts` | In external(), replace ../mods/lib with ../missing/lib in the gitfile | `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::corpus` | From repo/lib, rev-parse --absolute-git-dir returned Some(128), expected Some(0) | 1 passed, 0 failed |
| `hands::git::corpus::supported_layouts_are_git_checkouts` | Select real git instead of absent-git for MissingGit | `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::corpus` | Expected NotFound, got exit 0 and git version 2.53.0 | 1 passed, 0 failed |
| `hands::git::corpus::budget_inputs_count_real_entries_and_declared_missing_locations` | Invert the extra shared charge flag | `cargo test --locked --offline -p brokkr-hands --lib -- budget_inputs_count` | left 509, right 508 | `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::corpus` 2 passed |
| `hands::git::corpus::ordinary::activation_selects_the_entry_under_the_actual_module_top` | Substitute Hooks for HooksSetting, then separately omit the final child, then separately fetch wrong instead of fetched | `cargo test --locked --offline -p brokkr-hands --lib -- activation_selects` | observation 5 HooksSetting vs Hooks, after 5 Child vs None, bytes starting 119 vs 102 | corpus rerun 5 passed |
| `hands::git::corpus::discovery_names_distinguish_absence_aliases_and_existing_entries` | Return Absent on an exact lookup | `cargo test --locked --offline -p brokkr-hands --lib -- discovery_names_distinguish` | [Absent, Absent] vs [Occupied, Absent] | corpus rerun 5 passed |
| `hands::git::corpus::refused::destination_pairs_cover_both_path_orders_and_a_tie` | Change a-store to z-store | `cargo test --locked --offline -p brokkr-hands --lib -- destination_pairs_cover` | a-store vs z-store | corpus rerun 5 passed |
| `hands::git::corpus::discovery_plan_keeps_tracked_parents_links_and_the_negative_start` | Select file links instead of directory links | `cargo test --locked --offline -p brokkr-hands --lib -- discovery_plan_keeps` | starts lacked alias and outside | `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::corpus` 6 passed |
| `hands::git::corpus::supported_layouts_are_git_checkouts` | Redirect the external gitfile to the other valid store via ../../new/lib | `cargo test --locked --offline -p brokkr-hands --lib -- supported_layouts_are_git_checkouts` | absolute directory bytes ended in new/lib instead of old/lib | restored corpus command, 6 passed |

`cargo test --locked --offline -p brokkr-hands --lib -- hands::git::corpus`
gave 5 passed after restoring. The activation test initially failed
under the default mask with 436 vs 420. Setting umask 022 in the Git
child alone gave one passing test with the default runner mask.
`cargo clippy --locked --offline -p brokkr-hands --all-targets --all-features -- -D warnings`
finished, `cargo fmt --all -- --check` gave no diff and
`bash quality/ratchet.sh files` reported file size holds.
`bash quality/ratchet.sh clones` failed with
`quality/lib.sh: line 72: jscpd: command not found` and
`ratchet refusal: jscpd wrote no report for prod`.
`bash quality/ratchet.sh api` reported `no such command: public-api` and
`ratchet refusal: cargo public-api failed for brokkr-bridge`.
`typos --hidden` gave `typos: command not found`.

The first run with the external gitfile mutation passed the top-level status test.
Adding the independent module-directory query exposed the broken
gitfile. Both runs compiled.

### Group 2 route and refusal checks

R is `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::route`.
F uses `hands::git::refusal` in the same command. Both ran with umask 022.

| Test under hands::git | Compiling mutation | Command | Failing assertion | Restored |
| --- | --- | --- | --- | --- |
| `route::tests::canonical_locations_stop_at_the_entry_or_first_missing_name` | Require an earlier link before following any link | R | NotADirectory at alias | pass |
| `route::tests::search_denial_stops_the_route_and_refuses_a_directory_read` | Accept Unreadable as absence | R | expected PermissionDenied at the unsearchable parent | pass |
| `route::tests::forty_links_resolve_and_the_next_hop_fails_at_the_link` | Raise hop limit to 41 | R | reached 0 instead of ELOOP at 1 | pass |
| `route::tests::file_values_start_beside_the_spelled_link` | Canonicalize read_by before computing its base | R | next instead of reader/next for Gitfile | pass |
| `refusal::tests::snapshot_errors_keep_their_own_paths_and_causes` | Map NotRegularFile to SnapshotDirectory | F | SnapshotDirectory instead of SnapshotRegularFile | pass |
| `refusal::tests::nested_loop_and_missing_head_refuse_at_the_entry` | Match EBADF in place of ELOOP | F | Io with FilesystemLoop instead of Arm(InvalidNestedEntry) | pass |

The combined first R mutation also prevented the other two link tests
from reaching the intended comparisons (0 vs 40 links and ELOOP at the
file). Repeating with link following restored gave the two specific
failures above. F gave two failed. Both commands exited 101.
`cargo test --offline --locked -p brokkr-hands --lib -- hands::git::route hands::git::refusal`
passed all six after restoration. The macOS /var/tmp assertion under
the first mutation is pending until a CI run id exists.

`cargo check --offline --locked -p brokkr-hands` first reported E0603
(private GitPinError import in observe.rs). The first all-target workspace
check reported E0308 in keep_refs/tests.rs (expected CanonicalPath,
found PathBuf) and an unused DirectionEntry::Absent. After migration
`cargo check --locked --offline --workspace --all-targets` finished.
`cargo test --locked --offline -p brokkr-hands --lib -- hands::git --test-threads=4`
gave 52 passed under umask 022.
`cargo clippy --locked --offline -p brokkr-hands --all-targets --all-features -- -D warnings`
finished, `bash quality/ratchet.sh files` reported file size holds,
and `cargo fmt --all -- --check` and `git diff --check` gave no diff.

### Group 2 environment

`git --version` reported 2.53.0. A local Python check took
`GIT_[A-Z0-9_]+` from programs with execute bits directly under
`git --exec-path` and from decompressed git*.gz manuals. It gave
217 names from ELF programs and 148 from manuals after excluding
the documentation shorthand prefix in GIT_CONFIG_{COUNT,KEY,VALUE}.
That union had 234 names. The three shell helpers git-mergetool,
git-web--browse and git-difftool--helper added GIT_OK and GIT_DIFFTOOL.
Both classify as OtherGit. The program and manual counts differ
from D15's 215 and 148. The table keeps the two helper rows separately.
The inventory test checks executables by inode, including scripts.

E is `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::env`
under umask 022. The combined mutation compiled and gave five failures
(exit 101). Restoring both files gave five passes.

| Test under hands::git::env::tests | Compiling mutation | Command | Failing assertion | Restored |
| --- | --- | --- | --- | --- |
| `every_reviewed_name_has_its_expected_class` | Append an underscore to the objects variable in the classifier | E | OtherGit vs Direction(Objects) | pass |
| `arm_retains_locations_and_command_pairs_and_refuses_six_direction_names` | Same objects mutation | E | empty value gave no refusal | pass |
| `installed_git_programs_use_only_reviewed_names` | Replace GIT_INDEX_FILE in the table | E | unreviewed GIT_INDEX_FILE | pass |
| `nonempty_locations_must_be_absolute_without_dot_components_or_newlines` | Refuse byte 126 anywhere | E | Location(Home) at the literal tilde | pass |
| `first_variable_precedes_the_primary_commondir` | Judge keys in reverse order | E | WorkTree vs Dir | pass |

`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
initially reported chunks_exact_to_as_chunks in git.rs. After using
as_chunks it finished. `bash quality/ratchet.sh files` reported file size
holds. `cargo fmt --all -- --check` and `git diff --check` gave no diff.
Under umask 022, `cargo test --locked --offline -p brokkr-hands --lib -- --test-threads=4`
gave 789 passed and 11 ignored.
`cargo test --locked --offline -p brokkr-runtime --lib -- engine::worktree::tests --test-threads=4`
gave 27 passed.

### Group 2 process status

`cargo test --locked --offline -p brokkr-protocol --lib -- a_launch_left_a_zombie`
compiled with nonzero statuses mapped to success in reap. The existing
`process::tests::a_launch_left_a_zombie_while_the_tracker_reads_keeps_its_exit_code`
failed with Some(0) vs Some(7) and exit 101. Restored, the test passed.
`cargo test --locked --offline -p brokkr-drivers --lib -- probe:: --test-threads=4`
gave 99 passed. Regenerating quality/public-api/brokkr-protocol.txt is
pending under 11.4 (public-api tool unavailable, see Group 1).

### Group 2 question launch and file listings

A is `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::ask hands::git::answers --test-threads=4`.
It gave 6 passed, then 6 failed under the first combined mutation and
2 failed under the second. Both mutations compiled and exited 101.

| Test under hands::git | Compiling mutation | Command | Failing assertion | Restored |
| --- | --- | --- | --- | --- |
| `answers::tests::config_fields_preserve_bare_empty_and_multiline_values` | Read bare as explicit empty | A | Explicit([]) vs Bare | pass |
| `answers::tests::git_boolean_is_conservative_for_bare_and_unknown_values` | Same bare mutation, separately disable unknown | A | false vs true for bare and for unknown | pass |
| `ask::tests::answers_are_whole_and_only_a_success_can_supply_them` | Reject at the exact answer bound | A | OverBound vs the listing | pass |
| `ask::tests::a_killed_git_retains_its_signal` | Encode the signal as 128 plus its number | A | Code(137) vs Signal(9) | pass |
| `ask::tests::own_config_enable_cannot_be_masked_by_an_include` | Drop the own listing | A | masked enable returned false | pass |
| `ask::tests::file_deadlines_identify_the_listing_and_stop_at_first_failure` | Drop own, separately misreport real deadline as overrun | A | IncludingFile vs OwnFile, then ConfigUnanswered with OverBound vs Deadline for IncludingFile | pass |

The file test supplied Deadline for the first question and separately
used a 500 ms deadline on real Git reading an included FIFO. This does
not measure a seat's span close. After restoration under umask 022
`cargo test --offline --locked -p brokkr-hands --lib -- --test-threads=4`
listed all six ok, 795 passed and 11 ignored.
`cargo test --offline --locked -p brokkr-runtime --lib -- engine::worktree::tests snapshot::tests --test-threads=4`
gave 64 passed. `cargo fmt --all -- --check` and `git diff --check`
gave no diff, `bash quality/ratchet.sh files` reported file size holds,
and `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
finished.

### Group 2 data questions

The first run of A with the new cases gave eight passes and one failure.
The failed index diagnostic used the absolute path where Git without
explicit directory pins named .git/index. Supplying the independently
expected git directory and worktree to the control gave nine passes.
A combined mutation compiled and gave four failures (101), including
the previous file deadline test. T is
`cargo test --offline --locked -p brokkr-runtime --lib -- close_question_evidence_carries`
and failed with exit 101 under the diagnostic mutation.

| Test | Compiling mutation | Command | Failing assertion | Restored |
| --- | --- | --- | --- | --- |
| `hands::git::answers::tests::stage_and_ignored_require_complete_raw_paths` | Select 100644 instead of 160000 | A | empty link set | pass |
| `hands::git::ask::tests::data_stops_at_a_malformed_stage_and_keeps_the_first_git_diagnostic` | Drop the failed answer's first line | A | None vs the index diagnostic under exit 128 | pass |
| `hands::git::ask::tests::fifo_ignore_deadline_reaps_the_git_that_followed_the_stage` | Map real deadlines to OverBound | A | CloseQuestion for Ignored with OverBound vs Deadline | pass |
| `engine::heads::direction_tests::close_question_evidence_carries_the_outcome_and_only_a_present_diagnostic` | Filter out every diagnostic at serialization | T | missing fatal: invalid index in the index-stage cause | pass |

The FIFO test requires IndexStage then Ignored and checks waitpid for
ECHILD at both collected process IDs. This is a question-pair test.
Engine settlement and replay remain pending. Under umask 022
`cargo test --offline --locked -p brokkr-hands --lib -- --test-threads=4`
listed the nine question and reader tests ok, 798 passed and 11 ignored.
`cargo test --offline --locked -p brokkr-runtime --lib -- engine::worktree::tests snapshot::tests engine::heads::direction_tests --test-threads=4`
listed the evidence test ok, 65 passed.
`cargo fmt --all -- --check` and `git diff --check` gave no diff.
`bash quality/ratchet.sh files` reported file size holds, and
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
finished.

### Group 2 route questions

Under umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::ask hands::git::answers --test-threads=4`
gave 15 passed. Compiling six independent changes in one build and
repeating the command gave 9 passed and 6 failed. The exit trap restored
ask.rs and answers.rs. Each failure below is from that run.

| Test | Removed behaviour and observed failure |
| --- | --- |
| `report_preserves_origins_scopes_and_complete_fields` | Read the report as a guard. Got Guard(Local) instead of Report(Local, File(.git/config)). |
| `route_answers_keep_path_bytes_and_reject_partial_records` | Take only the first line. Got /a instead of /a with an embedded newline, b and a final newline. |
| `alternates_decode_the_path_quoted_by_git` | Skip C unquoting. Got UnknownLine instead of the absolute alternate with a tab and a quote. |
| `engine_questions_pin_hooks_and_isolate_files_from_the_checkout` | Request --deleted. Expected --stage. |
| `route_questions_pin_programs_without_overriding_direction` | Request --git-dir. Expected --absolute-git-dir. |
| `route_failures_name_the_question_and_only_var_accepts_empty_exit_one` | Admit code 2 in place of 1. Got VarGlobal Failed(Code(1)) instead of Ok. |

`cargo test --locked --offline -p brokkr-runtime --lib -- engine::worktree::tests engine::gate_head_tests --test-threads=4`
initially gave 60 passed and 7 failed. With a temporary arm error print,
`cargo test --locked --offline -p brokkr-runtime --lib -- panel_span_close_refuses_a_replaced_dot_git_entry pinned_checkout_helpers_cover_error_and_edge_branches a_planted_git_directory_below container_read_only_span_refuses_planted_nested contains_work_seat_refused_arm --test-threads=1 --nocapture`
gave two passes (panel and pinned helpers), two InvalidNestedEntry
refusals for the pre-existing empty .git, and a close IndexStage code
128 on a missing HEAD. The print was removed. The cause of the two
non-reproductions is unconfirmed. Updated the corrupt entry check for
the failed GitDir question. The subsequent two-thread run of the four
runtime filters below gave 101 passed, 4 failed. Both nested cases
still got generic end_unreadable. Both the missing HEAD and a bad
index now had close_question instead of end_unreadable. Projected the
first three ArmRefusal producers at this edge and checked the Git
diagnostics and nested paths. This does not yet implement Group 5's
before-launch settlement or its migration of the remaining evidence.

`cargo test --offline --locked -p brokkr-runtime --lib -- engine::heads::direction_tests a_planted_git_directory_below container_read_only_span_refuses_planted_nested contains_work_seat_refused_arm unreadable_tree_readings_cannot_pass_a_gate unpinnable_entry --test-threads=2`
gave 7 passed. Changing the arm question's number to 1 gave 6 passed
and failed `arm_question_evidence_names_the_region_without_the_config_argument`
with refusal 1 instead of 10 for config-file, signal 9. Restored tree.rs.

`bash quality/ratchet.sh files` reported file size holds,
`cargo fmt --all -- --check` and `git diff --check` had no diff.
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
initially flagged two chunks_exact_to_as_chunks uses in tests/ask.rs.
After the changes to as_chunks it finished.

After restoration, under umask 022,
`cargo test --offline --locked -p brokkr-hands --lib -- --test-threads=2`
gave 804 passed and 11 ignored.
`cargo test --offline --locked -p brokkr-runtime --lib -- engine::worktree::tests snapshot::tests engine::heads::direction_tests engine::gate_head_tests --test-threads=2`
gave 106 passed.

### Group 2 host controls for selection and configuration

`uname -s` and `git --version` gave Linux and git version 2.53.0.
Under umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::tests::git_behaviour --nocapture --test-threads=2`
first gave E0505 on a borrowed listing. Explicit argument lifetimes
through typed closure parameters fixed that. The first four controls
passed, then the five including command scope. With the next five the
first relative add failed the inode check (false vs true, 9 passed).
Keeping the old descriptor open across the command prevents reuse.
The repeat passed all 10, including the first and second registration
bytes, inode and relative gitdir checks and code 128 with the module
store unwritable.

Compiling mutations under the same command gave 2 failures in the first
run, 4 in the second, 1 in the third and 5 in the fourth. Exit traps
restored the originals. The 10 tests passed again after restoration.

| Test | Mutation and observed failure |
| --- | --- |
| `included_file_and_relative_hooks_have_one_base_from_both_starts` | Resolve from the start. NotFound on the subdirectory case. Also failed on missing refresh bytes. |
| `command_scope_preserves_subsections_and_pins_the_effective_monitor` | Set the program pin to true. Got command bytes for true instead of false. |
| `same_hooks_base_and_later_value_do_not_hide_earlier_changes` | Discard child bytes. Expected content at 0644. Separately keep only the last row. Got 1 instead of 2. |
| `branch_switch_replaces_only_the_tracked_child_at_the_selected_base` | Discard child bytes. Expected tracked at 0644. |
| `conditional_include_selects_the_feature_hook_only_after_switch` | Discard child bytes. Expected feature at 0644. |
| `initialized_update_replaces_only_the_module_config_and_requires_write_access` | Discard inode. Got 0 equal to 0. |
| `relative_registration_rewrites_config_once_and_names_each_gitfile` | Discard inode. Got false for first replacement. |
| `direct_git_dir_refuses_both_the_main_and_linked_worktree` | Classify GIT_DIR as OtherGit. The Environment match failed. |
| `global_rows_appear_only_when_the_file_and_parent_are_readable` | Leave the file unreadable. Got only xdg. |
| `include_cycle_fails_discovery_and_both_data_queries_only_when_active` | Switch to a nonmatching branch. GitDir exited 0 instead of 128. |

`cargo fmt --all -- --check` and `git diff --check` had no diff.
`bash quality/ratchet.sh files` reported file size holds.
`cargo clippy -p brokkr-hands --all-targets --all-features --locked --offline -- -D warnings` finished.

### Group 2 host controls for failed questions and moved links

Under umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::tests::git_behaviour --nocapture --test-threads=2`
on Linux Git 2.53.0 gave 14 then 17 passed. The first lines named
R/.git/index and R/.git/modules/lib/index for stage, and
R/nested/.git/index for both data questions, each ending in
"index file smaller than expected". All seven nested route probes
passed. Each active bare case gave "error: missing value for
'include.path'". Explicit empty gave "warning: unable to access
'.git/': Is a directory". Both listings failed with partial output
and discovery failed with empty output. Inactive listings preserved
bare versus explicit empty. The same test command without --nocapture
gave 21 passed before and after the last removal run. The worktree-link
case checks both the fixed hooks query and the changed worktree and
its inert child, plus the ignored hook diagnostic at commit. The
earlier independent trace in this file distinguishes those bases.

Compiling mutations and repeating the --nocapture command gave 4,
3 and 5 failures respectively. Restored through exit traps.

| Test | Removed behaviour and observed failure |
| --- | --- |
| `truncated_nested_index_breaks_both_data_queries_after_seven_complete_route_answers` | Substitute version for the data query. Got 0 instead of 128. |
| `bad_operated_and_module_indexes_name_their_respective_stores` | Same substitution. Got 0 instead of 128. |
| `unknown_extension_already_fails_directory_discovery` | Start in the outer repository. Got 0 instead of 128. |
| `include_value_and_condition_distinguish_success_from_partial_output` | Collapse Bare to Explicit([]). Got the latter instead of Bare. |
| `each_relative_next_step_starts_from_the_name_git_read` | Discard alternate rows. Missing mirror/objects. |
| `stale_administration_disappears_only_if_the_prune_can_remove_it` | Leave the stale directory writable. NotFound after gc. |
| `hooks_selection_follows_the_intermediate_link_including_the_linked_common_store` | Point to the original target. Got tools instead of evil. Also failed under the next run's omitted repoint. |
| `external_module_link_alone_moves_both_stores_and_the_local_origin` | Omit repoint. Got old instead of new. |
| `worktree_link_moves_the_commit_base_while_the_hooks_query_stays_at_the_start` | Omit repoint. Got . instead of alt. |
| `module_dot_dot_leaves_the_store_at_the_depth_reached_through_modules` | Replace modules target with missing. NotFound at parent resolution. |
| `template_link_controls_the_content_copied_at_each_init` | Omit repoint. Got good instead of evil. |

`cargo clippy -p brokkr-hands --all-targets --all-features --locked --offline -- -D warnings`
initially reported excessive_nesting at the diagnostic conditional.
Moving it to the outer loop resolved this. The repeat finished.
`bash quality/ratchet.sh files` reported file size holds,
`cargo fmt --all -- --check` and `git diff --check` had no diff.

### Group 2 host controls for registration and sparse histories

Under umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::tests::git_behaviour --test-threads=2`
gave 26, then 31 passed on Linux Git 2.53.0. The registration table
covered three operations, with and without a sibling. Both updates
preserved module config bytes after the sparse remedy and replaced
the inode only with an intervening update before that remedy. The
masked-extension checks kept the included false last while changing
only the own setting. The scope row was present for true and bare
and absent for false and explicit empty.

With --nocapture, a compiling removal run gave 21 passed and 5 failed.
The second gave 25 passed and 6 failed including the earlier bare
include control. Exit traps restored the changes. The repeat without
--nocapture gave 31 passed.

| Test | Removed behaviour and observed failure |
| --- | --- |
| `bare_template_keeps_installation_samples_but_empty_suppresses_them` | Disable installed templates. Missing default hooks directory. |
| `command_includes_without_a_file_base_only_list_while_inactive` | Keep the include inactive. Got 0 instead of 128. |
| `discovery_distinguishes_directory_file_lost_and_external_starts` | Use the top for every -C. Got 0 instead of 128. |
| `empty_hooks_distinguish_the_child_query_and_the_absolute_base` | Drop post-commit. Got .git/hooks instead of .git/hooks/post-commit. |
| `first_admin_additions_make_only_the_planned_child_and_gitfile` | List instead of adding. Missing gitfile. |
| `disabling_sparse_checkout_preserves_both_module_update_histories` | List instead of disabling sparse checkout. NotFound on the restored file. |
| `held_sparse_module_retains_the_extension_and_reactivates_sparse` | Same omission. NotFound on the restored file. |
| `raw_configuration_keeps_entry_boundaries_in_all_three_framings` | Parse bare as empty. Got Explicit([]) instead of Bare. |
| `own_extension_wins_even_when_the_include_or_command_disables_it` | Map worktree to local. Got None instead of .git/config.worktree. |
| `sparse_clone_reads_the_included_template_worktree_entry` | Map worktree to local. The expected worktree row assertion failed. |

`cargo clippy -p brokkr-hands --all-targets --all-features --locked --offline -- -D warnings`
initially reported cloned_ref_to_slice_refs. After std::slice::from_ref
it finished. `bash quality/ratchet.sh files` reported file size holds,
`cargo fmt --all -- --check` and `git diff --check` had no diff.

### Group 2 host controls for framing, object stores and locations

Under umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::tests::git_behaviour --test-threads=2`
first gave 34 passed, two failed. The ignored listing included
untracked/.gitignore and untracked/data alongside untracked itself.
The ordinary local reference clone still returned 0 for status despite
"unable to normalize alternate object path". Item 56 requires zero
objects in the borrower. A separate clone with --no-local --reference
had count and in-pack both zero. Against that control status and commit
gave 128 without the mirror and 0 after repack and detaching. The
repeat with the full ignored set and the separate borrower gave 36
passed. Adding the location and FIFO controls gave 41 passed and an
unused_mut warning on Launched. Removed mut. The first five mutations
below under --nocapture gave 31 passed and 5 failed, and the last five
gave 35 passed and 6 failed including the earlier command order test.
After exit trap restoration all 41 passed.

| Test | Removed behaviour and observed failure |
| --- | --- |
| `a_common_directory_is_followed_once_even_when_it_names_another` | Start at the second link destination. C instead of B. |
| `alternates_accept_git_quoting_and_follow_the_object_link` | Bypass C decoding. UnknownLine. |
| `ignored_directories_and_symlinks_are_listed_by_the_owning_region` | Retain directory slash. Extra 47 at the end of directory bytes. |
| `newline_and_nul_framing_keeps_the_whole_path` | Take first line. Path stopped after two. |
| `reference_requires_its_mirror_until_repacked_and_detached` | Drop --no-local. Zero-object assertion failed. |
| `file_and_command_include_rows_keep_their_distinct_origins` | Treat command as a file. Ordered suffix failed. |
| `file_queries_and_data_queries_wait_for_each_fifo` | Use a regular settings file. Exit 0 instead of signal 9. |
| `global_locations_track_creation_absence_and_literal_tildes` | Use HOME for XDG. First path had home/~/git/config instead of xdg/git/config. |
| `relative_global_paths_are_literal_at_each_start` | Expand tilde. Got expanded instead of outer. |
| `system_and_global_dot_dot_have_different_bases` | Substitute the null device for the system location. Missing lexical row. |

`git diff --check` gave no diff, `bash quality/ratchet.sh files` reported
file size holds and `cargo clippy -p brokkr-hands --all-targets --all-features --locked --offline -- -D warnings`
finished.

### Group 2 host controls for creation and activation

With umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- git_behaviour::creation --test-threads=2`
gave 4, then 9 and then 14 passed. These include three edits per
module spelling, explicit template source selection, fresh versus
retained stores, the six ignored dot entries, copied links, modules
and administration and the optional path controls. The root gitdir
copy and usable HEAD assertions establish the filesystem and branch
results. Claims about access to that file require the later trace.

The removal command was
`cargo test --offline --locked -p brokkr-hands --lib -- hands::git::tests::git_behaviour::creation --nocapture --test-threads=2`.
Three compiling runs gave 4, 5 and 5 failures, each restored by exit
trap. The restored command with filter hands::git::tests::git_behaviour
and without --nocapture gave 55 passed.

| Test | Removed behaviour and observed failure |
| --- | --- |
| `fresh_module_copies_the_template_while_reactivation_keeps_the_held_store` | Select no template. Missing hooks link. |
| `a_new_gitlink_requires_file_transport_before_fetching_its_inert_entry` | Omit successful activation. NotFound on starting in x. |
| `gitmodules_rejects_an_empty_command_and_ignores_a_parent_component` | Leave original .gitmodules. Registration succeeded with 0 instead of 128. |
| `retained_modules_read_the_same_include_through_direct_and_linked_configs` | Keep original include. Got held instead of changed. |
| `init_copies_common_alternates_and_file_links_under_their_own_names` | Disable init templates. Missing commondir. |
| `init_skips_dot_names_and_special_files_but_keeps_head_and_root_gitdir` | Disable init templates. Missing ignoring template diagnostic. |
| `relative_templates_use_each_new_repository_as_base` | Disable init templates. Missing one. |
| `template_links_resolve_from_the_copy_and_init_writes_through_config` | Disable init templates. Reading regular config as link gave InvalidInput. |
| `template_source_selects_each_created_store_but_no_worktree_admin` | Disable init templates. System case missing created. |
| `absent_optional_template_names_a_literal_directory_at_module_creation` | Select no template. Missing literal. |
| `copied_administration_selects_the_copied_module_and_lists_the_worktree` | Select no template. Missing copied store. |
| `include_and_worktree_read_the_optional_prefix_literally` | Drop prefix from conditional include. One literal row instead of two. |
| `optional_hooks_fall_back_to_default_then_select_the_new_child` | Write to default. Got .git/hooks instead of h. |
| `template_configuration_uses_the_new_git_directory_and_worktree` | Disable init templates. Missing copy. |

`git diff --check` and `cargo fmt --all -- --check` were clean,
`bash quality/ratchet.sh files` reported file size holds and
`cargo clippy -p brokkr-hands --all-targets --all-features --locked --offline -- -D warnings`
finished.

### Group 2 host controls for selection

Under umask 022, `cargo test --offline --locked -p brokkr-hands --lib -- git_behaviour::selection --test-threads=2`
gave 8 passed. With --nocapture and five more tests, 12 passed and
one failed. Shallow was still present after deepening once. Checking
its exact new boundary HEAD^ instead gave 13 passed. The host reported
"git version 2.53.0 fatal: fsmonitor--daemon not supported on this
platform". The socket and directory checks need a supporting host.
A later 14 passed and one failed with "failed to expand user dir"
for ~root. `id -un` returned runner. Selecting the test user's name at
runtime instead of assuming root is resolvable gave 15 passed.

Under `cargo test --offline --locked -p brokkr-hands --lib -- hands::git::tests::git_behaviour::selection --nocapture --test-threads=2`
three compiling mutation runs gave 8, 5 and 2 failures. Each restored
the files with a trap.

| Test | Removed behaviour and observed failure |
| --- | --- |
| `an_inactive_include_leaves_special_files_alone` | Select absent instead of active special file. Got 0 instead of 128. |
| `bare_discovery_uses_the_nearest_entry_and_its_common_hooks` | Ask top instead of GitDir. Got 128 instead of 0. |
| `discovery_skips_inert_markers_but_stops_at_an_invalid_gitfile` | Ask top instead of GitDir. Got R instead of R/.git. |
| `include_expansion_errors_are_local_to_the_repository_and_condition` | Remove invalid include. Got 0 instead of 128. |
| `ignored_linked_checkout_uses_its_own_relative_hooks` | Drop worktree rows. Missing R and R/build/wt. |
| `linked_worktree_lists_keep_the_main_entry_even_when_its_top_moves` | Drop worktree rows. Missing linked/inner/m and linked. |
| `named_common_stores_are_main_entries_and_only_the_module_has_a_worktree_there` | Drop worktree rows. Missing store. |
| `variables_override_their_own_location_and_config_only_changes_the_config_command` | Ask top instead of GitDir. Got R instead of other/.git. |
| `data_updates_deepen_shallow_history_and_materialize_the_split_index` | Fetch without deepening. HEAD^ unknown, exit 128. |
| `format_zero_one_and_bare_enable_the_worktree_scope_only_in_the_own_file` | Map worktree to local. Missing .git/config.worktree. |
| `host_monitor_reports_unsupported_or_creates_its_ipc_and_state` | Substitute version for start and stop. Missing socket. |
| `indirect_worktree_values_neither_enable_the_extension_nor_move_the_top` | Select unused include. Missing worktree row value. |
| `scoped_listing_orders_five_sources_including_the_linked_worktree` | Map worktree to local. Linked config.worktree scope was Local instead of Worktree. |
| `effective_location_kinds_distinguish_direct_and_included_readings` | Set global to null device. Got 0 instead of 128. |
| `prefix_and_known_user_expand_while_a_bad_template_fails_only_on_creation` | Substitute relative prefix. Absolute path check failed. |

Restored `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::route hands::git::refusal hands::git::env hands::git::ask hands::git::answers hands::git::tests::git_behaviour --test-threads=2`
gave 96 passed, 70 matching tests::git_behaviour. `git diff --check`
and `cargo fmt --all -- --check` were clean,
`bash quality/ratchet.sh files` reported file size holds and
`cargo clippy -p brokkr-hands --all-targets --all-features --locked --offline -- -D warnings`
finished.

## Continuation implementation (round 2)

The second delivery run implemented the direction module split and the
engine's pre-start park through `park_refused_arm` and
`settle_refused_arm`, then ran these local checks on Linux x86_64 with
Git 2.53.0 and no namespace box:

- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git --test-threads=4`
  gave 144 passed, 0 failed. A parallel run of the full hands library gave
  868 passed and 2 flaky failures caused by concurrent process-tracker
  strays, which passed alone.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::gate_head_tests engine::worktree::tests engine::heads::direction_tests --test-threads=4`
  gave 69 passed, 0 failed.
- `cargo clippy --locked --offline --workspace --all-targets --all-features -- -D warnings`
  finished, and `cargo fmt --all -- --check` gave no diff after formatting.
- Existing tests whose expectations changed by the approved specification
  were updated: visible `.libgit`/`mirror.git` fixtures became ignored
  layouts (Q83), symlink-target changes now name the target canonical path
  (CC8), arm budget evidence uses the numbered arm refusal, and tests that
  asserted removed nested mounts were deleted.
- Not run or still open: the exhaustive Group 3-6 tests and mutations,
  all Linux CI boxed tests, macOS checks, the census and sweep, the two
  bundles, exact coverage, API snapshots and the archive. The local
  `cargo test --workspace --all-features --locked` was not completed.


### Group 3 direction, configuration and close checks

All commands below ran on Linux x86_64 with Git 2.53.0, umask 022, and
`cargo test --locked --offline -p brokkr-hands --lib -- <filter>`.
Every mutation was compiling, observed failing the listed tests, and
restored before the next run.

| Test under `hands::git::tests::routes::` | Compiling mutation | Observed failing test |
| --- | --- | --- |
| `converging_includes_arm_at_exact_shared_and_held_totals` | m_shared_owner: disable the SharedConfig record override in `Budgets::charge` | failed: shared entries 508 vs 512 |
| `converging_include_overflow_names_the_canonical_second_file` | m_shared_owner and m_budget_const (`DIRECTION_ENTRY_LIMIT = usize::MAX`) | failed both |
| `many_modules_arm` | m_single_owner_budget: shadow every charge owner to SharedConfig | failed: DirectionManifestTooLarge |
| `unreadable_configuration_locations_are_recorded_and_close_refuses_changes` | m_unreadable: record Absent instead of Unreadable at a denied config file | failed |
| `device_configuration_locations_are_character_devices_with_no_listing` | m_device: `system_location` returns None | failed |
| `command_scope_route_values_name_their_variable_by_case` | m_command_var: always use GIT_CONFIG_PARAMETERS as variable | failed |
| `data_links_record_their_target_identity_without_walking_it` | m_admin_datalink_dir: directory DataLink returns Record | failed |
| `store_and_lfs_records_keep_exact_entries` | m_lfs_scope: Admin lfs descends Whole | failed |
| `template_content_records_symlinks_and_refuses_next_step_names` | m_template: `decide_template` returns None | failed |
| `moved_route_links_refuse_naming_the_link` | m_walk_scope_top: omit top from walk scope; m_held_filter: keep regions in held list | failed both |
| `held_module_configuration_and_hooks_close_refuses_edits_and_additions` | m_no_compare_existing: skip compare_existing | failed |
| `shared_template_bare_and_empty_settings_arm_without_a_route_and_refuse_edits` | m_bare_template: refuse ConfigValue::Bare as UnsupportedForm | failed |
| `inactive_include_loop_arms` | m_no_propagation: skip include propagation | failed |
| `shared_ordering_and_ordinary_worktree_additions_close_clean` | m_regular_digest: close hashes all regular files to zero | failed |
| `worktrees_inside_the_checkout_refuse_at_the_parent_or_child` | m_allow_worktrees: `valid_external_worktree` returns true | failed |
| `relative_first_worktree_refuses_at_the_rewritten_config` | m_no_compare_existing | failed |
| `registered_module_first_checkout_refuses_at_the_new_parent_or_child` | m_no_additions: skip compare_additions | failed |
| `gc_prunes_a_stale_worktree_and_closes_clean` | m_prune_off: `prune_allows_removal` returns false | failed |
| `literal_home_with_tilde_records_global_paths_preserving_the_tilde` | m_global_loc: drop `$HOME/.gitconfig` global location | failed |
| `global_includes_follow_the_spelling_and_close_refuses_edits` | m_no_compare_existing | failed |
| `absent_system_and_global_locations_refuse_creation` | m_no_compare_existing | failed |
| `operated_worktree_extension_enable_refuses_even_when_masked` | m_mask: skip own-file extension check in `check_operated` | failed |
| `per_worktree_extension_refuses_in_other_repositories_and_held_modules` | m_ext: skip other-repository/held extension check | failed |
| `fifo_index_refuses_before_data_questions_at_arm_and_close` | m_index_path: nonregular index refusal names git dir instead of index | failed |
| `invalid_regular_index_refuses_arm_and_close_as_typed_questions` | m_index_question: ask Ignored in place of IndexStage | failed |
| `walk_scope_skips_ignored_directories_and_never_follows_worktree_links` | m_walk_ignore: ignore ignored-listing skip; m_walk_nested: remove nested-marker stop | failed both |
| `equal_rewrite_through_a_symlinked_global_file_closes_clean` | m_no_compare_existing | failed |
| `a_file_read_by_shared_and_own_config_refuses_a_relative_hooks_path` | m_hooks_later: accept relative hooks path with later reader | failed |
| `template_config_worktree_include_is_recorded_without_the_extension` | m_template_worktree: stop enqueueing template config.worktree | failed |
| `external_mods_repoint_refuses_at_the_link_and_preserves_both_stores` | m_nested_raw: omit raw gitfile target route; m_no_compare_existing | failed both |
| `ignored_nested_git_layouts_arm_and_refuse_their_config_edit` | m_no_compare_existing | failed |
| `cc9_post_arm_flood_refuses_before_additions_and_config_change_wins` | m_cc9_flood: entry limit usize::MAX | failed |
| `lfs_first_parent_allowance_is_narrow` | m_lfs: `lfs_first_add_allowed` returns false | failed |
| `admin_ipc_socket_is_data_while_other_kinds_are_records` | m_ipc_socket: socket classifies as Record | failed |
| `scope_symlink_beside_a_fifo_ignore_file_refuses_without_asking_git` | m_scope_link_parent: scope link refusal names parent | failed |
| `worktrees_parent_and_stale_entry_removal_rules_hold_on_the_host` | m_prune_parent: omit empty-parent prunable candidate | failed |
| `held_slashed_modules_arm_and_refuse_their_edits` | m_no_compare_existing | failed |
| `shared_config_edit_and_hook_edit_choose_the_earlier_phase` | m_no_compare_existing | failed |
| `template_absolute_include_edit_names_the_included_file` | m_no_compare_existing | failed |
| `nested_gitfile_after_symlink_component_change_names_the_component` | m_scope_link_parent: scope link refusal names parent | failed |
| `initialized_module_updates_and_gitlink_commits_close_clean` | m_regular_digest | failed |
| `shared_store_checkouts_commit_and_close_clean` | m_regular_digest | failed |
| `nested_external_objects_link_and_target_identity_are_recorded` | m_no_alternates: skip alternates observation behind DataLink(Objects) | failed |
| `staged_nested_repository_in_an_ignored_tree_refuses_at_close` | m_no_nested_checks: skip new nested and gitlink checks | failed |
| `a_single_owner_include_flood_refuses_within_the_budget` | m_budget_const: entry limit usize::MAX | failed |
| `direction::data::tests::lfs_info_store_and_template_scopes_classify_exactly` | m_data_link: Lfs symlink DataLink returns Record | failed |

After restoring every mutation,
`cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::routes hands::git::direction::data --test-threads=1`
reported 48 passed, 0 failed. Parallel runs under `--test-threads=4`
reported `Unsettled(Strays)` flakes (2 in the 215-test `hands::git hands::snapshot` run and 8 in the 48-test routes run); the same tests passed with `--test-threads=1`. Earlier,
`cargo test --locked --offline -p brokkr-hands --lib -- hands::git --test-threads=4`
reported 144 passed before the Group 3 additions. `cargo clippy --locked --offline -p brokkr-hands --all-targets --all-features -- -D warnings` finished; `cargo fmt --all -- --check` and `git diff --check` gave no diff; `bash quality/ratchet.sh files` held.

### Group 3 completion (third delivery run)

The combined pending-discovery bound (DD5 step 1), reader/record union
across distinct bases, both arrival orders including the late Shared
reader, Q91 command-key mismatch attribution, Q64 location kinds, step-2
answer reuse, the DD27 changed-close nested index prefix, Q152 ownership
and listing checks, CC4 comparison orders and the synthetic LFS controls
were added. Every mutation below compiled, failed the named test, and was
restored. Commands ran on Linux x86_64 with Git 2.53.0, umask 022:

- `cargo test --locked --offline -p brokkr-hands --lib -- <filter> --test-threads=1`.
- `python3 -u .forge/mutate.py` recorded each mutation result in
  `.forge/mutations.log` during the session.

| Test under `hands::git::` | Compiling mutation | Observed failing assertion |
| --- | --- | --- |
| `tests::routes::inactive_include_loop_arms` | m_pending_spelled: key nodes and pending listings on the spelling | failed arm: refusal 11 instead of arm (48.84 s) |
| `tests::routes::converging_includes_keep_totals_and_crossing_in_both_arrival_orders` | m_no_late_propagation: do not propagate new readers to a node that already propagated | failed: late Shared reader did not reach `b.cfg` |
| `tests::routes::converging_includes_keep_totals_and_crossing_in_both_arrival_orders` | m_shared_owner: disable SharedConfig override in `owner_of` | failed: shared entries 4 vs 512 |
| `tests::routes::distinct_bases_share_one_record_and_charge_each_listing_once` | m_distinct_base: derive the base from the canonical file's directory | failed: one listing, expected two |
| `tests::routes::non_regular_configuration_locations_are_never_listed` | m_list_nonregular: treat a directory as listable | failed: arm refused on the directory listing |
| `tests::routes::step2_route_answers_are_reused_once_per_pair` | m_step2_report_twice: ignore the cached ConfigList report | failed: 2 ConfigList questions, expected 1 |
| `tests::routes::changed_nested_index_stops_the_close_at_its_exact_question` | m_index_order: ask Ignored before IndexStage in the data pair | failed: question order `[Ignored, IndexStage, Ignored]` |
| `tests::routes::close::retained_slashed_modules_charge_roots_and_list_once` | m_held_owner_ignored: pass empty held set to `owner_of` | failed: owner was not `GitDir(module)` |
| `tests::routes::close::repository_config_precedes_shared_config_and_a_component_precedes_its_resolution` | m_reverse_compare_order: reverse existing-entry order | failed: named shared `~/.gitconfig` instead of repository config |
| `tests::routes::close::ignored_nested_git_layouts_match_independent_git_and_close_their_inert_row` | m_skip_existing_compare: skip existing comparison | failed: close returned Ok instead of `DirectionChanged` at hidden/config |
| `tests::routes::close::large_lfs_objects_and_partial_tmp_writes_close_clean` | m_lfs_extra_data: classify files under `lfs/` as data | failed: close returned Ok instead of `DirectionChanged` at `lfs/extra` |
| `tests::routes::lfs_first_parent_allowance_is_narrow` | m_lfs_no_parent: disable the first LFS parent allowance | failed: first add refused |
| `tests::routes::literal_home_with_tilde_records_global_paths_preserving_the_tilde` | m_literal_home: emit `~/.gitconfig` instead of the literal HOME path | failed: missing `Absent` record at literal HOME |
| `tests::routes::operated_worktree_extension_enable_refuses_even_when_masked` | m_mask_own_check: skip the own-file extension refusal | failed: no step-2 refusal before data questions |
| `config_record::command::tests::command_pair_mismatch_is_unreadable_and_parameters_follow_the_pairs` | m_command_mismatch: ignore the per-position key mismatch | failed: returned Some instead of None |
| `ask::tests::a_reported_worktree_origin_refuses_step_two_at_its_own_path` | m_reported_worktree: ignore the reported worktree row | failed: unwrap_err on Ok |
| `tests::routes::scope_symlink_beside_a_fifo_ignore_file_refuses_without_asking_git` | m_scope_symlink_path: name a wrong path in `check_scope_links` | failed: named `/R/wrong` instead of `/R/src` |
| `tests::routes::template_content_records_symlinks_and_refuses_next_step_names` | m_template_none: `decide_template` returns None | failed: template layout armed |
| `tests::routes::module_flood_refuses_naming_a_path_in_it` | m_module_flood: entry limit `usize::MAX` | failed: unwrap_err on arm success |
| `tests::routes::sparse_huge_file_refuses_before_reading_and_empty_dirs_close_clean` | m_sparse_limit: file limit 2 MiB | failed: limit 2097152 vs 1048576 |

The existing `ask::tests::fifo_ignore_deadline_reaps_the_git_that_followed_the_stage`
covers the CC5 FIFO `.gitignore` short deadline at the data-question seam
with reaped children and ordered calls. All CI-only checks, including
boxed namespace cases, macOS canonical paths, census, sweep and exact
coverage, remain pending under 11.8.

### Group 4: refusals and the arm's check against Git

Linux x86_64, Git 2.53.0, umask 022. `ArmRefusal` already carried
variants 1 to 10 and `GitPinError` the three budget variants; Group 4
added their pinned operator text, the shared checkout discovery
`hands/git/checkout.rs`, `hands/git/direction/report.rs` with the typed
`GitReport`, `Destinations`, `DestinationKind`, pure `decide_reported`
and refusal 5 decisions, report collection from the answers already
asked during discovery and step 2, and refused-symlink reads through
`destination` before the no-follow small-file reader. The close walk no
longer asks `Toplevel` or adds regions at close: only the two data
questions per armed region run there. `resolve()` keeps the legacy
non-refusing ancestor walk for ordinary reads while `arm_in()` uses the
shared discovery that refuses a nearer bare shape; runtime's planted
bare-repository read test passed unchanged at
`engine::gate_head_tests::container_read_only_span_refuses_planted_bare_repository_without_running_filter`.

New tests: `hands::git::tests::refusals` covers refusals 1 to 8, 10 and
11, decision 0164, the index precondition, Q54 positives, Q108's two
bare shapes and step-4 ordering; `hands::git::tests::arm_report` covers
DD27 scenario 3, the older-Git `VarGlobal` fallback with a closure seam,
the four global-location environment cases, `WorktreeList` once and no
close route questions, CC1 symlinked gitfile/common/alternates arms,
refusal 9 over a full include arm, and the `/dev/null` global arm.
`hands::git::refusal` pins each refusal module's Display text once.

`python3 -u .forge/mutate.py` was not used for this group; each mutation
below was applied by a compiling edit, the named test run with
`cargo test --locked --offline -p brokkr-hands --lib -- <filter> --test-threads=1`,
observed failing, and restored:

| Test under `hands::git::` | Compiling mutation | Observed failure |
| --- | --- | --- |
| `tests::arm_report::reported_destinations_subtract_by_path_and_kind_then_choose_the_least` and `full_arm_refusal_nine_removes_only_the_reported_include_destination` | `decide_reported` returned `Ok(())` | both failed: `Ok(())` vs `Err(MissingDestination { path: ".../a.cfg" })` / `".../R/tools/git.config"` |
| `tests::refusals::refusal_five_names_worktrees_and_main_worktrees_and_supports_q54` | skip `report::decide_worktrees` in `decide_arm` | failed: arm returned the worktree refusal expected; no refusal |
| `tests::arm_report::unasked_var_global_records_the_documented_fallback_and_version` | ask `VarGlobal` unconditionally | failed: 2.41.0 asked `Route(VarGlobal)` once, expected 0 |
| `tests::arm_report::full_arm_destinations_match_symlinked_gitfile_common_and_alternates` (Gitfile) | record nested `GitDir` destination one child lower (`region.git_dir/wrong`) | failed: `Gitfile: MissingDestination { path: ".../R/real" }` |
| same test (Common) | record linked operated `CommonDir` destination one child lower | failed: `Common: MissingDestination { path: ".../R/.git" }` |
| same test (Alternates) | record each `Alternate` destination one child lower | failed: `Alternates: MissingDestination { path: ".../mirror/objects" }` |
| `tests::arm_report::global_null_arms_and_records_the_character_device_destination` | omit `add_global_destinations` | failed: `MissingDestination { path: "/dev/null" }` |

The `NextStepFile` wrong-base mutation that reads a gitfile's relative
target from its symlink target's directory was also run on the full
Gitfile arm: it stopped at `InvalidNestedEntry { path: ".../R/lib/.git" }`
rather than reaching the report comparison because the misplaced target
resolved to no directory.
The destination-record mutations above keep resolution intact and show
the report comparison naming the independently reported canonical git,
common and alternate destinations.

Focused results: `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::routes --test-threads=1` gave 56 passed;
`hands::git::tests::refusals hands::git::tests::arm_report hands::git::refusal`
gave 24 passed after the split and formatting; `hands::git::tests::routes`
and `hands::git::tests` with `--test-threads=1` showed the known parallel
`Unsettled(Strays)` flakes only under parallel execution, and each failed
case passed alone. `cargo fmt --all -- --check` was clean after
`cargo fmt --all`; `cargo clippy --locked --offline -p brokkr-hands --all-targets --all-features -- -D warnings`
finished with no findings; `bash quality/ratchet.sh files` held.
`cargo test --locked --offline -p brokkr-runtime --lib -- engine::worktree::tests`
gave 27 passed; `engine::gate_head_tests` after the ordinary-read
correction gave 39 passed with its single planted-bare case passing
alone. A full `cargo test -p brokkr-hands --lib` invocation exceeded the
seat's command window and remains covered by the workspace gate in 11.2;
no failure was observed in the focused runs. macOS canonical paths, the
runtime `SpanPin` integration tests of Group 5 and the CI-only checks
remain pending under 11.8.

### Group 5 partial work (in progress)

The visible production refactor for 5.1–5.3 landed without ticking those
tasks: `SpanPin` lost `Default` and holds `Option<SpanPin>` slots with
`Unchecked(NoRepository)`, `Refused(RefusedArm)` and the private
`ArmedSpan<T>` permit; `DispatchLaunch` carries gate/protection/guard and
the effect permit through admission, snapshot re-arm and
`provisioned_body`; the hand projection adds `ArmRefusalKind::ALL`,
`number()`, `RefusalKind`, `Decision0164Kind` and
`GitPinError::refusal_kind`; `pin_error_evidence` takes an
`ObservationStage` and `ArmCause` is a closed untagged enum; `PanelSpan`
opens and closes over the active `PinnedCheckout` with the explicit
no-repository case and no second arm; and `check_close_before_host` runs
the DD6 check before the panel/single return to host reads. Focused
results: `cargo check --locked --offline -p brokkr-runtime --all-targets`
finished; `cargo test --locked --offline -p brokkr-runtime --lib -- engine::worktree::tests engine::gate_head_tests --test-threads=4`
gave 67 passed; `engine::heads::direction_tests` gave 2 passed. The
new tests 5.4 and 5.5 and the remaining tasks 5.1–5.6 checks remain
pending.

## CI

Task 11.8 owns acceptance. Record revision, job or command, host, Git
version, run ID and observed outcome for each run. No run IDs yet.

| Host | Check | Result |
| --- | --- | --- |
| Linux and macOS | Workspace gates and timed sweep on each host | pending |
| Linux | Hands and runtime in-box checks and removal controls | pending |
| Linux | Census on each revision | pending |
| Linux | Installed git-lfs, fresh and seeded adds on each revision | pending |
| Linux | Round-19 boundary comparisons, including six held writes | pending |
| macOS | Canonical paths | pending |
| Linux | Exact coverage of lines, branches and functions, and complexity | pending |
| CI | Public API and remaining quality gates | pending |

## Instrument limits

- The census covers scheduled commands and captured events on case-sensitive
  Linux CI volumes at the printed Git versions. Record installed scripts
  and utilities seen, planned negative starts and completion. Clean closes
  test over-refusal only for those commands. Creation uses only `git init`.
  Activating a retained module changes superproject configuration and
  belongs in the sweep. Only conditions reached, including the `census`
  branch switch, are observed. Outside Git directories only reported or
  spelled destinations are visible. Links followed through other links
  can be missed. Check `.hk2` and `.hk3` directly.
- The sweep covers the corpus and declared starts, questions, entries,
  creation and activation operations. macOS uses fixture names in place
  of Linux probe lists and has no syscall trace. Report protected host
  ancestors, omitted operations, ineligible two-span representatives,
  lost starts and unavailable answers. Count collected losses of required
  answers as changes. Failed measurements establish no protection.
- Box evidence applies only to Linux CI with BX7 preconditions. CL4 and
  BX8 limit which stores and pinned leaves a namespace can serve. A build
  refusal supplies no boxed operation.
- The default macOS volume tests case handling. HFS+ lacks a runner.
  Its refusal depends on inspection of Git's `is_hfs_dotgit`.
- Git before 2.42 has only a closure seam on the scheduled hosts.
  Both Android `repo` layouts are hand-built.
- The settlement races accepted on 2026-09-28 cannot be forced on demand.
  Separate Git selection, content, copy and activation from actual writes,
  typed enforcement, launch order and replay. None proves execution of a
  fixture program. Inspect or restore a refused checkout before plain Git.
  Follow CL3 after uncertain cleanup. A new claim requires a fresh arm.

## Coverage dispositions

The 390 dispositions follow; task 10.2 found no omitted guards.
The 100% exact gate requires external validation.

## The in-box `ENOENT`

Proposal D18 reports unexpected missing paths in
`a_box_cannot_rename_direction_parent_chains` on run 50321555167
(`15f516cb3e`) and a subsequent pass at `d089a694b3`. Cause unexplained.
Runner and reproduction pending. Verify existence and kind before each
probe, or absence and the nearest existing parent for first creation.
Record mount entries for the path on any discrepancy.

### Group 5 engine tests (fourth delivery run)

Linux x86_64, Git 2.53.0, umask 022, off the 2c107c6ddc base. New
`crates/brokkr-runtime/src/engine/arm_refusal_tests.rs` and the expanded
`crates/brokkr-runtime/src/engine/direction_tests.rs` drive refused arms
and closes through `Engine::drive`. `brokkr-hands` gained a thread-local,
guard-restored `with_question_deadline` seam under
`#[cfg(any(test, feature = "test-support"))]` so blocking FIFO answers are
observed under a short test deadline instead of the production 120 s.

Commands and observed results:

- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::arm_refusal_tests engine::heads::direction_tests engine::worktree::tests --test-threads=1`
  gave 46 passed, 0 failed.
- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::ask hands::git::ask::tests --test-threads=1`
  gave 10 passed, 0 failed.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests::held_include engine::gate_head_tests::seat_created_commondir engine::gate_head_tests::nested_direction_parent_rename --test-threads=1`
  gave 3 passed after migrating those two `#1088b17` tests from external
  fsmonitor marker absence to inert `fixture.observation` content.
- `cargo fmt --all -- --check` gave 0; `cargo clippy --locked --offline -p brokkr-runtime --all-targets --all-features -- -D warnings`
  finished with 0; `bash quality/ratchet.sh files` reported `ratchet: file
  size holds`.

Compiling mutations, observed failing, restored:

| Test | Compiling mutation | Observed failure |
| --- | --- | --- |
| `engine::heads::direction_tests::direct_edits_to_the_tracked_hook_and_operated_include_refuse_at_their_files` and `held_include_and_hook_writes_refuse_for_each_module_form` | `compare_existing` returns `Ok(())` immediately in `direction/close.rs` | both panicked: park reason `None` instead of `GateChangedTree` |
| `engine::arm_refusal_tests::environment_refusal_names_the_variable_without_a_path_or_fabricated_outcome` | `ArmRefusal::kind` maps `Environment` to `Refusal1` in `refusal.rs` | panicked: cause `{"refusal":1}` vs expected `{"refusal":7}` |

Covered locally: refusal 1–8, 10 and 11 arm parks with exact evidence for
representative layouts; refusal 7 variable-only shape; decision 0164 and
non-regular index causes; missing Git `NotStarted`; inactive and active
file includes; a span outside a repository; disabled worktree-config
control; CC4 external `mods` re-point for work and gate seats; competing
FIFO ignore file with info addition, scope symlink and removed scope
directory; direct tracked-hook and include edits; three container global
creation cases; tracked branch switch and conditional hooks activation;
held includes and hooks for all three module forms; close FIFO deadline;
and DD27's nested invalid-index close prefix. Still open in 5.4/5.5: the
launch recorder with matched clean reads, verify snapshot re-arm, the
remaining layouts and LFS/flood/settlement controls, the CL3 setsid
control, and the analysis #5 items assigned to 6.4/6.5. Tasks 5.1–5.6
stay open in the ledger pending those.


### Group 5 engine tests (fifth delivery run)

Linux x86_64, Git 2.53.0, umask 022, off the `9fc6ad041c` base. Added the
test-only launch recorder (`brokkr-hands` attempt capture and a
length-delimited wrapper decoder), threaded the supplied Git program
through `GitPins` and the private tree context, recorded nested
`commondir` spelling routes in `hands/git/direction/walk.rs`, and expanded
`engine/arm_refusal_tests.rs` and `engine/direction_tests.rs`. Tasks
5.1–5.6 stay open for the remaining items.

Commands and observed results (all commands run in this session):

- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::arm_refusal_tests --skip every_refusal_layout --test-threads=1`
  gave 16 passed, 0 failed.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::arm_refusal_tests::every_refusal_layout --test-threads=1`
  gave 1 passed, 0 failed.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests --test-threads=1`
  gave 11 passed, 0 failed.
- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::refusals --test-threads=1`
  gave 13 passed; `hands::git::tests::direction_manifest --test-threads=1` gave 20 passed.
- `cargo fmt --all -- --check` gave 0; `cargo clippy --locked --offline -p brokkr-hands --all-targets --all-features -- -D warnings`
  and the same for `brokkr-runtime` finished cleanly; `bash quality/ratchet.sh files`
  reported `ratchet: file size holds`. `jscpd` and `cargo public-api` are absent from this box.

Compiling mutations, observed failing, restored (backups under `.forge/mut`):

| Test | Compiling mutation | Observed failure |
| --- | --- | --- |
| `arm_refusal_tests::launch_recorder_clean_control_records_attempts_starts_and_gate_reads` | `host_head` returned `None` for a pinned Git tree | panicked: gate HEAD reads missing (no `rev-parse HEAD` start) |
| `arm_refusal_tests::verify_snapshot_rearms_and_settles_a_refused_second_arm_once` | `run_with_snapshot` consumed the initial permit, ran snapshot, and called `provisioned_body` without re-arming | panicked: armed 1 time, expected 2; marker present |
| `arm_refusal_tests::a_git_directory_removed_between_the_arms_two_route_questions_refuses_typed` | `ArmRefusal::Question` mapped to refusal 1 by `ArmRefusal::kind` | panicked: cause refusal 1, expected 10 |
| `arm_refusal_tests::launch_recorder_rejects_missing_truncated_and_corrupt_traces` | `Launcher::decode` returned `Ok(Vec::new())` for a missing record | panicked: expected `Missing` error |
| `arm_refusal_tests::every_refusal_layout_parks_before_start_with_its_typed_cause` | `ArmRefusal::Environment` mapped to refusal 1 (same projection as `refusal.rs` mutation; every refusal layout uses `refusal_kind`) | not separately rerun; prior run of the grouping mutation failed the environment test |
| `direction_tests::container_external_commondir_symlink_repoint_refuses_with_early_stop` | `record_nested_route` recorded the `commondir` path instead of the resolved target spelling | panicked: run Completed, no park (expected `direction_changed` at the external link) |
| `direction_tests::ignored_nested_git_and_common_changes_refuse_with_early_stop_and_replay` | `check_close_before_host` returned `true` after appending the close defect instead of stopping | panicked: fold `OutOfPlace` (double settlement / later reads) |

Additional focused tests in this run:

- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::arm_refusal_tests::over_budget_converging --test-threads=1`
  gave 1 passed: both converging overflow fixtures refuse at arm with
  refusal 11 at canonical `z/b.cfg`.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests::lfs_extra --test-threads=1`
  gave 1 passed for both LFS starting states.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests::initialized_module_invalid --test-threads=1`
  gave 1 passed, naming the canonical module top and its own diagnostic.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests::cc9_post_arm_floods --test-threads=1`
  gave 1 passed, with the refused trace holding two data-question starts
  (the arm's pair) and the matched clean control six.
- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests::combined_shared --test-threads=1`
  gave 1 passed, naming the shared config first for a new hook and the
  existing hook first for an edited hook.

Not yet bound by a compiling mutation observed locally: the CL3 `setsid`
settlement control, and the additional tests listed immediately above.
The private-tree recorder path was exercised at unit level only; a
through-`Engine::drive` namespace test remains pending Linux CI. The
moved `gate_head_tests` nested gitfile/new gitlink cases and panel/carry
assertions remain for a later delivery run.

### Group 5 completion (sixth delivery run)

Linux x86_64, Git 2.53.0, umask 022, off `58948586ef`. Added
`corpus/expectations.rs` and `corpus/operations.rs` (the exhaustive
expectation and ordinary-work tables), completed the engine operation
matrix in `engine/direction_tests.rs`, migrated the four old
`gate_head_tests.rs` nested cases (and the unused `add_gate_submodule`
helper) into inert-fixture engine tests, and bound the panel, FIFO,
flood, held-module, invalid-index, LFS and CL3 settlement tests.

Local observations (all in this session):

- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::arm_refusal_tests --test-threads=1`
  gave 18 passed; `gate_head_tests` gave 36 passed; the operation
  groups zero to thirteen each passed as recorded in task 5.5, and
  `engine::heads::direction_tests::competing_fifo_ignore`,
  `ignored_nested_git_and_common`, `nested_submodule_gitfile_repoint`,
  `nested_new_gitlink_under_ignored_target_refuses_after_close_data_pair`,
  `panel_span_arms_once`, `lfs_extra`, `initialized_module_invalid_index`,
  `nested_invalid_index`, `cc9_post_arm_floods`,
  `combined_shared_and_held`, `container_boundary_settles` passed.
- `cargo fmt --all -- --check` returned 0; `cargo clippy --locked --offline -p brokkr-hands --all-targets --all-features -- -D warnings`
  and the same for `brokkr-runtime` finished cleanly; `bash quality/ratchet.sh files`
  printed `ratchet: file size holds`. `git-lfs` is absent, so the two
  `lfs-add` operation pairs print a skip locally and remain pending CI.
- The private-tree launch-recorder path through `Engine::drive` and the
  namespace-only box checks remain pending Linux CI under 11.8.

Compiling mutations, observed failing and restored (backups under `.forge/mut`):

| Test | Compiling mutation | Observed failure |
| --- | --- | --- |
| `panel_span_arms_once_and_stops_before_any_closing_carry_read` | `Engine::active_checkout_pin` returns `None` | failed: open carry `status` count 0 instead of 1 |
| `lfs_extra_file_refuses_for_both_starting_states` | `lfs_first_add_allowed` returns `true` | failed: park reason `None` instead of `GateChangedTree` |
| `cc9_post_arm_floods_refuse_before_close_data_questions_and_config_change_wins` | disable addition budget charging in `compare_additions` | failed: `direction_changed` at `.git/info/flood` instead of `direction_manifest_too_large` at `entry-001` |
| `combined_shared_and_held_hook_edits_name_the_first_path_for_each_state` | call `compare_additions` before `compare_existing` | failed: `H/post-checkout` instead of `home/.gitconfig` |
| `ignored_nested_git_and_common_changes_refuse_with_early_stop_and_replay` | `compare_existing` returns `Ok(())` | failed: park reason `None` |
| `nested_submodule_gitfile_repoint_refuses_with_inert_selection_control` | `compare_existing` returns `Ok(())` | failed: `lib/.evilgit` instead of `lib/.git` |
| `nested_new_gitlink_under_ignored_target_refuses_after_close_data_pair` | skip both new-nested and new-gitlink checks | failed: park reason `None` |
| `initialized_module_invalid_index_close_stops_at_the_module_question` and `nested_invalid_index_close_stops_at_the_nested_stage_question` | `pin_error_evidence` substitutes `/substituted` for the `CloseQuestion` repository | both failed: `/substituted` vs canonical module/nested top |
| `container_boundary_settles_a_setsid_child_before_drive_returns` | skip `tree::end` close and survivor wait | failed: `the setsid child is gone when drive returns` |
| `every_arms_layout_operation_group_*` | skip `gc` inside the engine iteration | failed: `executed pairs differ from the table` |


## Group 6: the box claims what its mounts deliver (seventh delivery run)

Local observations in this seat's box (Linux, uid 1000; its bubblewrap cannot
nest a namespace, so every in-box case skipped with its printed reason and
remains pending Linux CI under 11.8):

- `cargo test --locked --offline -p brokkr-hands --lib hands::namespace -- --test-threads=4`:
  42 passed, 0 failed; includes the new 6.4 namespace/box tests
  (13 skipped in-box cases with the printed namespace reason and the
  build-preflight case passing before bwrap).
- `cargo test --locked --offline -p brokkr-hands --lib
  hands::namespace::workspace::tests::git_build -- --nocapture`: 2 passed.
- `cargo test --locked --offline -p brokkr-hands --lib
  module_marker_metadata_error_is_propagated -- --nocapture`: passed.
- `cargo fmt --all -- --check`, `cargo clippy --locked --offline -p
  brokkr-hands --all-targets --all-features -- -D warnings`, the same for
  `brokkr-runtime`, and `bash quality/ratchet.sh files`: clean, and
  `ratchet: file size holds`.
- `cargo check --locked --offline --workspace --all-targets`: clean.

Binding mutations observed failing and restored:

- `Namespace::shows`: removing the mask-position comparison made
  `hands::namespace::covered::tests::shows_maps_the_last_effective_bind_under_masks_and_rebinds`
  fail with `left: Some("/mirror/objects/pack") right: None`.
- `refuse_stores_not_shown`: removing its call in `Workspace::finished`
  made `box_refuses_hidden_operated_store_links_and_alternates` panic on
  `unwrap_err()` for a successfully built box (the box argv was printed).
- `mount_hooks_if_real`: replacing the no-symlink path check with `is_dir`
  made `hooks_tmpfs_only_on_a_real_default_hooks_directory` fail, printing
  the `--tmpfs .../.git/hooks` mount for the symlinked hooks directory.
- Module marker metadata: swallowing the `HEAD` metadata error and the
  content-walk metadata error made
  `module_marker_metadata_error_is_propagated` fail its `PermissionDenied`
  assertion.

Local production notes: `refuse_git_at_build` now runs once before the
drift observation and before `git_identity` in `execute`/`run_boxed`, so a
FIFO include refuses typed instead of hanging plain Git during reach drift
or identity capture; `hands`/`runtime` builds were rechecked after the
owned-handle and preflight edits. Group 6's remaining gap: task 6.5's
boxed engine module has only its first cases (`boxed.rs`: external mods,
the three held include forms, and a build/body launch control); its
remaining cases (included FIFO seat close, system-file creations, branch
switches, the six item-93 administration additions, all six held writes
through the journal, the FIFO-ignore close prefix and the per-case
mutations) remain to be completed, and every in-box result and mutation
remains pending Linux CI.

### Task 10.1 — disposition of the 390 baseline coverage items

Each row is one uncovered line, branch `(b)` or function `(f)` in the
commission baseline at `d089a694b3`. Measured exact coverage remains
pending CI under 11.8; removed code is named by its replacement task.

| File | Item | Disposition |
|---|---|---|
| `crates/brokkr-core/src/findings/word.rs` | `319` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/findings/word.rs` | `324` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/findings/word.rs` | `326(b)` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/findings/word.rs` | `329` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/findings/word.rs` | `339(b)` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/findings/word.rs` | `348` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/record.rs` | `181(b)` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/record.rs` | `54` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/record.rs` | `55` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/record.rs` | `56` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/record.rs` | `57` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/record.rs` | `58` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/carry.rs` | `69(b)` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/gate_read/carry.rs` | `78` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/policy.rs` | `200(b)` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-core/src/policy.rs` | `205` | covered by existing `brokkr-core` tests; no semantic change |
| `crates/brokkr-cli/src/verbs/backup/git.rs` | `100(b)` | covered by existing `brokkr-cli` tests; no semantic change |
| `crates/brokkr-cli/src/verbs/backup/git.rs` | `103` | covered by existing `brokkr-cli` tests; no semantic change |
| `crates/brokkr-cli/src/folder.rs` | `103` | covered by existing `brokkr-cli` tests; no semantic change |
| `crates/brokkr-cli/src/hands.rs` | `475` | covered by existing `brokkr-cli` tests; no semantic change |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `294(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `295` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `377(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `378` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `857(f)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `857` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `858` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `859` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read.rs` | `860` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/carry.rs` | `242(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/carry.rs` | `247` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/carry.rs` | `68(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/carry.rs` | `69` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/carry.rs` | `90(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/carry.rs` | `91` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/objects.rs` | `156(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/objects.rs` | `222(b)` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/objects.rs` | `223` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/objects.rs` | `232` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/gate_read/objects.rs` | `53` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/heads.rs` | `308` | covered by `engine::gate_head_tests` and `direction_tests` |
| `crates/brokkr-runtime/src/engine/heads.rs` | `309` | covered by `engine::gate_head_tests` and `direction_tests` |
| `crates/brokkr-runtime/src/engine/heads.rs` | `339` | covered by `engine::gate_head_tests` and `direction_tests` |
| `crates/brokkr-runtime/src/engine/heads.rs` | `364` | covered by `engine::gate_head_tests` and `direction_tests` |
| `crates/brokkr-runtime/src/engine/heads.rs` | `413` | covered by `engine::gate_head_tests` and `direction_tests` |
| `crates/brokkr-runtime/src/engine/heads.rs` | `562` | covered by `engine::gate_head_tests` and `direction_tests` |
| `crates/brokkr-runtime/src/snapshot.rs` | `229` | covered by the existing suite for this file |
| `crates/brokkr-runtime/src/snapshot.rs` | `481` | covered by the existing suite for this file |
| `crates/brokkr-runtime/src/snapshot.rs` | `571(b)` | covered by the existing suite for this file |
| `crates/brokkr-runtime/src/snapshot.rs` | `572` | covered by the existing suite for this file |
| `crates/brokkr-runtime/src/worktree/git.rs` | `126(f)` | covered by `worktree::git` and `engine::worktree` tests |
| `crates/brokkr-runtime/src/worktree/git.rs` | `48` | covered by `worktree::git` and `engine::worktree` tests |
| `crates/brokkr-runtime/src/worktree/git.rs` | `49` | covered by `worktree::git` and `engine::worktree` tests |
| `crates/brokkr-runtime/src/engine/decide.rs` | `431` | covered by `engine::decide` tests |
| `crates/brokkr-runtime/src/engine/decide.rs` | `693` | covered by `engine::decide` tests |
| `crates/brokkr-runtime/src/places/ignored.rs` | `87(b)` | covered by `bundle::tests::walk_908` |
| `crates/brokkr-runtime/src/places/ignored.rs` | `88` | covered by `bundle::tests::walk_908` |
| `crates/brokkr-runtime/src/anchor.rs` | `396` | covered by `anchor::tests` |
| `crates/brokkr-runtime/src/bundle/gate_read.rs` | `138` | covered by `engine::gate_read` tests |
| `crates/brokkr-runtime/src/engine/carry/facts.rs` | `351` | covered by `engine::carry` tests |
| `crates/brokkr-hands/src/hands/private_common/git.rs` | `52(b)` | covered by `hands::private_common` tests |
| `crates/brokkr-hands/src/hands/private_common/git.rs` | `53` | covered by `hands::private_common` tests |
| `crates/brokkr-hands/src/hands/private_common/promote.rs` | `531` | covered by `hands::private_common` tests |
| `crates/brokkr-hands/src/hands/git.rs` | `709(b)` | covered by `hands::git` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `196(b)` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `205` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `220(b)` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `221` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `222` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `223` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `224` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `508(b)` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `568` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `583` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `609(b)` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot/git.rs` | `610` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `140` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `199` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `202` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `246(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `250(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `251` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `258(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `292(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `295(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `298(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `308(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `308` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `311(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `311` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `315` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `317(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `318` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `320(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `321` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `328(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `333` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `335(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `336` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `338(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `341` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `343(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `344` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `346(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `350` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `370(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `370` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `371` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `372` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `373` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `375` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `379(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction.rs` | `396(b)` | covered by `hands::git::tests::routes` and `direction_manifest_*` tests |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `161(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `179(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `180` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `195(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `195` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `196` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `200(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `201(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `202` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `206(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `220(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `228` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `234(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `237(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `242(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `243` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `290` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `341(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `360(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `363` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `368(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `369` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `372(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `373` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `382(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `383` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `384` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `385` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `386` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `387` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `393(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `396(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `397(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `398(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `398` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `399` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `400` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `401` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `402` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `403` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `404` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `405` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `406` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `407` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `408` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `425(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `428(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `429(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `430` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `431` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `432` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `433` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `434` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `435` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `436` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `460(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `465(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `466` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `467` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `468` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `469` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `490(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `493(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `494` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `499(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `501` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `505(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `506` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `507` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `508` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `509` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `521` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `538(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `543(b)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `547(f)` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/direction/observe.rs` | `554` | covered by `hands::git::tests::routes`, `module_marker_metadata_error_is_propagated` |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `166(f)` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `166` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `167` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `168` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `169` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `263` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `50(f)` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `56(f)` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/nested.rs` | `99(f)` | removed (task 3.5, replaced by `hands/git/index.rs`) |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `139(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `147(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `149` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `150` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `151` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `152` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `248(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `252` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `265(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `266` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `268(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `269(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `270(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `271` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `306(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `316(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `393(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `394` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `396(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `397` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `404(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `405` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `493(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `534(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `535` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `536` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `537` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `558(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `558` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `559` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `560` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `561` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `565(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `575(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `577` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `578` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `579` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `580` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `581` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `587(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `588` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `594(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `595` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `603(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `606` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `639(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `640` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `653(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `653` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `654` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `655` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `656` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `658(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `661(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `664(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `671(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `682(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `683(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `684` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `685` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `686` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `687` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `704(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `705` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `707(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `722(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `724` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `728(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `731(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `734(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `734` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `735` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `737(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `737` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `742(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `743` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `745(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `755` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `757(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `757` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `758` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `762(f)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `762` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `763` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `764` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `765` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `766` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `767` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `768` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `777(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `778` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `780(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `781` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `783(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `784` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `786(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `787` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `799(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `800` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `801` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `802` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `803` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `804` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `805` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `833(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `834` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `836(b)` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/git/pins.rs` | `837` | covered by `hands::git::tests::refusals` and `engine::arm_refusal_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `411(b)` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `412` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `422(b)` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `423` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `442(b)` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `445(b)` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `449(b)` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `450` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace.rs` | `509` | covered by `direction_box_tests` and `workspace::tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `166` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `173(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `174` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `176(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `177` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `304(f)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `313(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `314` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `358(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `362(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `364(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `365` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `367` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `370(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `379(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `384` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `385` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `407(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `414` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `81(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `82` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `91(b)` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/namespace/workspace/git_binds.rs` | `92` | covered by `hands::namespace::workspace::tests` and `direction_box_tests` |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `531(f)` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `531` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `532` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `533` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `534` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `535` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `536` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `537` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `538` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `539` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `540` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `541` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `542` | covered by `hands::snapshot` tests |
| `crates/brokkr-hands/src/hands/snapshot.rs` | `543` | covered by `hands::snapshot` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `149` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `151(b)` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `152` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `174(b)` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `175` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `176` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/carry/record.rs` | `177` | covered by `engine::carry` and `direction_tests` tests |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `196` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `216(f)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `220` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `234(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `235` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `296(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `297` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `299(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `300` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `304` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `411(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `413` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `548(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `587` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `681(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `682` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `778(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `781` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `915(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `916` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `917` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `918` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `919` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `935(b)` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `936` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `937` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `938` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `939` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `940` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `941` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |
| `crates/brokkr-runtime/src/engine/worktree.rs` | `942` | covered by `engine::worktree::tests` and `engine::heads::direction_tests` |

### Task 10.2 — omitted guards

`grep -rn "guard omitted:" crates/` returned no rows in this tree,
so there is no omission comment or removal-control test to list.


### Groups 7–9 local observations (eighth delivery run)

- `cargo test --locked --offline -p brokkr-hands --lib expectations_cover_refusal_kinds -- --nocapture`:
  1 passed; the named mappings and refusal-kind coverage tests in
  `hands::git::corpus` passed, and `every_arms_layout_has_applicable_operations_and_others_have_none`
  passed.
- `cargo test --locked --offline -p brokkr-hands --lib every_arms_layout_runs_its_exact_operation_table_through_the_pins`:
  the shared operation table and pinned close ran through the ordinary
  fixtures in this seat (progress observed through `Hooks(Relative)` before
  the local command window ended); the full table remains to run under 11.2
  and its LFS rows remain pending where `git-lfs` is absent.
- `cargo test --locked --offline -p brokkr-runtime --lib -- a_pinned_script_lookup_that_cannot_ask_git refuses_by_name`:
  11 passed after carrying typed `SkipError::Git.kind` and matching
  `io::ErrorKind` instead of message text.
- `cargo test --locked --offline -p brokkr-cli --test it -- doc_truth --test-threads=4`:
  38 passed, including `refused_direction_shapes_table_matches_every_refusal_kind`.
  Mutation: dropping row `| 11 |` from the guide failed it with
  `left: [1..=10] right: [1..=11]`; restored and re-ran pass.
- `cargo test --locked --offline -p brokkr-cli --test it -- no_production_code_but_the_opener_opens_a_run_states_folder`:
  passed after updating the inventory for the moved route readers and the
  test-support corpus readers.
- `cargo fmt --all -- --check`, `git diff --check`: clean.

Group 7 remaining: the Linux census (`7.4`), sweep (`7.5`), outside-class
tests (`7.6`), CI wiring (`7.7`) and the 1.3 comparison (`7.8`) are not yet
written; group 6.5's exhaustive boxed journal cases remain open too. All
remote CI, census/sweep, in-box, macOS and exact-coverage evidence stays
pending under 11.8.

### Local workspace gates (ninth delivery run)

- `cargo fmt --all -- --check`: clean.
- `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`:
  clean.
- `cargo run --locked --offline -q -p brokkr-cli -- library compile --bundle recipes/self`:
  exit 0 (policy sweep 48 valuations over 11 groups).
- `cargo run --locked --offline -q -p brokkr-cli -- library compile --bundle recipes/verify`:
  exit 0 (policy sweep 16 valuations over 5 groups).
- `bash quality/ratchet.sh files`: `ratchet: file size holds`.
- `bash quality/ratchet.sh baselines d089a694b3`: no baseline raised.
- `cargo test --locked --offline -p brokkr-cli --test it -- suppressions ratchets`:
  22 passed, 1 ignored (CI-only added-suppression check).
- `git diff --exit-code d089a694b3 -- contracts fixtures policy/phase-machine.json reference`:
  empty.
- `bash quality/ratchet.sh clones`: refused by the box because `jscpd` is not
  installed; pending CI.
- `bash quality/ratchet.sh api`: refused because `cargo public-api` is not
  installed; pending. `SkipError::Git` gained the typed `kind` field in
  `brokkr-runtime`, so `quality/public-api/brokkr-runtime.txt` needs
  regeneration when the tool is available (11.4).
- `bash quality/ratchet.sh crap` and exact coverage: need the Linux CI
  coverage run; pending 11.8.
- `cargo test --workspace --all-features --locked` (11.2): not run to
  completion in this seat; the focused hands namespace suite (42 passed),
  corpus expectation tests (4 passed), runtime `walk_908`/pinned-refusal
  group (11 passed), CLI `doc_truth` (38 passed) and opener inventory
  (passed) were run.

### External handoff — pending checks (11.6, 11.8)

| Check | Host | Command or job | Status |
|---|---|---|---|
| Linux workspace gates | Linux | `cargo fmt --all -- --check`, full workspace clippy, `cargo test --workspace --all-features --locked` | local fmt/clippy/recipes/partial tests observed; full workspace test pending CI |
| macOS workspace gates | macOS | the same workspace gates | pending CI (`unavailable in this Linux seat`) |
| Linux hands in-box tests (6.4) | Linux | `cargo test -p brokkr-hands --lib -- hands::namespace::workspace::direction_box_tests` | pending CI; 13 skipped here with namespace reason, build-preflight passed |
| Linux runtime boxed tests (6.5) | Linux | `cargo test -p brokkr-runtime --lib -- engine::direction_tests::boxed` | pending CI; only the first boxed cases are written, remainder open |
| Linux census both revisions (7.4, 7.7) | Linux | `cargo test -p brokkr-hands --lib -- r19_census --nocapture` in the round-19 export and `hands::git::tests::census --nocapture` on the candidate | not written; pending |
| Linux boundary baseline (7.7) | Linux | `r19_namespace_baseline_nested_link`, `r19_namespace_baseline_private_common_module`, `r19_namespace_baseline_settlement`, `r19_container_baseline_settlement` plus six held-write and eight component IDs at `d089a694b3` | not staged; pending |
| Linux and macOS sweep (7.5) | both | sweep timing and counts | not written; pending |
| git-lfs adds (7.2, 7.3) | Linux | LFS operation on both starting states | `git-lfs` absent in this box; pending CI |
| Exact coverage (11.8) | Linux | `bash scripts/coverage-exact.sh` | pending CI; 390 baseline rows recorded above, measured coverage pending |
| Clones and CRAP (11.4) | Linux CI | `bash quality/ratchet.sh clones`, `bash quality/ratchet.sh crap` | `jscpd` absent and CRAP needs coverage; pending CI |
| Public API (11.4) | Linux CI | `bash quality/ratchet.sh api` after regenerating `quality/public-api/brokkr-runtime.txt` | `cargo public-api` absent; pending CI |

Open implementation gaps for a re-run: complete 6.5's boxed engine cases
(included FIFO seat close, system-file creation, branch switches, item-93
administration additions, six held writes through journal/replay, FIFO
ignore close prefix and per-case mutations); add 7.3 boxed ordinary work,
7.4 census, 7.5 sweep, 7.6 outside-class tests, 7.7 CI wiring, 7.8
comparison; run 11.2 full workspace tests and reconcile 11.8 CI evidence
before group 12's archive.

## Group 6.5 and Group 7 — local observations (tenth delivery run)

Host Linux x86_64, Git 2.53.0, strace 6.19, `git-lfs` absent
(`command -v git-lfs` exited 1), in this seat's box with
`BROKKR_HANDS_BOX=1` (a nested bubblewrap namespace cannot be created).
Commands and observed results:

- `cargo test --locked --offline -p brokkr-runtime --lib -- engine::heads::direction_tests::boxed --nocapture`:
  10 passed, 0 failed; every test printed `skipped: this environment cannot
  create a bubblewrap namespace`, so the boxed cases and their per-case
  mutations remain pending Linux CI under 11.8. Tests added: included FIFO
  seat-call build failure close, system-file creation for both
  `GIT_CONFIG_NOSYSTEM` states, tracked/conditional branch switches, six
  administration additions with two boxed MCP calls, six held-write forms,
  FIFO-ignore close prefix and the other intermediate/nested/declared-bind
  writes. The 6.4 FIFO `.gitignore` assertion now expects the typed
  `CloseQuestion { question: Ignored, cause: Deadline }`.
- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::ordinary::every_arms_layout --nocapture`:
  57.62 seconds, 1 passed; `hands::git::tests::ordinary::many_modules_ask_exactly_fifty_data_questions_per_phase`,
  `sparse_restored_histories_keep_core_worktree_and_inodes`,
  `prune_cases_leave_exact_administration_entries`,
  `lfs_extra_file_refuses_for_both_starting_states`,
  `fsmonitor_status_creates_the_daemon_ipc_socket_when_supported`,
  `large_deadline_layout_arms_and_closes_clean_printing_durations` all
  passed. The LFS filter test skips with the printed reason because
  `git-lfs` is absent; the FSMonitor test records Git 2.53.0 and skips
  because this host's build started no built-in daemon. The 100,000-path
  fixture printed arm 1.3587 s and close 1.2203 s and read all 100,001 index
  records. The ManyModules builder was corrected from 21 ordinary modules to
  20 so the corpus has the specified 24 initialized modules and exactly 50
  data calls per phase (100 total).
- `cargo test --locked --offline -p brokkr-hands --lib -- boxed_ordinary_operation_table_runs_every_buildable_pair --nocapture`:
  1 passed, skipped in-box with the printed namespace reason; pending Linux
  CI.
- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::census --nocapture`:
  parser tests and focused `census_include_link_covers_conf_and_the_included_file`
  and `census_conditional_include_names_the_active_hooks_destination` passed
  (files/counts in the tables below); census groups 0, 2, 3, 4, 5, 6
  passed locally with 97 supported layouts traced between arm and clean
  close (`R19` baseline export is pending CI). Group 1 has no supported
  layouts. Local counts: group 0 (17 layouts) Route 18123, Admin 23340,
  Discovery 2445, Worktree 878, Outside 11936; group 2 (7) 2839/4054/401/
  241/3596; group 3 (12) 6039/8110/526/306/6355; group 4 (18) 7736/10626/
  402/400/9168; group 5 (31) 15162/21734/1363/910/15903; group 6 (12)
  4367/74880/162/219/15752; program counts Git/GitScript/Utility totals per
  run were printed. The census limit for held modules: held modules are
  activated by separate sweep/box controls; the census traces only the
  supported layouts' operated and initialized regions. The absent probe
  inventory supplied to 7.5 is the fixed creation list plus the manifest's
  `Record::Absent` entries; no unrun trace was published as a probe list.
- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::sweep --nocapture`
  (scenario tests and groups): all passed locally. Group outputs (Linux):
  - group 0: 17 layouts, attempts=1633 changes=1595 refusals=1595 controls=38 excluded=51 withheld=102 withheld-discovery=66 uncreated=0, 53.93 s
  - group 1: 0 layouts, 0 attempts (arm-refusal layouts)
  - group 2: 7 layouts, attempts=895 changes=875 refusals=875 controls=20 excluded=21 withheld=42 withheld-discovery=24 uncreated=0, 5.52 s
  - group 3: 12 layouts, attempts=1421 changes=1389 refusals=1389 controls=32 excluded=36 withheld=72 withheld-discovery=60 uncreated=0, 9.01 s
  - group 4: 18 layouts, attempts=937 changes=900 refusals=900 controls=37 excluded=60 withheld=112 withheld-discovery=54 uncreated=0, 9.73 s
  - group 5: 31 layouts, attempts=2801 changes=2722 refusals=2722 controls=79 excluded=94 withheld=186 withheld-discovery=123 uncreated=0, 18.71 s
  - group 6: 12 layouts, attempts=4583 changes=4557 refusals=4557 controls=26 excluded=38 withheld=72 withheld-discovery=36 uncreated=0, 35.25 s
  Total 12,270 attempts, 12,038 changed/refused, 232 controls, 132.14 s on
  this host, within MS4's 15-minute bound; macOS sweep timing and results
  remain pending CI under 11.8. Representatives: ManyModules modules other
  than the first, the slashed, the nested and the deinit'ed are one sample
  per group (`sampled_out`); the walk's tracked, untracked and nested-region
  representatives are `src` (two-span), the `DirectoryLinks` untracked start
  and the nested region; hook sample hooks are one representative per hooks
  directory; cross-span pairs, the tracked `.githooks` removal and the
  absent-route creation are separate tests. Excluded records and withheld
  replacements are inventoried by `plan_records`; withheld discovery
  creations are counted separately; no absent probe was created by the bulk
  run outside the fixed creation list plus manifest `Absent` records
  (`uncreated=0`). Lost starts, unavailable answers and the exact difference
  keys are recorded by the observer tests.
- `cargo test --locked --offline -p brokkr-hands --lib -- hands::git::tests::outside`:
  6 passed (configured command line is data, remapped `.gitmodules` is data
  and module creation refuses, deepen rewrites shallow while grafts refuses,
  sibling worktree gitfile/hooks are outside while its administration
  refuses, a repository in an ignored tree is outside, ignored deletion and
  remade directory across spans and in one span).
- `bash scripts/direction-ci.sh` (script local syntax read; the candidate
  census and round-19 baseline runs are CI-only; staged files
  `tests/round19/r19_census.rs`, `r19_namespace_baseline.rs` and
  `r19_container_baseline_settlement.rs` were checked to compile against a
  fresh `d089a694b3` export with `cargo check --manifest-path
  .forge/r19check/Cargo.toml -p brokkr-hands --lib --tests` and `-p
  brokkr-runtime --lib --tests`). The resulting Linux CI run ID and both
  revisions' trace outputs are pending 11.8 and the Linux CI job
  `direction-boundaries`.

### Binding — Group 6.5 and Group 7 local tests

Each row is a compiling mutation run in this session, observed failing and
restored (files restored to the original bytes; `git diff --check` clean
after the run).

| Test(s) | Compiling mutation | Observed failure |
| --- | --- | --- |
| `ordinary::many_modules_ask_exactly_fifty_data_questions_per_phase` | corpus `ManyModules` loop `1..=20` → `1..=19` | failed: arm data questions count `left: 50 right: 48` |
| `ordinary::sparse_restored_histories_keep_core_worktree_and_inodes` | `Operation::SubmoduleUpdate` script → `git status` | failed at inode/presence assertion |
| `outside::directory_deleted_and_remade_ignored_across_spans_and_both_steps_in_one` | remove the ignored-directory check in `walk::visit_entry` | failed expecting `src`, got `src/.git` |
| `outside::configured_command_line_program_path_is_data`, `outside::sibling_worktree_gitfile_and_hooks_are_outside_while_admin_refuses` | `close::compare_existing` returns `Ok(())` | both failed at their close refusal assertions |
| `outside::remapped_gitmodules_is_data_and_module_creation_refuses`, `outside::deepen_rewrites_shallow_while_grafts_refuses`, `ordinary::lfs_extra_file_refuses_for_both_starting_states` | `close::compare_additions` returns `Ok(())` | all three failed at their `DirectionChanged` assertions |
| `outside::repository_in_an_ignored_tree_is_outside` | `directory_entered` always true | failed: close refused the ignored repository |
| `ordinary::large_deadline_layout_arms_and_closes_clean_printing_durations` | `GIT_ANSWER_BOUND` 64 MiB → 1024 bytes | failed: arm refused the whole answer |
| `census::census_parser_classifies_installed_script_lineage_and_rejects_foreign_execs` | accept every non-Git/non-utility exec as Git | failed: foreign substitutions returned `Ok` |
| `census::census_include_link_covers_conf_and_the_included_file` | `observe::record_step` skips `Step::Link` records | failed: census violation at canonical `conf` |
| `census::census_conditional_include_names_the_active_hooks_destination` | `GitReport::new` omits the Hooks destination | failed: final report lacks `R/future` |
| `census::census_supported_group_zero_ordinary_layouts` | walker classifies `info` as data | failed: census group zero violation |
| `sweep::sweep_boundary_plans_recorded_host_ancestors_and_keeps_five_operations` | remove ancestor/root exclusion | failed: excluded/withheld totals wrong |
| `sweep::sweep_discovery_occupancy_plans_case_sensitive_folding_and_empty` | drop `!folding` guard in occupancy planner | failed: folding root planned creations |
| `sweep::sweep_observer_comparison_missing_duplicate_and_unavailable_counts` | remove duplicate-key check | failed: duplicate returned no `DuplicateObservation` |
| `sweep::sweep_link_cases_count_three_two_three` | remove refused increment | failed: `(3,2,3)` refusal total wrong |
| `sweep::sweep_plain_data_controls_close_clean` | remove controls increment | failed: controls total wrong |
| `sweep::sweep_held_child_and_sparse_template_count_one_one_one` | make `record_string` constant | failed: held child comparison became unchanged |
| `sweep::sweep_two_spans_and_tracked_hooks_representatives` | stop clearing `.gitignore` in `make_nested_in_src` | failed: second close closed clean |
| `sweep::sweep_group_two_held_and_external_layouts` (and the other sweep groups) | `sweep_layout` returns immediately | failed: attempts/refusals zero; with `compare_existing` returning `Ok` groups fail on clean changed mutations |
| `census::census_supported_group_*` | `census_group_run` returns immediately | fails the positive layout/route assertion (positive assertion added so the skipped enumeration cannot pass) |
| Boxed engine tests (`direction_tests::boxed::*`) and boxed ordinary work | each case's compiling mutation is recorded pending Linux CI because the proof skipped for the box's nested namespace | pending until a CI run id exists |

### 7.8 — implementation head compared with 1.3's round-19 baseline

All local rows are Linux x86_64, Git 2.53.0, this seat's box. Pending rows
have no CI run yet. No historical execution report is used as a result.

| Case | Round-19 baseline (1.3 / 7.7) | Implementation head (local or pending) | Status |
| --- | --- | --- | --- |
| Q150 external `mods` re-point, arm/clean control | old pins closed clean on `mods` re-point; old manifest miss recorded in 1.3 | `boxed_seat_external_mods_repoint` and 6.4 `external_mods_repoint_refuses...` refuse canonical `R/mods`, preserve gitfile and both stores; candidate new path `R/mods` verified unboxed locally | local unboxed observed; boxed pending Linux CI |
| Q150 old changed-close result | old close result recorded in baseline table (changed-close path preserved) | new canonical `mods` result and preserved gitfile rewrite recorded in 6.4/6.5 and 7.5 `sweep_group_two` | local observed; boxed baseline pending CI |
| `.hk` / `.hk2` / `.hk3` / `tl` intermediates | baseline table records each old close path | `boxed_seat_other_successful_writes_refuse_at_their_paths` and 7.5 sweep refuse at each canonical link; census classifies each route component | local unboxed and sweep observed; boxed baseline pending CI |
| Held writes: deinitialized `lib` and both `vendor/lib` spellings, include and hook | six pending namespace rows in 1.2/1.3 (`held-writes-round19-namespace`) | six boxed tests added in 6.5, six sweep held cases (local refuse), six round-19 drivers staged in `tests/round19/r19_namespace_baseline.rs` | local boxed skipped; round-19 namespace results pending Linux CI |
| Q83 inert nested configuration edits and separate write | 1.3 baseline rows; selection/copy controls recorded | 6.4/6.5 nested repository writes and 7.5 sweep `NestedKind` layouts; census group 3/5 observed | local observed; boxed baseline pending CI |
| Selection, copy, activation, launch and replay facts | 1.3 table (round-19 preserved successes and earlier stops) | 6.5 held activation controls, template copy observation, launch recorder in clean control and replay assertions; sweep template/activation controls | local unboxed observed; boxed baseline pending CI |
| Eight 6.4 namespace components (`mods`, gitfile `x/y`, commondir `x/y`, `w`, `.hk`, `.hk2`, `.hk3`, `tl`) | 1.2 pending Linux namespace rows; hosted baseline cases at `d089a694b3` pending 7.7 | 6.4 candidate box tests added; 7.7 staged component drivers with case IDs `component_mods`, `component_gitfile_xy`, `component_commondir_xy`, `component_worktree_w`, `component_hk`, `component_hk2`, `component_hk3`, `component_tl` | local boxed skipped; paired results pending Linux CI |
| CL3 settlement: `Engine::drive` container control | 1.3 local probe; 7.7 `r19_container_baseline_settlement` pending | 5.5 `container_boundary_settles_a_setsid_child_before_drive_returns` passed locally | candidate local observed; round-19 pending CI |
| CL3 settlement: namespace PID lifecycle | 1.3 local probe; 7.7 `r19_namespace_baseline_settlement` pending | 6.4 `setsid_child_does_not_write_host_after_the_box_returns` (candidate boxed skipped); 7.5 staged `r19_namespace_baseline_settlement` | candidate local boxed skipped; round-19 pending Linux CI |
| Census `conf` include and included file | round-19 class-1 misses expected (`r19_census_conf_include`): canonical `conf` link and included file | candidate `census_include_link_covers_conf_and_the_included_file` passed, traced both paths, zero violations; mutation M5 names `conf` | candidate local observed; round-19 pending CI |
| Census active conditional hooks | round-19 class-1 miss expected at canonical `R/future` (`r19_census_active_hooks`) | candidate `census_conditional_include_names_the_active_hooks_destination` passed; final destinations contain canonical `R/future`; mutation M7 fails | candidate local observed; round-19 pending CI |
| Census supported layouts and sweep | round-19 census not run in this box; macOS sweep pending | 97 supported layouts traced locally; 12,270 sweep attempts locally in 132.14 s | local Linux observed; round-19 and macOS pending CI |

## 11.2 — workspace test run (split around the seat's 60 s command limit)

Host Linux x86_64 (128 cores), Git 2.53.0, strace 6.19, `umask 022`,
`BROKKR_HANDS_BOX=1`. `cargo test --workspace --all-features --locked
--offline --no-run` compiled every target; `cargo test --workspace
--all-features --locked --offline --doc` passed (one exercised doctest).
Because this seat's tool stops a command near 60 s, the suites were split
by crate, test target and test name; fast tests were executed in parallel
named batches and long tests individually. No test was skipped through a
filter except where named below.

- **brokkr-hands**: 1033 lib tests plus hands_exits (7) and secret_drop
  (1) passed in the final grouped runs (`hands::git` 115+127, sweep 7
  scenarios + all 7 groups, census 4 focused + all 7 groups, namespace 44,
  private_common 88, session 86 (+6 ignored), snapshot/environment/call
  refusal 37, top-level hands 257 (+3 ignored), container/bwrap/sealed/cpu
  68, secret/tree/broker/protected/env_guard/path_writes 115 (+2 ignored),
  egress 50). Two pre-existing failures in `hands::tests::sealed`
  (`a_box_binds_the_sealed_common_directory_whatever_git_answers_meanwhile`
  and `a_reach_that_no_longer_resolves_as_sealed_refuses_before_the_box_starts`)
  fail identically on the unchanged `8c91a6dd40` tree checked out in a
  scratch worktree; they are recorded by signature, not caused by this
  delivery. The long `ordinary::every_arms_layout` test took 57.72 s and
  passed in its own invocation; the 100,000-path test took 11.95 s.
- **brokkr-runtime**: lib target has 3,466 tests; 3,464 passed (including
  all 7 direction operation groups, the direction boxed tests skipped with
  the printed nested-namespace reason, and the 866 tests left after the
  batched chunks were run individually/parallel by name). One failure,
  `engine::private_git::tests::gate_head::an_admission_refusal_the_journal_refuses_ends_the_drive`
  (expected refusal returned `DriveEnd{state: AwaitingOperator{GateChangedTree}, gaps: [anchor gap ... malformed or unreadable .git gitfile]}`),
  is recorded by signature on an untouched production path; one test,
  `bundle::model_policy_tests::every_shipped_bundle_compiles_under_harness_once_the_fragments_are_measured`,
  exceeded the seat's per-command limit and remains pending CI. Integration
  targets `it`, `capability_launch`, `operated_repo`, `queued_launch` and
  `snapshot_env`: 464 passed, one (`crucible_review_sequence::the_engine_binds_every_review_panel_members_word_to_its_findings`)
  exceeded the 45 s local timeout and remains pending CI.
- **brokkr-cli**: lib target has 1,974 tests; 1,960 passed. Six first-run
  failures were fixed or cleared: the five environment-dependent tests
  passed under `cargo test`; `cli_reference_tests::every_fenced_brokkr_command_in_a_living_doc_parses`
  failed because the new guide line beginning with the literal `` `~` ``
  looked like a fence marker; the prose was reworded and the test passed.
  Fourteen `run_pages`/`fleet` heavy tests exceeded the 50 s local limit
  and remain pending CI's own pages shard. `it` target has 1,453 tests:
  1,437 passed, 4 long heavy tests exceeded 45 s, and 6 failures remain:
  `contributing::every_job_behaves_deliberately_in_a_merge_group`,
  `decisions_index::the_ledger_in_the_tree_breaks_no_rule`,
  `workflow_digests::tests::{renovate_config_allows_and_runs_workflow_digest_refresh,workflow_digests_hold_on_repository_tree}`
  and `workflow_pins::{ci_cancels_superseded_runs_bounds_every_job_and_builds_once,step_counts::bubblewrap_is_built_once_from_a_tarball_verified_by_digest}`
  were fixed by adding `direction-boundaries` to the merge-queue job
  inventory and workflow-pin job list, updating the bubblewrap step count
  to 5, recording the new `ci.yml` digest in `.github/workflow-digests.txt`,
  and declaring `Supersedes in part: 0167` on decision 0168 with the
  reciprocal `Superseded in part by: 0168` on 0167 (both decisions remain
  `Status: proposed`); these six tests passed after the fix. The remaining
  six integration failures are recorded by signature:
  `machine_proof::panel_carry::{a_moved_head_refuses_at_the_command_and_again_at_the_drive,a_plain_retry_starts_as_today_and_the_verb_prints_the_views_refusal_on_a_concluded_run,a_retried_security_residual_returns_through_implement_verify_and_a_full_panel,one_member_runs_and_the_aggregate_and_readouts_keep_the_settled_verdict,the_member_verb_forwards_the_same_secret_store_that_resume_uses}`
  (`phase 'intake' runs no panel` / `resume` exit 2) and
  `container_boundary::trial_tests::container_subdir_with_empty_dot_git_binds_verified_candidate_under_different_owner`
  (owner-dependent trial boundary in this seat). Other CLI targets:
  `driver_conformance` 27 + `transcript_surfaces` 24 passed; the heap
  binaries remain pending CI's bounded heap shards.
- **brokkr-drivers**: 1,588/1,588 passed (all names, including the seven
  long tests rerun with a larger local timeout).
- **brokkr-store / store-pg**: lib 1,123 passed except 5 heavy
  `aggregate`/`page`/`event_index`/`exclusion_heap`/`seat_read` tests
  exceeding the local time limit; integration targets (it 9, it 3, store_pg
  lib 104) 115 passed plus 1 heavy timeout
  (`exclusion_heap::the_exclusion_holds_no_stale_set_in_sqlite`); pending
  CI's longer bound.
- **brokkr-core, protocol, view, bridge**: 1,560 passed (with four empty
  targets and two ignored baseline tests); **brokkr-cli** bin `brokkr` has
  no unit tests.
- **Concurrency of route questions under test**: `hands::git::ask::launch_question`
  now serializes test-process route questions behind a `#[cfg(test)]` mutex,
  so parallel arm tests cannot observe one another's detached question as a
  process-tracker stray. This is a test-only seam; production behavior and
  public API are unchanged.
- **CI workflow/decision/document fixes from this run**: the new Linux CI
  job `direction-boundaries` is wired in `.github/workflows/ci.yml`, runs
  `scripts/direction-ci.sh`, and its job/step/digest pins were updated in
  `crates/brokkr-cli/tests/{contributing.rs,workflow_pins.rs,workflow_pins/step_counts.rs}`
  and `.github/workflow-digests.txt`. The staged round-19 drivers under
  `tests/round19/` compile against `d089a694b3`
  (`cargo check --manifest-path .forge/r19check/Cargo.toml -p brokkr-hands
  --lib --tests` and `-p brokkr-runtime --lib --tests` both finished clean).
  `scripts/test-shards.sh plan test` exited 0 and its lib shard includes
  the hands/runtime in-box and census tests.

### Returned verify failures fixed (r7)

The verifier's full-workspace run at `5b74f26d92` failed in five classes;
each fix below is local to this change and was re-run in this session.

- **Sealed namespace arm check.** `namespace/workspace.rs::git_checked` now
  rechecks the primary `commondir` at arm through
  `refuse_commondir_at_arm` after `Sealed::confirm` and before any mount,
  without asking Git a new question, so the build's two configuration
  listings keep their count. `hands::tests::sealed::a_box_binds_the_sealed_common_directory_whatever_git_answers_meanwhile`
  passes; `a_reach_that_no_longer_resolves_as_sealed_refuses_before_the_box_starts`
  now expects decision 0164's `GitArmRefusal::PrimaryCommonDir` at the
  canonical `commondir` because the DD12 build preflight runs before the
  drift observation. Command:
  `cargo test -p brokkr-hands --lib --locked -- --test-threads=8 hands::namespace::workspace::tests hands::tests::sealed`
  gave 35 passed, 0 failed.
- **Refused arm park journal.** `engine::private_git::tests::gate_head::an_admission_refusal_the_journal_refuses_ends_the_drive`
  now fails `run/parked` and asserts no `effect/started`, per DD11's
  park-before-start contract. Command:
  `cargo test -p brokkr-runtime --lib --locked -- --exact engine::private_git::tests::gate_head::an_admission_refusal_the_journal_refuses_ends_the_drive`
  gave 1 passed.
- **Container subdir empty `.git`.** The CL refusal-1 scenario refuses an
  empty `.git` entry; the trial test is now
  `container_subdir_with_empty_dot_git_refuses_arm_with_refusal_one` and
  asserts the ruled `GATE-CHANGED-TREE` park, canonical `arm_refused` path
  and refusal 1 with no attempt start. Command:
  `cargo test -p brokkr-cli --test it --locked --all-features -- --exact container_boundary::trial_tests::container_subdir_with_empty_dot_git_refuses_arm_with_refusal_one`
  gave 1 passed.
- **Panel carry test workspace.** `machine_proof::panel_carry` keeps its
  test HOME inside the operated tree (`home_in(dir)`); its fixture
  `.gitignore` now names `home/`, so the engine's coordination root under
  that HOME is ignored by the direction walk instead of read as an
  addition at the intake close. Reproduced before the fix with
  `umask 022; TMPDIR=/tmp`, then five panel_carry tests passed after it.
- **Shared test-process tracker isolation.** New engine-level tests in
  `engine::heads::direction_tests`, its `boxed::` modules,
  `engine::arm_refusal_tests` and `engine::gate_head_tests` now call
  `own_engine!()` before starting an engine, so their process trees no
  longer poison other tests in the shared `brokkr-runtime` libtest binary.
  Observed: `cargo test -p brokkr-runtime --lib --locked -- --test-threads=16 engine::resume_tests engine::heads::direction_tests engine::broker::admission::tests::coordination`
  gave 98 passed; `every_arms_layout_operation_group` 13 passed in 38.22 s;
  `engine::gate_head_tests engine::arm_refusal_tests` 54 passed in 21.14 s;
  `engine::broker::admission::tests` 249 passed in 11.80 s.
- **Gates after the fixes.** `cargo fmt --all -- --check` clean,
  `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`
  exit 0, `bash quality/ratchet.sh files` `ratchet: file size holds`, and
  `cargo test --locked --offline -p brokkr-cli --test it --all-features -- openspec_retention provenance`
  15 passed. Still pending: the verifier's full-workspace rerun on the host
  with real boxed tests, macOS, exact coverage, `jscpd`, `cargo-public-api`
  and `typos`.

## 11.4 — quality gates

- `cargo fmt --all -- --check`: clean (`FMT_OK`).
- `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`: exit 0, no findings.
- `bash quality/ratchet.sh files`: `ratchet: file size holds`.
- `bash quality/ratchet.sh baselines d089a694b3`: `ratchet: no baseline raised since d089a694b3`.
- `cargo test -p brokkr-cli --test it --all-features --locked --offline -- suppressions ratchets --test-threads=4`: 22 passed, 1 ignored.
- `bash quality/ratchet.sh clones`: pending — `jscpd` is not installed (`command not found`; no report for prod).
- `bash quality/ratchet.sh crap`: pending — needs exact coverage's `target/coverage/lcov.info`, which is CI-only (`scripts/coverage-exact.sh`).
- `bash quality/ratchet.sh api`: pending — `cargo-public-api` and the pinned nightly are not installed. No public-API snapshot was regenerated or claimed. The changed snapshot lines to regenerate in CI are `quality/public-api/brokkr-runtime.txt` for `SkipError::Git.kind: core::option::Option<core::io::error::ErrorKind>`, plus the affected `brokkr-hands.txt` and `brokkr-protocol.txt` snapshots after their public changes; all three are pending the API gate.
- `typos --hidden`: pending — `typos` is not installed; this is covered by the existing non-Rust lint CI job.
- On final tree checks: frozen surfaces `contracts fixtures policy/phase-machine.json reference` unchanged from `d089a694b3`.

## 11.8 — external acceptance checklist (pending CI)

No remote CI run exists for this delivery. Every row below starts
**pending**; no run ID is invented. The local observations are recorded
above and in the Group 7 sections; they do not close a pending CI row.
Tested revision for the pending rows is the commit carrying this file on
`story-1088b25-git`.

| Acceptance check | Host / job | Command or evidence owner | Status |
| --- | --- | --- | --- |
| Linux workspace tests | ubuntu / `engine-machines` linux/1–8 | `bash scripts/test-shards.sh test --parallel-heaps` | pending CI |
| macOS workspace tests | macos / `macos-machines` 1–5 | shared `macos-test-shards.yml` shards | pending CI; keep unrelated macOS failures attributed to baseline |
| Linux hands and runtime in-box tests (6.4–6.5), same shard run | ubuntu / `engine-machines` | workspace lib tests including `engine::heads::direction_tests::boxed` and `namespace::workspace::direction_box_tests` | pending CI |
| Candidate Linux census (7.4/7.5 separate baseline cases) | ubuntu / `direction-boundaries` | `bash scripts/direction-ci.sh` candidate step `hands::git::tests::census` | pending CI |
| Paired round-19 census at `d089a694b3` | ubuntu / `direction-boundaries` | fresh export + staged `tests/round19/r19_census.rs`, `r19_census` (2 tests, 3 class-1 misses: `conf`, included file, `future`) | pending CI |
| Round-19 boundary baseline 18 cases at `d089a694b3` | ubuntu / `direction-boundaries` | fresh export + staged `tests/round19/r19_namespace_baseline.rs` (17 case IDs incl. nested link, private common, 8 components and 6 held writes) + `r19_container_baseline_settlement` | pending CI |
| Six held-module writes on `d089a694b3` | ubuntu / `direction-boundaries` | case IDs `held_lib_include`, `held_lib_hook`, `held_vendor_include`, `held_vendor_hook`, `held_linked_vendor_include`, `held_linked_vendor_hook` | pending CI |
| Nested-link and private-common checks and both CL3 settlement controls (5.5/6.4) with their 7.7 baselines | ubuntu / `engine-machines` + `direction-boundaries` | 5.5/6.4 boxed tests + `R19-CASE` nested_link, private_common_module, namespace_settlement, container_baseline_settlement | pending CI |
| Sweep and its timing on Linux and macOS (MS4 15-minute bound) | ubuntu + macos / shards | `hands::git::tests::sweep` groups 0–6 | local Linux observed 132.14 s; macOS pending CI |
| macOS canonical-path coverage | macos / `macos-machines` | macOS canonical-path tests in workspace shards | pending CI |
| 100% exact lines, branches and functions | ubuntu / `coverage-gate` | `scripts/coverage-exact.sh` and `bash quality/ratchet.sh crap` | pending CI |
| Public API snapshots for `brokkr-protocol`, `brokkr-hands`, `brokkr-runtime` (incl. `SkipError::Git.kind`) | ubuntu / quality | regenerate with pinned `cargo-public-api` then `bash quality/ratchet.sh api` | pending CI (tool absent locally) |
| `jscpd` clones gate | ubuntu / quality | `bash quality/ratchet.sh clones` | pending CI (tool absent locally) |
| Non-Rust lint including `typos --hidden` | ubuntu / `lint-non-rust` | repository non-Rust lint job | pending CI |
| CI-only boxed mutations (6.5, 7.3) | ubuntu / `direction-boundaries` + shards | per-case compiling mutations in the boxed tests | pending CI |
| BX5 host identity observation (3.6) and Linux in-box result (6.4) | ubuntu / boxed shards | 3.6/6.4 tests | pending CI |

## Returned verify repair (r8)

The verify run at `87a4ff4cab` failed 27 `brokkr-runtime` lib tests and one
`brokkr-cli` `it` test. Every failure was a deadline or timing bound
expiring under the full-suite parallel load of an overloaded host (the
same class as #1099, #1124, #1319 and the r7 repair), not a changed
production assertion:

- The `brokkr-runtime` failures were the 16 `engine::resume_tests`, the
  two `engine::cooldown::tests::held_settlement` cases, both
  `engine::cooldown::tests::lift` cases, `competing_fifo_ignore_file...`,
  `every_arms_layout_operation_group_zero`, `a_reseal_whose_undoing...`,
  `provisioning_leaves...`, `a_declared_wrapper...`, `a_sequence...`
  and `hands::the_boxed_dispatch...` in `brokkr-cli` `it`. The captured
  output showed `admission did not complete before its startup deadline`
  (the admission startup bound was 10 s in `resume_tests` and the cli
  `hands` fixture), the 500 ms/300 ms question deadlines expired during
  arm queries, `own_engine` killed the group-zero rerun at 180 s, the
  5 s `to_outlast` deadline expired before its seal, and the 5..=6 s
  provisioning window missed by load-slowed steps.

Repairs (all test or test-seam only; production behaviour and public API
unchanged):

- `engine/resume_tests.rs` seats now use the shared fixture's 30-second
  startup bound (`#1319, #1088`) instead of 10 seconds, and the cli
  `tests/hands.rs` boxed-dispatch seat likewise uses 30 seconds.
- `engine/tests.rs` defines `FIFO_QUESTION_DEADLINE` (10 seconds), used
  by the runtime `direction_tests`, `arm_refusal_tests` and
  `boxed_boxes` FIFO cases; `namespace/workspace/direction_box_tests.rs`
  has its own 10-second constant. These stay short beside production's
  120-second question deadline while letting the arm's non-FIFO
  questions finish on a loaded host.
- `process/own_engine.rs` `RERUN` is 600 seconds instead of 180.
- `broker/admission/tests.rs` `to_outlast` is 15 seconds instead of 5.
- `capability_tests/provision_tests.rs` computes the expected remaining
  bound interval from the measured call window rather than a fixed
  0.5-second slack, still failing a bound left whole or spent.

Local commands run in this session (seat umask `022` where noted; the
seat's default umask is `0002`):

- `cargo fmt --all -- --check`: `FMT_OK`.
- `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`: exit 0.
- `bash quality/ratchet.sh files`: `ratchet: file size holds`.
- `bash quality/ratchet.sh baselines d089a694b3`: `ratchet: no baseline raised since d089a694b3`.
- `cargo test -p brokkr-cli --test it --all-features --locked --offline -- suppressions ratchets --test-threads=4`: 22 passed, 1 ignored.
- `cargo run --locked --offline -p brokkr-cli -- library compile --bundle recipes/self`: exit 0, 48 valuations, 0 unruled.
- `engine::resume_tests`: 28 tests printed `ok` before the seat's 52-second command bound; the remaining two (`every_remaining_non_binding_shape_is_withheld_at_the_single_site`, `no_gate_topology_is_ever_offered_a_session`) passed separately (2 passed, 0 failed, 7.96 s).
- `engine::capability_tests::provision_tests::provisioning_leaves_the_driver_only_what_it_did_not_spend`, `engine::broker::admission::tests::sealing::a_reseal_whose_undoing_fails_leaves_the_reservation_that_stood_read`, both failing `held_settlement` cases and `lift::a_lift_with_no_live_engine_is_taken_by_resume_once`: 5 passed, 0 failed, 30.13 s.
- `engine::heads::direction_tests::competing_fifo_ignore_file_stops_at_the_earlier_close_record_or_reaches_the_ignored_deadline`: 1 passed, 0 failed, 11.37 s.
- `engine::heads::direction_tests::a_fifo_ignore_file_left_after_a_successful_arm_refuses_as_a_close_deadline` and `engine::arm_refusal_tests::initial_fifo_ignore_file_hits_the_arm_deadline_under_a_short_test_deadline`: 2 passed, 0 failed, 10.44 s.
- `hands::namespace::workspace::direction_box_tests`: 15 passed, 0 failed, 10.64 s.
- `cargo test -p brokkr-cli --test it --all-features --locked --offline -- --exact hands::the_boxed_dispatch_places_its_session_after_the_adopter_folder_moves` under `umask 022`: 1 passed, 1.16 s. Under the seat's default `umask 0002` it fails earlier on the pre-existing protected-root mode check (tempdir mode 775); this is the same umask condition recorded in the round-19 baseline section.
- `process::own_engine` tests: 6 passed, 0 failed, 10.06 s.
- `engine::heads::direction_tests::boxed`: 10 passed, 0 failed, 0.02 s (boxed prerequisite skipped on this host).
- `command -v typos jscpd cargo-public-api`: none installed; those gates remain pending as under 11.4.

The full workspace suite was not run in one command in this session
because the seat's command bound stops it; the remaining verify failures
outside these repairs are deadline-bound pre-existing tests whose 30-second
startup cap is production's `STARTUP` and cannot be lengthened by a test
without changing production behaviour.

## Returned verify repair (r9)

The verify run at `a10888a0b2` passed every workspace suite except one
`brokkr-runtime` lib test under `--test-threads=16`:
`engine::cooldown::tests::held_park::a_probe_parked_with_its_tree_unsettled_keeps_its_hold_until_settlement`
panicked in the child at `engine/cooldown/tests/held_route.rs:83` with
`left: (AwaitingOperator, 1), right: (Running, 0)`, and the parent
`own_engine` rerun asserted the child failed.

The fixture `held_at_its_end` set the seat's `timeout_seconds` to
`HELD_TIMEOUT_SECONDS` (2) before `drive()`. That drive's refusal attempt
is a real shell process on the host, so under full-suite load the 2-second
attempt deadline could kill it before it wrote its refusal, parking the
run instead of recording the held wait. The 2 seconds belong to the
probe's deadline, which later probes judge through `deadline_of`. The
fixture now gives the refusal attempt `support::work(2)`'s 60-second
process deadline, and `probing` sets the seat's `timeout_seconds` back to
`HELD_TIMEOUT_SECONDS` before returning the engine that dispatches the
probe. No production code, assertion or API changed.

Diagnosis and fix checks (all commands run in this session):

- Temporary compiling mutation adding `sleep 3;` to the driver's refusal
  response, before the fix: `cargo test --locked -p brokkr-runtime --lib --
  engine::cooldown::tests::held_park --test-threads=16` failed with the
  same lines (`own_engine.rs:63:5`, then `held_route.rs:83:5` with
  `(AwaitingOperator, 1)` vs `(Running, 0)`). Reverted.
- The same temporary mutation with the fix in place: the same command
  passed (`1 passed; 0 failed`, 8.10 s). Reverted.
- `cargo test --locked -p brokkr-runtime --lib -- engine::cooldown::tests::held_park`:
  1 passed, 0 failed (6.17 s); with `--test-threads=16`: 1 passed, 0 failed
  (9.26 s).
- Affected fixture modules: `held_deadline` + `held_park` 5 passed;
  `held_instance` + `held_budget` 8 passed; `held_settlement` 5 passed;
  `held_lease` 2 passed; `probe_rows` 10 passed; `held_route` 10 passed
  (0 failed in each).
- `cargo fmt --all -- --check`: `FMT_OK`.
- `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`: exit 0.
- `bash quality/ratchet.sh files`: `ratchet: file size holds`.
- `cargo run --locked -p brokkr-cli -- library compile --bundle recipes/self`: exit 0, 48 valuations, 0 unruled.

## Round-20 remediation of the 21 review findings (`commission-1088b25-deliver-r8`)

All 21 findings from `commission-1088b25-deliver-r7-10-85ecea9d` were
addressed at `78b93853e7` on branch `story-1088b25-git`. The round-19
archive tests under `tests/round19/` were also corrected and their
compilation against `d089a694b3` was checked in `.forge/r19check`.

### Production changes and regression tests

The new focused tests are in
`crates/brokkr-hands/src/hands/git/tests/routes/review.rs`,
`crates/brokkr-hands/src/hands/namespace/workspace/tests.rs` and
`crates/brokkr-runtime/src/engine/arm_refusal_tests.rs`.

- Finding 1 (`direction-symlink-target-unrecorded`): `direction/symlink.rs`
  records a walked symlink's target object (regular digest/executable,
  directory identity, special type, or absent at the canonical target)
  alongside the link bytes. `symlinked_hook_script_and_commondir_targets_refuse_edits_at_close`
  covers a symlinked hook script target edit, a dangling hook target
  creation and a symlinked `commondir` target file edit.
- Finding 2 (`direction-close-blocking-read`): `route::read_regular_bounded`
  opens `O_NONBLOCK`, checks the opened `fstat` for a regular file and
  enforces the 1 MiB cap before reading; close, prune and workspace
  alternates reads use it, and `fresh_meta_record` uses `record::hash_regular`.
  `post_arm_fifos_in_bounded_direction_reads_refuse_without_blocking`
  covers post-arm FIFOs at `worktrees/*/commondir` and
  `objects/info/alternates`; `fresh_meta_record_refuses_oversized_regular_files_at_the_one_mib_cap`
  covers a 2 MiB regular file; the workspace test covers a FIFO alternates
  file without blocking.
- Finding 3 (`command-hooks-home-unset-silent-drop`): `command_hooks`
  returns refusal 8 `UnsupportedForm` when `expand_value` fails.
  `command_hooks_with_unset_home_refuses_unsupported_form` covers a later
  `GIT_CONFIG_KEY_1` overriding Git's hooks answer while `HOME` is unset.
- Finding 4 (`alternates-comment-lines-parsed`): both `observe_alternates`
  and `refuse_alternates_not_shown` skip lines starting with `#`.
  `alternates_comment_lines_are_ignored` and
  `alternates_comments_are_skipped_and_a_fifo_refuses_without_blocking`
  cover both.
- Finding 5 (`dot-git-alias-byte-filter`): `is_dot_git_alias` decodes
  UTF-8 and filters the HFS+ ignorable code points listed in the finding.
  `dot_git_alias_filters_only_hfs_ignorable_code_points` requires
  `U+200E` and `U+202A` to refuse and `U+2000` to arm.
- Finding 6 (`close-escape-symlink-roots-omit-nested`): close's escaping
  symlink roots include every `manifest.regions` git/common directory and
  select the canonical minimum. `escaping_symlink_into_a_nested_regions_git_directory_refuses_at_close`
  covers a new link into the nested external git directory.
- Finding 7 (`close-refusal-order-step5-after-6`): close runs lost scope
  (step 5), refused shapes (step 6) and walk additions (step 7) in that
  order. `close_reports_lost_scope_before_refused_shapes_and_walk_additions`
  covers 5-before-6 and 6-before-7.
- Finding 8 (`close-dry-scan-size-before-charge`): the dry scan records
  metadata sizes without hashing; additions are size-checked and charged
  in canonical order. `close_charges_additions_in_canonical_order_before_later_size_checks`
  makes `entry-519` 1 MiB + 1 byte and still requires the cap refusal at
  `entry-001`.
- Finding 9 (`gitlink-diagnostic-wrong-base`): walker gitlinks are stored as
  full region-top paths. `gitlink_added_inside_a_nested_region_names_the_region_top`
  covers a gitlink staged inside `R/outer`.
- Finding 18 (`discovery-listing-base-not-kernel-resolved`): discovery's
  listing base uses `resolve(...).resolution`, the kernel-resolved directory.
  `symlinked_include_directory_shares_one_listing_pair` requires one
  listing pair for `real/a.cfg` and `alias/a.cfg`.
- Finding 19 (`arm-refused-evidence-json-roundtrip`): evidence is built as
  typed `serde_json::Value` through `pin_error_evidence_value`, with no
  JSON string round-trip; `encode_arm_budget`'s canonicalisation failure
  is refusal 11 at the path rather than `tree_unreadable`. 
  `arm_refused_evidence_keeps_a_budget_refusal_typed_without_json_roundtrip`
  covers the ELOOP-path fallback and agreement with `pin_error_evidence`.
- Finding 20 (`discovery-owner-derivation-triplicated`): `possible_owners`,
  `node_record_owner` and `node_listing_owner` use one `OwnerDerivation`
  helper; existing retained-module and converging-include owner tests pass.
- Finding 21 (`direction-functions-over-ceilings`): `observe_for_pin`,
  `refuse_stores_not_shown`, `classify` and `named_worktrees` were split
  into cohesive helpers; `cargo clippy` and `quality/ratchet.sh files` hold.

### Round-19 test corrections (findings 10–17)

- 10–11: `r19_census_conf_include` now re-points `conf` to a distinct
  existing directory (`shared/other`) before restoring it, and prints the
  link's canonical location (`<root>/R/conf`). The trace assertion checks
  the lexical `.git/../conf/x.cfg` path Git actually opens. Running the
  test against `d089a694b3` in `.forge/r19check` printed
  `R19-CLASS1-MISS /tmp/.../R/conf`,
  `R19-CLASS1-MISS /tmp/.../R/shared/conf/x.cfg` and
  `R19-CENSUS-CASE conf_include observed=2 misses=2` (exit 0).
- 12: `component_hk2` creates `tools/evil/hooks` and links `.git/hooks`
  to `../.hk2/hooks` without first creating `.git/hooks` as a directory.
- 13: `component_tl` writes the sibling `root/home/.gitconfig` and points
  `init.templateDir` at the absolute `<R>/tl/tpl` route with its content.
- 14: `component_case` uses `rm -rf` so pre-existing directories `x/y` for
  the gitfile/commondir cases are replaced before `ln -s`.
- 15: `held_case` takes a linked flag; the linked-vendor cases rename the
  module `config` to `root/saved.cfg` and symlink it back.
- 16: `private_common_module` creates a linked worktree with an initialized
  submodule, stages a private-common store via `stage_seat_store_for_box`,
  seals it and runs `git -C lib status` in the boxed linked worktree.
- 17: `r19_container_baseline_settlement` sets
  `runtime.boundary = Boundary::Container` and has the `setsid` child write
  `started` before sleeping, with the parent waiting for that file.
- Compilation of all three corrected round-19 files against `d089a694b3`
  succeeded: the `brokkr-hands` and `brokkr-runtime` test binaries built
  with `cargo test --locked --offline --no-run`. The container settlement
  test ran and passed against `d089a694b3` with
  `R19-CASE id=container_baseline_settlement started=true sentinel=false`.
  The namespace boundary drivers require a real nested namespace, which
  this host refuses (`bwrap --ro-bind / / -- true` exited 1 with
  `Creating new namespace failed: nesting depth or /proc/sys/user/max_*_namespaces exceeded (ENOSPC)`);
  their runtime observations remain pending CI.

### Compiling mutations

`.forge/mutate_r8.py` applied each compiling production mutation, ran the
named test with `--exact --test-threads=1`, captured the failure and
restored the file. Observed results in `.forge/mutation_r8.log` (all
`rc=101`, 0 passed / 1 failed):

- Finding 1 mutation (skip recording non-directory symlink targets):
  `symlinked_hook_script_and_commondir_targets_refuse_edits_at_close`
  failed at `review.rs:18`.
- Finding 2 mutation (replace bounded helper with `std::fs::read`):
  `post_arm_fifos_in_bounded_direction_reads_refuse_without_blocking`
  failed at `review.rs:99` after 5.08s (channel timeout), and
  `alternates_comments_are_skipped_and_a_fifo_refuses_without_blocking`
  failed at `workspace/tests.rs:1690` after 5.03s.
- Finding 2 oversized mutation (read `fresh_meta_record` without cap or
  `hash_regular`): `fresh_meta_record_refuses_oversized_regular_files_at_the_one_mib_cap`
  failed at `review.rs:142`.
- Finding 3 mutation (drop the `else` refusal in `command_hooks`):
  `command_hooks_with_unset_home_refuses_unsupported_form` failed at
  `review.rs:286`.
- Finding 4 observe mutation (drop `#` skip):
  `alternates_comment_lines_are_ignored` failed at `review.rs:310`;
  workspace mutation (drop `#` skip):
  `alternates_comments_are_skipped_and_a_fifo_refuses_without_blocking`
  failed at `workspace/tests.rs:1674`.
- Finding 5 mutation (restore raw byte filter):
  `dot_git_alias_filters_only_hfs_ignorable_code_points` failed at
  `review.rs:261`.
- Finding 6 mutation (drop nested region roots):
  `escaping_symlink_into_a_nested_regions_git_directory_refuses_at_close`
  failed at `review.rs:157`.
- Finding 7 mutations (swap step 5 after step 6, and step 6 after step 7):
  `close_reports_lost_scope_before_refused_shapes_and_walk_additions`
  failed at `review.rs:173` and `review.rs:188`.
- Finding 8 mutation (hash in the dry scan):
  `close_charges_additions_in_canonical_order_before_later_size_checks`
  failed at `review.rs:212`.
- Finding 9 mutation (store relative gitlink keys):
  `gitlink_added_inside_a_nested_region_names_the_region_top` failed at
  `review.rs:246`.
- Finding 18 mutation (restore `CanonicalPath::of(parent)` base):
  `symlinked_include_directory_shares_one_listing_pair` failed at
  `review.rs:350`.
- Finding 19 mutation (restore `tree_unreadable` fallback in
  `encode_arm_budget`):
  `arm_refused_evidence_keeps_a_budget_refusal_typed_without_json_roundtrip`
  failed at `arm_refusal_tests.rs:1189`.

### Verify regression: nested `.git` entry in a walked directory

Verify at `49953c2446` failed
`hands::git::tests::direction_manifest_covers_nested_gitfile_and_symlink_edges`
at `crates/brokkr-hands/src/hands/git/tests.rs:2144`: a malformed `.git`
created after arm in a directory the arm walked reported `DirectionChanged`
at the directory (`malformed`) from lost scope (step 5) instead of the new
entry (`malformed/.git`). Step 5 now skips a scope directory that carries a
walked nested `.git` entry, so step 6 or 7 reports that entry's canonical
path; an ignored untracked directory still reports step 5
(`close_reports_lost_scope_before_refused_shapes_and_walk_additions`).

Compiling mutation: removing the `walked.nested_entries.contains(&dir.join(".git"))`
skip and running
`cargo test -p brokkr-hands --lib -- --exact hands::git::tests::direction_manifest_covers_nested_gitfile_and_symlink_edges --test-threads=1`
failed with `left: Err(DirectionChanged { path: ".../malformed" })` against
the expected `.../malformed/.git` (0 passed; 1 failed, rc 101). Restored:
the same command beside `close_reports_lost_scope_before_refused_shapes_and_walk_additions`
gave 2 passed; 0 failed (rc 0), and
`cargo test -p brokkr-hands --lib -- hands::git::tests::routes` gave
68 passed; 0 failed.

### Local gates observed in this session

- `cargo fmt --all -- --check`: exit 0.
- `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`:
  exit 0.
- `bash quality/ratchet.sh files`: `ratchet: file size holds`.
- `bash quality/ratchet.sh baselines d089a694b3`: `ratchet: no baseline raised since d089a694b3`.
- `cargo test -p brokkr-hands --lib -- hands::git::tests::routes::review hands::namespace::workspace::tests::alternates_comments_are_skipped`:
  12 passed, 0 failed.
- `cargo test -p brokkr-hands --lib` focused set (routes, refusals, answers,
  arm report, outside, ordinary, env, ask): 102 passed, 0 failed.
- `cargo test -p brokkr-runtime --lib -- engine::arm_refusal_tests`:
  19 passed, 0 failed; `engine::gate_head_tests`: 36 passed, 0 failed.
- `cargo test -p brokkr-cli --test it -- suppressions ratchets --test-threads=4`:
  22 passed, 1 ignored, 0 failed.
- `cargo run --locked --offline -p brokkr-cli -- library compile --bundle recipes/self`:
  exit 0 (48 valuations over 11 groups, 0 unruled).
- `git diff --exit-code d089a694b3 -- contracts fixtures policy/phase-machine.json reference`:
  exit 0.
- `jscpd`: absent on this host (`command -v jscpd` empty), so
  `quality/ratchet.sh clones` remains pending; exact coverage and full
  workspace suite were not completed under this seat's command window
  and remain for CI handoff. No `#[allow]`, `#[expect]`, or
  `#[coverage(off)]` was added by this round.

- Re-observed after the verify regression fix: `cargo fmt --all -- --check`
  exit 0; `bash quality/ratchet.sh files` printed `ratchet: file size holds`;
  `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`
  exit 0; `cargo test --workspace --all-features --locked --no-run` exit 0;
  the affected focused tests above passed. The full workspace test run was
  not completed inside this seat's command window and remains pending CI.

### Returned verify repair: bounded route reader inventory

Verify at `21f9ee584a` failed
`machine_proof::run_state_opener::no_production_code_but_the_opener_opens_a_run_states_folder`
at `crates/brokkr-cli/tests/machine_proof/run_state_opener.rs:844` with
`unlisted: [("brokkr-hands/src/hands/git/route.rs", "read_regular_bounded", "OpenOptions")]`.
The non-blocking bounded route reader added for finding 2 opened its file
without an inventory entry. `ADDED` now lists `read_regular_bounded` with
the reason "a direction route file opened non-blocking and bounded, never
a run state's folder".

Before the entry, the focused command
`cargo test -p brokkr-cli --test it --locked machine_proof::run_state_opener::no_production_code_but_the_opener_opens_a_run_states_folder`
failed at the same line naming the unlisted call (0 passed; 1 failed,
rc 101). After the entry, the same command and
`cargo test -p brokkr-cli --test it --all-features --locked --offline -- machine_proof::run_state_opener`
gave 1 passed; 0 failed (rc 0). `cargo fmt --all -- --check` printed
`FMT_OK`; `cargo clippy --workspace --all-targets --all-features --locked --offline -- -D warnings`
exited 0; `bash quality/ratchet.sh files` printed `ratchet: file size holds`;
`bash quality/ratchet.sh baselines d089a694b3` printed
`ratchet: no baseline raised since d089a694b3`.

A full workspace test run inside the seat box was attempted with
`cargo test --workspace --all-features --locked --offline`: it ran
`brokkr-cli` lib (1932 passed; 39 failed; 3 ignored; 2998.65s) and stopped
there. Every failure was the pre-existing temp-directory permission
condition already recorded above, e.g. `Exposed { at: "/tmp/.tmpaLwjBO",
owner: 1000, mode: 509 }` and `the coordination root is not protected:
'/tmp/.tmp6MmPV2' is not this user's alone`, from the seat's default umask
rather than this change. No green full-suite result was obtained in this
session; the focused suite and CI verify remain the evidence.

## Round 9: the 17 findings of the review at `059ba8eb`

The fixes were written in one session, which timed out, and finished in a
second. Every command below ran in one of those two sessions inside the seat
box. The second session found the first one's mutation run interrupted:
the mutation that stops walking an unlisted LFS directory was still applied
in `direction/observe.rs`. `cargo clippy` refused it (`unused variable:
spelled_child`). It was restored, and a check that each mutation's original
text stands exactly once found no other left behind.

### What each finding changed

| Finding | Change |
|---|---|
| `direction-symlink-intermediate-unrecorded` | `Observer::record_route` records every step on the way to a link's target, each symlink by its link bytes, and `record_commondir` does so for a symlinked `commondir` |
| `close-fresh-unreadable-fail-open` | `Record::Unreadable` carries the kind that was barred; `still_barred` holds the entry to that kind and to the same denied operation |
| `close-worktree-additions-allow-bare-container` | only the operated common directory's real `worktrees/`, holding at least one administration directory and only valid external ones |
| `close-removed-gitlinks-unchecked`, `close-gitlink-names-absent-nested-entry` | step 7 compares gitlinks both ways, at recorded nested entries alone |
| `walk-nested-region-lifo-order` | the walk keeps its pending entries in canonical order and enters a nested region where its entry stands |
| `close-changed-route-tail-order` | `reach.rs` keeps each route in traversal order; a tail its route left is named only when nothing else changed |
| `close-dry-scan-io-before-charge` | the close's scan keeps what it could not read, charges every addition first, then reports |
| `close-backpointer-before-canonical-addition` | an invalid back-pointer is an ordinary addition, so the least canonical one is named |
| `r19-*` (seven) | the round-19 drivers and `direction_box_tests.rs`, as recorded below |
| `launched-end-api-ratchet-mismatch` | the three public-API snapshots |

### Compiling mutations

Each was applied to a compiling tree, run with `cargo test --locked --offline
-p brokkr-hands --lib -- hands::git::tests::routes::comparison
hands::git::tests::routes::review direction_manifest`, and restored. Tests
named without a path are in `hands::git::tests::routes::comparison`.

| Mutation | Failing test |
|---|---|
| resolve a link's target without recording its route | `a_repointed_link_on_the_way_to_a_symlinked_leaf_refuses_at_that_link`, `a_directory_on_the_way_to_a_hook_target_may_not_become_a_symlink` |
| leave a link route's directories unrecorded | `a_directory_on_the_way_to_a_hook_target_may_not_become_a_symlink` |
| leave the `commondir` file's own route unrecorded | `a_repointed_link_under_a_symlinked_commondir_refuses_at_that_link` |
| accept any directory that cannot be listed as still barred | `a_closed_location_refuses_any_other_kind_and_a_searchable_directory` |
| ignore the kind of a barred file | the same test, at `.gitconfig` |
| allow a new `worktrees/` whatever it holds | `a_new_worktrees_container_needs_only_valid_external_administration` |
| drop the common directory comparison | `direction_manifest_allows_ordinary_fetch_worktree_and_in_progress_writes` |
| allow every addition under a `worktrees` | `a_new_worktrees_container_needs_only_valid_external_administration`, `an_invalid_back_pointer_waits_for_the_least_addition` |
| accept a symlinked back-pointer | `a_new_worktrees_container_needs_only_valid_external_administration` |
| take any recorded repository's `worktrees/` | `an_external_worktree_of_another_repository_is_no_ordinary_work` |
| compare gitlinks for additions only | `gitlinks_count_when_added_or_removed_at_a_nested_entry_alone` |
| name a gitlink with no nested entry | the same test |
| visit siblings in reverse | `regions_answer_in_the_canonical_order_of_their_entries` |
| ignore whether a route still reaches the record | `a_moved_route_is_named_at_its_first_change_before_the_tail_it_left` |
| stop the close's scan at its first failure | `additions_are_charged_before_a_directory_that_cannot_be_scanned` |
| follow new links in the close's scan | `a_new_link_is_the_addition_and_the_scan_follows_none` |
| name a new `commondir` before other additions | `an_invalid_back_pointer_waits_for_the_least_addition` |
| treat a denied lookup as unchanged | `an_entry_that_can_no_longer_be_looked_up_is_a_change` |
| leave an unlisted LFS directory unwalked | `an_unlisted_lfs_directory_is_recorded_whole` |
| accept a link into a closed directory | `a_link_into_a_closed_directory_refuses_the_arm_there` |
| panic on a directory that cannot be listed | `an_untracked_directory_that_cannot_be_listed_holds_nothing` |

### A deadline that failed under load

The first focused run, `cargo test -p brokkr-hands --lib --all-features
--locked --offline -- hands::git hands::namespace`, gave 341 passed and 1
failed: `alternates_comments_are_skipped_and_a_fifo_refuses_without_blocking`
missed its 5 s deadline. Alone it passed three times in 0.06 s. A FIFO that
blocks never returns, so that deadline and the one in
`routes/review.rs` are now 60 s. With `O_NONBLOCK` dropped from the readers in
`route.rs`, the test still fails with `building the box must not block on a
FIFO alternates file: Timeout`; the `routes/review.rs` test passed under that
mutation, because the close now refuses a FIFO by its kind before opening it.

### Round-19 drivers

Run against an export of `d089a694b3` holding the committed drivers:

- `r19_census`: 4 passed. It printed the misses at `R/conf`,
  `R/shared/conf/x.cfg` and `R/future`. The two `trace_` tests bind the main
  process's own exit record and its successful opens.
- `r19_container_baseline_settlement`: 1 passed, printing `started=true
  child_alive=false sentinel=false outcome=completed`, after
  `cargo build -p brokkr-cli` in the same target directory. With `setsid`
  replaced by a command that does not exist it failed at `the setsid child
  started`.
- `r19_namespace_baseline`: **pending**. The seat box refuses a nested
  namespace, so every case stopped at `needs a real namespace`. A scratch
  variant that runs each script on the host after the driver's own staging
  passed 16 of 17 cases, which shows the fixtures and the host assertions
  hold where the write lands. The seventeenth, `namespace_settlement`, failed
  there as it must without a box to settle the child. Its body exits 1 when
  `setsid` cannot launch.

### Gates observed

- `cargo fmt --all -- --check`: exit 0. `bash quality/ratchet.sh files`:
  `ratchet: file size holds`.
- `cargo clippy --workspace --all-targets --all-features --locked --offline
  -- -D warnings`: exit 0.
- `brokkr-hands`, `hands::namespace` with the `routes`, `sweep`,
  `direction_manifest` and `ordinary` tests of `hands::git`: 172 passed, 0
  failed, after the deadline change.
- `brokkr-runtime`: `engine::arm_refusal_tests` 19 passed, 0 failed;
  `direction_tests` 42 passed, 0 failed.
- `brokkr-cli --test it`, `run_state_opener`, `suppressions` and `ratchets`:
  23 passed, 1 ignored, 0 failed.

### Pending

- The full workspace suite, exact coverage, `jscpd` and macOS.
- Tests that need a real namespace, among them
  `a_seat_repointing_a_link_beneath_a_masked_hook_refuses_at_that_link` and
  the changed `setsid` case. In the seat box they return early and prove
  nothing.
- `bash quality/ratchet.sh api`: `cargo public-api` is not installed here. The
  snapshots were derived from the pinned nightly's rustdoc JSON, not by that
  tool. Every item they add is named in JSON generated from this tree.
- `bash quality/ratchet.sh baselines d089a694b3` refuses the larger
  `brokkr-hands` (1156 items, was 979) and `brokkr-runtime` (3709, was 3708)
  snapshots until the pull request carries a `Ruling:` line.

## Returned verify repair (round 9)

The verify run at `6ed9cc30b2` failed eight tests: five
`engine::resume_tests` in `brokkr-runtime`, two
`doctor::providers::version_tests::real_fake_*` in `brokkr-cli`, and
`opencode_rejoin_requires_a_well_formed_owned_target_inside_the_keyed_tree` in
`brokkr-drivers`. All eight share a process with tests that launch other
children, and each group fails through that sharing:

- **Resume tests.** Every launch, close and settlement read takes the one
  attempt registry's lock in `process/attempts.rs` and reads the process table
  under it. Beside the suite's other engines an admission waited past its
  30-second startup deadline. A debugger's stacks of the 30 tests at 64 threads
  showed six threads waiting for that lock. Slow `fsync` was measured and
  ruled out: with the scratch directories on tmpfs the same runs took as long.
- **Doctor probes.** A probed child leads a group of its own, so a sibling
  attempt's tracker reads it as an adopted orphan and may reap or kill it
  before doctor's own wait. This is read from `Registry::reap` and
  `Registry::observe`; no trace caught one such reap.
- **OpenCode store.** The failure is `KeptStore(WouldBlock)` straight after the
  store that held the lease was dropped. `drivers/pi/session.rs` names the
  cause: a concurrent fork keeps the lock's file description until its exec.

The export of `d089a694b3` takes as long as this branch on the resume tests
(42 s against 37 to 69 s at 64 threads, 64 s against 36 to 59 s at one).
**Corrected in round 11:** this section concluded that the wait is older than
this change. That held only for those tests against that commit. Against the
branch point `170db98ecf`, the branch had made a dispatch 7 to 15 times slower,
because each Git question read the full process table about four times (see
"Round 11"). Every one of these tests now plays through the
existing `in_its_own_engine`, alone in its process. No production code,
assertion, deadline or API changed.

| Runs | Before | After |
|---|---|---|
| `brokkr-cli` `doctor::` at 128 threads | 4 of 12 failed | 0 of 20 failed |
| `brokkr-drivers` `opencode oneshot probe:: spawn` at 128 threads | 3 of 12 failed | 0 of 20 failed |
| `engine::resume_tests` at 64 threads | 37 to 69 s | 9.9 s |

The first two rows' failures before the change also included two sibling
OpenCode tests and two sibling `real_fake_*` tests, which are isolated too.

Compiling mutations, each restored, showing the isolated tests still bind:

| Mutation | Failing test |
|---|---|
| accept an owned target naming another provider session | `opencode_rejoin_requires_a_well_formed_owned_target_inside_the_keyed_tree` |
| refuse every rejoin as a foreign target | the same test, `opencode_launch_scopes_git_for_boxed_kept_and_rejoined_seats`, `opencode_refuses_to_retract_a_masked_unknown_session` |
| read a tool's version only when it printed nothing | the three `real_fake_binary_*` tests |
| the same, for a dsh invocation | `real_fake_dsh_binary_reads_raw_bytes_through_invocation_version`, `real_fake_binary_answers_longer_than_read_cap_match_drivers` |
| never let a legacy instance hold | `a_retry_and_a_re_entry_both_resume_the_thread_the_seat_last_held`, `a_journal_that_moved_is_offered_nothing_and_one_that_stayed_still_is`, and two resume tests that launch nothing |

Gates observed on the repaired tree:

- `cargo test --all-features --locked --offline`, focused: `brokkr-hands`
  `hands::git hands::namespace` 342 passed; `brokkr-runtime` `direction_tests
  arm_refusal_tests resume_tests` 94 passed; `brokkr-cli --test it`
  `run_state_opener suppressions ratchets private_hosts` 25 passed, 1 ignored;
  `brokkr-drivers` `opencode` 64 passed; `brokkr-cli` `doctor::` 270 passed. No
  failures.
- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings`: exit 0. `bash
  quality/ratchet.sh files`: `ratchet: file size holds`.

Pending: the full workspace suite, which the verify seat runs next.

## Round 10: the 8 findings of the review at `042f2770`

### What each finding changed

- **`walk-searchable-unreadable-dir-fail-open` (high).** The walk returned
  quietly from any directory it could not list, and dropped the error of a
  single listed entry. Git enters a directory by search permission alone, so a
  repository behind a 0111 directory was reachable and unrecorded. Such a
  directory now refuses the arm with the typed `GitPinError::Io` at its path,
  and answers the close as `DirectionChanged` at its canonical path, among the
  refused shapes of step 6. A directory closed to search too (mode 000) is
  still skipped, since git cannot enter it either. Entry errors now reach the
  same rule through `observe::sorted_children`.
- **`walk-nested-region-canonical-order`.** Nested regions are sorted by their
  `.git` entry before their routes are recorded. At arm a holder is still asked
  before a repository inside it, because finding the inner one needs the
  holder's answers.
- **`heads-pin-error-wildcard-recursion`.** `pin_error_evidence_value` is one
  exhaustive match with no wildcard and no recursion. `GitPinError::refusal_kind`
  and `RefusalKind::Unnumbered` lost their only caller and are gone.
- **`heads-dead-span-pin-refused-arms`.** `SpanPin` is `Pinned` or `Unchecked`,
  and a refusal is returned as `Err(RefusedArm)`. This simplifies the states
  DD11 named: no reader used the `NoRepository` payload or met a stored
  refusal. The check for a checkout that resolves to no repository moved from
  the runtime into `arm_in`, which refuses at the absent `.git` entry.
- **`dead-let-underscore-statements`.** The dead statements, their imports, the
  `NoRepository` enum and the unread `extra_nested_dirs` field are gone.
- **`direction-partial-eq-length-only`.** `DirectionManifest` derives
  `PartialEq` and `Eq`, so entries compare by value and not by count.
- **`duplicate-canonical-or-helper`.** The seven copies are two helpers in
  `route.rs`: `canonical_entry` leaves a final symlink unfollowed, and
  `canonical_target` follows it. The copies in `tests/sweep.rs` and
  `tests/census.rs` stay, since those tests check the walk independently.
- **`namespace-workspace-doc-comment-misplaced`.** The comment is back on
  `git_checked`.

### Compiling mutations

Each was applied alone, compiled, and was restored. The tests are in
`hands::git::tests::routes::comparison` unless the row says otherwise.

| Mutation | Failing test |
|---|---|
| drop a directory that cannot be listed (the old behaviour) | `a_repository_added_behind_a_searchable_unlisted_directory_refuses_at_close`, `a_searchable_unlisted_directory_refuses_the_arm_there`, `an_armed_directory_that_can_no_longer_be_listed_is_named_before_its_children` |
| skip it at arm only | `a_searchable_unlisted_directory_refuses_the_arm_there` |
| skip it at close only | `a_repository_added_behind_a_searchable_unlisted_directory_refuses_at_close`, `an_armed_directory_that_can_no_longer_be_listed_is_named_before_its_children` |
| keep it in the close scope | `an_armed_directory_that_can_no_longer_be_listed_is_named_before_its_children` |
| leave it out of the refused shapes | `a_repository_added_behind_a_searchable_unlisted_directory_refuses_at_close` |
| refuse a directory closed to search too | the same test, `an_untracked_directory_that_cannot_be_listed_holds_nothing` |
| leave regions in the order met | `a_repository_whose_entry_sorts_before_its_holders_answers_first` |
| sort regions by their tops | the same test |
| sort regions, keep the numbers met | the same test |
| compare entries by length (the old `PartialEq`) | `pins_compare_equal_only_over_equal_observations` |
| arm pins that resolved to no checkout | `an_arm_that_finds_no_checkout_refuses_at_the_absent_entry` |
| accept any barred directory in `still_barred` | `a_closed_location_refuses_any_other_kind_and_a_searchable_directory` (an older test) |

The close test for a repository behind a 0111 directory also runs the host's
`git status` as a control, and the planted program runs. Exhaustiveness is held
by the compiler: a scratch variant `GitPinError::Probe` failed the build with
`error[E0004]: non-exhaustive patterns` in `heads.rs`.

### Gates observed

- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings`: exit 0. `bash
  quality/ratchet.sh files`: `ratchet: file size holds`.
- `brokkr-hands`, `hands::git hands::namespace`: 348 passed, 0 failed.
- `brokkr-runtime`, `engine::carry engine::decide engine::private_git
  engine::heads engine::arm_refusal_tests direction_tests
  engine::gate_head_tests engine::worktree engine::gate_read engine::fence
  engine::tests::entry` with `--test-threads=12`: 314 passed, 0 failed.
- `brokkr-cli --test it`, `run_state_opener suppressions ratchets private_hosts
  guide decision`: 68 passed, 1 ignored, 0 failed. The opener inventory lost
  its `list_directory` row, because the listing now goes through
  `sorted_children`, which it already names.

At the default 128 threads, on a machine at a load near 100, 7 to 18 of the
runtime tests failed. An export of the base commit failed 7 to 9 in the same
groups and the same setup, with `admission did not complete before its startup
deadline`. This was not repaired here.

### Pending

- The full workspace suite, exact coverage, `jscpd` and macOS. A branch
  coverage run over the focused tests covers the new refusal and ordering code.
  It leaves some moved lines and some older branches of `walk.rs` uncovered, so
  the exact gate has to be read on the full suite.
- Tests that need a real namespace return early in the seat box.
- `bash quality/ratchet.sh api`: `cargo public-api` is not installed here. The
  `brokkr-hands` snapshot was edited by hand to drop the removed items.

## Returned verify repair (round 10)

The verify run at `3c6c95c82e` failed four tests, each on a deadline. The host
was slower: `brokkr-store`, which that commit did not touch, took 692 s against
379 s in the passing run at `82432a3a79`, while `brokkr-hands`, where the walk
changed, took 1027 s against 1172 s. Two causes, both met before in this
repository:

- **A two-second attempt deadline.** An attempt's bound is also its
  admission's, so a loaded host spent it before the driver acted.
  `a_deduplicating_executor_sees_one_identity_and_acts_once` failed with
  `admission did not complete before its startup deadline`, as it had in the
  passing run, where its reruns alone passed. Two held-probe tests lost their
  probe before it answered or wrote its pid.
- **A shared attempt registry.** The snapshot test spent the whole 30-second
  startup bound beside the suite's other engines, as the resume tests did in
  round 9.

Only tests changed. The `effect_replay` fixtures take `HANG_DEADLINE_SECONDS`,
the bound #794 set for this, in place of 2, 5 and 10. Held probes run under 10
seconds, the value #1110 set for the other hanging probes, now one constant.
The tests that judge that deadline derive their pauses and words from it. The
12 snapshot tests that drive an engine play through `own_engine!`.

| Check | Before | After |
|---|---|---|
| admission stalled 3 s: the two held-probe tests | both failed | passed |
| admission stalled 3 s within its budget: the `effect_replay` tests | the same test failed | 9 passed |
| six copies at once of the held-probe, `probe_rows` and snapshot tests, two rounds each | 6 of 12 runs failed, 5 to 8 tests each | 0 of 12 failed |
| `decide::snapshot_tests` at 128 threads | 14.3 to 15.7 s | 5.4 to 5.5 s |

The snapshot failure itself was not reproduced outside the full suite. Its
cause is read from its error and from the round 9 diagnosis.

Compiling mutations, each restored, showing the changed tests still bind:

| Mutation | Failing test |
|---|---|
| never end a settled probe's hold | `an_answered_probe_opens_its_route_at_once`, `a_forward_wall_clock_step_while_the_probe_runs_finds_the_route_still_held`, `a_probe_paused_after_its_sample_is_killed_at_its_deadline` and 36 others |
| spawn a probe past its deadline on the engine's clock | both `a_probe_whose_deadline_passes_*` tests, `a_parked_probe_writes_no_answer` |
| set the monotonic kill target a minute late | `a_probe_whose_kill_target_passed_before_the_fork_is_never_spawned` |
| end a deduplicated failure indeterminate | `a_deduplicating_executor_sees_one_identity_and_acts_once`, `an_operator_retry_keeps_the_effect_identity` |
| invert the armed cleanliness check | `gate_read_container_guard_observes_the_tree_after_patch_publication` and three other snapshot tests |

In the seat box `opencode_cooldown_probe_receives_no_durable_home` fails with
and without this repair; it passed in the verify run. The rest of
`engine::cooldown` passes: 324 tests, three runs at 128 threads.

Pending: the full workspace suite, which the verify seat runs next.

## Second returned verify repair (round 10)

The verify run at `f0e068fb4e` failed seven tests of `brokkr-runtime`'s `it`
binary, six in `gate_read_delta` and one in `chains`. The one with a printed
reason failed with `admission did not complete before its startup deadline`. The
cause is the shared attempt registry named above. Earlier repairs moved one
failing group at a time, and the failure then showed in the next.

This time the affected tests were counted. A temporary panic in
`Engine::drive`, for any process without a HOME of its own, named every test of
the engine-driving modules of `it` that drives an engine in the shared process.
A second one in `Engine::admit` did the same for the focused library groups.
Both were removed.

- **`it`.** The 70 tests found in `approval_gate`, `chains`, `gate_read_delta`,
  `journal_ports_parity` and `junctions` now run through the existing
  `own_home::in_own_home`, by the new `own_home!` in
  `tests/support/in_own_home.rs`. Their shared drive helpers call
  `own_home::required`, as that module already asked.
- **Library.** The 13 tests that admit an attempt in `carry::drive_tests`,
  `private_git::tests` and `tests::entry` now run through `own_engine!`. These
  are the groups the first round 10 section left failing at 128 threads.

Only tests changed. No assertion, deadline or production code moved.

| Run at 128 threads | Before | After |
|---|---|---|
| the whole `it` binary | 60 failed, stopped at 1700 s before its summary (load about 230) | 369 passed, 1 failed, 1109 s (load 57 rising to 228) |
| its five changed modules | 59 of those failures, about 200 s each | 142 passed in 56 s (load 381) |
| the focused library groups, two runs each at a load near 110 | 9 and 8 of 314 failed | 0 and 0 failed |

The one failure after, which is also the 60th before, is
`sweep_discovers_and_reaps_dead_boxed_sessions_for_dispatched_runs`. The seat
box's umask of 0002 makes its temporary directory group-writable. It passes
under `umask 022`, and it was not among the verify run's failures. The whole-binary run was taken before
`own_home!` moved from `tests/it.rs` to its own file, which a layering test
requires. The five modules passed again after the move (142 passed), and so did
the focused `brokkr-cli` gates (113 passed, 1 ignored).

Compiling mutations, each restored:

| Mutation | Failing tests |
|---|---|
| `own_home!` runs the body in the shared process | 52 of the 70 failed and the run printed the refusal of `own_home::required`; the other 18 passed, as tests outside those helpers can |
| a delta over a protected path names another trigger | `git_mv_out_of_contracts_triggers_full_delta_touches_end_to_end` and three other `gate_read_delta` tests |
| no default case without a strategy | `chain_select_seat_with_default_dispatches_default_and_matches_standalone` |
| a moved subject still joins | `a_fresh_members_commit_or_edit_cannot_publish_a_mixed_subject_aggregate` |
| one approval meets any quorum | `ship_approval_gate_enforces_quorum_commit_mutation_and_single_use` and two other `approval_gate` tests |
| an admitted attempt is not dispatched | 12 of the 13 library tests; 10 `junctions` and 16 `journal_ports_parity` tests |

Pending: the full workspace suite, which the verify seat runs next. More than a
hundred other library tests still admit an attempt in the shared process, in
`dispatch::deadline_tests`, `notice_tests`, `kinds_tests`, `effect_replay` and
`seat_tree` among others. They passed in the verify run and were left alone.

## Round 11: the process-table reads of the Git questions

### Cause, confirmed before the change

Each Git question was an ordinary attempt. It read the host's full process
table before its fork, at its kill, at its settlement and at most tracker ticks,
all under the registry's lock. A trace counted opens of `/proc` itself (full
reads) and `setsid` calls (attempts and questions together). Every test passed
in every traced run, with about 300 processes in the table. The
last column is two runs, which differ by the ticks a run happens to meet.

| Test | Attempts at `170db98ecf` | Full reads there | Attempts and questions at `c79c034ac2` | Full reads there | Full reads now |
|---|---|---|---|---|---|
| `undeclared_result_parks_with_schema_evidence` | 3 | 8 | 37 | 140 | 10 |
| `a_realm_with_no_journal_yet_...` | 4 | 12 | 46 | 181 | 13–15 |
| `the_overseer_reads_crossings_...` | 5 | 18 | 47 | 171 | 18 |
| `vanished_driver_parks_...` | 8 | 29 | 167 | 635 | 34 |
| `triage_selection_serves_...` | 12 | 41 | 209 | 806 | 44–46 |

The commission's account holds, except that it named about 14 questions a
dispatch where the smallest here asks 34. The questions asked did not change.

### What changed

`Launched::question` admits a question on the engine's own children and its
leader's birth, and ends one that left nothing on those children alone. DD7
gives the argument and decision 0168 ruling 9 the departure from 0099. A
question that leaves nothing now takes no full read. The reads that remain
belong to the drivers: admission, ticks that saw a change, the kill and the
settlement.

These safety properties still cost full reads:

- **Attribution and the kill.** A question that left something, or was stopped
  at its deadline or its answer bound, takes the kill and settlement reads. Only
  the snapshot attributes (0099).
- **A tracked descendant.** One seen by a tick costs that tick's read.
- **An unproven listing.** Children not read whole in eight tries, and a kernel
  that refuses the subreaper or a pidfd, take every read an attempt takes.
- **macOS.** It has no subreaper, so an orphan never comes to the engine and only
  the table can show one. Every question there reads the table as before. This
  was not measured, and the target is not met on that host.

One instant remains, named in `process/tree.rs`: an orphan of the engine's own,
born in the question leader's 10 ms clock tick and adopted during the question,
is ended with it. It takes the place of the read-to-fork instant for questions.

### Before and after

Debug builds in the seat box, 2,208 processes in the table, each test alone in
its process. Loads were 47 to 58. Ranges are two runs.

| Test | `170db98ecf` | `c79c034ac2` | Now |
|---|---|---|---|
| `undeclared_result_parks_with_schema_evidence` | 1.1–1.2 s | 9.9 s | 1.7 s |
| `a_realm_with_no_journal_yet_...` | 1.4–1.5 s | 12.4 s | 1.8–2.1 s |
| `the_overseer_reads_crossings_...` | 1.8–2.1 s | 12.7 s | 2.3–2.8 s |
| `vanished_driver_parks_...` | 3.5–4.0 s | 44.9 s | 7.5–8.6 s |
| `triage_selection_serves_...` | 4.2–4.6 s | 63.0 s | 7.6–9.8 s |

All 7 tests the verify run failed, side by side in one process over that table:

| | `170db98ecf` | `c79c034ac2` | Now |
|---|---|---|---|
| four rounds, alternating | 4.1–4.5 s | 56.4–58.6 s | 6.5–7.2 s |
| three rounds of the final tree | not run | not run | 7.8–8.5 s |
| an earlier four rounds | none failed | 2, 6 and 7 tests failed in three of them | none failed |

One earlier run of the changed tree took 41 s and passed. It was not explained
and did not recur. What is left above the branch point was not profiled; the
direction checks still run a Git process for each question.

No test was given a process or HOME of its own for this: none needs it now. The
new tests that end real trees or count the process's reads do run in their own.

### The regression test and the mutations

`an_arm_and_its_close_read_the_process_table_no_more_for_more_questions` arms and
closes two real repositories, the second asking more than twice the questions.
It bounds the full reads of each by 4, one attempt's. It counts, never times. It
passed 30 of 30 repeated runs.

Each mutation compiled, was applied alone, and was restored:

| Mutation | Failing test |
|---|---|
| each question is an ordinary attempt again | `an_arm_and_its_close_read_the_process_table_no_more_for_more_questions` |
| a question is always admitted on the full table; always ends on full reads | the same test, for each |
| any child is taken for another's | `a_descendant_a_question_leaves_is_ended_with_it`, `a_question_that_may_have_left_something_is_not_over` |
| ignore a zombie child, a member of the question's group, a recorded descendant, or a doubted orphan | `a_question_that_may_have_left_something_is_not_over`, for each |
| take a birth in the leader's own tick for older | the same test, `a_descendant_a_question_leaves_is_ended_with_it` |
| forget the children before the spawn, births, the engine's orphans, or another attempt's children; leave the group open | `a_question_that_left_nothing_is_over_without_a_full_read`, for each |
| end a driver's attempt as a question | `an_attempt_whose_end_cannot_be_proven_parks` |
| take a running leader for exited | `a_killed_git_retains_its_signal` |
| ignore a refused means; read no birth | `a_question_is_admitted_on_the_engines_children_or_the_full_table` |
| a tick never reads for questions, always reads, or reads for a zombie or the engine's own group | `a_tick_reads_the_table_for_a_questions_descendant_alone`, for each |
| a process older than some question's leader is known to a tick | `a_tick_reads_the_table_for_a_descendant_older_than_another_questions_leader` |
| a question's leader is a change beside a driver | `a_questions_leader_is_no_change_beside_a_driver` |
| keep the walk from before the questions | `a_driver_admitted_beside_questions_alone_starts_with_no_walk` |
| the engine's stop spares questions | `a_stop_ends_a_running_question` |
| do not check a listed child's parent; skip a child or thread that went; read the first thread first, or alone | `the_engines_children_are_read_whole_or_not_at_all`, for each |

### Gates observed

- `brokkr-protocol` `process::`: 180 passed, 1 ignored. Older tests of real trees
  fail at times: over 155 repeated runs, 4 runs failed one each, and over 80
  runs of `c79c034ac2`, 2 did. None of the new tests failed.
- `brokkr-hands` `hands::git`: 303 passed. `brokkr-runtime`
  `engine::direction_tests engine::arm_refusal_tests`: 19 passed.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings` and `bash quality/ratchet.sh
  files`: clean.
- `quality/public-api/brokkr-protocol.txt` gained `Launched::question` by hand:
  `cargo public-api` is not installed here.

Pending: the full workspace suite, which the verify seat runs next, exact
coverage, `jscpd`, macOS, and `quality/ratchet.sh api`.

## Round 12: a deadline for every engine Git read

Commission `1088-landing-r12`. The work took three implement visits. What the
first two observed is credited to them. Everything else was run in the third
visit, in the seat box, on Git 2.53.0.

### The defect, confirmed

Plain Git in a fresh repository, each command under `timeout 3`:

| Stalled file | Question | Result |
|---|---|---|
| included configuration is a FIFO | `rev-parse --git-dir`, `rev-parse --git-common-dir`, `config user.name` | none returned (exit 124) |
| `objects/info/alternates` is a FIFO | `rev-parse --git-dir`, `rev-parse --git-common-dir` | returned (exit 0) |
| the same | `rev-parse HEAD^{tree}` | did not return (exit 124) |

This agrees with the commission for 2.53.0. Its account of 2.56.1, where every
`rev-parse` opens the alternates, was not checked here: that Git is not in the
box. The unbounded code was wider than the commission's list. `pins.rs`,
`private_common/git.rs`, `heads/tree.rs`, `keep_refs.rs`, `places/ignored.rs`,
`worktree/git.rs` and `phase_guard.rs` had it too.

### Every engine Git read and its answer

The sites were found by searching all non-test Rust under `crates/` for
`.output()`, `.status()`, `.spawn()`, `spawned::*` and every builder of a Git
command. The number in brackets is the commission's line.

| Site | What it asks | Answer |
|---|---|---|
| `hands/git/ask.rs` `launch_question` | the direction questions | bounded before this round, now by the shared runner |
| `hands/git.rs` `git_dirs_for` | the two Git directories | bounded; the second is asked only after the first is answered |
| `hands/git.rs` `git_identity_for` | `user.name`, `user.email` | bounded |
| `hands/git.rs` `toplevel` (642) | `--is-inside-work-tree`, `--show-toplevel` | bounded |
| `hands/git/pins.rs` `discovery_answer` | discovery in `resolve`, `resolve_bare` | bounded; alternates checked first |
| `hands/private_common/git.rs` `run_git_with_env`, `git_with_stdin` | staging and promotion of the private store | bounded |
| `engine/worktree.rs` `preflight_pinned_tree` (273) | `ls-files --stage` | bounded |
| `engine/worktree.rs` `read_tree_with_pinned` (367) | `status` | bounded |
| `engine/worktree.rs` `git_head_pinned_trust`, `git_candidate_pinned`, `rev_parse_scoped`, `rev_parse_bounded` (541, whose helper is gone) | `rev-parse` | bounded |
| `engine/worktree.rs` `rev_parse_output_full` (609), `pinned_output` (736) | the presence and missing-candidate probes | bounded |
| `snapshot.rs` `head_in_snapshot` (265), `git_output` (806), `git_stdout_with_stdin` | every step of the snapshot | bounded; an unanswered `HEAD` is no longer an unborn one |
| `anchor.rs` `ask_git` (126, 187) | every anchor and verify question | bounded; also `keep_refs.rs` `git_under` |
| `engine/gate_read.rs` `observe_git_diff` (302), `observe_worktree` (332), `read_bounded_patch`; `gate_read/objects.rs` | the diff, the listings, `check-ignore`, patches and objects | bounded; one latch for each observation |
| `engine/heads/tree.rs` `stdout` | the tracked tree | bounded |
| `engine/phase_guard.rs` `docs_class` | the delivery classes | bounded |
| `places/ignored.rs`, `worktree/git.rs` `run_git` | ignored bundles, the base commit | bounded |
| `brokkr-drivers` `dsh_launch.rs` `git_context`, `probe/observe.rs` | `git_facts` | bounded through it; a stall refuses the launch |
| `brokkr-cli` `ledger.rs`, `folder/tracked.rs`, `verbs/backup/git.rs` | the operator's own verbs | **not bounded, not engine reads.** Their pins are bounded, but a FIFO met later holds the command until the operator ends it. No run waits on them. Follow-up. |
| `brokkr-cli` `recipes.rs` `clone` | `git clone` of the source an operator names | not bounded: it reads that source, and no run waits on it |
| `brokkr-cli` `doctor.rs` | `git --version` | reads no repository |

`snapshot.rs` also opens the index itself. A probe with a FIFO index was refused
before that open, by the bounded `ls-files` of the preflight, after one wait.

### What changed in meaning

- `git_facts`, `git_dirs_for`, `drifted` and the identity read return a refusal
  where Git gave no answer. They used to answer that no repository stood there.
- A gate whose `HEAD` cannot be read refuses the arm, or settles the close with
  the cause. An arm and a close that both failed to read it used to agree.
- A partly written batch is refused (`InputRefused`). The third visit found that
  no test caught the loss of this rule, with 398 tests passing under the
  mutation, and added `git/tests/bounded.rs`.
- Two questions that ended together each doubted the same orphan, and both
  refused a healthy answer. The second visit found this through four failing
  `brokkr-runtime` tests and fixed it in `process/attempts.rs`. It was a fault
  of the product, not of the tests.

### The boxed FIFO test

`boxed_seat_included_fifo_build_failure_closes_at_the_include` hung because the
box server is a process of its own, which no test deadline reaches. The harness
now makes the FIFO after the server's start, and a writer that ends with the
seat's tree answers each open with a malformed section. The build is therefore
refused at once, with the same assertions as before. The engine's own reads
have the test deadline. There is no new production setting.

### Mutations

Each compiled, was applied alone to a copy of the tree and was restored. "Hangs"
means the test had not ended 90 s after a mutation that removed the bound, and
was killed. The tests' own deadline is 3 or 10 s.

| Mutation | Caught by |
|---|---|
| `git_answer` answers none for any cause | `an_included_fifo_leaves_the_git_directories_and_identity_unanswered`, `an_included_fifo_refuses_every_pin_after_one_wait`, `an_unanswered_recheck_of_a_sealed_reach_is_not_a_clean_one` |
| `git_dirs_for` asks again after a stall | the first and third of those |
| the alternates check passes everything | `a_fifo_for_alternates_refuses_before_git_is_asked`, `a_fifo_for_alternates_refuses_a_linked_worktree_before_git_is_asked` |
| it looks in the Git directory, not the common one | the second of those |
| a deadline ends the leader alone | `a_stalled_question_leaves_no_process_behind` |
| a store step runs unbounded | `a_stalled_git_step_is_named_with_its_deadline` hangs |
| a partial batch is an answer; a failed Git loses its complaint to it | `an_answer_to_a_batch_not_read_whole_is_no_answer`, for each |
| an unfinished write is a whole one | `a_batch_still_unwritten_at_the_drain_is_refused` |
| the `io::Error` loses its cause, or its kind | `an_unanswered_cause_survives_as_an_io_error`, for each |
| a question keeps a doubt that was proved gone; a driver loses one | `a_question_outlives_a_doubt_it_proved_gone_and_a_driver_does_not`, for each |
| a dsh launch goes on without the facts | `a_stalled_repository_gives_a_dsh_launch_no_git_context` |
| the arm reads an unanswered `HEAD` as none | `a_head_the_arm_cannot_read_refuses_the_arm` |
| the close does | `a_head_the_close_cannot_read_settles_with_the_unanswered_cause` |
| the arm reads the host beside an unread private tree | `an_arm_that_cannot_read_the_private_tree_does_not_wait_on_the_host` |
| the tree reader is unbounded | `a_tree_the_arm_cannot_read_is_waited_on_once` hangs |
| the class reader is unbounded | `a_stalled_repository_declares_no_docs_class_after_one_wait` hangs |
| a pin asks on past an unanswered question | the same test, `an_included_config_a_seat_made_a_fifo_is_waited_on_once` |
| a carry reads the head of an unread tree | `a_stalled_repository_is_read_once_for_a_carry` |
| the door skips an unanswered box | `a_held_reach_git_gives_no_answer_of_refuses_the_door_after_one_wait` |
| evidence loses the question's words | `an_unanswered_git_question_keeps_its_own_words` |
| an unanswered candidate, unpinned or pinned, is probed as missing | `a_stalled_branch_leaves_the_head_and_candidate_unread_after_one_wait`, for each |
| a stalled listing is called refused | `a_stall_past_the_pin_leaves_the_tree_unrun` |
| the status runs unbounded | the same test hangs |
| an unanswered pin is called refused | `an_included_fifo_leaves_every_unpinned_read_unanswered` |
| the gate-read latch never sets | the three `a_stalled_..._is_waited_on_once_by_each_observation` |
| a gate-read question is unbounded | two of those had not ended at 90 s |
| an anchor reads an unanswered question as no ref; asks unbounded | `a_stalled_repository_refuses_the_anchor_after_one_wait`; it hangs |
| a batch question is asked without the runner | `a_stalled_repository_refuses_every_keep_ref_question_after_one_wait` |
| an unanswered snapshot `HEAD` is unborn; a step is unbounded | `a_stalled_repository_refuses_the_snapshot_at_the_step_that_waited`; it hangs |
| the ignore question is unbounded | `a_stalled_bundle_repository_refuses_the_ignore_question_after_one_wait` hangs |
| the base commit is asked unbounded; an unanswered one is none | `a_stalled_repository_gives_no_base_commit_and_is_waited_on_once` hangs; it fails |

`a_fifo_for_alternates_refuses_every_unpinned_read_unasked` was not mutated on
its own: the check it reads through is the one mutated in the third row.

No test runs a bounded question inside a driver whose reaper is serving. That
such a child keeps its status rests on `Spawned`, which has its own tests.

### The landing commits

- `2310d46eee`: read with `--remerge-diff`. One fault. The merge took
  `parse_agent` past its complexity allowance of 28, because it kept both sides'
  additions. `agent::declared` now reads the security flag too, and behaviour is
  the same. `quality/ratchet.sh crap`, which measures it, needs the coverage
  run. The two removed test items, an opencode session test and `to_outlast`,
  are gone from `main` too.
- `2480e9c636` and `ccea953aef`: each changed expectation corrected the test.
  Git prints a tab after the scope. A linked `commondir` is refused at build by
  decision 0168 ruling 3. The clean control runs a work seat, which reads no
  gate `HEAD`. The arm asks its data pair of the checkout and of the external
  module, which makes four. The control asks for the effective hooks directory,
  because the key it asked for is unset. The boxed body writes its result where
  the exec driver's contract says. A changed link is expected at the link. The
  rest show the box a repository its script fetches from, stop the Git monitor
  a test started, or drop a variable the case says is unset.
- `66104ccf11`: the design's list of proposed decisions ran `0164–0168`, which
  after the renumbering took in `main`'s 0165 and 0166. It names the three now.
- `8d2c193cd7`: no fault found.

### Observed by the operator's assistant on the host

At `a1033a801e`, unboxed, as that commit records. None of it was repeated here.

- `engine direction_tests::boxed`, including the included FIFO case, passed on
  Git 2.53.0 and 2.56.1. The alternates FIFO case passed on both.
- The process census passed on Git 2.56.1.
- In the three library suites every failure passed when run alone, except three
  tests that need `git-lfs`, one that needs a user namespace and one that the
  host's snapd mount refuses.

### Gates observed in the seat box

**The boxed direction tests skip here and report `ok`. That is not evidence, and
no boxed result is claimed from this visit.** They are counted in the totals
below.

- `brokkr-protocol` `process::`: 189 passed, 1 ignored.
- `brokkr-hands` `hands::git`: 308 passed, 1 failed. `hands::namespace
  hands::container::tests hands::tests hands::private_common`: 412 passed,
  1 failed. The two are `file_deadlines_identify_the_listing_and_stop_at_first_failure`
  and `git_build_deadline_checks_stop_at_own_file_and_include_fifo`. Each gives
  a question that must first answer 500 ms or 150 ms, and that question ran out
  of time beside the rest of the suite. Each passed 3 of 3 alone. Both limits
  predate this round and were left as they are, so they can fail again under
  load. The three tests of `git/tests/bounded.rs` came later and passed 3 of 3.
- `an_arm_and_its_close_read_the_process_table_no_more_for_more_questions`
  passed, unchanged.
- `brokkr-runtime` `direction_tests engine::arm_refusal_tests engine::worktree
  snapshot engine::gate_read` and the new tests elsewhere: 224 passed.
- `brokkr-drivers` `dsh`: 335 passed.
- `brokkr-cli` `it`, for dsh, drivers, hands and the container boundary: 119
  passed, 2 failed.
  `a_pass_hands_its_run_to_a_driver_of_its_own_that_completes_it` passed alone.
  `the_shipped_hands_less_codex_seats_read_measured_where_u0b_measured_them`
  fails each time. This box gives the worktree a private common directory, so
  compiling any bundle of the checkout is refused. The engine built from
  `ccea953aef` refuses it with the same words. Three document tests fail in the
  checkout for this reason too.
- The same crate's `doc_truth decisions_index doc_samples init_doctor`, on an
  export of the final tree into a repository of its own: 122 passed. That
  includes the four tests above that fail in the checkout.
- `library compile` of `recipes/self` and `recipes/verify`: exit 0, from an
  export of the tree, for the same reason.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings` and `bash quality/ratchet.sh
  files`: clean on the final tree.
- `cargo check --tests` for `aarch64-apple-darwin` of the protocol, hands,
  drivers, runtime and CLI crates finished, with a stub in place of the C
  compiler. Nothing was linked or run for macOS.

### After the first verify

Verify ran at `da9ff47d4e` and its suite was red. Two more implement visits and
the operator's assistant changed the product and the tests for it (`e22de7d77b`,
`015125a1c0`, `4a4b4ddde2`), and a last visit reviewed that work, closed one gap
and wrote this section. The sections above describe `da9ff47d4e`. Where they say
that a bundle of this checkout cannot be compiled in the box, that has changed.

**The cause.** The box gives a linked worktree a private common directory, so
its `commondir` names the store. The pins read that as a primary repository with
a `commondir` file and refused it, and with it every bundle compiled from the
checkout. The engine at `ccea953aef` did the same, so this is a fault of the
landed work and not of the deadline. Those visits also found that a question
could end or reap its asker's own children and take its stop signals. The design's
round 12 list describes all of this.

**A gap closed by the last visit.** A signal between the making of the session's
tree and its registration left the tree to the next start's reaper. So could one
just before the making, because its end let go before the exit.
`Termination::session` replaces `Session::remove_on_termination` and closes both.

Mutations, each compiled, applied alone and restored. All were run in the last
visit:

| Mutation | Caught by |
|---|---|
| a question takes every stop signal not ignored; a driver takes only the unanswered ones | `a_question_leaves_a_stop_signal_to_the_process_that_answers_it`, for each |
| a zombie is reaped whatever its mark | `a_question_leaves_the_status_of_a_driver_that_ran_before_it`, `a_question_leaves_a_driver_that_started_beside_it` |
| an orphan is attributed whatever its mark | the second of those |
| the leader lowers no limit | `a_descendant_a_question_leaves_is_ended_with_it` |
| a child's session is not read | `an_attempt_leaves_a_child_in_the_asking_processs_own_session` |
| a question holds `FORKING` alone; a driver does not take it | `questions_fork_beside_each_other_and_a_driver_beside_none`, for each |
| the two directories' identities are not compared; a mount is never recognized | `an_admin_directory_a_mount_shows_in_the_named_store_is_a_linked_worktrees`, for each |
| the canonical path is not compared | `a_symlink_to_the_admin_directory_does_not_make_the_named_store_common` |
| a session is made without holding the end off; the end lets go before the exit | `a_signal_as_a_session_is_made_leaves_no_tree`, for each |
| the server exits without the question's end | `a_server_whose_placement_git_stalls_ends_at_the_signal` ("Git still reads it") |
| the server observes its signals only after its placement's questions | `a_killed_servers_tree_is_reaped_at_the_next_start_and_a_live_ones_kept` |

Observed in the last visit, in the seat box, whose `commondir` names a private
store as verify's does:

- `brokkr-runtime`, the modules verify named (`engine::verdict` word and stop
  tests, `bundle` tier, model policy, entry and confine tests, the resume test
  and `launch`'s): 202 passed, none failed.
- `brokkr-protocol` `process::tests::asking` and `attempts::tests::questions`:
  15 passed. `brokkr-hands` `mounted_admin` and the session signal test: 3
  passed. `brokkr-cli` `it`: the two server tests above, the three `a_run_state`
  tests and the run state opener's table passed.
- `brokkr-hands` `git::tests::stalled`: 6 passed, and
  `an_arm_and_its_close_read_the_process_table_no_more_for_more_questions`
  passed. `brokkr-runtime` `direction_tests::stalled`: 5 passed.
- `brokkr-cli` `it`, `decisions_index`, `doc_truth` and `doc_samples`: 91
  passed, in the checkout itself.
- `library compile` of `recipes/self` and `recipes/verify`: exit 0, in the
  checkout itself.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings` and `bash quality/ratchet.sh
  files`: clean. `cargo check --tests` for `aarch64-apple-darwin` of the
  protocol, hands, drivers, runtime and CLI crates finished, with a stub for the
  C compiler. Nothing was linked or run for macOS.

Observed by the operator's assistant on the host, as the three commits record,
and not repeated: the 172 tests verify saw failing passed inside a real hands
box; the parallel mix around `store_ports_cli` passed 3 of 3; the
`brokkr-protocol` and `brokkr-drivers` library suites passed; `brokkr-hands` had
1063 passed and 4 failed, three of which need `git-lfs` and one of which meets a
snapd mount.

Not observed: a box's mount itself in a unit test, which plants the identities
instead; the mark for an engine that holds `CAP_SYS_RESOURCE`; how much time the
parallel fork saves, which only its own test shows to happen.

### After the review

The review of `ca1e533f60` left one medium residual and eight smaller ones. One
more implement visit answered them all. It ran on a host whose load average
moved between 13 and 500.

**The medium one.** An arm whose tracked tree Git gave no answer for still
succeeded, and the close then said only that both trees were unreadable. The arm
now refuses with the cause, the close settles with it, and an admission whose
second read of the private tree goes unanswered settles the attempt and releases
its lease before a driver starts.

| Finding | Answer |
|---|---|
| a refused repository gives `queue add` no base commit (low) | `worktree/git.rs` keeps the pins' refusal; only a Git that could not start still gives none |
| a cause lost by a ship, a verification candidate and a delta `gate_read` (low) | each refuses or parks with the cause; design, round 12 |
| the same of `phase/entered`'s head (low) | unchanged. `phase-entered-head.v1` says an unreadable head is left out, and the arm that follows refuses with the cause |
| a dispatcher's question reaps the dispatcher's own driver (low) | `attempts.rs` records what an attempt runs. The fault was in a question admitted on the full table, on Linux where a means is refused or the children do not read whole, and on macOS always |
| the `commondir` `x/y` case (low) | the measurement spec and task 6.4 now ask for the refusal at build, and the boxed test is two, each named for its case |
| `verify` of a refused bare repository (info) | it refuses with the pins' cause, not "no anchor" |
| a refused writing thread panics (info) | the batch is refused with the host's error |
| the ledger's plain reads (info) | bounded, as the design's round 12 list says. The table above, which calls them unbounded, describes `da9ff47d4e` |
| untested identity refusals (info) | tested, for a seat tree, both namespace calls and a container call |

A store that stalls whole is met by admission's own staging before the tree is
read again. That attempt is refused as an admission, and the close of its span
then waits once more, as a separate observation.

Two tests named in the first table of mutations asserted the old arm and were
rewritten: `a_tree_the_arm_cannot_read_is_waited_on_once` is now
`a_tree_the_arm_cannot_read_refuses_the_arm`, and
`an_arm_that_cannot_read_the_private_tree_does_not_wait_on_the_host` is now
`an_arm_that_cannot_read_the_private_tree_refuses_after_one_wait`.

Mutations, each compiled, applied alone and restored:

| Mutation | Caught by |
|---|---|
| a refused tree reads as none | `a_tree_the_arm_cannot_read_refuses_the_arm`, `a_tree_the_close_cannot_read_settles_with_the_unanswered_cause`, `an_arm_that_cannot_read_the_private_tree_refuses_after_one_wait`, `an_admission_that_cannot_read_the_private_tree_settles_the_attempt` |
| the close alone does that | the second of those |
| the arm reads the host before it refuses | the third |
| admission takes the refusal for an admission; it keeps the spans and asks again | the fourth, for each |
| a ship's refusal is dropped; it overrides a rule's own park; a row the facts missed keeps "no rule matched" | `an_unanswered_git_parks_the_decision_with_its_cause`, for each |
| an unanswered candidate status is unclean; an unanswered candidate is an unreadable tree | the same test, for each; the second also fails two of `worktree::tests::stalled` |
| the delta's head, or its status, loses the cause | `a_delta_over_a_stalled_worktree_is_refused_as_unread`, for each |
| a refused repository has no base commit | `a_refused_repository_gives_no_base_commit` |
| a refused bare repository is no repository | `a_refused_bare_repository_is_not_called_unanchored` |
| the reap is not told what is being admitted; a question is known by its admission in the reap, or as an orphan is attributed | `a_question_admitted_on_the_table_leaves_a_drivers_status`, for each |
| the ledger asks on past a refusal; it calls an unread commit absent | `a_ledger_over_a_stalled_repository_waits_once_and_says_so`, for each |
| the refused thread's error is dropped | `a_batch_no_thread_can_write_is_refused` |
| either namespace call, or a container call, takes an unanswered identity for none | `a_call_without_an_answered_identity_is_refused_with_the_cause`, for each |
| a seat tree does | `an_unanswered_identity_refuses_the_seat_tree` |

Observed in this visit, in the seat box, on Git 2.53.0. **The boxed direction
tests skip here and report `ok`, the two renamed ones among them. That is not
evidence, and no boxed result is claimed.**

- `brokkr-hands`: `hands::git` without its sweep and census, 290 passed in
  1161 s; the sweep, the census and the call and CPU tests, 51 passed. The rest
  of the named modules (`namespace`, `tests`, `container`, `private_common`,
  `session`, `sealed`, `snapshot`): 544 passed and 1 failed,
  `a_launch_starts_within_the_startup_or_never_runs_and_is_settled`. It gives a
  child 200 ms to start, and it passed 3 of 3 alone. The build of `ca1e533f60`
  passed the same test 3 of 3 alone, and failed a different one in the same
  run. The two builds took the same time over 16 of the `hands::git` tests.
- `an_arm_and_its_close_read_the_process_table_no_more_for_more_questions`
  passed, unchanged, in the first of those runs.
- `brokkr-protocol` `process::`: 195 passed, 1 ignored. An earlier run, at a load
  near 500, failed
  `a_real_tree_s_peak_memory_counts_what_its_child_touched`, which samples a
  live tree on a tick; it then passed 3 of 3 alone.
- `brokkr-runtime`, the modules this visit touched and those beside them: 1005
  passed, 1 ignored. The whole library suite was not run.
- `brokkr-cli` `ledger`: 23 passed. Its `it` binary, for hands, ledger, queue
  and stats: 119 passed, 1 ignored; for the document, decision and layering
  tests: 135 passed. `brokkr-drivers` `dsh`: 335 passed.
- `library compile` of `recipes/self` and `recipes/verify`: exit 0.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings` and `bash quality/ratchet.sh
  files`: clean. `cargo check --tests` for `aarch64-apple-darwin` of the
  protocol, hands, drivers, runtime and CLI crates finished, with a stub for the
  C compiler. Nothing was linked or run for macOS, so the change to what a
  question reaps there is reasoned and not observed.

### Round 13: the answer read against the review

Commission `1088-landing-r13` read `git diff ca1e533f60..f32e85c4e0` against the
nine findings. Eight were answered. `unanswered-cause-lost-refusal-cluster` was
answered in part: a delta `gate_read` looks at its worktree again once its span
is armed, and that look still called a Git that gave no answer a dirty worktree.
It was refused either way. `ActiveGateRead` now keeps the cause, and the check of
the armed span refuses with it. `covered.dirty` stays fail-closed.

An arm asks about the same files first, so a file a seat left before it refuses
the arm: a FIFO `.gitignore`, in the worktree or in a submodule, was tried and
did. What the look can meet is a Git that stops answering after the arm.

`a_delta_over_a_stalled_worktree_is_refused_as_unread` now covers that look. It
failed on `f32e85c4e0`'s code with "worktree is now dirty or unreadable", and
fails if an unanswered look is not recorded as dirty.

Observed in the seat box, on Git 2.53.0:

- At `f32e85c4e0`, the tests that hold the nine findings and the two modules of
  stalled reads and questions beside them: `brokkr-runtime` 13, `brokkr-protocol`
  16, `brokkr-hands` 4, `brokkr-cli` `ledger` 17, and the opener census, all
  passed. `a_symlinked_commondir_refuses_the_box_at_build` is one of the four and
  only skips here, so it is no evidence.
- With the change: `brokkr-runtime` `gate_read`, `engine::heads`,
  `engine::sequence`, `engine::verdict` and `engine::dispatch`, 263 passed.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
  --all-features --locked --offline -- -D warnings` and `bash quality/ratchet.sh
  files`: clean.

An approval gate still names an unanswered candidate `dirty-worktree`, and
refuses it. Its codes are a closed, journaled set (`ApprovalGateProblemCode`) and
the review did not name it, so another code is left as a follow-up.

### Pending

- The full workspace suite, which the verify seat runs next, exact coverage,
  `jscpd`, `quality/ratchet.sh crap` and the API snapshots. The snapshots were
  edited by hand, because `cargo public-api` is not installed here.
- The boxed tests on the host, on Git 2.53.0 and 2.56.1, at the final commit.
- macOS CI.
