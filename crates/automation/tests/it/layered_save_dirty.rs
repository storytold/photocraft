//! Regression for #1547: a successful save back to the document's own PSD or PSB file must
//! record the current revision as saved, so the session stops reporting `dirty` (as `.pcraft`
//! already did). A flat export stays a copy and leaves the dirty state and path alone.

use photocraft_automation::Headless;
use serde_json::json;

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pc-layered-save-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The issue's scenario: create `name`, reopen it, edit, then save with no path. The save writes
/// the document's own file and must clear `dirty`.
fn pathless_save_clears_dirty(dir: &std::path::Path, name: &str) {
    let path = dir.join(name);
    let mut headless = Headless::trusted_local();
    headless.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    headless.handle("doc.save", json!({"path": path.to_str().unwrap()})).unwrap();
    assert!(path.is_file(), "{name} was written");

    // Reopen the saved file and edit it, so the pathless save below writes back over its own file.
    headless.handle("doc.open", json!({"path": path.to_str().unwrap()})).unwrap();
    headless.handle("engine.execute", json!({"command": "image.adjustments.invert", "params": {}})).unwrap();
    assert!(headless.session.active().unwrap().is_dirty(), "{name}: the edit dirties");

    // The reported symptom: the save succeeds but the session still reports `dirty`.
    headless.handle("doc.save", json!({})).unwrap();
    assert!(!headless.session.active().unwrap().is_dirty(), "{name}: a pathless save is clean");
    let revision = headless.session.active().unwrap().revision;
    assert_eq!(headless.session.active().unwrap().saved_revision, revision, "{name}: the current revision is recorded");
    assert_eq!(headless.session.active().unwrap().path.as_deref(), path.to_str(), "{name}: the file is still the path");

    // A second save, with no further edit, stays clean.
    headless.handle("doc.save", json!({})).unwrap();
    assert!(!headless.session.active().unwrap().is_dirty(), "{name}: a repeat save stays clean");

    let bytes = std::fs::read(&path).unwrap();
    if name.ends_with("psd") {
        assert!(photocraft_io::is_psd(&bytes), "{name}: PSD magic");
    } else {
        assert_eq!(&bytes[..4], b"8BPS", "{name}: PSB magic");
    }
}

#[test]
fn pathless_psd_and_psb_saves_clear_dirty() {
    let dir = tmp("clean");
    pathless_save_clears_dirty(&dir, "a.psd");
    pathless_save_clears_dirty(&dir, "a.psb");
    std::fs::remove_dir_all(dir).unwrap();
}

/// The control from the issue: exporting a flat copy is not a document save, so it must neither
/// clear `dirty` nor retarget the document's path. A `.pcraft` save sets the path on both the old
/// and the new code, so this test isolates the flat-export behaviour.
#[test]
fn a_flat_export_is_a_copy_and_leaves_the_document_dirty() {
    let dir = tmp("copy");
    let native = dir.join("doc.pcraft");
    let png = dir.join("copy.png");
    let mut headless = Headless::trusted_local();
    headless.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    headless.handle("doc.save", json!({"path": native.to_str().unwrap()})).unwrap();
    headless.handle("engine.execute", json!({"command": "image.adjustments.invert", "params": {}})).unwrap();
    assert!(headless.session.active().unwrap().is_dirty(), "the edit dirties");

    headless.handle("doc.save", json!({"path": png.to_str().unwrap()})).unwrap();
    assert!(png.is_file(), "the PNG copy was written");
    assert!(headless.session.active().unwrap().is_dirty(), "a flat export leaves the document dirty");
    assert_eq!(headless.session.active().unwrap().path.as_deref(), native.to_str(), "the path is not retargeted to the copy");

    // ...and the document can still be saved back to its own native file.
    headless.handle("doc.save", json!({})).unwrap();
    assert!(!headless.session.active().unwrap().is_dirty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A PSD or PSB keeps one frame of a video layer. Once the document has one, a pathless save
/// refuses to overwrite its file, and a save to a PSD or PSB path writes a copy and warns: the
/// document keeps its file and stays unsaved.
#[test]
fn a_psd_or_psb_save_never_counts_as_saving_the_frames_of_video_layers() {
    let dir = tmp("video");
    for ext in ["psd", "psb"] {
        let path = dir.join(format!("clip.{ext}"));
        let mut headless = Headless::trusted_local();
        headless.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
        let plain = headless.handle("doc.save", json!({"path": path.to_str().unwrap()})).unwrap();
        let original = std::fs::read(&path).unwrap();
        headless.handle("engine.execute", json!({"command": "layer.videoLayers.newBlankVideoLayer", "params": {}})).unwrap();
        assert!(headless.session.active().unwrap().is_dirty(), "{ext}: the new layer dirties");

        let refused = headless.handle("doc.save", json!({}));
        assert!(refused.is_err(), "{ext}: {refused:?}");
        assert!(std::fs::read(&path).unwrap() == original, "{ext}: the file is left as it was");

        let copy = dir.join(format!("copy.{ext}"));
        let saved = headless.handle("doc.save", json!({"path": copy.to_str().unwrap()})).unwrap();
        assert!(copy.is_file(), "{ext}: the copy was written");
        let warnings = |reply: &serde_json::Value| reply["warnings"].as_array().map_or(0, Vec::len);
        assert!(warnings(&saved) > warnings(&plain), "{ext}: the save says what the file leaves out: {saved}");
        let state = headless.session.active().unwrap();
        assert!(state.is_dirty(), "{ext}: a copy leaves the frames unsaved");
        assert_eq!(state.path.as_deref(), path.to_str(), "{ext}: the document keeps its file");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A flat save over the document's own file is what Revert goes back to, so the opened image has its canvas then (#28252).
#[test]
fn before_follows_a_flat_save_over_the_own_file_through_revert() {
    let dir = tmp("flat-own");
    let path = dir.join("a.png");
    let path = path.to_str().unwrap();
    let mut headless = Headless::trusted_local();
    let run = |h: &mut Headless, id: &str, p: serde_json::Value| h.handle("engine.execute", json!({"command": id, "params": p})).unwrap();
    headless.handle("doc.new", json!({"width": 12, "height": 8, "background": "white"})).unwrap();
    run(&mut headless, "select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4}));
    run(&mut headless, "edit.fill", json!({"contents": "color", "color": "#000000"}));
    headless.handle("doc.save", json!({"path": path})).unwrap();
    headless.handle("doc.open", json!({"path": path})).unwrap();
    assert_eq!(headless.session.active().unwrap().path.as_deref(), Some(path));

    run(&mut headless, "image.imageRotation.180", json!({}));
    run(&mut headless, "layer.new.layer", json!({}));
    headless.handle("doc.save", json!({"path": path})).unwrap();
    run(&mut headless, "file.revert", json!({}));
    let dark =
        |at: [i32; 2], doc: &photocraft_doc::Document| photocraft_compose::render(doc, photocraft_geom::Rect::from_xywh(at[0], at[1], 1, 1)).px[0][0] < 0.5;
    let before = headless.session.before_image().unwrap();
    for at in [[1, 1], [10, 6]] {
        assert_eq!(dark(at, &before), dark(at, &headless.session.active().unwrap().doc), "{at:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The control channel's `doc.save` takes the TIFF Options (#8827): compression, Save
/// Transparency and Save Image Pyramid; a bad value is an error and writes nothing.
#[test]
fn doc_save_takes_tiff_options() {
    let dir = tmp("tiff-options");
    let mut headless = Headless::trusted_local();
    headless.handle("doc.new", json!({"width": 200, "height": 100, "background": "transparent"})).unwrap();
    let path = dir.join("o.tif");
    let p = path.to_str().unwrap();
    headless.handle("doc.save", json!({"path": p, "tiffCompression": "zip", "tiffTransparency": false, "tiffPyramid": true})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let info = photocraft_codecs::tiff_info(&bytes).unwrap();
    assert_eq!(info.pages.len(), 3);
    assert!(info.pages.iter().all(|pg| pg.compression == 8));
    assert!(!photocraft_codecs::decode(&bytes).unwrap().layout().has_alpha());
    let bad = dir.join("bad.tif");
    for params in [json!({"tiffCompression": "jpeg"}), json!({"tiffPyramid": 1}), json!({"tiffTransparency": "no"})] {
        let mut params = params;
        params["path"] = json!(bad.to_str().unwrap());
        assert!(headless.handle("doc.save", params.clone()).is_err(), "{params}");
    }
    assert!(!bad.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A flat save over the document's own file is a copy, but Revert reads that file back: the "before" of the reverted
/// document is the turned picture the file holds, not the canvas from before the turn.
#[test]
fn a_flat_save_over_the_own_file_changes_the_canvas_revert_goes_back_to() {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
    let dir = tmp("flat-own");
    let path = dir.join("photo.png");
    // Red at the top left corner, white elsewhere.
    let mut pixels = vec![255u8; 4 * 2 * 3];
    pixels[1] = 0;
    pixels[2] = 0;
    let image = Image::from_u8(4, 2, ChannelLayout::Rgb, pixels).unwrap();
    std::fs::write(&path, encode(&image, Format::Png, &EncodeOptions::default()).unwrap()).unwrap();
    let mut headless = Headless::trusted_local();
    headless.handle("doc.open", json!({"path": path.to_str().unwrap()})).unwrap();
    headless.handle("engine.execute", json!({"command": "image.imageRotation.180", "params": {}})).unwrap();
    headless.handle("doc.save", json!({"path": path.to_str().unwrap()})).unwrap();
    headless.handle("engine.execute", json!({"command": "file.revert"})).unwrap();
    let mut before =
        |x: u32, y: u32| headless.handle("engine.execute", json!({"command": "document.before", "params": {"x": x, "y": y}})).unwrap()["pixel"].clone();
    assert_eq!(before(3, 1), json!([1.0, 0.0, 0.0, 1.0]), "the red corner is where the turned file has it");
    assert_eq!(before(0, 0), json!([1.0, 1.0, 1.0, 1.0]));
    std::fs::remove_dir_all(dir).unwrap();
}
