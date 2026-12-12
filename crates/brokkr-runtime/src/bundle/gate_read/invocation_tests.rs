//! Single invocation fixture for gate-read tests.

use crate::bundle::Invocation;

pub(super) fn single_invocation<C>(class: C) -> Invocation<C> {
    Invocation::Single {
        role_path: "role.md".into(),
        command: vec!["true".into()],
        candidates: Vec::new(),
        written: Vec::new(),
        class,
    }
}
