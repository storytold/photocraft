//! #28473: the document tab names a spot channel targeted in a flat RGB document, and a lone ink without dots.
//! Several inks are in `tab_title_multichannel_tests.rs`.

use serde_json::json;

use super::tab_title_at;
use crate::PhotocraftApp;

fn flat() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "name": "oracle"})).unwrap();
    app
}

#[test]
fn a_spot_channel_targeted_in_a_flat_document_is_named() {
    let mut app = flat();
    app.run("channel.newSpot", json!({"name": "Ink"})).unwrap();
    app.run("channel.target", json!({"channel": 0})).unwrap();
    assert_eq!(tab_title_at(&app, 0, 100.0), "oracle @ 100% (Ink/8)");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(tab_title_at(&app, 0, 100.0), "oracle @ 100% (RGB/8)");
}

#[test]
fn a_document_with_one_ink_shows_no_dots() {
    let mut app = flat();
    app.run("image.mode.grayscale", json!({})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let st = app.session.active().unwrap();
    assert!(st.channel_view.all_inks && st.doc.channels.len() == 1, "the conversion targets every ink, here one");
    assert_eq!(tab_title_at(&app, 0, 100.0), format!("oracle @ 100% ({}/8)", st.doc.channels[0].name));
}
