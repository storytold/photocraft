//! #25913: Preferences › File Handling › Ignore Rotation Metadata. Off, a JPEG stored landscape with
//! EXIF Orientation = 6 opens turned upright, as before; on, it opens as stored.

use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image};
use photocraft_io::{ImportOptions, import_with_options};

/// EXIF block with only an Orientation tag.
fn exif(o: u16) -> Vec<u8> {
    let mut v = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    v.extend_from_slice(&o.to_le_bytes());
    v.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    v
}

/// A 40×24 landscape JPEG (left half red, right half blue) tagged Orientation = 6.
fn landscape_tagged_6() -> Vec<u8> {
    let (w, h) = (40usize, 24usize);
    let mut px = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            px[(y * w + x) * 3..][..3].copy_from_slice(if x < w / 2 { &[220, 30, 30] } else { &[30, 30, 220] });
        }
    }
    let img = Image::from_u8(w as u32, h as u32, ChannelLayout::Rgb, px).unwrap();
    let jpeg = photocraft_codecs::encode(&img, Format::Jpeg, &EncodeOptions { jpeg_quality: 95, ..Default::default() }).unwrap();
    let mut seg = b"Exif\0\0".to_vec();
    seg.extend_from_slice(&exif(6));
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&((seg.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&seg);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn size(opts: &ImportOptions) -> (u32, u32) {
    let d = import_with_options("turned.jpg", &landscape_tagged_6(), opts).unwrap().document;
    (d.size.width, d.size.height)
}

#[test]
fn off_a_tagged_jpeg_opens_turned_upright() {
    let (w, h) = size(&ImportOptions::default());
    assert!(h > w, "turned to portrait: {w}×{h}");
}

#[test]
fn on_a_tagged_jpeg_opens_with_its_stored_width_and_height() {
    let (w, h) = size(&ImportOptions { ignore_rotation: true, ..Default::default() });
    assert_eq!((w, h), (40, 24), "the stored landscape, not turned");
}
