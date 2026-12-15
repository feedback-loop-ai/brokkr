use super::*;
use crate::{cell_of, ModelAtBoundary, Node};

#[test]
fn node_state_keeps_its_wire_bytes_and_worst_first_order() {
    let states = [
        (NodeState::Failed, "failed", "on-halt"),
        (NodeState::Indeterminate, "indeterminate", "on-park"),
        (NodeState::Unknown, "", ""),
        (NodeState::Active, "active", "in-active"),
        (NodeState::Finished, "finished", "on-phosphor"),
    ];
    assert!(states.windows(2).all(|pair| pair[0].0 < pair[1].0));
    for (state, word, class) in states {
        let node = Node {
            label: "build".to_owned(),
            key: "e".to_owned(),
            state,
            served: ModelAtBoundary {
                model: cell_of(None, None),
                boundary: cell_of(None, None),
            },
        };
        let expected = format!(
            r#"{{"label":"build","key":"e","state":"{word}","state_class":"{class}","model":{{"text":"—","absent":true,"note":null}},"boundary":{{"text":"—","absent":true,"note":null}}}}"#
        );
        assert_eq!(serde_json::to_string(&node).unwrap(), expected);
    }
}
