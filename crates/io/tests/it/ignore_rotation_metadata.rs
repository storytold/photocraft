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

/// One RIFF chunk, padded to an even length.
fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A 40×24 WebP tagged Orientation = 6, still or as an animation of two frames.
fn webp_tagged_6(animated: bool) -> Vec<u8> {
    let img = Image::from_u8(40, 24, ChannelLayout::Rgb, vec![120; 40 * 24 * 3]).unwrap();
    let still = photocraft_codecs::encode(&img, Format::WebP, &EncodeOptions::default()).unwrap();
    // The encoder's image chunk (`VP8 ` or `VP8L`), wherever it stands in the file.
    let mut at = 12;
    let image = loop {
        let len = u32::from_le_bytes(still[at + 4..at + 8].try_into().unwrap()) as usize;
        let end = at + 8 + len + len % 2;
        if still[at..].starts_with(b"VP8 ") || still[at..].starts_with(b"VP8L") {
            break &still[at..end];
        }
        at = end;
    };
    let size = [39, 0, 0, 23, 0, 0]; // 40 × 24, each less one, in 24 bits.
    let mut body = b"WEBP".to_vec();
    let flags = if animated { 0x0A } else { 0x08 }; // EXIF, and the animation flag.
    body.extend(chunk(b"VP8X", &[&[flags, 0, 0, 0], &size[..]].concat()));
    if animated {
        body.extend(chunk(b"ANIM", &[0; 6]));
        let frame = chunk(b"ANMF", &[&[0; 6], &size[..], &[100, 0, 0, 0], image].concat());
        body.extend_from_slice(&frame);
        body.extend_from_slice(&frame);
    } else {
        body.extend_from_slice(image);
    }
    body.extend(chunk(b"EXIF", &exif(6)));
    chunk(b"RIFF", &body)
}

#[test]
fn on_a_still_webp_opens_as_stored_and_an_animated_one_upright() {
    let on = ImportOptions { ignore_rotation: true, ..Default::default() };
    let landscape = |animated, opts: &ImportOptions| {
        let d = import_with_options("turned.webp", &webp_tagged_6(animated), opts).unwrap().document;
        d.size.width > d.size.height
    };
    assert!(!landscape(false, &ImportOptions::default()), "still, setting off: upright");
    assert!(landscape(false, &on), "still, setting on: as stored");
    assert!(!landscape(true, &ImportOptions::default()), "animated, setting off: upright");
    assert!(!landscape(true, &on), "animated, setting on: upright");
}
