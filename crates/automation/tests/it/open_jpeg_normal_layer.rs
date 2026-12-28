//! #31680: the headless `doc.open` builds its own import options, so it has to pass on Preferences › File Handling ›
//! Open JPEG without Background layer itself.

use photocraft_automation::Headless;
use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
use serde_json::json;

#[test]
fn doc_open_follows_the_preference() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    let img = Image::from_u8(8, 6, ChannelLayout::Rgb, vec![120; 8 * 6 * 3]).unwrap();
    std::fs::write(&path, encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap()).unwrap();
    let mut headless = Headless::trusted_local();
    let set = json!({"command": "prefs.set", "params": {"path": "fileHandling.openJpegWithoutBackground", "value": true}});
    headless.handle("engine.execute", set).unwrap();
    headless.handle("doc.open", json!({"path": path.to_str().unwrap()})).unwrap();
    let doc = &headless.session.active().unwrap().doc;
    assert!(doc.background().is_none());
    assert_eq!(doc.layers[0].name, "photo.jpg");
}
