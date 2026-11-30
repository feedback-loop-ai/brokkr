//! #1091 ar22l, F1: overlay written-layer strings and loop `backing_file` paths
//! were resolved when the overlay was mounted or the file opened, so a mount
//! covering the resolving mount later leaves the hidden record in mountinfo
//! while H6's walk names the cover. Both inputs refuse whenever H6's walk or
//! any record whose mount point is a component prefix of the path (hidden or
//! not) places it where [`Places::shows`] holds; H6's walk itself stays
//! unchanged for every other caller.

use super::tests::{check_bare, overlay_write, place, ROOT};
use super::*;

const BASE_ROOT: &str = "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n";
const RS_LAYERS: &str = "rw,lowerdir=/l,upperdir=/srv/rs/k/up,workdir=/srv/rs/k/work";

fn overlay_table(bind_root: &str, cover: &str, supers: &str) -> String {
    format!(
        "{BASE_ROOT}\
         5 1 8:1 {bind_root} /srv/rs rw,relatime - ext4 /dev/sda1 rw\n\
         7 1 0:50 / /x/view/sub rw - overlay overlay {supers}\n\
         {cover}"
    )
}

fn loop_table(bind_root: &str, bind_point: &str, cover: &str) -> String {
    format!(
        "{BASE_ROOT}\
         5 1 8:1 {bind_root} {bind_point} rw,relatime - ext4 /dev/sda1 rw\n\
         {cover}\
         32 1 259:5 / /w/img rw,relatime - xfs /dev/nvme0n1p5 \
         rw,attr2,inode64,logdev=/dev/loop4,noquota\n"
    )
}

fn check_loop(table: &str, device: &str, backing: &str) -> Result<(), Bound> {
    let root = Path::new(ROOT);
    let bare = Contained::Mount(1);
    let entry = LoopBacking {
        device: PathBuf::from(device),
        backing: PathBuf::from(backing),
    };
    Mounted::of_table(
        root,
        root,
        Ok(table.as_bytes().to_vec()),
        Ok(vec![entry]),
        |_| bare,
    )
    .and_then(|mounted| mounted.refuse(Path::new("/w"), bare))
}

fn loop_refused(device: &str, backing: &str) -> Result<(), Bound> {
    Err(Bound::LoopBacking {
        device: PathBuf::from(device),
        backing: PathBuf::from(backing),
        root: PathBuf::from(ROOT),
    })
}

/// #1091 ar22l, F1 (H6r ancestor cover): an overlay whose `upperdir` or
/// `workdir` resolved through a bind of `run-states` at `/srv/rs` refuses after
/// a later tmpfs at `/srv` hides the bind, while `place_at` still returns the
/// walk's own answer on the cover. Uncovered controls, an unrelated bind, and a
/// byte-prefix-only sibling (`/srv/rs-other`) keep their verdicts. Removal
/// control: drop the hidden-prefix scan in `shows_by_walk_or_prefix`, and this
/// test fails admitting the covered table.
#[test]
fn covered_overlay_layer_refuses_ancestor_cover() {
    let ancestor_cover = "6 1 0:60 / /srv rw,relatime - tmpfs tmpfs rw\n";

    // H6r ancestor cover at `/srv`: refused; H6's walk still names the cover.
    let covered = overlay_table(ROOT, ancestor_cover, RS_LAYERS);
    let parsed = records(covered.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed, Path::new("/srv/rs/k/up")),
        Some(place((0, 60), "/rs/k/up"))
    );
    assert_eq!(
        check_bare(&covered, "/x/view"),
        overlay_write("/x/view/sub", "/srv/rs/k/up")
    );

    // Covered workdir with unrelated upperdir also refuses.
    let work_only = "rw,lowerdir=/l,upperdir=/tmp/up,workdir=/srv/rs/k/work";
    assert_eq!(
        check_bare(&overlay_table(ROOT, ancestor_cover, work_only), "/x/view"),
        overlay_write("/x/view/sub", "/srv/rs/k/work")
    );

    // Uncovered bind of run-states refuses; unrelated bind (uncovered or covered)
    // and non-component-prefix sibling (`/srv/rs-other`) are admitted.
    assert_eq!(
        check_bare(&overlay_table(ROOT, "", RS_LAYERS), "/x/view"),
        overlay_write("/x/view/sub", "/srv/rs/k/up")
    );
    assert_eq!(
        check_bare(&overlay_table("/home/u/src", "", RS_LAYERS), "/x/view"),
        Ok(())
    );
    assert_eq!(
        check_bare(
            &overlay_table("/home/u/src", ancestor_cover, RS_LAYERS),
            "/x/view"
        ),
        Ok(())
    );
    let sibling = "rw,lowerdir=/l,upperdir=/srv/rs-other/k/up,workdir=/srv/rs-other/k/work";
    assert_eq!(
        check_bare(&overlay_table(ROOT, ancestor_cover, sibling), "/x/view"),
        Ok(())
    );
}

/// #1091 ar22l, F1 (H6r stacked cover): an overlay whose `upperdir` resolved
/// through a bind of `run-states` at `/srv/rs` refuses after a later tmpfs
/// stacked at `/srv/rs` hides the bind, while `place_at` still names the cover.
/// Removal control: drop the hidden-prefix scan in `shows_by_walk_or_prefix`,
/// and this test fails admitting the stacked-cover table independently of the
/// ancestor-cover test.
#[test]
fn covered_overlay_layer_refuses_stacked_cover() {
    let stacked_cover = "6 5 0:60 / /srv/rs rw,relatime - tmpfs tmpfs rw\n";
    let covered = overlay_table(ROOT, stacked_cover, RS_LAYERS);
    let parsed = records(covered.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed, Path::new("/srv/rs/k/up")),
        Some(place((0, 60), "/k/up"))
    );
    assert_eq!(
        check_bare(&covered, "/x/view"),
        overlay_write("/x/view/sub", "/srv/rs/k/up")
    );
}

/// #1091 ar22l, F1 (H7r ancestor cover): a bound loop device opened through a
/// bind of `run-states` at `/mnt/a` refuses under the XFS `logdev` fixture
/// after a covering tmpfs at `/mnt` hides the bind, while `place_at` still
/// returns the walk's own answer on the cover. Uncovered controls and snap
/// backings under `/var/lib/snapd/snaps` on an unshadowed root keep their
/// verdicts. Removal control: drop the hidden-prefix scan in
/// `shows_by_walk_or_prefix`, and this test fails admitting the covered table.
#[test]
fn covered_loop_backing_refuses_ancestor_cover() {
    let ancestor_cover = "6 1 0:60 / /mnt rw,relatime - tmpfs tmpfs rw\n";
    let backing = "/mnt/a/k/log.img";

    // H7r ancestor cover at `/mnt`: refused; H6's walk still names the cover.
    let covered = loop_table(ROOT, "/mnt/a", ancestor_cover);
    let parsed = records(covered.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed, Path::new(backing)),
        Some(place((0, 60), "/a/k/log.img"))
    );
    assert_eq!(
        check_loop(&covered, "loop4", backing),
        loop_refused("loop4", backing)
    );

    // Uncovered bind of run-states refuses; unrelated bind (uncovered or covered) is admitted.
    assert_eq!(
        check_loop(&loop_table(ROOT, "/mnt/a", ""), "loop4", backing),
        loop_refused("loop4", backing)
    );
    assert_eq!(
        check_loop(&loop_table("/home/u/src", "/mnt/a", ""), "loop4", backing),
        Ok(())
    );
    assert_eq!(
        check_loop(
            &loop_table("/home/u/src", "/mnt/a", ancestor_cover),
            "loop4",
            backing
        ),
        Ok(())
    );

    // Snap backings under `/var/lib/snapd/snaps` on an unshadowed root stay admitted,
    // both on a bare root and alongside unrelated covered binds elsewhere.
    let snap = "/var/lib/snapd/snaps/core22_1.snap";
    assert_eq!(check_loop(BASE_ROOT, "loop0", snap), Ok(()));
    assert_eq!(check_loop(&covered, "loop0", snap), Ok(()));
}

/// #1091 ar22l, F1 (H7r stacked covers): a bound loop device opened through a
/// bind of `run-states` at `/mnt/a` (or correctness's `/srv/images`) refuses
/// under the XFS `logdev` fixture after a stacked tmpfs hides the bind, while
/// `place_at` still names the cover. Removal control: drop the hidden-prefix
/// scan in `shows_by_walk_or_prefix`, and this test fails admitting the
/// stacked-cover table independently of the ancestor-cover test.
#[test]
fn covered_loop_backing_refuses_stacked_cover() {
    let stacked_cover = "6 5 0:60 / /mnt/a rw,relatime - tmpfs tmpfs rw\n";
    let backing = "/mnt/a/k/log.img";

    let covered = loop_table(ROOT, "/mnt/a", stacked_cover);
    let parsed = records(covered.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed, Path::new(backing)),
        Some(place((0, 60), "/k/log.img"))
    );
    assert_eq!(
        check_loop(&covered, "loop4", backing),
        loop_refused("loop4", backing)
    );

    // Correctness's `/srv/images` stacked-cover table also refuses.
    let srv_images = loop_table(
        ROOT,
        "/srv/images",
        "6 5 0:60 / /srv/images rw,relatime - tmpfs tmpfs rw\n",
    );
    assert_eq!(
        check_loop(&srv_images, "loop4", "/srv/images/k/log.img"),
        loop_refused("loop4", "/srv/images/k/log.img")
    );
}
