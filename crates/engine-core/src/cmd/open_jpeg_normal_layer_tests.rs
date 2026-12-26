//! #31680: Preferences › File Handling › Open JPEG without Background layer. With it on, a JPEG opens with one normal
//! layer named after the file. Other formats, and the JPEGs other commands read, keep their Background layer.

use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
use photocraft_doc::{BlendMode, Document};
use serde_json::json;

use crate::Session;

fn image(layout: ChannelLayout, format: Format) -> Vec<u8> {
    let img = Image::from_u8(8, 6, layout, vec![120; 8 * 6 * layout.channels()]).unwrap();
    encode(&img, format, &EncodeOptions::default()).unwrap()
}

fn open(s: &mut Session, name: &str, bytes: &[u8], as_ext: Option<&str>) {
    crate::file_cmds::open_bytes_as(s, name, bytes, as_ext, None).unwrap();
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn has_background(d: &Document) -> bool {
    d.layers.len() == 1 && d.background().is_some()
}

#[test]
fn a_jpeg_opens_with_a_normal_layer_named_after_the_file() {
    let mut s = crate::session();
    let rgb = image(ChannelLayout::Rgb, Format::Jpeg);
    open(&mut s, "photo.jpg", &rgb, None);
    assert!(has_background(doc(&s)), "off, the default");

    s.execute("prefs.set", json!({"path": "fileHandling.openJpegWithoutBackground", "value": true})).unwrap();
    let gray = image(ChannelLayout::Gray, Format::Jpeg);
    let cmyk = image(ChannelLayout::Cmyk, Format::Jpeg);
    // The last one is opened with Open As, which decodes it under another extension.
    for (name, bytes, as_ext) in [("rgb.jpg", &rgb, None), ("gray.jpeg", &gray, None), ("cmyk.jpg", &cmyk, None), ("photo.dat", &rgb, Some("jpg"))] {
        open(&mut s, name, bytes, as_ext);
        let [layer] = doc(&s).layers.as_slice() else { panic!("{name}: one layer") };
        assert_eq!(layer.name, name);
        assert_eq!(layer.locks, Default::default(), "{name}");
        assert_eq!((layer.opacity, layer.blend), (1.0, BlendMode::Normal), "{name}");
        assert!(!s.active().unwrap().is_dirty() && !s.undo(), "{name}: saved, with no step after Open");
    }
    open(&mut s, "flat.png", &image(ChannelLayout::Rgb, Format::Png), None);
    assert!(has_background(doc(&s)), "PNG");
    open(&mut s, "flat.tif", &image(ChannelLayout::Rgb, Format::Tiff), None);
    assert!(has_background(doc(&s)), "TIFF");
}

/// Batch copies the user's preferences for some of its options, so it must drop this one there.
#[test]
fn batch_keeps_the_background_layer() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("photo.jpg");
    std::fs::write(&input, image(ChannelLayout::Rgb, Format::Jpeg)).unwrap();
    let output = dir.path().join("out");
    let mut s = crate::session();
    s.execute("prefs.set", json!({"path": "fileHandling.openJpegWithoutBackground", "value": true})).unwrap();
    let params = json!({"input": [input], "output": output, "format": "psd", "steps": [], "suppressWarnings": true});
    let result = s.execute("file.automate.batch", params).unwrap();
    assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
    let saved = photocraft_io::import("photo.psd", &std::fs::read(output.join("photo.psd")).unwrap()).unwrap().document;
    assert!(has_background(&saved), "{:?}", saved.layers.iter().map(|l| &l.name).collect::<Vec<_>>());
}
