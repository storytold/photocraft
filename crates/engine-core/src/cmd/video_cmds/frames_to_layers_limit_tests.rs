//! #26747: Video Frames to Layers makes at most 500 layers in its new document (#26742). Longer footage imports its
//! first 500 frames and the result says so; with `askOverLimit` it opens nothing, so a caller can ask first.

use super::*;
use photocraft_codecs::web::{GifFrame, encode_gif_animated};
use serde_json::{Value, json};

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

/// The 8-bit colour of the layers named "Layer N", by N, in the active document.
fn frame_layers(s: &Session) -> Vec<(usize, [u8; 3])> {
    let doc = &s.active().unwrap().doc;
    let mut found: Vec<(usize, [u8; 3])> = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| {
            let n: usize = l.name.strip_prefix("Layer ")?.parse().ok()?;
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
    let r = s.execute(COMMAND, json!({"path": footage("over", 600)})).unwrap();
    assert_eq!((r["layers"].as_u64(), r["frames"].as_u64(), r["limit"].as_u64()), (Some(500), Some(600), Some(500)), "{r}");
    assert_eq!(r["limited"], true, "{r}");
    let note = r["note"].as_str().expect("a note about the frames left out");
    assert!(note.contains("600") && note.contains("500"), "{note}");

    assert_eq!(s.documents().len(), 2, "the frames opened as a second document");
    assert_eq!(s.active().unwrap().doc.layer_count(), 500);
    let layers = frame_layers(&s);
    let expected: Vec<(usize, [u8; 3])> = (0..500).map(|i| (i + 1, level(i))).collect();
    assert_eq!(layers, expected, "the first 500 frames, in order");
}

#[test]
fn footage_at_the_limit_imports_whole_with_nothing_about_a_limit() {
    for ask in [false, true] {
        let mut s = session();
        let r = s.execute(COMMAND, json!({"path": footage("at", 500), "askOverLimit": ask})).unwrap();
        assert_eq!((r["layers"].as_u64(), r["frames"].as_u64()), (Some(500), Some(500)), "{r}");
        for key in ["limited", "limit", "note", "overLimit"] {
            assert!(r.get(key).is_none(), "`{key}` in {r}");
        }
        assert_eq!(s.active().unwrap().doc.layer_count(), 500, "askOverLimit {ask}");
        assert_eq!(s.documents().len(), 2, "askOverLimit {ask}");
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
    assert_eq!((s.documents().len(), after.history.past_len()), (1, history), "no document opens and no history step");

    // The answer Continue: the same import without the question, in a new document.
    let r = s.execute(COMMAND, json!({"path": &path})).unwrap();
    assert_eq!(r["layers"], 500);
    assert_eq!(s.documents().len(), 2);
    assert_eq!(s.active().unwrap().doc.layer_count(), 500);

    let layers = s.active().unwrap().doc.layer_count();
    let documents = s.documents().len();
    for bad in [json!("yes"), Value::Null] {
        let err = s.execute(COMMAND, json!({"path": &path, "askOverLimit": bad})).unwrap_err().to_string();
        assert!(err.contains("askOverLimit"), "{bad}: {err}");
    }
    assert_eq!((s.active().unwrap().doc.layer_count(), s.documents().len()), (layers, documents), "a refused call imports nothing");
}

#[test]
fn a_recorded_import_keeps_no_question_and_plays_capped() {
    let mut s = session();
    s.execute("actions.record", json!({"name": "Import"})).unwrap();
    let path = footage("record", 3);
    s.execute(COMMAND, json!({"path": &path, "askOverLimit": true})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Import"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([[COMMAND, {"path": &path}]]));

    // The same folder holds more footage when the action is played.
    assert_eq!(footage("record", 600), path);
    let documents = s.documents().len();
    s.execute("actions.play", json!({"action": "Import"})).unwrap();
    assert_eq!(s.documents().len(), documents + 1, "the step opens a document");
    assert_eq!(s.active().unwrap().doc.layer_count(), 500);
}

#[test]
fn a_call_that_only_asks_records_no_step() {
    let mut s = session();
    let path = footage("asked", 501);
    s.execute("actions.record", json!({"name": "Asked"})).unwrap();
    let r = s.execute(COMMAND, json!({"path": &path, "askOverLimit": true})).unwrap();
    assert_eq!(r["overLimit"], true, "{r}");
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Asked"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([]));
}

#[test]
fn a_floating_selection_drops_only_when_frames_are_imported() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 2, 2), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    let path = footage("float", 501);
    let st = s.active().unwrap();
    let (doc, history) = (st.doc.clone(), st.history.past_len());
    let offset = |s: &Session| crate::float_cmds::floating(&s.documents()[0]).map(|f| f.offset);

    let r = s.execute(COMMAND, json!({"path": &path, "askOverLimit": true})).unwrap();
    assert_eq!(r["overLimit"], true, "{r}");
    assert!(s.execute(COMMAND, json!({"path": format!("{path}.missing")})).is_err());
    let st = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&st.doc, &doc), "neither changes the document");
    assert_eq!((st.history.past_len(), offset(&s)), (history, Some((4, 0))), "and the piece floats on");

    // The import opens its frames as a new document: the open one keeps its piece, floating, and gets no step (#26742).
    s.execute(COMMAND, json!({"path": &path, "coalesce": "import"})).unwrap();
    assert_eq!(s.documents().len(), 2);
    let open = &s.documents()[0];
    assert!(std::sync::Arc::ptr_eq(&open.doc, &doc), "the open document is as it was");
    assert_eq!((open.history.past_len(), offset(&s)), (history, Some((4, 0))), "the piece floats on, with no History step");
}
