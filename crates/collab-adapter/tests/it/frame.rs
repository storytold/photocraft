//! Conformance cases for the bounded, compressed tile frame: round-trip, the encoded limit, the
//! split of a wide set, and every refusal the decoder promises before `apply` runs.

use photocraft_collab_adapter::{FrameError, Part, TileAddr, TileDelta, TileImage, TilePatch, decode, decode_batch, encode, encode_batch};
use photocraft_color::PixelFormat;
use photocraft_doc::LayerId;
use photocraft_geom::{TILE_SIZE, TileCoord};

const BPP: usize = 4;
const TILE_BYTES: usize = (TILE_SIZE as usize) * (TILE_SIZE as usize) * BPP;

fn noise(seed: u32, len: usize) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

fn addr(layer: u64, part: Part, tx: i32, ty: i32) -> TileAddr {
    TileAddr { layer: LayerId(layer), part, coord: TileCoord::new(tx, ty) }
}

fn patch(at: TileAddr, indices: Vec<u32>, seed: u32) -> TileDelta {
    let pixels = noise(seed, indices.len() * BPP);
    TileDelta::Patch { addr: at, patch: TilePatch { format: PixelFormat::RGBA8, default: vec![0, 0, 0, 0], indices, pixels } }
}

fn image(at: TileAddr, seed: u32) -> TileDelta {
    TileDelta::Replace { addr: at, image: TileImage { format: PixelFormat::RGBA8, default: vec![0, 0, 0, 0], bytes: noise(seed, TILE_BYTES) } }
}

fn varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// One patch tile in the payload layout, with the indices written as the given deltas.
fn patch_payload(deltas: &[u32], pixel_bytes: usize) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.push(0);
    payload.extend_from_slice(&7u64.to_le_bytes());
    payload.push(0);
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&[3, 0, 1]);
    payload.push(BPP as u8);
    payload.extend_from_slice(&[0, 0, 0, 0]);
    payload.extend_from_slice(&(deltas.len() as u32).to_le_bytes());
    for &delta in deltas {
        varint(&mut payload, delta);
    }
    payload.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
    payload.extend_from_slice(&vec![7u8; pixel_bytes]);
    payload
}

fn raw_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::new();
    frame.extend_from_slice(b"PCDF");
    frame.push(1);
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(&ruzstd::encoding::compress_to_vec(payload, ruzstd::encoding::CompressionLevel::Fastest));
    frame
}

#[test]
fn a_patch_round_trips_through_a_compressed_frame() {
    let tiles = vec![patch(addr(7, Part::Mask, 2, -1), vec![0, 1, 7, 256, 65_535], 11)];
    let frame = encode(&tiles, 64 * 1024).expect("a sparse patch fits");
    assert_eq!(decode(&frame, 64 * 1024).expect("the frame decodes"), tiles);
}

#[test]
fn a_whole_tile_round_trips() {
    let tiles = vec![image(addr(3, Part::Pixels, 0, 0), 5)];
    let frame = encode(&tiles, 4 * TILE_BYTES).expect("a tile fits its own frame");
    assert_eq!(decode(&frame, 4 * TILE_BYTES).expect("the frame decodes"), tiles);
}

#[test]
fn an_empty_set_round_trips_as_an_empty_frame() {
    let frame = encode(&[], 64).expect("an empty payload is small");
    assert!(decode(&frame, 64).expect("the frame decodes").is_empty());
    assert!(encode_batch(&[], 64).expect("an empty set needs no frames").is_empty());
}

#[test]
fn a_frame_over_the_encoded_limit_is_refused() {
    let indices = (0..4096u32).collect();
    let tiles = vec![patch(addr(1, Part::Pixels, 0, 0), indices, 3)];
    match encode(&tiles, 1024) {
        Err(FrameError::TooLarge { limit, .. }) => assert_eq!(limit, 1024),
        other => panic!("expected TooLarge, got {other:?}"),
    }
}

#[test]
fn a_wide_set_is_split_at_tile_boundaries() {
    let tiles: Vec<TileDelta> = (0..8).map(|i| patch(addr(1, Part::Pixels, i, 0), (0..256u32).collect(), 100 + i as u32)).collect();
    let limit = 4 * 1024;
    let frames = encode_batch(&tiles, limit).expect("each tile fits a frame");
    assert!(frames.len() > 1, "the set is wider than one frame");
    for frame in &frames {
        assert!(frame.len() <= limit, "frame of {} bytes over {limit}", frame.len());
    }
    assert_eq!(decode_batch(&frames, 64 * 1024).expect("the batch decodes"), tiles);
}

#[test]
fn a_tile_that_does_not_fit_alone_is_refused() {
    // Noisy whole-tile pixels do not compress under the limit, and one tile cannot be split.
    let tiles = vec![image(addr(2, Part::Pixels, 0, 0), 9)];
    match encode_batch(&tiles, 1024) {
        Err(FrameError::TileTooLarge { addr, limit, .. }) => {
            assert_eq!(addr.layer, LayerId(2));
            assert_eq!(limit, 1024);
        }
        other => panic!("expected TileTooLarge, got {other:?}"),
    }
}

#[test]
fn a_truncated_or_foreign_frame_is_refused() {
    let frame = encode(&[patch(addr(1, Part::Pixels, 0, 0), vec![0, 1], 1)], 1024).expect("a patch fits");
    assert_eq!(decode(&frame[..5], 1024), Err(FrameError::Truncated));
    let mut wrong_magic = frame.clone();
    wrong_magic[0] = b'X';
    assert_eq!(decode(&wrong_magic, 1024), Err(FrameError::Magic));
    let mut wrong_version = frame;
    wrong_version[4] = 9;
    assert_eq!(decode(&wrong_version, 1024), Err(FrameError::Version(9)));
}

#[test]
fn a_declared_payload_over_the_decoded_limit_is_refused_before_decoding() {
    let frame = encode(&[patch(addr(1, Part::Pixels, 0, 0), (0..64u32).collect(), 1)], 16 * 1024).expect("a patch fits");
    let declared = u32::from_le_bytes([frame[5], frame[6], frame[7], frame[8]]) as usize;
    assert!(declared > 0);
    match decode(&frame, declared - 1) {
        Err(FrameError::DecodedTooLarge { declared: seen, limit }) => {
            assert_eq!(seen as usize, declared);
            assert_eq!(limit, declared - 1);
        }
        other => panic!("expected DecodedTooLarge, got {other:?}"),
    }
}

#[test]
fn a_payload_that_expands_past_its_declared_length_is_refused() {
    // Four mebibytes of zeros compress to a few hundred bytes; the header declares four bytes.
    // The decoder must stop at the declaration instead of materialising the expansion.
    let mut payload = vec![0u8; 4 * 1024 * 1024];
    payload[..4].copy_from_slice(&0u32.to_le_bytes());
    let mut frame = raw_frame(&payload);
    frame[5..9].copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(decode(&frame, 8 * 1024 * 1024), Err(FrameError::Malformed("declared payload length")));
}

#[test]
fn a_truncated_compressed_stream_is_refused() {
    let frame = encode(&[patch(addr(1, Part::Pixels, 0, 0), (0..128u32).collect(), 4)], 16 * 1024).expect("a patch fits");
    let truncated = &frame[..frame.len() - 1];
    assert!(decode(truncated, 64 * 1024).is_err());
}

#[test]
fn a_patch_with_a_pixel_length_that_does_not_match_its_indices_is_refused() {
    let frame = raw_frame(&patch_payload(&[0], 5));
    assert_eq!(decode(&frame, 64 * 1024), Err(FrameError::Malformed("patch pixel length")));
}

#[test]
fn a_patch_index_outside_the_tile_is_refused() {
    let pixels = (TILE_SIZE as usize) * (TILE_SIZE as usize);
    let frame = raw_frame(&patch_payload(&[pixels as u32], 0));
    assert_eq!(decode(&frame, 64 * 1024), Err(FrameError::Malformed("patch index outside the tile")));
}

#[test]
fn indices_that_do_not_increase_are_refused() {
    let frame = raw_frame(&patch_payload(&[3, 0], 8));
    assert_eq!(decode(&frame, 64 * 1024), Err(FrameError::Malformed("patch indices are not strictly increasing")));
}

#[test]
fn a_whole_tile_of_the_wrong_length_is_refused() {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.push(1);
    payload.extend_from_slice(&7u64.to_le_bytes());
    payload.push(0);
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&[3, 0, 1]);
    payload.push(BPP as u8);
    payload.extend_from_slice(&[0, 0, 0, 0]);
    payload.extend_from_slice(&16u32.to_le_bytes());
    payload.extend_from_slice(&[0u8; 16]);
    let frame = raw_frame(&payload);
    assert_eq!(decode(&frame, 64 * 1024), Err(FrameError::Malformed("tile image length")));
}
