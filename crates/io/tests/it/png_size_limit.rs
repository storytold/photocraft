//! A PNG over the decoder's size limits is refused with its size and the limit in words, not the
//! codec's raw "limit exceeded" text (#23713).

use std::sync::Arc;

use photocraft_io::{IoError, PngImport, import};

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 12);
    out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    let mut tagged = kind.to_vec();
    tagged.extend_from_slice(data);
    out.extend_from_slice(&tagged);
    out.extend_from_slice(&crc32fast::hash(&tagged).to_be_bytes());
    out
}

/// A `w` × `h` 8-bit gray PNG whose IDAT is an empty zlib stream: a few dozen bytes that declare
/// the size without any pixel data, so the test never allocates the image.
fn header_only(w: u32, h: u32) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend(chunk(b"IHDR", &ihdr));
    // zlib header, one empty stored block, adler32 of nothing.
    png.extend(chunk(b"IDAT", &[0x78, 0x01, 0x01, 0x00, 0x00, 0xff, 0xff, 0x00, 0x00, 0x00, 0x01]));
    png.extend(chunk(b"IEND", &[]));
    png
}

fn message(r: Result<impl Sized, IoError>) -> String {
    match r {
        Ok(_) => panic!("an oversized PNG opened"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn a_png_over_2_30_pixels_names_its_size_and_the_limit() {
    // 47,000 × 48,000 px, 2.26 GP, about the size of the file in #23713.
    let png = header_only(47_000, 48_000);
    let expected = "this PNG is 47,000 × 48,000 px, 2,256,000,000 pixels in total (2.26 gigapixels); PhotoCraft opens PNGs of up to 1,073,741,824 pixels in total (1.07 gigapixels, for example 32,768 × 32,768 px)";
    let e = message(import("big.png", &png));
    assert!(e.contains(expected), "{e}");
    assert!(!e.contains("limit exceeded"), "{e}");
    // The stepped import (the web build) says the same.
    let e = message(PngImport::new("big.png", &Arc::new(png)));
    assert!(e.contains(expected), "{e}");
}

#[test]
fn a_png_just_over_2_30_pixels_is_refused_and_one_at_it_is_not_refused_for_its_size() {
    // 32,769 × 32,768 is 2^30 + 32,768 px.
    let e = message(import("over.png", &header_only(32_769, 32_768)));
    assert!(
        e.contains(
            "this PNG is 32,769 × 32,768 px, 1,073,774,592 pixels in total (1.07 gigapixels); PhotoCraft opens PNGs of up to 1,073,741,824 pixels in total"
        ),
        "{e}"
    );
    // Exactly 2^30 px passes the size check and fails on its missing pixel data instead.
    let e = message(import("at.png", &header_only(32_768, 32_768)));
    assert!(!e.contains("PhotoCraft opens PNGs of up to"), "{e}");
}

#[test]
fn a_png_wider_than_the_side_limit_names_it() {
    let e = message(import("wide.png", &header_only(300_000, 1)));
    assert!(e.contains("this PNG is 300,000 × 1 px; PhotoCraft opens PNGs up to 262,144 px a side"), "{e}");
}

/// The pixel counts in `e` (the comma-grouped numbers followed by " pixels in total"), in order.
fn pixel_counts(e: &str) -> Vec<u64> {
    e.split(" pixels in total").filter_map(|before| before.rsplit(' ').next()).filter_map(|n| n.replace(',', "").parse().ok()).collect()
}

#[test]
fn a_png_within_the_side_limit_but_over_the_pixel_count_gives_both_counts_in_pixels() {
    // 32,000 × 39,000 px, the image in storytold/artcraft#3123: within the side limit but over the
    // pixel count, which shown next to the sides alone read as far larger than the image.
    let e = message(import("tall.png", &header_only(32_000, 39_000)));
    let counts = pixel_counts(&e);
    assert_eq!(counts.len(), 2, "{e}");
    assert!(counts[0] > counts[1], "the image's pixel count should read as over the limit: {e}");
}
