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

use std::path::Path;
#[cfg(test)]
use std::sync::{Arc, Mutex};

use brokkr_core::envelope::EventType;
use brokkr_core::gate_moved_head::{self, MovedHead};
use brokkr_core::realms::Boundary;
use brokkr_core::EventEnvelope;
use brokkr_hands::hands::{SnapshotError, WorkspaceSnapshot};

use super::worktree::git_head_scoped;
use super::{Engine, EngineError};

pub(crate) mod tree;

/// One read of the HEAD of a repository.
#[cfg(test)]
type ReadHead = dyn Fn(&Path) -> Option<String> + Send + Sync;

/// Where the engine reads HEAD: git (strictly unscoped by default, or scoped
/// with `-c safe.directory=<repo>` when the run opts into verify snapshotting),
/// or a planned sequence in a test (decision 0071 ruling 2).
pub(super) enum HeadReads {
    Git {
        safe_directory: bool,
    },
    #[cfg(test)]
    Scripted(Box<ReadHead>),
}

#[cfg(test)]
impl Default for HeadReads {
    fn default() -> HeadReads {
        HeadReads::Git {
            safe_directory: false,
        }
    }
}

impl HeadReads {
    /// Choose scoped `safe.directory` for `boundary: container` (#1570) or
    /// opted-in verify snapshot runs (#1571) so gate spans and `ship` drift
    /// checks read the same commit, keeping non-opted namespace runs strictly
    /// unscoped.
    pub(super) fn for_bundle(bundle: &crate::bundle::Bundle) -> HeadReads {
        HeadReads::Git {
            safe_directory: bundle.boundary == Boundary::Container
                || crate::snapshot::verify_snapshot(bundle).is_some(),
        }
    }

    /// The repository's HEAD at `repo`, as this seam reads it now.
    pub(super) fn read(&self, repo: &Path) -> Option<String> {
        match self {
            Self::Git { safe_directory } => git_head_scoped(repo, *safe_directory),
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
        safe_directory: bool,
    },
    #[cfg(test)]
    Scripted(Box<ReadTree>),
}

impl TreeReads {
    /// Choose scoped `safe.directory` for `boundary: container` (#1570) or
    /// opted-in verify snapshot runs (#1571) so gate-span tree reads agree
    /// with `HeadReads`, keeping non-opted namespace runs strictly unscoped.
    pub(super) fn for_bundle(bundle: &crate::bundle::Bundle) -> Self {
        Self::Git {
            safe_directory: bundle.boundary == Boundary::Container
                || crate::snapshot::verify_snapshot(bundle).is_some(),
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
}

/// An armed span retains gate head/tracked-tree readings and (under
/// `boundary: container`) the full-tree read-only workspace snapshot
/// independently, so a read-only `class: work` seat is guarded against tree
/// mutations without recording a gate `checked_head` observation.
#[derive(Debug, Default)]
struct SpanStart {
    gate: Option<GateStart>,
    container_ro: Option<Result<WorkspaceSnapshot, SnapshotError>>,
}

impl Spans {
    /// Abandon every armed span: an attempt that left through an `Err`
    /// appends no terminal event, so no start outlives it.
    pub(super) fn abandon(&mut self) {
        self.effect = SpanStart::default();
        self.step = SpanStart::default();
    }

    /// Abandon only the current sequence step span (e.g., when a dialect step
    /// ends before running its body).
    pub(super) fn abandon_step(&mut self) {
        self.step = SpanStart::default();
    }

    /// True when the effect-level gate span is currently armed.
    pub(super) fn is_effect_armed(&self) -> bool {
        self.effect.gate.is_some()
    }
}

/// `observed`'s head, when it is `effect_id`'s and HEAD read.
fn head_of<'a>(observed: Option<&'a Observed>, effect_id: &str) -> Option<&'a str> {
    observed
        .filter(|observed| observed.effect_id == effect_id)
        .and_then(|observed| observed.head.as_deref())
}

impl Engine {
    /// Read the active repository HEAD: when a boxed attempt holds a staged
    /// private Git store (and head reads are real Git reads, not test scripts),
    /// inspect the private store's HEAD so sequence gate checks observe
    /// in-attempt work commits and catch gate commits before promotion.
    fn current_head(&self) -> Option<String> {
        if matches!(self.heads, HeadReads::Git { .. }) {
            if let Some((_, store)) = &self.private_git {
                return store.read_head();
            }
        }
        self.heads.read(&self.repo)
    }

    /// Read the active tracked tree snapshot: when a boxed attempt holds a
    /// staged private Git store (and tree reads are real Git reads, not test
    /// scripts), read against the private store's index and objects so files
    /// added and committed by earlier work steps are tracked by gate checks.
    fn current_tree(&self, head_oid: &str) -> Option<tree::Snapshot> {
        match &self.trees {
            TreeReads::Git { safe_directory } => {
                if let Some((scope, store)) = &self.private_git {
                    let index_bytes = store.read_worktree_index()?;
                    let objects_dir = store.verified_objects_dir()?;
                    let ctx = tree::PrivateTreeContext {
                        git_dir: &scope.git_dir,
                        common_dir: &scope.common_dir,
                        work_tree: &scope.workspace,
                        index_bytes: &index_bytes,
                        objects_dir: &objects_dir,
                        head_oid,
                    };
                    return tree::read_private(&ctx, *safe_directory);
                }
                tree::read(&self.repo, *safe_directory)
            }
            #[cfg(test)]
            TreeReads::Scripted(read) => read(&self.repo),
        }
    }

    fn read_gate_start(&self) -> GateStart {
        let head = self.current_head();
        let tree = head.as_deref().and_then(|oid| self.current_tree(oid));
        GateStart { head, tree }
    }

    /// Re-read the armed effect span's start tree once admission has staged
    /// a private store, so both ends of the span read the private index.
    /// The span is armed before admission, from the host index, whose staged
    /// entries and assume-unchanged or skip-worktree flags the private index
    /// starts without; the end reads the private index, and the two would
    /// disagree on a tree no seat touched. The start head is kept: a private
    /// `HEAD` that differs from it is the end check's moved head.
    pub(super) fn restage_effect_tree(&mut self) {
        if self.private_git.is_none() {
            return;
        }
        let Some(head) = self.spans.effect.gate.as_ref().and_then(|g| g.head.clone()) else {
            return;
        };
        let tree = self.current_tree(&head);
        if let Some(gate) = self.spans.effect.gate.as_mut() {
            gate.tree = tree;
        }
    }

    fn read_container_ro_start(&self) -> Result<WorkspaceSnapshot, SnapshotError> {
        let workdir = self.workdir();
        let excludes = self.container_ro_excludes(&workdir);
        crate::container::snapshot_for_ro_guard(&workdir, &excludes)
    }

    /// Begin an effect: every earlier observation is spent, the effect's
    /// span reads its start head and tree when `armed`, arms full-tree
    /// read-only hashing when `container_ro`, and `protected` says whether
    /// its results journal the effect's observation.
    pub(super) fn begin_effect_span(&mut self, armed: bool, protected: bool, container_ro: bool) {
        self.spans = Spans {
            effect: SpanStart {
                gate: armed.then(|| self.read_gate_start()),
                container_ro: container_ro.then(|| self.read_container_ro_start()),
            },
            protected,
            ..Spans::default()
        };
    }

    /// Begin a sequence step: the previous span's own observation is
    /// spent, the effect's is not, and a `gate` step reads its start head and
    /// tree while any read-only step under `boundary: container` arms full-tree
    /// read-only hashing.
    pub(super) fn begin_step_span(&mut self, gate: bool, container_ro: bool) {
        self.spans.observed = None;
        self.spans.step = SpanStart {
            gate: gate.then(|| self.read_gate_start()),
            container_ro: container_ro.then(|| self.read_container_ro_start()),
        };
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
        let observation = match armed.gate {
            Some(GateStart { head: start, tree }) => {
                let end = self.current_head();
                if let Some(reason) = self.gate_defect(start, &end, tree) {
                    return Some(reason);
                }
                Some(Observed {
                    effect_id: effect_id.to_string(),
                    head: end,
                })
            }
            None => None,
        };
        if let Some(before) = armed.container_ro {
            let after = self.read_container_ro_start();
            if let Some(reason) = crate::container::encode_ro_tree_defect(before, after) {
                return Some(reason);
            }
        }
        if let Some(observed) = observation {
            self.spans.checked = Some(observed.clone());
            self.spans.observed = Some(observed);
        }
        None
    }

    fn gate_defect(
        &self,
        start: Option<String>,
        end: &Option<String>,
        tree: Option<tree::Snapshot>,
    ) -> Option<String> {
        if start != *end {
            Some(gate_moved_head::encode(&MovedHead {
                head_at_start: start,
                head_at_end: end.clone(),
            }))
        } else if let Some(oid) = end.as_deref() {
            tree::defect(tree, self.current_tree(oid))
        } else {
            None
        }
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
