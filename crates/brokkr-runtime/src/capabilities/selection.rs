//! Validation of an adapter's declared `native_capabilities.selection` list
//! flags against its harness (#1269).
//!
//! Harnesses with a modelled CLI grammar require a top-level `selection` flag
//! mapping whenever any native entry uses `Disposition::Selection`, and each
//! flag must match the harness's own grammar. Harnesses with no modelled CLI
//! tool-list grammar — such as Antigravity CLI (`agy`), whose gate hook reads
//! its admission out-of-band, or an opaque wrapper — carry no CLI list flags.

use std::collections::BTreeMap;

use brokkr_protocol::native_controls::grammar::{self, ListKind};

use super::{Disposition, NativeCapability, SelectionFlags};

/// Verify `selection` list flags for `harness`: a harness with a modelled CLI
/// grammar that declares a `Disposition::Selection` must declare `selection`
/// list flags, and every declared flag must match its grammar's list kind and
/// separator rules.
pub(super) fn check_selection(
    what: &str,
    harness: &str,
    table: &grammar::Grammar,
    known: &BTreeMap<String, NativeCapability>,
    selection: Option<&SelectionFlags>,
) -> Result<(), String> {
    let Some(flags) = selection else {
        for (key, native) in known {
            let selects = [&native.on, &native.off]
                .iter()
                .any(|disposition| matches!(disposition, Disposition::Selection(_)));
            if selects {
                return Err(format!(
                    "{what} 'native_capabilities' key '{key}' uses a selection control, but the \
                     adapter declares no 'selection' list flags to express it with"
                ));
            }
        }
        return Ok(());
    };
    let what = format!("{what} 'native_capabilities'");
    for (slot, kind, list) in [
        ("include", ListKind::Include, &flags.include),
        ("allow", ListKind::Allow, &flags.allow),
        ("deny", ListKind::Deny, &flags.deny),
    ] {
        if grammar::list_of(harness, &list.flag) != Some(kind) {
            return Err(format!(
                "{what} selection '{slot}' flag {} is not what the '{harness}' grammar \
                 reads as the '{slot}' tool list",
                table.label(&list.flag)
            ));
        }
        grammar::managed_separator(&list.separator)
            .map_err(|cause| format!("{what} selection '{slot}' separator {cause}"))?;
    }
    Ok(())
}
