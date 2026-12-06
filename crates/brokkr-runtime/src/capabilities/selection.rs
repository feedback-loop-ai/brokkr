//! Validation and plan lowering of an adapter's `native_capabilities`
//! `Disposition::Selection` controls and top-level `selection` list flags
//! (#1269).
//!
//! Every harness whose descriptor does not state out-of-band selection delivery
//! (`delivers_flagless_selection`) requires top-level `selection` list flags
//! whenever any entry uses `Disposition::Selection` — for modelled CLI grammars
//! and for unmodelled harnesses (`qoder`, `exec`, custom drivers) alike. A
//! harness whose descriptor states out-of-band gate delivery (`agy`) refuses
//! top-level `selection` list flags and admits a flagless selection in one
//! form only: ON, with `include` equal to the entry's `tools` and both `allow`
//! and `deny` empty.

use std::collections::BTreeMap;

use brokkr_protocol::native_controls as launch;
use brokkr_protocol::native_controls::grammar::{self, ListKind};
use serde_json::{json, Value};

use super::{Disposition, Holding, ListFlag, NativeCapability, SelectionFlags, ToolLists};

/// Validate one `Disposition::Selection` on a harness whose adapter declares
/// no top-level `selection` list flags (#1269).
///
/// Harnesses without out-of-band selection delivery are refused with main's
/// exact message; an exempted harness accepts only an ON selection whose
/// `include` equals `tools` and whose `allow` and `deny` are empty. No refusal
/// echoes a declared token.
pub(super) fn check_flagless_selection(
    what: &str,
    harness: &str,
    key: &str,
    half: &str,
    selected: &ToolLists,
    tools: &[String],
) -> Result<(), String> {
    if !launch::delivers_flagless_selection(harness) {
        return Err(format!(
            "{what} 'native_capabilities' key '{key}' uses a selection control, but the adapter \
             declares no 'selection' list flags to express it with"
        ));
    }
    if half != "ON" {
        return Err(format!(
            "{what} 'native_capabilities' key '{key}' {half} uses a selection control, which \
             harness '{harness}' cannot deliver without list flags"
        ));
    }
    if !selected.allow.is_empty() || !selected.deny.is_empty() {
        return Err(format!(
            "{what} 'native_capabilities' key '{key}' {half} selection sets 'allow' or 'deny', \
             which harness '{harness}' cannot deliver without list flags"
        ));
    }
    if selected.include != tools {
        return Err(format!(
            "{what} 'native_capabilities' key '{key}' {half} selection 'include' must match the \
             entry's 'tools', which is the only selection harness '{harness}' delivers without \
             list flags"
        ));
    }
    Ok(())
}

/// Verify top-level `selection` list flags against a modelled CLI `grammar`.
fn check_selection_flags(
    what: &str,
    harness: &str,
    table: &grammar::Grammar,
    flags: &SelectionFlags,
) -> Result<(), String> {
    let what = format!("{what} 'native_capabilities'");
    for (slot, kind, list) in [
        ("include", ListKind::Include, &flags.include),
        ("allow", ListKind::Allow, &flags.allow),
        ("deny", ListKind::Deny, &flags.deny),
    ] {
        if grammar::list_of(harness, &list.flag) != Some(kind) {
            return Err(format!(
                "{what} selection '{slot}' flag {} is not what the '{harness}' grammar reads as \
                 the '{slot}' tool list",
                table.label(&list.flag)
            ));
        }
        grammar::managed_separator(&list.separator)
            .map_err(|cause| format!("{what} selection '{slot}' separator {cause}"))?;
    }
    Ok(())
}

/// Verify `selection` declarations and top-level `selection` list flags for
/// `harness`, whether or not `harness` has a modelled CLI grammar (#1269).
pub(super) fn check_selection(
    what: &str,
    harness: &str,
    table: Option<&grammar::Grammar>,
    known: &BTreeMap<String, NativeCapability>,
    selection: Option<&SelectionFlags>,
) -> Result<(), String> {
    let Some(flags) = selection else {
        for (key, native) in known {
            for (half, disposition) in [("ON", &native.on), ("OFF", &native.off)] {
                if let Disposition::Selection(lists) = disposition {
                    check_flagless_selection(what, harness, key, half, lists, &native.tools)?;
                }
            }
        }
        return Ok(());
    };
    if launch::delivers_flagless_selection(harness) {
        return Err(format!(
            "{what} 'native_capabilities' declares 'selection' list flags, which harness \
             '{harness}' does not accept because its driver delivers tool selections out-of-band"
        ));
    }
    let Some(table) = table else {
        return Ok(());
    };
    check_selection_flags(what, harness, table, flags)
}

/// Accumulator for `Disposition::Selection` entries while `Authority::native_plan`
/// lowers an adapter's known capabilities (#1269).
///
/// The type makes silently dropping a non-empty list unrepresentable: `Flags`
/// always writes every accumulated list to both the wire plan and
/// `NativeContribution::selection`, while `Flagless` carries no list fields at
/// all and accepts only the exempted out-of-band ON shape whose admitted tools
/// ride `expected.admits()`.
pub(super) enum PlannedSelection<'a> {
    Flags {
        flags: &'a SelectionFlags,
        lists: ToolLists,
    },
    Flagless {
        harness: &'a str,
    },
}

impl<'a> PlannedSelection<'a> {
    pub(super) fn new(selection: Option<&'a SelectionFlags>, harness: &'a str) -> Self {
        match selection {
            Some(flags) => Self::Flags {
                flags,
                lists: ToolLists::default(),
            },
            None => Self::Flagless { harness },
        }
    }

    pub(super) fn apply(
        &mut self,
        what: &str,
        key: &str,
        selected: &ToolLists,
        native: &NativeCapability,
        holding: Option<&Holding>,
    ) -> Result<(), String> {
        match self {
            Self::Flags { lists, .. } => {
                compose_native_lists(lists, selected, native, holding);
                Ok(())
            }
            Self::Flagless { harness } => {
                let half = if holding.is_some() { "ON" } else { "OFF" };
                check_flagless_selection(what, harness, key, half, selected, &native.tools)
            }
        }
    }

    pub(super) fn finish(self, controls: &mut Value) -> launch::Selection {
        match self {
            Self::Flags { flags, lists } => {
                let list =
                    |list: &ListFlag| json!({"flag": list.flag, "separator": list.separator});
                controls["selection"] = json!({
                    "include": lists.include,
                    "allow": lists.allow,
                    "deny": lists.deny,
                    "flags": {
                        "include": list(&flags.include),
                        "allow": list(&flags.allow),
                        "deny": list(&flags.deny),
                    },
                });
                let typed = |list: &ListFlag| launch::ListFlag {
                    flag: list.flag.clone(),
                    separator: list.separator.clone(),
                };
                launch::Selection {
                    include: lists.include,
                    allow: lists.allow,
                    deny: lists.deny,
                    flags: Some([
                        typed(&flags.include),
                        typed(&flags.allow),
                        typed(&flags.deny),
                    ]),
                }
            }
            Self::Flagless { .. } => launch::Selection::default(),
        }
    }
}

fn compose_native_lists(
    lists: &mut ToolLists,
    selected: &ToolLists,
    native: &NativeCapability,
    holding: Option<&Holding>,
) {
    let Some(holding) = holding else {
        lists.include.extend(selected.include.iter().cloned());
        lists.allow.extend(selected.allow.iter().cloned());
        lists.deny.extend(selected.deny.iter().cloned());
        return;
    };
    let admitted = |names: &[String]| {
        names
            .iter()
            .filter(|tool| holding.tools.contains(tool))
            .cloned()
            .collect::<Vec<_>>()
    };
    lists.include.extend(admitted(&selected.include));
    lists.allow.extend(admitted(&selected.allow));
    lists.deny.extend(selected.deny.iter().cloned());
    lists.deny.extend(
        native
            .tools
            .iter()
            .filter(|tool| !holding.tools.contains(tool))
            .cloned(),
    );
}
