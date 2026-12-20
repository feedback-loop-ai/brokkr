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
| ExternalMods unchanged | Ok(()) | no write, Ok(()) | pending |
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

## CI

Task 11.8 owns acceptance. Record revision, job or command, host, Git
version, run ID and observed outcome for each run. No run IDs yet.

| Host | Check | Result |
| --- | --- | --- |
| Linux and macOS | Workspace gates and timed sweep on each host | pending |
| Linux | Hands and runtime in-box checks and removal controls | pending |
| Linux | Census on each revision | pending |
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

Task 10.1's 390 individual dispositions and task 10.2's guard checks
are pending. The 100% exact gate requires external validation.

## The in-box `ENOENT`

Proposal D18 reports unexpected missing paths in
`a_box_cannot_rename_direction_parent_chains` on run 50321555167
(`15f516cb3e`) and a subsequent pass at `d089a694b3`. Cause unexplained.
Runner and reproduction pending. Verify existence and kind before each
probe, or absence and the nearest existing parent for first creation.
Record mount entries for the path on any discrepancy.
