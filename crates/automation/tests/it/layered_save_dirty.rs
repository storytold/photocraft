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

#[test]
fn reopening_a_lossy_copy_reads_the_overwritten_destination() {
    let dir = tmp("overwritten-copy");
    for ext in ["psd", "psb"] {
        let path = dir.join(format!("target.{ext}"));
        let mut h = Headless::trusted_local();
        h.handle("doc.new", json!({"width": 8, "height": 8})).unwrap();
        h.handle("doc.save", json!({"path": path})).unwrap();
        h.handle("doc.new", json!({"width": 16, "height": 8})).unwrap();
        h.handle("engine.execute", json!({"command":"layer.new.layer","params":{"mode":"Reflect"}})).unwrap();
        let saved = h.handle("doc.save", json!({"path": path})).unwrap();
        assert!(saved["warnings"].to_string().contains("Reflect"));
        assert!(h.session.active().unwrap().is_dirty());
        let count = h.session.documents().len();
        h.handle("doc.open", json!({"path": path})).unwrap();
        assert_eq!(h.session.documents().len(), count + 1, "neither open document is the lossy copy");
        assert_eq!(h.session.active().unwrap().doc.size.width, 16);
        assert_eq!(h.session.documents()[0].doc.size.width, 8);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn psd_save_guard_preserves_the_original_file_and_dirty_revision() {
    let dir = tmp("lossy");
    for ext in ["psd", "psb"] {
        let path = dir.join(format!("original.{ext}"));
        let mut h = Headless::trusted_local();
        h.handle("doc.new", json!({"width": 8, "height": 8})).unwrap();
        h.handle("doc.save", json!({"path": path})).unwrap();
        h.handle("engine.execute", json!({"command": "layer.new.layer", "params": {"mode": "Multiply"}})).unwrap();
        h.handle("doc.save", json!({})).unwrap();
        assert!(!h.session.active().unwrap().is_dirty());
        let original = std::fs::read(&path).unwrap();

        h.handle("engine.execute", json!({"command": "layer.new.layer", "params": {"mode": "Reflect"}})).unwrap();
        let result = h.handle("doc.save", json!({}));
        assert!(std::fs::read(&path).unwrap() == original, "the {ext} changed, dirty = {}, result = {result:?}", h.session.active().unwrap().is_dirty());
        assert!(result.unwrap_err().to_string().contains("Reflect"));
        let copy = dir.join(format!("copy.{ext}"));
        let saved = h.handle("doc.save", json!({"path": copy})).unwrap();
        assert!(copy.is_file() && saved["warnings"].to_string().contains("Reflect"));
        let st = h.session.active().unwrap();
        assert!(st.is_dirty());
        assert_eq!(st.path.as_deref(), path.to_str());
    }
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

#[test]
fn raw_develop_cannot_overwrite_a_layered_original() {
    let dir = tempfile::tempdir().unwrap();
    for ext in ["psd", "psb"] {
        let path = dir.path().join(format!("original.{ext}"));
        let mut h = Headless::trusted_local();
        h.handle("doc.new", json!({"width":8,"height":8})).unwrap();
        h.handle("doc.save", json!({"path":path})).unwrap();
        let original = std::fs::read(&path).unwrap();
        h.handle("engine.execute", json!({"command":"layer.newAdjustmentLayer.rawDevelop","params":{"exposure":1.0}})).unwrap();
        let result = h.handle("doc.save", json!({}));
        assert!(std::fs::read(&path).unwrap() == original, "overwrote {ext}: {result:?}");
        assert!(result.is_err());
        let copy = dir.path().join(format!("copy.{ext}"));
        let saved = h.handle("doc.save", json!({"path":copy})).unwrap();
        assert!(saved["warnings"].to_string().contains("adjustment is not yet written"));
        assert!(h.session.active().unwrap().is_dirty());
    }
}
