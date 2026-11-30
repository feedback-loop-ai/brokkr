//! The driver's reaper (#1133) held to the real exec driver: the cases the
//! process layer's reaper suite writes, served by the driver it names none
//! of (decision 0129 ruling 8).

use super::AdapterKind;
use crate::process::reaper::tests as reaper;

fn exec(extra: Vec<String>) {
    super::serve(AdapterKind::Exec, extra, || Ok(())).unwrap();
}

/// The orphan runs until it is seen adopted, for the suite's patience at
/// most, so no stall of the test's reads lets the reaper clear it first.
#[test]
fn a_driver_reaps_the_orphan_its_harness_leaves_while_the_harness_runs() {
    reaper::adopted_orphans_are_reaped(
        "adapters::reaper_tests::a_driver_reaps_the_orphan_its_harness_leaves_while_the_harness_runs",
        exec,
        "(i=0; while [ ! -e adopted ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done \
         </dev/null >/dev/null 2>&1 & echo $! >> orphans)",
        1,
    );
}

/// Each orphan sleeps 15 s, well past the 200 forks on a loaded host, so
/// all are seen adopted.
#[test]
fn a_driver_reaps_every_one_of_many_adopted_orphans() {
    reaper::adopted_orphans_are_reaped(
        "adapters::reaper_tests::a_driver_reaps_every_one_of_many_adopted_orphans",
        exec,
        "i=0; while [ $i -lt 200 ]; do \
         (sleep 15 </dev/null >/dev/null 2>&1 & echo $! >> orphans); i=$((i+1)); done",
        200,
    );
}

#[test]
fn a_harness_that_exits_at_once_is_left_to_its_handle() {
    reaper::a_harness_that_exits_at_once_keeps_its_handle(
        "adapters::reaper_tests::a_harness_that_exits_at_once_is_left_to_its_handle",
        exec,
    );
}
