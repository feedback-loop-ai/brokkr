//! CPU-budget and Linux affinity enforcement door for driver child spawns (#1572).
//!
//! Every child process a driver spawns — model harnesses, version probes,
//! composition gates, and sandbox or git probes — runs through
//! [`apply_cpu_budget`] (via [`run_with_cpu_budget`], [`budgeted_output`], or
//! [`budgeted_succeeds`]) so capped seats narrow concurrency hints and Linux
//! CPU affinity uniformly and fail closed on invalid budgets or affinity errors.

use std::io;
use std::process::{Command, Output};

use crate::hands::cpu::{CpuBudget, CpuBudgetError};

use super::Unstarted;

/// Run `spawn` inside `budget`'s narrowed Linux CPU affinity mask, restoring
/// the previous affinity mask before returning.
pub(super) fn budget_with_affinity<R>(
    budget: &CpuBudget,
    spawn: &mut dyn FnMut() -> R,
) -> Result<R, CpuBudgetError> {
    budget.with_affinity(spawn)
}

/// Whether the caller's environment admits supplemental CPU hints.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hints {
    Apply,
    Omit,
}

/// Detect the active CPU budget, apply bounded concurrency hints to `command`,
/// and run `run` inside the narrowed CPU affinity mask, returning any budget or
/// affinity error before `run` executes.
fn apply_cpu_budget<R>(
    command: &mut Command,
    hints: Hints,
    detect: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    with_affinity: impl FnOnce(&CpuBudget, &mut dyn FnMut() -> R) -> Result<R, CpuBudgetError>,
    mut run: impl FnMut(&mut Command) -> R,
) -> Result<R, CpuBudgetError> {
    let budget = detect(None)?;
    if hints == Hints::Apply {
        budget.apply_env_to_command(command, true);
    }
    let mut run_spawn = || run(command);
    with_affinity(&budget, &mut run_spawn)
}

/// Detect the active CPU budget, apply bounded concurrency hints to `builder`,
/// and run `run` inside the narrowed CPU affinity mask, failing closed with
/// [`Unstarted::CpuBudget`] before the child starts on any budget or affinity
/// error.
pub(super) fn run_with_cpu_budget<T>(
    mut builder: Command,
    hints: Hints,
    detect: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    with_affinity: impl FnOnce(
        &CpuBudget,
        &mut dyn FnMut() -> io::Result<T>,
    ) -> Result<io::Result<T>, CpuBudgetError>,
    run: impl FnMut(&mut Command) -> io::Result<T>,
) -> Result<T, Unstarted> {
    apply_cpu_budget(&mut builder, hints, detect, with_affinity, run)?.map_err(Unstarted::Spawn)
}

/// Closure seam for [`budgeted_output`] accepting CPU-budget detection and
/// affinity hooks.
pub(super) fn budgeted_output_with(
    command: &mut Command,
    detect: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    with_affinity: impl FnOnce(
        &CpuBudget,
        &mut dyn FnMut() -> io::Result<Output>,
    ) -> Result<io::Result<Output>, CpuBudgetError>,
) -> io::Result<Output> {
    apply_cpu_budget(
        command,
        Hints::Apply,
        detect,
        with_affinity,
        crate::process::spawned::output,
    )
    .map_err(io::Error::other)?
}

/// [`crate::process::spawned::output`] through the driver's CPU-budget and
/// Linux affinity door, failing closed with `io::Error` if budget detection or
/// affinity narrowing fails.
pub(crate) fn budgeted_output(command: &mut Command) -> io::Result<Output> {
    budgeted_output_with(command, CpuBudget::detect, budget_with_affinity)
}

/// Closure seam for [`budgeted_succeeds`] accepting CPU-budget detection and
/// affinity hooks.
pub(super) fn budgeted_succeeds_with(
    command: &mut Command,
    detect: impl FnOnce(Option<usize>) -> Result<CpuBudget, CpuBudgetError>,
    with_affinity: impl FnOnce(&CpuBudget, &mut dyn FnMut() -> bool) -> Result<bool, CpuBudgetError>,
) -> bool {
    apply_cpu_budget(
        command,
        Hints::Apply,
        detect,
        with_affinity,
        crate::process::spawned::succeeds,
    )
    .unwrap_or(false)
}

/// [`crate::process::spawned::succeeds`] through the driver's CPU-budget and
/// Linux affinity door, returning `false` (fail closed) if budget detection or
/// affinity narrowing fails.
pub(crate) fn budgeted_succeeds(command: &mut Command) -> bool {
    budgeted_succeeds_with(command, CpuBudget::detect, budget_with_affinity)
}
