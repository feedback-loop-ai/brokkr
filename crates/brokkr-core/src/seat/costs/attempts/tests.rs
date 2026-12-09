use super::*;

#[test]
fn combining_buckets_keeps_turns_from_either_side() {
    let empty = BucketUsage::default();
    let turn = BucketUsage {
        has_turns: true,
        ..BucketUsage::default()
    };

    for (left, right, expected) in [
        (&empty, &empty, false),
        (&turn, &turn, true),
        (&turn, &empty, true),
        (&empty, &turn, true),
    ] {
        assert_eq!(left.combine(right).has_turns, expected);
    }
}

fn input(count: u64) -> BucketUsage {
    BucketUsage {
        usage: Usage {
            input: Some(count),
            ..Usage::default()
        },
        ..BucketUsage::default()
    }
}

#[test]
fn tree_updates_each_leaf_and_ancestor_once_and_leaves_node_zero_unused() {
    let mut tree = UsageTree::default();
    tree.set(0, input(3));
    assert_eq!((tree.cap, tree.node_updates), (1, 1));
    tree.set(1, input(5));
    assert_eq!((tree.cap, tree.node_updates), (2, 4));
    assert_eq!(tree.total(), input(8));
    assert_eq!(tree.nodes[0], BucketUsage::default());

    tree.grow(4);
    assert_eq!(tree.total(), input(8));
    assert_eq!(tree.nodes[3], BucketUsage::default());

    tree.set(3, input(7));
    assert_eq!(tree.total(), input(15));

    let mut sparse = UsageTree::default();
    sparse.set(2, input(11));
    assert_eq!((sparse.cap, sparse.node_updates), (4, 3));
    assert_eq!(sparse.total(), input(11));
    assert_eq!(sparse.nodes[0], BucketUsage::default());
}
