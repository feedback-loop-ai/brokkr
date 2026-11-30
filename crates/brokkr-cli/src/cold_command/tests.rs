//! The kinds no driver reads a cold command of are refused; the four with a
//! reading are held through doctor's own lines, end to end.

use serde_json::json;

use super::*;

#[test]
fn a_kind_no_driver_reads_is_refused_rather_than_admitted_unread() {
    for kind in [AdapterKind::Qoder, AdapterKind::Agy, AdapterKind::Exec] {
        assert_eq!(
            check(kind, &[], "/", &json!({})),
            Err(
                "no driver reads an adapter-level cold command of this kind, so its plan is not \
                 reported as admitted (decision 0129 ruling 8)"
                    .to_string()
            ),
            "{kind:?}"
        );
    }
}
