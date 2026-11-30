//! The capability-grammar fixtures the suites of the grammar
//! (`brokkr-protocol`'s `native_controls`) and of the drivers' final check
//! (`brokkr-drivers`) share: plans, provenances and the hand-written
//! refusals they expect. Each includer names `native_controls` at its crate
//! root.

use crate::native_controls::{grammar, Controls, ListFlag, Provenance, Refusal, Site};

pub(crate) fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| part.to_string()).collect()
}

pub(crate) fn claude_flags() -> Option<[ListFlag; 3]> {
    let flag = |flag: &str| ListFlag {
        flag: flag.into(),
        separator: ",".into(),
    };
    Some([
        flag("--tools"),
        flag("--allowedTools"),
        flag("--disallowedTools"),
    ])
}

/// What each held capability admits, as the engine seals it from the
/// holding's own adapter entry.
pub(crate) fn admits(held: &[(&str, &[&str])]) -> std::collections::BTreeMap<String, Vec<String>> {
    held.iter()
        .map(|(capability, tools)| (capability.to_string(), argv(tools)))
        .collect()
}

/// What a plan types (rebuild unit 12-fix-c): how many leading arguments of
/// the fragment are the box's hands, and the local permissions lowered
/// from the site's typed allow.
pub(crate) fn typed(hands: usize, local: &[&str]) -> Provenance {
    Provenance {
        hands,
        local: argv(local),
    }
}

/// A ready plan for `provider`: every known power answered for.
pub(crate) fn ready(provider: &str, held: &[&str], denied: &[&str]) -> Controls {
    Controls {
        provider: provider.into(),
        harness: provider.into(),
        held: argv(held),
        denied: argv(denied),
        ..Controls::default()
    }
}

/// Operator ruling 1 of 2026-09-23 at compilation: the cause of a refused
/// authored option, `what` it is, at its 1-based harness position.
pub(crate) fn authored_refused(harness: &str, option: &str, at: usize, what: &str) -> Refusal {
    Refusal {
        authored: true,
        cause: format!(
            "carry '{option}' (argument {at}), {what} of harness '{harness}'. A recipe authors no \
             capability-bearing option, whatever its value, polarity or grant: tools come from \
             typed declarations and the realm's grant, composed by the engine alone (operator \
             ruling 1 of 2026-09-23)"
        ),
    }
}

pub(crate) const BEARS: &str = "a capability-bearing option";

pub(crate) fn unready_refusal(provider: &str, capability: &str, problem: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "provider '{provider}' is known to carry native capability '{capability}', and the \
             capability plan {problem}; a known native power is launched only with a delivered \
             control for it, never on what absence implies (decision 0066 ruling 1)"
        ),
    }
}

pub(crate) fn form_refusal(provider: &str, form: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "the capability plan carries {form} for provider '{provider}', which its launch does \
             not consume; a control that cannot reach the final command is refused rather than \
             recorded and dropped (decision 0066 ruling 3)"
        ),
    }
}

/// The refusal of a carried allowance that no holding admits and no typed
/// contribution of the site made, in the list `owner` carries (rebuild
/// unit 12-fix-c).
pub(crate) fn carried_refusal(provider: &str, owner: &str, tool: &str) -> Refusal {
    carried_named(provider, owner, &format!("tool '{tool}'"))
}

/// [`carried_refusal`], naming the allowance as `named` does: its tool, or
/// the fixed label of a name that is not plain ([`UNPLAIN_TOOL`]).
pub(crate) fn carried_named(provider: &str, owner: &str, named: &str) -> Refusal {
    Refusal {
        authored: false,
        cause: format!(
            "{owner} '--allowedTools' allow list names {named} for provider '{provider}', which \
             no realm holding admits, the site's typed hands do not carry and its typed \
             'tools.allow' did not lower; an allowance is admitted by the typed contribution \
             that made it, never by its spelling or by the list it stands in (design D6)"
        ),
    }
}

pub(crate) const UNPLAIN_TOOL: &str = "a tool whose name is not plain";

/// A plain site, which a compiled refusal names whole.
pub(crate) const PLAIN_SITE: Site<'static> = Site {
    seat: "work",
    office: "o",
    realm: "r",
};

/// A refusal as compilation renders it after its site: the portion design
/// D6 bounds.
pub(crate) fn unsited(refusal: &Refusal) -> String {
    refusal
        .at_compile(&PLAIN_SITE)
        .strip_prefix(&PLAIN_SITE.to_string())
        .expect("a plain site is named whole")
        .to_string()
}

/// A private path, as the reviews planted it.
pub(crate) const PRIVATE: &str = "/private/REVIEW_SENTINEL";

/// The complete refusal `parse_origin` renders for an authored argv the
/// grammar cannot place, with the bounded label that names the token.
pub(crate) fn unplaced(harness: &str, at: usize, label: &str, cause: &str) -> String {
    format!(
        "do not parse: the '{harness}' command grammar cannot place argument {at} ({label}): it \
         {cause}. A harness brokkr launches is parsed against a model of its options, and a \
         token that grammar cannot place is refused rather than passed through, because a \
         control nobody can read is a control nobody can rule on (decision 0066 ruling 6)"
    )
}

/// The exact rendered problem one argv refuses with.
pub(crate) fn problem_of(harness: &str, written: &[String]) -> String {
    grammar::parse(harness, written)
        .expect("a modelled harness")
        .expect_err("the argv does not parse")
        .to_string()
}

pub(crate) fn grammar_problem(harness: &str, at: usize, label: &str, cause: &str) -> String {
    unplaced(harness, at, label, cause)
        .strip_prefix("do not parse: ")
        .expect("the authored prefix")
        .to_string()
}
