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
    let snapshots: Vec<&str> = st.snapshots().iter().map(|snap| snap.name.as_str()).collect();
    assert_eq!(snapshots, ["Open"], "one snapshot, named like the state");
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

/// A GIF with a header and a screen size but no image decodes without an error, to no frames.
#[test]
fn footage_without_a_frame_opens_nothing() {
    let mut s = crate::session();
    let dir = std::env::temp_dir().join(format!("pc-frames-new-doc-{}-empty", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("empty.gif");
    // Header, a 4 × 4 logical screen with no colour table, the trailer and a byte after it, which the decoder
    // needs to see the trailer.
    std::fs::write(&path, b"GIF89a\x04\x00\x04\x00\x00\x00\x00\x3b\x00").unwrap();
    let error = s.execute("file.import.videoFramesToLayers", json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
    // The file itself reads: the refusal is for the missing frames, not a decoding error.
    assert!(error.contains("no frames"), "{error}");
    assert!(s.documents().is_empty(), "no new document");
}

/// Each frame is far under the render limit; the canvas that holds both, the widest by the tallest, is past it.
#[test]
fn frames_whose_shared_canvas_is_too_large_open_nothing() {
    let mut s = crate::session();
    let dir = std::env::temp_dir().join(format!("pc-frames-new-doc-{}-wide-tall", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let side = 40_000u32;
    assert!(u64::from(side) * u64::from(side) > photocraft_compose::MAX_RENDER_PIXELS);
    for (name, w, h) in [("f01.png", side, 1), ("f02.png", 1, side)] {
        let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgb, vec![128; (w * h * 3) as usize]).unwrap();
        std::fs::write(dir.join(name), photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
    }
    let wide = dir.join("f01.png");
    s.execute("file.import.videoFramesToLayers", json!({"path": wide.to_string_lossy()})).expect("one frame alone opens");
    assert!(s.execute("file.import.videoFramesToLayers", json!({"path": dir.to_string_lossy()})).is_err());
    assert_eq!(s.documents().len(), 1, "no document for the pair");
}

#[test]
fn the_opening_snapshot_and_state_bring_back_layer_1() {
    let mut s = crate::session();
    let path = sequence("snapshot", 8, 6, &[30, 90, 150]);
    s.execute("file.import.videoFramesToLayers", json!({"path": path})).unwrap();
    let bottom = s.active().unwrap().doc.layers[0].id;
    assert_eq!(s.active().unwrap().layer_anchor, Some(bottom), "a range selection starts from Layer 1");
    s.execute("layer.select", json!({"layer": s.active().unwrap().doc.layers[2].id.0})).unwrap();
    assert_ne!(s.active().unwrap().active_layer, Some(bottom));
    let snapshot = s.active().unwrap().snapshots()[0].id;
    s.execute("history.selectSnapshot", json!({"snapshot": snapshot})).unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(bottom), "the first snapshot restores Layer 1 active");
}

#[test]
fn a_floating_piece_in_the_open_document_stays_floating() {
    check_floating_import(json!({"dx": 1}), json!("pixels"));
    check_floating_import(json!({"dx": 1, "target": {"color": 0}}), json!({"color": 0}));
}

fn check_floating_import(params: serde_json::Value, target: serde_json::Value) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30})).unwrap();
    s.execute("layer.duplicate", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    s.execute("select.float", params).unwrap();
    let piece = crate::float_cmds::floating(s.active().unwrap()).unwrap();
    assert_eq!(piece.parts.target_param(), target);
    let source = piece.parts.clone();
    let check_piece = |open: &crate::DocState| {
        let pending = crate::float_cmds::floating(open).expect("the piece still floats");
        assert_eq!(pending.offset, (1, 0));
        assert!(std::sync::Arc::ptr_eq(&pending.parts, &source));
    };
    let history = s.active().unwrap().history.entries().to_vec();
    // A failed import and a successful one: neither drops the piece or adds a step to the open document.
    let dir = std::env::temp_dir().join(format!("pc-frames-new-doc-{}-float-bad", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bad = dir.join("clip.mp4");
    std::fs::write(&bad, b"not a movie").unwrap();
    assert!(s.execute("file.import.videoFramesToLayers", json!({"path": bad.to_string_lossy()})).is_err());
    let open = &s.documents()[0];
    check_piece(open);
    assert_eq!(open.history.entries(), history.as_slice());
    s.execute("file.import.videoFramesToLayers", json!({"path": sequence("float-ok", 8, 6, &[70])})).unwrap();
    let open = &s.documents()[0];
    check_piece(open);
    assert_eq!(open.history.entries(), history.as_slice(), "no step in the open document");
}

/// The import does not touch the open document, so a job running there does not hold it back, and the job's result
/// still lands in the document it started on.
#[test]
fn a_job_running_on_the_open_document_does_not_block_the_import() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 30, "height": 20})).unwrap();
    let steps = s.documents()[0].history.past_len();
    let gate = std::sync::Arc::new(AtomicBool::new(false));
    let open = gate.clone();
    let started = s
        .start_job(
            "test.gated",
            json!({}),
            "Gated Job",
            true,
            move |ctx| {
                while !open.load(Ordering::Relaxed) {
                    ctx.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |s, ()| s.edit("Gated Job", |_, _| Ok(())).map(|_| json!({})),
        )
        .unwrap();
    let crate::jobs::Started::Job(id) = started else { panic!("the job ran inline") };
    assert!(s.execute("layer.new.layer", json!({})).is_err(), "the open document is locked by the job");

    let r = s.execute("file.import.videoFramesToLayers", json!({"path": sequence("job", 8, 6, &[70, 90])}));
    gate.store(true, Ordering::Relaxed);
    let r = r.expect("the import runs while the job does");
    assert_eq!(r["layers"], 2, "{r}");
    assert_eq!(s.documents().len(), 2, "the frames opened as a second document");

    s.wait_job(id).expect("the job ends and applies");
    assert!(s.documents()[0].history.past_len() > steps, "the job's step landed in the document it started on");
    assert_eq!(s.documents()[1].history.entries(), ["Open"], "and not in the frames' document");
}

#[test]
fn import_during_a_channel_transform_job_keeps_the_two_documents_separate() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":30,"height":20})).unwrap();
    s.execute("channel.new", json!({"fill":"black"})).unwrap();
    s.edit("Mark channel", |doc, _| {
        doc.channels[0].surface.write_pixel(3, 4, &[1.0]);
        Ok(())
    })
    .unwrap();
    let import = "file.import.videoFramesToLayers";
    let target = json!({"channel":0});
    let st = s.active_mut().unwrap();
    st.channel_transform = Some(crate::channel_transform::Guard { layer: st.active_layer, target: target.clone(), live_mask: false });
    assert!(!s.is_enabled(import), "an interactive transform still owns the canvas");
    s.active_mut().unwrap().channel_transform = None;

    let params = json!({"target":target,"matrix":[1,0,0,1,2,0],"interpolation":"nearest"});
    let crate::jobs::Started::Job(job) = s.start("edit.transform", params).unwrap() else { panic!("expected a channel worker") };
    assert!(s.channel_transform_running());
    assert!(s.is_enabled(import));
    s.execute(import, json!({"path": sequence("channel-job", 8, 6, &[70, 90])})).unwrap();
    s.wait_job(job).unwrap();
    assert_eq!(s.active_index(), Some(1));
    assert_eq!(s.documents()[1].history.entries(), ["Open"]);
    let channel = &s.documents()[0].doc.channels[0].surface;
    assert_eq!(channel.sample_channel(3, 4, 0), 0.0);
    assert_eq!(channel.sample_channel(5, 4, 0), 1.0);
}

#[test]
fn transparent_edges_keep_the_footage_size() {
    // A 20 × 10 RGBA frame whose right half and bottom rows are clear: the canvas is the frame's own size, not just
    // the pixels it covers.
    let dir = std::env::temp_dir().join(format!("pc-frames-new-doc-{}-alpha", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (w, h) = (20u32, 10u32);
    let px: Vec<u8> = (0..w * h).flat_map(|i| if i % w < 10 && i / w < 6 { [200, 100, 50, 255] } else { [0, 0, 0, 0] }).collect();
    let img = photocraft_codecs::Image::from_u8(w, h, photocraft_codecs::ChannelLayout::Rgba, px).unwrap();
    let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    std::fs::write(dir.join("f01.png"), bytes).unwrap();
    let mut s = crate::session();
    s.execute("file.import.videoFramesToLayers", json!({"path": dir.to_string_lossy()})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), (20, 10), "the canvas is the footage's size");
}
