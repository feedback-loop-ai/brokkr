//! The bounded decoder's own outcomes, beside the probe's refusals of the
//! same frames (`brokkr-drivers`' `probe/tests/compressed.rs`): a read the
//! bound stops keeps its bytes and says there is more, and a read the caller
//! cut reads its last frame as the edge of that read, never as a frame cut
//! short.

use std::io::Read;
use std::path::Path;

use super::{unpack, Edge, Refused, Unpacked};

/// One of the probe's recorded streams, `brokkr-drivers`' fixtures, read at
/// run time: they live outside this crate, so no `include_bytes!` in `src/`
/// may reach them.
fn recorded(name: &str) -> Vec<u8> {
    let streams =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../brokkr-drivers/src/probe/measure/streams");
    std::fs::read(streams.join(name)).unwrap()
}

/// The controller's dsh skeleton and its zstd CLI 1.5.7 twin, one
/// checksummed frame.
fn skeleton() -> Vec<u8> {
    recorded("dsh-plain.jsonl")
}

fn packed() -> Vec<u8> {
    recorded("dsh-plain.jsonl.zstd")
}

/// A bound inside a frame keeps exactly the bound's bytes and says the
/// source holds more; a bound at a frame's end keeps every byte and says
/// nothing more.
#[test]
fn the_bound_keeps_its_bytes_and_says_there_is_more() {
    let (skeleton, packed) = (skeleton(), packed());
    let len = skeleton.len();
    let two = [&packed[..], &packed].concat();
    let both = [&skeleton[..], &skeleton].concat();
    let read = |packed: &[u8], bound: usize| unpack(packed, false, bound as u64).unwrap();
    assert_eq!(
        [read(&packed, 10), read(&two, len + 1), read(&two, 2 * len)],
        [
            Unpacked {
                bytes: skeleton[..10].to_vec(),
                past_bound: true
            },
            Unpacked {
                bytes: both[..len + 1].to_vec(),
                past_bound: true
            },
            Unpacked {
                bytes: both,
                past_bound: false
            },
        ]
    );
}

/// Input the caller cut ends its read: a frame it ends inside contributes
/// nothing, one it ends after is kept, and either way the source holds
/// more. The same input not cut is a frame cut short, refused.
#[test]
fn a_cut_read_ends_at_its_last_whole_frame() {
    let (skeleton, packed) = (skeleton(), packed());
    let two = [&packed[..], &packed].concat();
    let inside = &two[..packed.len() + 100];
    let read = |packed: &[u8]| unpack(packed, true, 1 << 20).unwrap();
    assert_eq!(
        [read(inside), read(&packed), read(&packed[..100])],
        [
            Unpacked {
                bytes: skeleton.clone(),
                past_bound: true
            },
            Unpacked {
                bytes: skeleton,
                past_bound: true
            },
            Unpacked {
                bytes: Vec::new(),
                past_bound: true
            },
        ]
    );
    let refused = unpack(inside, false, 1 << 20).unwrap_err();
    assert!(matches!(refused, Refused::Undecodable(_)), "{refused:?}");
}

/// A cut read still refuses a frame read whole that its checksum does not
/// vouch for, and bytes that are no frame at all: only running out of
/// the caller's input is the edge of the read.
#[test]
fn a_cut_read_still_refuses_what_it_read_whole() {
    let (skeleton, packed) = (skeleton(), packed());
    let mut corrupt = packed.clone();
    let last = corrupt.len() - 1;
    corrupt[last] ^= 1;
    let mut bare = packed[..packed.len() - 4].to_vec();
    bare[4] &= !0b100;
    let outcome = |packed: &[u8]| match unpack(packed, true, 1 << 20) {
        Err(Refused::Mismatch(_)) => "mismatch",
        Err(Refused::Unchecksummed) => "unchecksummed",
        Err(Refused::Undecodable(_)) => "undecodable",
        Ok(_) => "read",
    };
    assert_eq!(
        [
            outcome(&[&corrupt[..], &packed].concat()),
            outcome(&[&bare[..], &packed].concat()),
            outcome(&skeleton)
        ],
        ["mismatch", "unchecksummed", "undecodable"]
    );
}

/// Only a read that asks for bytes the spent source no longer holds
/// reaches its edge; a read into no room asks for nothing.
#[test]
fn an_empty_read_never_reaches_the_edge() {
    let mut edge = Edge {
        rest: &[],
        reached: false,
    };
    let empty = edge.read(&mut []).unwrap();
    let before = edge.reached;
    let asked = edge.read(&mut [0; 1]).unwrap();
    assert_eq!((empty, before, asked, edge.reached), (0, false, 0, true));
}
