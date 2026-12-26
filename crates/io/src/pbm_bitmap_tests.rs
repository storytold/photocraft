//! #31000: a PBM file opens in Bitmap mode with one Background layer; the other portable maps open as before.

use photocraft_color::ColorMode;

use crate::import;

/// The first row of the opened picture, 1 for white.
fn first_row(bytes: &[u8]) -> (ColorMode, Vec<f32>) {
    let doc = import("a.pbm", bytes).unwrap().document;
    assert_eq!((doc.layers.len(), doc.layers[0].name.as_str()), (1, "Background"));
    assert!(doc.icc_profile.is_none());
    let surface = doc.layers[0].surface().unwrap();
    (doc.mode, (0..doc.size.width as i32).map(|x| surface.pixel(x, 0)[0]).collect())
}

#[test]
fn a_pbm_file_opens_in_bitmap_mode() {
    // A 1 bit is black. Rows of the binary form end on a whole byte.
    let row = vec![0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0];
    assert_eq!(first_row(b"P4\n10 2\n\xa0\x40\xff\xc0"), (ColorMode::Bitmap, row.clone()));
    assert_eq!(first_row(b"P1\n# a comment\n10 2\n1 0 1 0 0 0 0 0 0 1\n1111111111\n"), (ColorMode::Bitmap, row));
}

#[test]
fn gray_and_colour_maps_keep_their_mode() {
    assert_eq!(first_row(b"P5\n2 1\n255\n\x00\xff"), (ColorMode::Grayscale, vec![0.0, 1.0]));
    assert_eq!(first_row(b"P5\n2 1\n1\n\x00\x01"), (ColorMode::Grayscale, vec![0.0, 1.0]), "two levels are not a PBM");
    assert_eq!(first_row(b"P6\n1 1\n255\n\xff\x00\x00"), (ColorMode::Rgb, vec![1.0]));
}
