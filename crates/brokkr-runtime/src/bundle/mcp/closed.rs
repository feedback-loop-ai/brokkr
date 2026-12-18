//! A serving's SI2 verdict where its driver alone holds a boxed seat
//! closed (#1235; decision 0115). A child module because its parent nears
//! the production file ceiling.

use brokkr_protocol::adapter_data::{AdapterKind, StrictCause};

use super::McpIntent;
use crate::capabilities::McpFence;

/// `verdict` as `fence` admits it, except where `harness` serves `set`'s
/// boxed hands by a launch its driver composes whole: Qoder's driver serves
/// the box's hands only on a measured shape, and no compiled fragment keeps
/// its seat boxed in their place, so a missing measured shape refuses that
/// seat whichever way the fence stands. The standing fence (macOS) keeps
/// every other harness's verdict on its record as before, and every set
/// without boxed hands waits on the fence, Qoder's included.
pub(super) fn admitted(
    fence: McpFence,
    (set, harness): (Option<McpIntent>, &str),
    verdict: Option<StrictCause>,
) -> Result<(), StrictCause> {
    let boxed = set.is_some_and(McpIntent::boxes_hands);
    let composed_whole =
        AdapterKind::parse(harness).is_some_and(AdapterKind::composes_boxed_launch_whole);
    match (boxed && composed_whole, verdict) {
        (true, Some(cause)) => Err(cause),
        (true, None) => Ok(()),
        (false, verdict) => fence.admit(verdict),
    }
}
