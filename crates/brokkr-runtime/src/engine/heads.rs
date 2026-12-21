//! The engine's reads of the repository's HEAD behind one seam, and the
//! observation a checked span's stable-head check accepted (decision
//! 0109 ruling 7, fix rounds 0109a1r2 and r3).
//!
//! A checked span compares HEAD at its start and end, then compares
//! tracked tree content if the same HEAD read at both ends. The accepted
//! head is kept as the span's [`Observed`] head, and the `covered` stamp
//! reads it. A protected effect journals its observation as its result's
//! `checked_head`, durable before the success is, and decide's covered
//! check and its `reviewed_heads` read that record from the fold, never
//! process memory, so a resumed engine decides on the head the check
//! compared, "equal by construction", with no HEAD read of its own. A
//! head that moves after the observation is the drift ship refuses.

use std::marker::PhantomData;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::EventType;
use brokkr_core::gate_moved_head::{self, MovedHead};
use brokkr_core::EventEnvelope;
use brokkr_hands::hands::{
    expected_checkout, CheckoutDiscovery, GitEnvironment, GitPinError, GitScope, NoRepository,
    SeatGitStore, SnapshotError,
};

use crate::container::ReadOnlyStart;

use super::dispatch::Dispatch;
use super::sequence::StepAt;
use super::worktree::{
    arm_checkout_pin_in, git_head_pinned_trust, git_head_scoped, missing_checkout, GitTrust,
    PinnedCheckout,
};
use super::{Engine, EngineError};
use crate::bundle::{ExecutableBody, SeatClass};

pub(crate) mod tree;

/// One read of the HEAD of a repository.
#[cfg(test)]
type ReadHead = dyn Fn(&Path) -> Option<String> + Send + Sync;

/// Where the engine reads HEAD: git under its bundle's [`GitTrust`], or a
/// planned sequence in a test (decision 0071 ruling 2).
pub(super) enum HeadReads {
    Git {
        trust: GitTrust,
    },
    #[cfg(test)]
    Scripted(Box<ReadHead>),
}

#[cfg(test)]
impl Default for HeadReads {
    fn default() -> HeadReads {
        HeadReads::Git {
            trust: GitTrust::Ownership,
        }
    }
}

impl HeadReads {
    /// Choose Git ownership trust for `bundle` (decision 0071 ruling 5;
    /// decision 0162 ruling 4) so gate spans, delta dispatch checks, and `ship`
    /// drift checks agree on the exact checkout.
    pub(super) fn for_bundle(bundle: &crate::bundle::Bundle) -> HeadReads {
        HeadReads::Git {
            trust: GitTrust::for_bundle(bundle),
        }
    }

    /// The repository's HEAD at `repo`, as this seam reads it now.
    pub(super) fn read(&self, repo: &Path) -> Option<String> {
        match self {
            Self::Git { trust } => git_head_scoped(repo, *trust),
            #[cfg(test)]
            Self::Scripted(read) => read(repo),
        }
    }

    /// A seam that answers `plan` in order, one head per read, and then
    /// the last head for every later read: a head that moves at a chosen
    /// read with no sleep and no racing commit.
    #[cfg(test)]
    pub(super) fn scripted(plan: &[&str]) -> HeadReads {
        HeadReads::Scripted(Box::new(scripted_reads(
            plan.iter().map(|head| Some(head.to_string())).collect(),
            Arc::default(),
        )))
    }
}

#[cfg(test)]
type ReadTree = dyn Fn(&Path) -> Option<tree::Snapshot> + Send + Sync;

/// Where the engine reads the tracked tree for an armed span (0071 ruling 2).
pub(super) enum TreeReads {
    Git {
        trust: GitTrust,
        git: GitEnvironment,
    },
    #[cfg(test)]
    Scripted(Box<ReadTree>),
}

impl TreeReads {
    /// Choose Git ownership trust for `bundle` so gate-span tree reads agree
    /// with [`HeadReads`] (decision 0071 ruling 5; decision 0162 ruling 4).
    pub(super) fn for_bundle(bundle: &crate::bundle::Bundle) -> Self {
        Self::Git {
            trust: GitTrust::for_bundle(bundle),
            git: GitEnvironment::capture(),
        }
    }

    #[cfg(test)]
    pub(super) fn scripted(plan: Vec<Option<tree::Snapshot>>) -> Self {
        Self::counted(plan).0
    }

    #[cfg(test)]
    pub(super) fn counted(plan: Vec<Option<tree::Snapshot>>) -> (Self, Arc<Mutex<usize>>) {
        let next = Arc::default();
        (
            Self::Scripted(Box::new(scripted_reads(plan, Arc::clone(&next)))),
            next,
        )
    }
}

#[cfg(test)]
fn scripted_reads<T: Clone + Send + Sync + 'static>(
    plan: Vec<Option<T>>,
    next: Arc<Mutex<usize>>,
) -> impl Fn(&Path) -> Option<T> + Send + Sync {
    move |_| {
        let mut next = next.lock().unwrap();
        let reading = plan.get(*next).or(plan.last()).cloned().flatten();
        *next += 1;
        reading
    }
}

/// The end head the stable-head check of `effect_id`'s span compared
/// with its start and accepted; `None` where HEAD did not read at either
/// end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Observed {
    pub(super) effect_id: String,
    pub(super) head: Option<String>,
}

/// The engine's head spans (fix round 0109a1r3, H1). An effect's span and
/// a sequence gate step's span are armed apart, and two observations are
/// kept apart: the latest span's own accepted head, which stamps that
/// span's `covered`, and the effect's observation, which a protected
/// effect journals as its `checked_head`. A gate step sets both; a later
/// work step spends only the first, so a sequence's observation stays
/// its latest gate step's accepted head.
#[derive(Debug, Default)]
pub(super) struct Spans {
    /// Where the effect span stands.
    effect: SpanStart,
    /// Where the sequence gate step's span stands.
    step: SpanStart,
    /// The latest span's accepted end head.
    pub(super) observed: Option<Observed>,
    /// The effect's one observation source.
    pub(super) checked: Option<Observed>,
    /// Whether the effect is the protected phase's, whose results
    /// journal the effect's observation.
    pub(super) protected: bool,
    /// The checkout and `.git` entry identity captured when the effect span
    /// armed, kept after the span closes so the decision that follows reads
    /// through the same pin (every span, work spans and unboxed seats
    /// included).
    effect_pin: Option<SpanPin>,
    /// The checkout and `.git` entry identity captured when the current step
    /// span armed, so a step never overwrites the effect's own arm-time pin.
    step_pin: Option<SpanPin>,
}

/// The arm-time checkout pin of a span: pinned, explicitly unchecked where no
/// repository exists, or refused with its typed cause.
#[derive(Debug)]
enum SpanPin {
    Pinned(Box<PinnedCheckout>),
    Unchecked(NoRepository),
    Refused(RefusedArm),
}

/// One typed arm refusal kept for the one failing exit (design DD11).
#[derive(Debug)]
pub(super) struct RefusedArm {
    error: GitPinError,
}

impl RefusedArm {
    fn new(error: GitPinError) -> Self {
        Self { error }
    }

    pub(super) fn error(&self) -> &GitPinError {
        &self.error
    }

    pub(super) fn into_error(self) -> GitPinError {
        self.error
    }
}

/// A private zero-sized permit issued by [`Spans`] only after a successful
/// arm; neither `Copy` nor `Clone`, so it is consumed exactly once.
pub(super) struct ArmedSpan<T> {
    _role: PhantomData<fn() -> T>,
    _private: (),
}

impl<T> ArmedSpan<T> {
    fn new() -> Self {
        Self {
            _role: PhantomData,
            _private: (),
        }
    }

    /// Consume the one-time permit at its body launch.
    pub(super) fn consume(self) {}
}

/// A borrowed view of the active span's arm-time checkout pin.
#[derive(Debug, Clone, Copy)]
pub(in crate::engine) enum SpanPinRef<'a> {
    Unchecked(NoRepository),
    Pinned(&'a PinnedCheckout),
    Refused,
}

/// Which span a head check closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Span {
    Effect,
    Step,
}

#[derive(Debug)]
struct GateStart {
    head: Option<String>,
    tree: Option<tree::Snapshot>,
    /// The host repository's own reading, kept apart while a boxed
    /// attempt's private store is staged: `head` and `tree` then read the
    /// private store, which an unboxed seat beside it (a dialect step, an
    /// unboxed gate step or member) never writes, since it runs against
    /// the host `.git`.
    host: Option<HostReading>,
}

/// The host repository's `HEAD` and tracked tree at a span's start.
#[derive(Debug)]
struct HostReading {
    head: Option<String>,
    tree: Option<tree::Snapshot>,
}

/// An armed span retains gate head/tracked-tree readings and (under
/// `boundary: container`) the full-tree read-only workspace snapshot
/// independently, so a read-only `class: work` seat is guarded against tree
/// mutations without recording a gate `checked_head` observation.
#[derive(Debug, Default)]
struct SpanStart {
    gate: Option<GateStart>,
    container_ro: Option<Result<ReadOnlyStart, SnapshotError>>,
}

impl Spans {
    /// Abandon every armed span: an attempt that left through an `Err`
    /// appends no terminal event, so no start outlives it.
    pub(super) fn abandon(&mut self) {
        self.effect = SpanStart::default();
        self.step = SpanStart::default();
        self.effect_pin = None;
        self.step_pin = None;
    }

    /// Abandon only the current sequence step span (e.g., when a dialect step
    /// ends before running its body).
    pub(super) fn abandon_step(&mut self) {
        self.step = SpanStart::default();
        self.step_pin = None;
    }

    /// The pin of the span currently in force: the active step's while a
    /// step slot is present, otherwise the effect's (kept after it closes).
    fn active_pin(&self) -> Option<&SpanPin> {
        match &self.step_pin {
            Some(pin) => Some(pin),
            None => self.effect_pin.as_ref(),
        }
    }

    /// True when the effect-level gate span is currently armed.
    pub(super) fn is_effect_armed(&self) -> bool {
        self.effect.gate.is_some()
    }

    /// Start HEAD observed when `span` was armed, or `None` when `span` is
    /// currently unarmed.
    pub(super) fn start_head(&self, span: Span) -> Option<Option<&str>> {
        let start = match span {
            Span::Effect => &self.effect,
            Span::Step => &self.step,
        };
        start.gate.as_ref().map(|gate| gate.head.as_deref())
    }
}

/// `observed`'s head, when it is `effect_id`'s and HEAD read.
fn head_of<'a>(observed: Option<&'a Observed>, effect_id: &str) -> Option<&'a str> {
    observed
        .filter(|observed| observed.effect_id == effect_id)
        .and_then(|observed| observed.head.as_deref())
}

/// The defect between a span's `start` head and `tree` and its `end` head,
/// reading the end tree by `end_tree` only once the heads agree.
fn reading_defect(
    start: Option<String>,
    end: &Option<String>,
    tree: Option<tree::Snapshot>,
    end_tree: impl FnOnce(&str) -> Option<tree::Snapshot>,
) -> Option<String> {
    if start != *end {
        Some(gate_moved_head::encode(&MovedHead {
            head_at_start: start,
            head_at_end: end.clone(),
        }))
    } else if let Some(oid) = end.as_deref() {
        tree::defect(tree, end_tree(oid))
    } else {
        None
    }
}

pub(super) fn arm_refused_evidence(error: &GitPinError) -> serde_json::Value {
    use serde_json::json;
    let reason = pin_error_evidence(error.clone(), ObservationStage::Arm);
    if let Some(rest) = reason.strip_prefix("GATE-CHANGED-TREE ") {
        if let Ok(value) = serde_json::from_str(rest) {
            return value;
        }
    }
    match error {
        GitPinError::DirectionManifestTooLarge { path, .. }
        | GitPinError::DirectionEntryTooLarge { path, .. }
        | GitPinError::DirectionManifestBytesTooLarge { path, .. } => json!({
            "arm_refused": path.display().to_string(),
            "cause": {"refusal": 11}
        }),
        _ => json!({"unreadable": true}),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ObservationStage {
    Arm,
    Close,
}

pub(super) fn pin_error_evidence(error: GitPinError, stage: ObservationStage) -> String {
    use brokkr_hands::hands::{Decision0164Kind, RefusalKind};
    match stage {
        ObservationStage::Arm => match error {
            GitPinError::Arm(refusal) => tree::encode_arm_refused(&refusal),
            GitPinError::PrimaryCommonDir { path } => {
                tree::encode_arm_decision(&path, Decision0164Kind::PrimaryCommonDir.name())
            }
            GitPinError::WorktreeConfigEnabled { path } => {
                tree::encode_arm_decision(&path, Decision0164Kind::WorktreeConfigEnabled.name())
            }
            GitPinError::UnresolvableEntry { path, .. } => {
                tree::encode_arm_decision(&path, Decision0164Kind::UnresolvableEntry.name())
            }
            GitPinError::NonRegularIndex { path } => tree::encode_arm_precondition(&path),
            GitPinError::DirectionManifestTooLarge { path, .. }
            | GitPinError::DirectionEntryTooLarge { path, .. }
            | GitPinError::DirectionManifestBytesTooLarge { path, .. } => {
                tree::encode_arm_budget(&path)
            }
            GitPinError::Io { path, errno, .. } => tree::encode_arm_resolution(&path, errno),
            other => {
                debug_assert!(matches!(other.refusal_kind(), RefusalKind::Unnumbered));
                pin_error_evidence(other, ObservationStage::Close)
            }
        },
        ObservationStage::Close => match error {
            GitPinError::EntryChanged { path } => tree::encode_entry_changed(&path),
            GitPinError::DirectionChanged { path } => tree::encode_direction_changed(&path),
            GitPinError::NearerGit { path } => tree::encode_nearer_git(&path),
            GitPinError::DirectionManifestTooLarge { path, .. }
            | GitPinError::DirectionEntryTooLarge { path, .. }
            | GitPinError::DirectionManifestBytesTooLarge { path, .. } => {
                tree::encode_direction_manifest_too_large(&path)
            }
            GitPinError::CloseQuestion {
                repository,
                question,
                cause,
                diagnostic,
            } => tree::encode_close_question(
                repository.as_path(),
                question,
                &cause,
                diagnostic.as_deref(),
            ),
            GitPinError::NonRegularIndex { path } => tree::encode_non_regular_index(&path),
            GitPinError::Io { .. } => tree::encode_tree_unreadable(tree::Unreadable::End),
            other => match other.refusal_kind() {
                RefusalKind::Decision0164(_) | RefusalKind::Numbered(_) => {
                    pin_error_evidence(other, ObservationStage::Arm)
                }
                RefusalKind::Unnumbered => tree::encode_tree_unreadable(tree::Unreadable::End),
            },
        },
    }
}

impl Engine {
    /// Park a refused arm before the attempt's start is journaled.
    pub(super) fn park_refused_arm(&mut self, error: &GitPinError) -> Result<(), EngineError> {
        let evidence = arm_refused_evidence(error);
        let reason = brokkr_core::gate_moved_head::TREE_PREFIX;
        self.park_with_evidence(&brokkr_core::park::Park::ruled(reason), evidence)
    }

    /// Settle a refused arm after start, preserving the indeterminate reason.
    pub(super) fn settle_refused_arm(
        &mut self,
        effect_id: &str,
        attempt_id: Option<String>,
        error: &GitPinError,
    ) -> Result<(), EngineError> {
        let reason = pin_error_evidence(error.clone(), ObservationStage::Arm);
        self.append_gate_defect(effect_id, attempt_id, &reason)?;
        Ok(())
    }

    /// The staged private Git store the engine's head reads follow: none
    /// where no boxed attempt staged one, or where head reads are test
    /// scripts rather than real Git reads.
    fn read_private(&self) -> Option<&(GitScope, SeatGitStore)> {
        match self.heads {
            HeadReads::Git { .. } => self.private_git.as_ref(),
            #[cfg(test)]
            HeadReads::Scripted(_) => None,
        }
    }

    /// Read the host repository's HEAD through the active span's arm-time
    /// checkout pin, refusing when the span's arm was refused.
    pub(in crate::engine) fn host_head(&self) -> Option<String> {
        match &self.heads {
            HeadReads::Git { .. } => match self.span_pin() {
                SpanPinRef::Refused => None,
                SpanPinRef::Pinned(pinned) => match &self.trees {
                    TreeReads::Git { trust, .. } => {
                        git_head_pinned_trust(&self.repo, *trust, pinned)
                    }
                    #[cfg(test)]
                    TreeReads::Scripted(_) => None,
                },
                SpanPinRef::Unchecked(reason) => {
                    let _: NoRepository = reason;
                    self.heads.read(&self.repo)
                }
            },
            #[cfg(test)]
            HeadReads::Scripted(_) => self.heads.read(&self.repo),
        }
    }

    /// Read the active repository HEAD: when a boxed attempt holds a staged
    /// private Git store (and head reads are real Git reads, not test scripts),
    /// inspect the private store's HEAD so sequence gate checks observe
    /// in-attempt work commits and catch gate commits before promotion.
    fn current_head(&self) -> Option<String> {
        match self.read_private() {
            Some((_, store)) => store.read_head(),
            None => self.host_head(),
        }
    }

    /// The host repository's tracked tree, whatever store is staged.
    pub(in crate::engine) fn host_tree(&self) -> Option<tree::Snapshot> {
        match &self.trees {
            TreeReads::Git { trust, .. } => match self.span_pin() {
                SpanPinRef::Pinned(pinned) => tree::read_pinned(&self.repo, *trust, pinned),
                SpanPinRef::Refused => None,
                SpanPinRef::Unchecked(_) => tree::read(&self.repo, *trust),
            },
            #[cfg(test)]
            TreeReads::Scripted(read) => read(&self.repo),
        }
    }

    /// The host's own reading beside a staged private store, which an
    /// unboxed seat's moved host `HEAD` or changed host tree is checked
    /// against; none where no private store is staged, as the span's own
    /// reading is then the host's.
    fn read_host_beside_private(&self) -> Option<HostReading> {
        self.read_private()?;
        let head = self.host_head();
        let tree = head.as_ref().and_then(|_| self.host_tree());
        Some(HostReading { head, tree })
    }

    /// Read the active tracked tree snapshot: when a boxed attempt holds a
    /// staged private Git store (and tree reads are real Git reads, not test
    /// scripts), read against the private store's index and objects so files
    /// added and committed by earlier work steps are tracked by gate checks.
    fn current_tree(&self, head_oid: &str) -> Option<tree::Snapshot> {
        if let (TreeReads::Git { trust, git }, Some((scope, store))) =
            (&self.trees, &self.private_git)
        {
            let index_bytes = store.read_worktree_index()?;
            let objects_dir = store.verified_objects_dir()?;
            let ctx = tree::PrivateTreeContext {
                program: git.program().to_os_string(),
                git_dir: &scope.git_dir,
                common_dir: &scope.common_dir,
                work_tree: &scope.workspace,
                index_bytes: &index_bytes,
                objects_dir: &objects_dir,
                head_oid,
            };
            return tree::read_private(&ctx, *trust);
        }
        self.host_tree()
    }

    /// The arm-time checkout pin for the span about to start, armed for
    /// every span so a close-time reader can refuse a replaced `.git`; a
    /// repository entry that exists but cannot be pinned arms as refused so
    /// a later swap cannot close unchecked.
    fn arm_span_checkout(&self) -> SpanPin {
        match &self.trees {
            TreeReads::Git { trust, git } => match expected_checkout(&self.repo) {
                Err(error) => SpanPin::Refused(RefusedArm::new(error)),
                Ok(CheckoutDiscovery::NoRepository(reason)) => SpanPin::Unchecked(reason),
                Ok(CheckoutDiscovery::Found { .. }) => {
                    match arm_checkout_pin_in(&self.repo, *trust, git) {
                        Ok(Some(pinned)) => SpanPin::Pinned(Box::new(pinned)),
                        Ok(None) => SpanPin::Refused(RefusedArm::new(missing_checkout(&self.repo))),
                        Err(error) => SpanPin::Refused(RefusedArm::new(error)),
                    }
                }
            },
            #[cfg(test)]
            TreeReads::Scripted(_) => SpanPin::Unchecked(NoRepository::NoRepositoryInAncestors),
        }
    }

    /// The active span's arm-time checkout pin, for every close-time reader
    /// to route through.
    pub(in crate::engine) fn span_pin(&self) -> SpanPinRef<'_> {
        match self.spans.active_pin() {
            None => SpanPinRef::Unchecked(NoRepository::NoRepositoryInAncestors),
            Some(SpanPin::Pinned(pinned)) => SpanPinRef::Pinned(pinned.as_ref()),
            Some(SpanPin::Refused(_)) => SpanPinRef::Refused,
            Some(SpanPin::Unchecked(reason)) => {
                let _ = reason;
                SpanPinRef::Unchecked(*reason)
            }
        }
    }

    /// Run the DD6 close check at the first return from settled work to a
    /// host read: a refused pin settles one indeterminate event with its
    /// typed close evidence and returns false so no host read follows
    /// (design DD11).
    pub(super) fn check_close_before_host(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
    ) -> Result<bool, EngineError> {
        let error = match self.spans.active_pin() {
            Some(SpanPin::Pinned(pinned)) => pinned.verify_entry().err(),
            Some(SpanPin::Refused(arm)) => Some(arm.error().clone()),
            Some(SpanPin::Unchecked(_)) | None => None,
        };
        let Some(error) = error else {
            return Ok(true);
        };
        let reason = pin_error_evidence(error, ObservationStage::Close);
        self.append_gate_defect(effect_id, Some(attempt_id.to_string()), &reason)?;
        Ok(false)
    }

    /// The active span's arm-time checkout pin cloned for a panel span's
    /// open or close read (design DD11, DD6); none where no repository is
    /// pinned or the pin is not pinned.
    pub(super) fn active_checkout_pin(&self) -> Option<PinnedCheckout> {
        match self.spans.active_pin() {
            Some(SpanPin::Pinned(pinned)) => Some(pinned.as_ref().clone()),
            Some(SpanPin::Unchecked(_)) | Some(SpanPin::Refused(_)) | None => None,
        }
    }

    fn read_gate_start(&self) -> GateStart {
        let head = self.current_head();
        let tree = head.as_deref().and_then(|oid| self.current_tree(oid));
        let host = self.read_host_beside_private();
        GateStart { head, tree, host }
    }

    /// Re-read the armed effect span's start tree once admission has staged
    /// a private store, so both ends of the span read the private index.
    /// The span is armed before admission, from the host index, whose staged
    /// entries and assume-unchanged or skip-worktree flags the private index
    /// starts without; the end reads the private index, and the two would
    /// disagree on a tree no seat touched. The start head is kept: a private
    /// `HEAD` that differs from it is the end check's moved head. The host
    /// reading the span was armed with is kept too, as the host's own start
    /// reading, which an unboxed seat's moves are checked against.
    pub(super) fn restage_effect_tree(&mut self) {
        if self.private_git.is_none() {
            return;
        }
        // The gate is taken out while the private store is read, so it is
        // held once and put back whole, untouched where it read no head.
        let gate = self.spans.effect.gate.take();
        let Some(GateStart {
            head: Some(head),
            tree: armed,
            host,
        }) = gate
        else {
            self.spans.effect.gate = gate;
            return;
        };
        let tree = self.current_tree(&head);
        let staged = self.read_private().is_some();
        let host = host.or(staged.then_some(HostReading {
            head: Some(head.clone()),
            tree: armed,
        }));
        self.spans.effect.gate = Some(GateStart {
            head: Some(head),
            tree,
            host,
        });
    }

    /// Workspace-relative path of this run's Markdown ledger when the run-local
    /// state lives inside `workdir` (decision 0071 ruling 5; decision 0162 ruling 2).
    pub(crate) fn container_ro_ledger(&self, workdir: &Path) -> Option<PathBuf> {
        let run_local = self.run_local();
        let rel_state = run_local.strip_prefix(workdir).ok().or_else(|| {
            let resolved = std::fs::canonicalize(workdir).ok()?;
            run_local.strip_prefix(&resolved).ok()
        })?;
        Some(crate::places::ledger_path(rel_state, &self.run_id))
    }

    fn read_container_ro_start(&self) -> Result<ReadOnlyStart, SnapshotError> {
        let workdir = self.workdir();
        let excludes = self.container_ro_excludes(&workdir);
        let ledger = self.container_ro_ledger(&workdir);
        crate::container::snapshot_for_ro_guard(workdir, excludes, ledger)
    }

    /// Arm the container guard after the engine publishes its gate-read patch.
    pub(super) fn arm_effect_container_ro(&mut self) {
        self.spans.effect.container_ro = Some(self.read_container_ro_start());
    }

    /// Take a refused slot out for the one failing exit (design DD11).
    fn take_slot_refusal(slot: &mut Option<SpanPin>) -> Option<RefusedArm> {
        if matches!(slot, Some(SpanPin::Refused(_))) {
            return match slot.take() {
                Some(SpanPin::Refused(arm)) => Some(arm),
                _ => None,
            };
        }
        None
    }

    /// Begin an effect: every earlier observation is spent, the effect's
    /// slot is installed before any gate or container read, and a private
    /// permit is issued only for a successful arm.
    pub(super) fn begin_effect_span<'a>(
        &mut self,
        armed: bool,
        protected: bool,
        container_ro: bool,
    ) -> Result<ArmedSpan<Dispatch<'a>>, RefusedArm> {
        self.spans = Spans {
            effect_pin: Some(self.arm_span_checkout()),
            protected,
            ..Spans::default()
        };
        if let Some(refused) = Self::take_slot_refusal(&mut self.spans.effect_pin) {
            return Err(refused);
        }
        let gate = armed.then(|| self.read_gate_start());
        let container_ro = container_ro.then(|| self.read_container_ro_start());
        self.spans.effect = SpanStart { gate, container_ro };
        Ok(ArmedSpan::new())
    }

    /// Begin a sequence step: the previous span's own observation is
    /// spent, the effect's is not, the step slot is installed before any
    /// gate or container read, and a private permit is issued only for a
    /// successful arm, leaving the effect's pin intact.
    pub(super) fn begin_step_span<'a>(
        &mut self,
        gate: bool,
        container_ro: bool,
    ) -> Result<ArmedSpan<StepAt<'a>>, RefusedArm> {
        self.spans.observed = None;
        self.spans.step = SpanStart::default();
        self.spans.step_pin = Some(self.arm_span_checkout());
        if let Some(refused) = Self::take_slot_refusal(&mut self.spans.step_pin) {
            return Err(refused);
        }
        let gate = gate.then(|| self.read_gate_start());
        let container_ro = container_ro.then(|| self.read_container_ro_start());
        self.spans.step = SpanStart { gate, container_ro };
        Ok(ArmedSpan::new())
    }

    /// Arm the effect's one observation source, and its covering when it has
    /// a gate. Every protected effect has exactly one observation source
    /// (decision 0109 ruling 7, fix round 0109a1r3): a sequence with a gate
    /// step observes through its gate steps' own spans, and any other
    /// protected effect, a sequence of work steps included, is a checked
    /// span of its own, whatever its class. Only a gate records `covered`: a
    /// sequence's gate steps from their own spans, an all-gate body from the
    /// effect's. Covering is armed only for an effect with a gate body or a
    /// gate step (fix round 0109a1r4, K3), so a work-only protected effect
    /// journals its `checked_head` and no `covered`.
    pub(super) fn arm_observation<'a>(
        &mut self,
        body: &ExecutableBody<'_>,
        gate_effect: bool,
        protected: bool,
        container_ro: bool,
    ) -> Result<ArmedSpan<Dispatch<'a>>, RefusedArm> {
        let gate_steps = matches!(body, ExecutableBody::Sequence { steps }
            if steps.iter().any(|step| step.class == SeatClass::Gate));
        let permit = self.begin_effect_span(
            gate_effect || (protected && !gate_steps),
            protected,
            container_ro,
        )?;
        self.covering =
            (gate_effect || gate_steps).then(|| super::verdict::Covering::of(protected));
        self.observe_active_gate_read_cleanliness();
        Ok(permit)
    }

    /// The accepted head of `effect_id`'s latest span, if that span was
    /// checked and HEAD read: what stamps that span's own `covered`.
    pub(super) fn observed_head_of(&self, effect_id: &str) -> Option<&str> {
        head_of(self.spans.observed.as_ref(), effect_id)
    }

    /// The observation a protected effect journals as its `checked_head`:
    /// none outside the protected phase, and none where no span of the
    /// effect accepted a head that reads.
    pub(super) fn checked_head_of(&self, effect_id: &str) -> Option<&str> {
        let checked = head_of(self.spans.checked.as_ref(), effect_id);
        checked.filter(|_| self.spans.protected)
    }

    /// Close an armed span without appending an event yet: returns
    /// `Some(reason)` when HEAD moved or the tracked tree changed, or `None`
    /// after recording the accepted [`Observed`] head.
    pub(super) fn check_gate_span(&mut self, span: Span, effect_id: &str) -> Option<String> {
        let armed = match span {
            Span::Effect => std::mem::take(&mut self.spans.effect),
            Span::Step => std::mem::take(&mut self.spans.step),
        };
        if span == Span::Effect {
            self.spans.step_pin = None;
        }
        let pin_error = {
            let pin = match span {
                Span::Effect => self.spans.effect_pin.as_ref(),
                Span::Step => self.spans.step_pin.as_ref(),
            };
            match pin {
                Some(SpanPin::Refused(arm)) => Some(pin_error_evidence(
                    arm.error().clone(),
                    ObservationStage::Arm,
                )),
                Some(SpanPin::Pinned(pinned)) => match pinned.verify_entry() {
                    Ok(()) => None,
                    Err(error) => Some(pin_error_evidence(error, ObservationStage::Close)),
                },
                Some(SpanPin::Unchecked(_)) | None => None,
            }
        };
        let mut defect = pin_error;
        let mut observation = None;
        if defect.is_none() {
            if let Some(GateStart {
                head: start,
                tree,
                host,
            }) = armed.gate
            {
                let end = self.current_head();
                if let Some(reason) = self.gate_defect(start, &end, tree) {
                    defect = Some(reason);
                } else if let Some(reason) = self.host_defect(host) {
                    defect = Some(reason);
                } else {
                    observation = Some(Observed {
                        effect_id: effect_id.to_string(),
                        head: end,
                    });
                }
            }
            if defect.is_none() {
                if let Some(reason) = armed
                    .container_ro
                    .and_then(crate::container::check_ro_guard)
                {
                    defect = Some(reason);
                }
            }
        }
        if defect.is_none() {
            if let Some(observed) = observation {
                self.spans.checked = Some(observed.clone());
                self.spans.observed = Some(observed);
            }
        }
        if span == Span::Step {
            self.spans.step_pin = None;
        }
        defect
    }

    fn gate_defect(
        &self,
        start: Option<String>,
        end: &Option<String>,
        tree: Option<tree::Snapshot>,
    ) -> Option<String> {
        reading_defect(start, end, tree, |oid| self.current_tree(oid))
    }

    /// The host's moved `HEAD` or changed tree since `start`, the host
    /// reading taken beside a private store: what an unboxed seat did to
    /// the host `.git`, which the private store's reading cannot see.
    fn host_defect(&self, start: Option<HostReading>) -> Option<String> {
        let start = start?;
        let end = self.host_head();
        reading_defect(start.head, &end, start.tree, |_| self.host_tree())
    }

    /// Append the `effect/indeterminate` event for a gate HEAD/tree defect
    /// carrying `reason` (packed with [`gate_moved_head::encode`] or
    /// [`gate_moved_head::encode_tree`]) and any active stderr/kept-store tail.
    pub(super) fn append_gate_defect(
        &mut self,
        effect_id: &str,
        attempt_id: Option<String>,
        reason: &str,
    ) -> Result<EventEnvelope, EngineError> {
        // EffectIndeterminate has only a reason string in the frozen event
        // contract. Keep the evidence packed there and attach its structured
        // copy to run/parked rather than widening that contract in this slice.
        let mut payload =
            super::payloads::effect_indeterminate_opt(effect_id, attempt_id.as_deref(), reason);
        self.stderr
            .name(EventType::EffectIndeterminate, &mut payload)?;
        self.append_raw(EventType::EffectIndeterminate, payload, attempt_id)
    }

    /// Close an armed span, checking HEAD first. Only a span that passes
    /// both checks supplies the head observation; either defect settles
    /// the effect as indeterminate with the corresponding evidence.
    pub(super) fn finish_gate_head_check(
        &mut self,
        span: Span,
        effect_id: &str,
        attempt_id: Option<String>,
    ) -> Result<Option<EventEnvelope>, EngineError> {
        let Some(reason) = self.check_gate_span(span, effect_id) else {
            return Ok(None);
        };
        self.append_gate_defect(effect_id, attempt_id, &reason)
            .map(Some)
    }
}

#[cfg(test)]
#[path = "direction_tests.rs"]
mod direction_tests;
