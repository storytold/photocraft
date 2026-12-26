//! A command that makes a new document leaves one that no file holds, so it counts as unsaved: closing it asks, and
//! crash recovery keeps it (reported for Photomerge in #14089).

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::Document;
use photocraft_geom::{Rect, Size};
use serde_json::{Value, json};

use crate::Session;

/// A flat RGB document: `fill` paints each rectangle over white.
fn flat(name: &str, w: u32, h: u32, fill: &[(Rect, [f32; 3])]) -> Document {
    let mut doc = Document::with_background(name, Size::new(w, h), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    let surf = doc.layers[0].surface_mut().unwrap();
    for (area, [r, g, b]) in fill {
        surf.fill_rect(*area, &[*r, *g, *b, 1.0][..surf.format().channels()]);
    }
    doc
}

fn session(docs: impl IntoIterator<Item = Document>) -> Session {
    let mut s = crate::session();
    for doc in docs {
        s.add_document(doc, None);
    }
    s
}

/// A document with a color picture and one alpha channel.
fn picture() -> Session {
    let mut s = session([flat("picture", 40, 30, &[(Rect::new(5, 5, 25, 20), [0.8, 0.3, 0.1])])]);
    s.execute("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    s
}

/// Runs `cmd` on documents that count as saved: it must open new ones, each unsaved with no path, and leave the others
/// saved.
#[track_caller]
fn makes_unsaved(s: &mut Session, cmd: &str, params: Value) {
    for i in 0..s.documents().len() {
        s.set_active(i);
        let st = s.active_mut().unwrap();
        st.saved_revision = st.revision;
    }
    s.set_active(0);
    let old: Vec<_> = s.documents().iter().map(|d| d.doc.id).collect();
    let reply = s.execute(cmd, params).unwrap();
    let made: Vec<usize> = (0..s.documents().len()).filter(|&i| !old.contains(&s.documents()[i].doc.id)).collect();
    assert!(!made.is_empty(), "{cmd} opens a document: {reply}");
    for (i, st) in s.documents().iter().enumerate() {
        assert_eq!(st.is_dirty(), made.contains(&i), "{cmd}: {}", st.doc.name);
    }
    for &i in &made {
        assert_eq!(s.documents()[i].path, None);
        let refused = s.execute("file.close", json!({"document": i, "save": "ask"})).unwrap_err().to_string();
        assert!(refused.contains("unsaved changes"), "{cmd}: {refused}");
    }
}

#[test]
fn merge_channels() {
    let gray = |name: &str| Document::with_background(name, Size::new(16, 12), ColorMode::Grayscale, SampleType::U8, Color::WHITE);
    makes_unsaved(&mut session(["r", "g", "b"].map(gray)), "channel.merge", json!({"mode": "rgb", "documents": [0, 1, 2]}));
}

#[test]
fn calculations_to_a_new_document() {
    let params = json!({"source1": {"channel": "red"}, "source2": {"channel": "green"}, "blending": "multiply", "result": "newDocument"});
    makes_unsaved(&mut picture(), "image.calculations", params);
}

#[test]
fn select_and_mask_to_a_new_document() {
    for output in ["newDocument", "newDocumentWithMask"] {
        let mut s = picture();
        s.execute("select.rect", json!({"x": 5, "y": 5, "width": 20, "height": 15})).unwrap();
        makes_unsaved(&mut s, "select.refineEdge", json!({"output": output}));
    }
}

#[test]
fn a_new_document_from_a_history_state() {
    makes_unsaved(&mut picture(), "history.newDocument", json!({}));
}

#[test]
fn photomerge() {
    let docs = [("left", [0.8, 0.2, 0.1]), ("right", [0.1, 0.2, 0.8])].map(|(name, c)| flat(name, 64, 48, &[(Rect::new(10, 10, 40, 30), c)]));
    makes_unsaved(&mut session(docs), "file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition"}));
}

#[test]
fn merge_to_hdr_pro() {
    let docs = [("dark", 0.2), ("middle", 0.4), ("light", 0.8)].map(|(name, v)| flat(name, 32, 24, &[(Rect::new(0, 0, 32, 24), [v, v, v])]));
    makes_unsaved(&mut session(docs), "file.automate.mergeToHdrPro", json!({"useOpenDocuments": true, "exposures": [0, 1, 2], "align": false}));
}

#[test]
fn crop_and_straighten_photos() {
    let scan = flat("scan", 300, 220, &[(Rect::new(20, 40, 130, 160), [0.2, 0.25, 0.3]), (Rect::new(170, 40, 280, 160), [0.5, 0.2, 0.2])]);
    makes_unsaved(&mut session([scan]), "file.automate.cropAndStraightenPhotos", json!({}));
}

#[test]
fn load_files_into_stack() {
    let dir = tempfile::tempdir().unwrap();
    let fill: Vec<_> =
        (0..40).map(|k| (Rect::new(k * 37 % 88, k * 23 % 66, k * 37 % 88 + 3 + k % 5, k * 23 % 66 + 2 + k % 4), [(k % 7) as f32 / 6.0, 0.4, 0.5])).collect();
    let doc = flat("texture", 96, 72, &fill);
    let files = ["a.png", "b.png"].map(|name| dir.path().join(name).to_string_lossy().into_owned());
    for path in &files {
        crate::file_cmds::save_doc(&doc, path, None).unwrap();
    }
    for smart in [false, true] {
        let mut s = session([]);
        makes_unsaved(&mut s, "file.scripts.loadFilesIntoStack", json!({"paths": files, "createSmartObject": smart}));
    }
}
