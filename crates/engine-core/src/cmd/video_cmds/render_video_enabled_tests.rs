//! File › Export › Render Video is greyed while the document's only layer is the Background
//! (#18258), in any mode and depth, and available as soon as there is any other layer.

use serde_json::json;

use crate::Session;

const RENDER_VIDEO: &str = "file.export.renderVideo";

fn document(background: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "background": background})).unwrap();
    s
}

fn background_only() -> Session {
    document("white", 8)
}

fn assert_greyed(s: &mut Session, what: &str) {
    assert!(s.active().unwrap().doc.background().is_some(), "{what}: has a Background");
    assert!(!s.is_enabled(RENDER_VIDEO), "{what}: the menu entry is greyed");
    let listed = crate::commands::find(RENDER_VIDEO).map(|c| (c.enabled)(s));
    assert!(matches!(listed, Some(Err(_))), "{what}: the command list reports it disabled");
    // A fresh parent the test owns, so a leftover from another run or process can't fail the check below.
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("unused");
    let why = s.execute(RENDER_VIDEO, json!({"dir": dir.to_string_lossy()})).unwrap_err().to_string();
    assert!(why.ends_with(crate::layer_menu_cmds::GLOBAL_LIGHT_BACKGROUND_ONLY), "{what}: refused with the reason: {why}");
    assert!(!dir.exists(), "{what}: nothing is written");
}

fn assert_enabled(s: &Session, what: &str) {
    assert!(s.is_enabled(RENDER_VIDEO), "{what}: the menu entry is enabled");
}

#[test]
fn a_background_only_document_greys_render_video() {
    assert_greyed(&mut background_only(), "RGB 8");

    let mut indexed = background_only();
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_greyed(&mut indexed, "Indexed Color");

    let mut bitmap = background_only();
    bitmap.execute("image.mode.grayscale", json!({})).unwrap();
    bitmap.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    assert_greyed(&mut bitmap, "Bitmap");
}

#[test]
fn the_state_follows_the_layer_stack() {
    let mut s = background_only();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_enabled(&s, "a layer added");

    let bg = s.active().unwrap().doc.layers[0].id;
    s.active_mut().unwrap().set_active_layer(Some(bg));
    assert_enabled(&s, "the Background active, another layer present");

    s.execute("layer.flattenImage", json!({})).unwrap();
    assert_greyed(&mut s, "flattened");

    s.undo();
    assert_enabled(&s, "flatten undone");
}

#[test]
fn turning_the_only_layer_into_a_background_greys_it() {
    let mut s = document("transparent", 8);
    assert_eq!(s.active().unwrap().doc.layers.len(), 1);
    assert_enabled(&s, "one empty normal layer");
    s.execute("layer.new.backgroundFromLayer", json!({})).unwrap();
    assert_greyed(&mut s, "the only layer made the Background");
}

#[test]
fn hidden_layers_and_32_bit_documents_stay_enabled() {
    let mut s = document("transparent", 8);
    let id = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.hideLayers", json!({"layer": id.0})).unwrap();
    assert!(!s.active().unwrap().doc.layers[0].visible);
    assert_enabled(&s, "every layer hidden");

    assert_enabled(&document("transparent", 32), "32 bit with a layer");
    let mut deep = document("white", 32);
    deep.execute("layer.new.layer", json!({})).unwrap();
    assert_enabled(&deep, "32 bit, Background and a layer");
}

#[test]
fn no_document_stays_greyed() {
    let mut s = crate::session();
    assert!(!s.is_enabled(RENDER_VIDEO));
    assert!(s.execute(RENDER_VIDEO, json!({"dir": "unused"})).is_err());
}
