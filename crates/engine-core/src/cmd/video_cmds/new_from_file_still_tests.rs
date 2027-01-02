//! A single unnumbered still cannot start a video layer (#30185).

use serde_json::json;

const NEW: &str = "layer.videoLayers.newVideoLayerFromFile";

#[test]
fn a_refused_still_leaves_a_moved_selection_floating() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8,"background":"white"})).unwrap();
    let path = dir.path().join("still.png");
    std::fs::write(&path, photocraft_io::export(&s.active().unwrap().doc, "png", &Default::default()).unwrap().bytes).unwrap();
    s.execute("select.rect", json!({"x":1,"y":1,"width":4,"height":4})).unwrap();
    s.execute("select.float", json!({"dx":3,"dy":1})).unwrap();
    let before = s.active().unwrap();
    let (steps, revision) = (before.history.past_len(), before.revision);
    assert!(s.execute(NEW, json!({"path":path})).unwrap_err().to_string().contains("numbered series"));
    let st = s.active().unwrap();
    assert_eq!(st.history.past_len(), steps);
    assert_eq!(st.revision, revision);
    assert_eq!(crate::float_cmds::floating(st).unwrap().offset, (3, 1));
}

#[test]
fn a_webp_extension_does_not_exempt_a_still_of_another_format() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8,"height":8})).unwrap();
    let path = dir.path().join("cover.webp");
    // One red RGBE pixel in a flat Radiance scanline generated here.
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n".to_vec();
    bytes.extend_from_slice(&[128, 0, 0, 129]);
    std::fs::write(&path, bytes).unwrap();
    assert!(s.execute(NEW, json!({"path":path})).unwrap_err().to_string().contains("numbered series"));
}

#[test]
fn animated_png_keeps_its_first_frame_import() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8,"height":8})).unwrap();
    let path = dir.path().join("animation.png");
    // Generate two single-pixel frames locally.
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_animated(2, 0).unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[255, 0, 0]).unwrap();
        writer.write_image_data(&[0, 0, 255]).unwrap();
        writer.finish().unwrap();
    }
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(s.execute(NEW, json!({"path":path})).unwrap()["frames"], 1);
}

#[test]
fn standalone_stills_require_a_number_in_the_file_stem_before_the_document_changes() {
    let dir = tempfile::Builder::new().prefix("take42").tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let before = s.active().unwrap();
    let (layers, steps) = (before.doc.layers.len(), before.history.past_len());
    for format in ["png", "jpg", "tif"] {
        // Encode the blank document here so only the file name and format vary.
        let bytes = photocraft_io::export(&s.active().unwrap().doc, format, &Default::default()).unwrap().bytes;
        let path = dir.path().join(format!("cover.final.{format}"));
        std::fs::write(&path, bytes).unwrap();
        let error = s.execute(NEW, json!({"path": path})).unwrap_err().to_string();
        assert!(error.contains("numbered series"), "{format}: {error}");
        let st = s.active().unwrap();
        assert_eq!(st.doc.layers.len(), layers);
        assert_eq!(st.history.past_len(), steps);
        assert!(st.doc.timeline.is_none());
    }
    let numbered = dir.path().join("cover7.final.png");
    std::fs::rename(dir.path().join("cover.final.png"), &numbered).unwrap();
    assert_eq!(s.execute(NEW, json!({"path": numbered})).unwrap()["frames"], 1);
}

#[test]
fn one_image_in_a_folder_is_still_a_sequence_and_a_still_webp_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    let doc = &s.active().unwrap().doc;
    let webp = photocraft_io::export(doc, "webp", &Default::default()).unwrap().bytes;
    std::fs::write(dir.path().join("cover.png"), photocraft_io::export(doc, "png", &Default::default()).unwrap().bytes).unwrap();
    assert_eq!(s.execute(NEW, json!({"path": dir.path()})).unwrap()["frames"], 1);
    let path = dir.path().join("cover.webp");
    std::fs::write(&path, webp).unwrap();
    assert_eq!(s.execute(NEW, json!({"path": path})).unwrap()["frames"], 1);
}
