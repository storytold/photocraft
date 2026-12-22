//! #25913: the headless `doc.open` reads Preferences › File Handling › Ignore Rotation Metadata,
//! so a Revert in the same session keeps the shape the file opened in.

use photocraft_automation::Headless;
use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
use serde_json::json;

/// A landscape JPEG tagged with EXIF Orientation 6 (upright: portrait).
fn tagged_jpeg() -> Vec<u8> {
    let img = Image::from_u8(40, 24, ChannelLayout::Rgb, vec![120; 40 * 24 * 3]).unwrap();
    let jpeg = encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
    let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
    out.extend_from_slice(exif);
    out.extend_from_slice(&jpeg[2..]);
    out
}

#[test]
fn doc_open_and_revert_agree_on_the_orientation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tagged.jpg");
    std::fs::write(&path, tagged_jpeg()).unwrap();
    for ignore in [false, true] {
        let mut headless = Headless::trusted_local();
        let set = json!({"command": "prefs.set", "params": {"path": "fileHandling.ignoreRotationMetadata", "value": ignore}});
        headless.handle("engine.execute", set).unwrap();
        headless.handle("doc.open", json!({"path": path.to_str().unwrap()})).unwrap();
        let opened = headless.session.active().unwrap().doc.size;
        assert_eq!(opened.width > opened.height, ignore, "{opened:?}");
        headless.handle("engine.execute", json!({"command": "file.revert"})).unwrap();
        assert_eq!(headless.session.active().unwrap().doc.size, opened, "Revert, setting {ignore}");
    }
}
