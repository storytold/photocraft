//! #26747: Video Frames to Layers makes at most 500 layers. Longer footage imports its first 500
//! frames and the result says so; with `askOverLimit` it changes nothing, so a caller can ask first.

use super::*;
use photocraft_codecs::web::{GifFrame, encode_gif_animated};
use serde_json::json;

const COMMAND: &str = "file.import.videoFramesToLayers";

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
    s
}

/// The red level frame `i` is filled with: frames 0 to 599 each get their own.
fn level(i: usize) -> [u8; 3] {
    [(i % 256) as u8, (i / 256) as u8 * 80, 0]
}

/// A 4x4 GIF of `count` frames, frame `i` filled with [`level`]`(i)`.
fn footage(name: &str, count: usize) -> String {
    let dir = std::env::temp_dir().join(format!("pc-ftl-limit-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let frames: Vec<GifFrame> = (0..count).map(|i| GifFrame { indices: vec![0; 16], palette: vec![level(i)], transparent: None, delay_cs: 3 }).collect();
    let path = dir.join("clip.gif");
    std::fs::write(&path, encode_gif_animated(4, 4, &frames, true).unwrap()).unwrap();
    path.to_string_lossy().into_owned()
}

/// The 8-bit colour of the layers named "Frame N", by N.
fn frame_layers(s: &Session) -> Vec<(usize, [u8; 3])> {
    let doc = &s.active().unwrap().doc;
    let mut found: Vec<(usize, [u8; 3])> = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| {
            let n: usize = l.name.strip_prefix("Frame ")?.parse().ok()?;
            let LayerContent::Raster(surface) = &l.content else { return None };
            let px = surface.pixel(1, 1);
            Some((n, [0, 1, 2].map(|c| (px[c] * 255.0).round() as u8)))
        })
        .collect();
    found.sort();
    found
}

#[test]
fn footage_over_the_limit_imports_its_first_500_frames_and_says_so() {
    let mut s = session();
    let before = s.active().unwrap().doc.layer_count();
    let r = s.execute(COMMAND, json!({"path": footage("over", 600)})).unwrap();
    assert_eq!((r["layers"].as_u64(), r["frames"].as_u64(), r["limit"].as_u64()), (Some(500), Some(600), Some(500)), "{r}");
    assert_eq!(r["limited"], true, "{r}");
    let note = r["note"].as_str().expect("a note about the frames left out");
    assert!(note.contains("600") && note.contains("500"), "{note}");

    assert_eq!(s.active().unwrap().doc.layer_count(), before + 500);
    let layers = frame_layers(&s);
    let expected: Vec<(usize, [u8; 3])> = (0..500).map(|i| (i + 1, level(i))).collect();
    assert_eq!(layers, expected, "the first 500 frames, in order");
}

#[test]
fn footage_at_the_limit_imports_whole_with_nothing_about_a_limit() {
    for ask in [false, true] {
        let mut s = session();
        let before = s.active().unwrap().doc.layer_count();
        let r = s.execute(COMMAND, json!({"path": footage("at", 500), "askOverLimit": ask})).unwrap();
        assert_eq!((r["layers"].as_u64(), r["frames"].as_u64()), (Some(500), Some(500)), "{r}");
        for key in ["limited", "limit", "note", "overLimit"] {
            assert!(r.get(key).is_none(), "`{key}` in {r}");
        }
        assert_eq!(s.active().unwrap().doc.layer_count(), before + 500, "askOverLimit {ask}");
    }
}

#[test]
fn asking_first_leaves_the_document_alone_over_the_limit() {
    let mut s = session();
    let path = footage("ask", 501);
    let before = s.active().unwrap();
    let (doc, history) = (before.doc.clone(), before.history.past_len());
    let r = s.execute(COMMAND, json!({"path": &path, "askOverLimit": true})).unwrap();
    assert_eq!((r["overLimit"].as_bool(), r["layers"].as_u64(), r["frames"].as_u64(), r["limit"].as_u64()), (Some(true), Some(0), Some(501), Some(500)), "{r}");
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &doc), "no layer is added before the answer");
    assert_eq!(after.history.past_len(), history, "and no history step");

    // The answer Continue: the same import without the question, one undoable step.
    let r = s.execute(COMMAND, json!({"path": &path})).unwrap();
    assert_eq!(r["layers"], 500);
    assert_eq!(s.active().unwrap().history.past_len(), history + 1);

    let err = s.execute(COMMAND, json!({"path": &path, "askOverLimit": "yes"})).unwrap_err().to_string();
    assert!(err.contains("askOverLimit"), "{err}");
}
