//! #30967: File › Place Embedded, Place Linked and a canvas drop are refused in a Bitmap document
//! with a message naming the mode, leaving layers and History unchanged. Indexed Color keeps its
//! refusal, while RGB, Grayscale, CMYK and Lab still accept a place.

use std::sync::Arc;

use photocraft_color::ColorMode;
use serde_json::{Value, json};

use crate::file_cmds::{place_bytes, place_refusal};
use crate::{Result, Session};

fn red_png(w: u32, h: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((w * h * 3) as usize);
    for _ in 0..(w * h) {
        pixels.extend_from_slice(&[220, 30, 30]);
    }
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, pixels).unwrap();
    photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

fn png_file(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-place-bitmap-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("red.png");
    std::fs::write(&path, red_png(40, 30)).unwrap();
    path
}

fn bitmap_doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "mode": "bitmap", "depth": 1, "background": "white"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Bitmap);
    s
}

fn assert_refused(s: &mut Session, expected_mode: &str, what: &str, f: impl FnOnce(&mut Session) -> Result<Value>) {
    let doc = Arc::clone(&s.active().unwrap().doc);
    let history = s.active().unwrap().history.entries();
    let err = f(s).expect_err(what).to_string();
    assert!(err.contains(expected_mode), "{what}: expected refusal naming {expected_mode:?}, got {err:?}");
    assert!(Arc::ptr_eq(&doc, &s.active().unwrap().doc), "{what}: document changed");
    assert_eq!(s.active().unwrap().history.entries(), history, "{what}: History changed");
}

#[test]
fn place_embedded_and_linked_are_refused_in_a_bitmap_document() {
    let path = png_file("cmds");
    let mut s = bitmap_doc();
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        assert_refused(&mut s, "Bitmap", cmd, |s| s.execute(cmd, json!({"path": path.to_string_lossy()})));
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A refused place leaves a floating selection floating: no drop, no Move step, the selection where it was.
fn assert_refused_keeps_floating(mut s: Session, expected_mode: &str) {
    let path = png_file(&format!("float-{expected_mode}").replace(' ', "-"));
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    s.execute("select.float", json!({"dx": 15, "dy": 0})).unwrap();
    assert!(s.active().unwrap().floating.is_some(), "{expected_mode}: the selection floats");
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        let selection = s.active().unwrap().doc.selection.clone();
        assert_refused(&mut s, expected_mode, cmd, |s| s.execute(cmd, json!({"path": path.to_string_lossy()})));
        let st = s.active().unwrap();
        assert!(st.floating.is_some(), "{expected_mode} {cmd}: the piece was dropped");
        assert_eq!(st.floating.as_ref().unwrap().offset, (15, 0), "{expected_mode} {cmd}: the piece moved");
        assert_eq!(st.doc.selection.is_some(), selection.is_some(), "{expected_mode} {cmd}: the selection changed");
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_refused_place_leaves_a_floating_selection_floating() {
    assert_refused_keeps_floating(bitmap_doc(), "Bitmap");
    let mut indexed = crate::session();
    indexed.execute("file.new", json!({"width": 200, "height": 100, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_refused_keeps_floating(indexed, "Indexed Color");
}

#[test]
fn canvas_drop_bytes_paths_are_refused_in_a_bitmap_document() {
    let mut s = bitmap_doc();
    let refusal = place_refusal(&s.active().unwrap().doc).expect("Bitmap documents refuse placing");
    assert!(refusal.contains("Bitmap"), "place_refusal should name Bitmap, got {refusal:?}");
    assert_refused(&mut s, "Bitmap", "place_bytes", |s| place_bytes(s, "red.png", red_png(40, 30), None, &json!({})));
    assert_refused(&mut s, "Bitmap", "start_place_bytes", |s| s.start_place_bytes("red.png", red_png(40, 30), None, json!({})).map(|_| Value::Null));
}

#[test]
fn indexed_keeps_refusal_and_other_modes_keep_placing() {
    let path = png_file("modes");

    let mut indexed = crate::session();
    indexed.execute("file.new", json!({"width": 200, "height": 100, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    indexed.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"})).unwrap();
    assert_eq!(indexed.active().unwrap().doc.mode, ColorMode::Indexed);
    assert!(place_refusal(&indexed.active().unwrap().doc).is_some_and(|r| r.contains("Indexed Color")));
    for cmd in ["file.placeEmbedded", "file.placeLinked"] {
        assert_refused(&mut indexed, "Indexed Color", cmd, |s| s.execute(cmd, json!({"path": path.to_string_lossy()})));
    }

    for (mode, depths) in [("rgb", &[8, 16, 32][..]), ("grayscale", &[8, 16, 32]), ("cmyk", &[8, 16]), ("lab", &[8, 16])] {
        for &depth in depths {
            for cmd in ["file.placeEmbedded", "file.placeLinked"] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 200, "height": 100, "mode": mode, "depth": depth, "background": "white"})).unwrap();
                let before_mode = s.active().unwrap().doc.mode;
                let before_depth = s.active().unwrap().doc.depth;
                let layers = s.active().unwrap().doc.layer_count();
                s.execute(cmd, json!({"path": path.to_string_lossy()})).unwrap_or_else(|e| panic!("{mode} {depth}-bit {cmd}: {e}"));
                let doc = &s.active().unwrap().doc;
                assert!(doc.layer_count() > layers, "{mode} {depth}-bit {cmd}: expected placed layer");
                assert_eq!(doc.mode, before_mode, "{mode} {depth}-bit {cmd}: mode changed");
                assert_eq!(doc.depth, before_depth, "{mode} {depth}-bit {cmd}: depth changed");
            }
        }
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
