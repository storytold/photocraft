//! The previews Manually Set EV shows: linear sources (OpenEXR) are sRGB-encoded before they become 8-bit codes, as
//! the canvas shows them; sources that hold encoded values (PNG) keep their codes.

use photocraft_codecs::{ChannelLayout, Format, Image};

use super::hdr_sources;

/// Writes `image` as `name` in `dir` (each test's own temporary folder, removed when its guard drops).
fn write(dir: &tempfile::TempDir, name: &str, image: &Image, format: Format) -> String {
    let path = dir.path().join(name).to_string_lossy().into_owned();
    std::fs::write(&path, photocraft_codecs::encode(image, format, &Default::default()).unwrap()).unwrap();
    path
}

#[test]
fn linear_exr_previews_are_srgb_encoded() {
    let grey = |v: f32| Image::from_f32(2, 1, ChannelLayout::Rgba, &[v, v, v, 1.0, v, v, v, 1.0]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = [write(&dir, "dark.exr", &grey(0.18), Format::OpenExr), write(&dir, "bright.exr", &grey(0.72), Format::OpenExr)];
    let sources = hdr_sources(&crate::session(), &paths, 4).unwrap();
    let expected = |v: f32| (photocraft_color::convert::linear_to_srgb(v) * 255.0).round() as u8;
    assert_eq!(sources[0].preview[..4], [expected(0.18), expected(0.18), expected(0.18), 255], "linear 0.18 shows as sRGB, not code 46");
    assert_eq!(sources[1].preview[..4], [expected(0.72), expected(0.72), expected(0.72), 255]);
}

#[test]
fn encoded_png_previews_keep_their_codes() {
    let grey = |v: u8| Image::from_u8(2, 1, ChannelLayout::Rgba, vec![v, v, v, 255, v, v, v, 255]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let paths = [write(&dir, "dark.png", &grey(46), Format::Png), write(&dir, "bright.png", &grey(200), Format::Png)];
    let sources = hdr_sources(&crate::session(), &paths, 4).unwrap();
    assert_eq!(sources[0].preview[..4], [46, 46, 46, 255]);
    assert_eq!(sources[1].preview[..4], [200, 200, 200, 255]);
}
