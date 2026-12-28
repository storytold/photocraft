//! #26742: File › Import › Video Frames to Layers opens a new document, as the reference application does: named
//! like File › New's next untitled document, the footage's size, RGB 8 bits, 72 ppi and no Background, with the frames
//! as Layer 1 (the first, at the bottom) to Layer N, Layer 1 active, and the History of an opened document. An open
//! document is left as it was, none needs to be open, and footage that can't be read opens nothing.

use serde_json::json;

use crate::Session;
use photocraft_color::{ColorMode, SampleType};

/// A folder with `levels.len()` opaque grey `w` × `h` PNG frames, `f01.png`, `f02.png`, …
fn sequence(name: &str, w: u32, h: u32, levels: &[u8]) -> String {
    let dir = std::env::temp_dir().join(format!("pc-frames-new-doc-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (i, level) in levels.iter().enumerate() {
        let px = vec![*level; (w * h * 3) as usize];
        let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, px).unwrap();
        let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        std::fs::write(dir.join(format!("f{:02}.png", i + 1)), bytes).unwrap();
    }
    dir.to_string_lossy().into_owned()
}

fn level_at(s: &Session, layer: usize) -> f32 {
    let l = &s.active().unwrap().doc.layers[layer];
    l.surface().unwrap().read_region(photocraft_geom::Rect::new(2, 2, 3, 3))[0] * 255.0
}

#[test]
fn the_frames_open_as_a_new_document_and_the_open_one_is_left_alone() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let (open_doc, open_history) = { (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().to_vec()) };
    let path = sequence("three", 16, 12, &[40, 120, 200]);
    let r = s.execute("file.import.videoFramesToLayers", json!({"path": path})).unwrap();
    assert_eq!(r["layers"], 3, "{r}");
    assert_eq!(s.documents().len(), 2, "a second document");
    assert_eq!(r["document"], 1, "{r}");

    let st = s.active().unwrap();
    let doc = &st.doc;
    assert!(doc.name.starts_with("Untitled-") && doc.name != open_doc.name, "named like File › New's next document: {}", doc.name);
    assert_eq!((doc.size.width, doc.size.height), (16, 12), "the footage's size");
    assert_eq!((doc.mode, doc.depth), (ColorMode::Rgb, SampleType::U8));
    assert_eq!(doc.resolution_dpi, 72.0);
    assert!(st.path.is_none(), "unsaved, without a file");
    let names: Vec<&str> = doc.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["Layer 1", "Layer 2", "Layer 3"], "bottom first, no Background");
    assert!(doc.background().is_none() && doc.layers.iter().all(|l| l.visible), "normal, visible layers");
    assert_eq!(st.active_layer, Some(doc.layers[0].id), "Layer 1, the bottom one, is active");
    assert_eq!(st.history.entries(), ["Open"], "the History of an opened document");
    for (i, level) in [40.0, 120.0, 200.0].into_iter().enumerate() {
        assert!((level_at(&s, i) - level).abs() < 0.6, "Layer {} holds frame {}", i + 1, i + 1);
    }

    let open = &s.documents()[0];
    assert!(std::sync::Arc::ptr_eq(&open.doc, &open_doc), "the open document's layers and pixels are unchanged");
    assert_eq!(open.history.entries(), open_history.as_slice(), "and so is its History");
}

#[test]
fn it_works_with_no_document_open() {
    let mut s = crate::session();
    assert!(s.active().is_none());
    assert!(s.is_enabled("file.import.videoFramesToLayers"), "enabled without a document");
    let path = sequence("none-open", 8, 6, &[90, 160]);
    s.execute("file.import.videoFramesToLayers", json!({"path": path})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height, doc.layers.len()), (8, 6, 2));
}

#[test]
fn footage_that_cant_be_read_opens_nothing() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 300, "height": 200})).unwrap();
    let dir = std::env::temp_dir().join(format!("pc-frames-new-doc-{}-bad", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clip.mp4");
    std::fs::write(&path, b"not a movie").unwrap();
    assert!(s.execute("file.import.videoFramesToLayers", json!({"path": path.to_string_lossy()})).is_err());
    assert_eq!(s.documents().len(), 1, "no new document");
}
