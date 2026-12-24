//! New Video Layer from File is off in Indexed Color and Bitmap documents (#31255).

use serde_json::json;

use super::*;

const NEW: &str = "layer.videoLayers.newVideoLayerFromFile";

fn session(mode: &str, depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth})).unwrap();
    s
}

/// A document taken to a mode `file.new` doesn't offer.
fn converted(mode: &str, command: &str, params: Value) -> Session {
    let mut s = session(mode, 8);
    s.execute(command, params).unwrap();
    s
}

fn footage(test: &str) -> String {
    use photocraft_codecs::web::{GifFrame, encode_gif_animated};
    let path = std::env::temp_dir().join(format!("pc-video-modes-{}-{test}.gif", std::process::id()));
    let frame = |level: u8| GifFrame { indices: vec![0; 64], palette: vec![[level; 3]], transparent: None, delay_cs: 10 };
    std::fs::write(&path, encode_gif_animated(8, 8, &[frame(9), frame(99)], true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

#[test]
fn indexed_and_bitmap_documents_refuse_it_before_reading_the_file() {
    let bitmap = converted("gray", "image.mode.bitmap", json!({"method": "threshold"}));
    let indexed = converted("rgb", "image.mode.indexedColor", json!({}));
    for (mut s, reason) in [(bitmap, "not available in Bitmap mode"), (indexed, "not available in Indexed Color mode")] {
        assert!(!s.is_enabled(NEW), "{reason}");
        let before = s.active().unwrap().doc.clone();
        let states = s.active().unwrap().history.past_len();
        let error = s.execute(NEW, json!({"path": "/no/such/file.gif"})).unwrap_err();
        assert!(matches!(&error, EngineError::Disabled(..)), "{error}");
        assert!(error.to_string().contains(reason), "{error}");
        let state = s.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&state.doc, &before) && state.history.past_len() == states, "{reason}");
        assert!(s.is_enabled("layer.videoLayers.newBlankVideoLayer"), "the other commands stay as they were");
    }
}

#[test]
fn other_modes_take_the_layer_and_keep_their_mode_and_depth() {
    let path = footage("other");
    let mut sessions: Vec<Session> =
        [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("gray", 8), ("lab", 8)].map(|(mode, depth)| session(mode, depth)).into();
    sessions.push(converted("rgb", "image.mode.multichannel", json!({})));
    sessions.push(converted("gray", "image.mode.duotone", json!({})));
    for s in &mut sessions {
        let kind = |s: &Session| s.active().map(|state| (state.doc.mode, state.doc.depth));
        let before = kind(s);
        assert_eq!(s.execute(NEW, json!({"path": path})).unwrap()["frames"], 2, "{before:?}");
        assert_eq!(kind(s), before);
    }
}

#[test]
fn it_needs_a_document_and_comes_back_after_leaving_indexed_color() {
    assert!(!crate::session().is_enabled(NEW));
    let mut s = converted("rgb", "image.mode.indexedColor", json!({}));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.is_enabled(NEW));
}
