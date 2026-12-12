//! Artboards to PDF's JPEG Quality (#13652): it starts at 8, and quality 12 writes the colour
//! without chroma subsampling. Other qualities keep the codec's 2x2 sampling.

use super::pdf_overlapping_areas_tests::paint;
use super::*;
use photocraft_geom::Rect;

const CMD: &str = "file.export.artboardsToPdf";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 150, "depth": 8, "resolution": 72, "background": "transparent"})).unwrap();
    let board = s.execute("layer.new.artboard", json!({"rect": [0, 0, 200, 150], "name": "Board", "background": "white"})).unwrap()["layer"].as_u64().unwrap();
    paint(&mut s, board, "Red", Rect::new(20, 20, 120, 100), [220, 30, 30]);
    s
}

/// The PDF `params` write: its bytes, or the command's error.
fn export(s: &mut Session, tag: &str, mut params: Value) -> Result<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("photocraft-pdf-quality-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = join(&dir.to_string_lossy(), "boards.pdf");
    params["path"] = json!(path);
    let r = s.execute(CMD, params);
    let bytes = std::fs::read(&path);
    let _ = std::fs::remove_dir_all(&dir);
    r.map(|_| bytes.unwrap())
}

/// The JPEG page image's first-component sampling factors `(h, v)`, read from its frame header.
fn luma_sampling(pdf: &[u8]) -> (u8, u8) {
    let at = pdf.windows(2).position(|w| w == [0xff, 0xc0] || w == [0xff, 0xc1] || w == [0xff, 0xc2]).expect("a JPEG frame header");
    // Marker, length (2), precision, height (2), width (2), components, then id, sampling, table.
    let hv = pdf[at + 2 + 2 + 1 + 2 + 2 + 1 + 1];
    (hv >> 4, hv & 15)
}

#[test]
fn quality_twelve_pages_have_no_chroma_subsampling_and_the_default_keeps_it() {
    let mut s = session();
    assert_eq!(luma_sampling(&export(&mut s, "default", json!({})).unwrap()), (2, 2));
    assert_eq!(luma_sampling(&export(&mut s, "eleven", json!({"quality": 11})).unwrap()), (2, 2));
    assert_eq!(luma_sampling(&export(&mut s, "twelve", json!({"quality": 12})).unwrap()), (1, 1));
    // A quality past the range clamps to 12.
    assert_eq!(luma_sampling(&export(&mut s, "huge", json!({"quality": 99})).unwrap()), (1, 1));
}

#[test]
fn the_default_quality_is_eight_not_ten() {
    let mut s = session();
    let default = export(&mut s, "d", json!({})).unwrap();
    assert!(default == export(&mut s, "eight", json!({"quality": 8})).unwrap(), "no quality writes the same file as quality 8");
    assert!(default != export(&mut s, "ten", json!({"quality": 10})).unwrap(), "not the old default of 10");
}

#[test]
fn a_bad_quality_never_panics() {
    let mut s = session();
    for q in [json!("abc"), json!(f64::NAN), json!(1e300), json!(-5)] {
        let _ = export(&mut s, "bad", json!({"quality": q}));
    }
}
