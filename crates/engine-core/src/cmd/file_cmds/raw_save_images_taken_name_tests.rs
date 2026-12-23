//! Save Images beside a file of the same name: the next free `_1`, `_2`… name, nothing replaced, for the raw's own name
//! and for names set in the Save Options window.

use photocraft_raw::testgen::{DngSpec, mosaic, scene};
use serde_json::{Value, json};

use super::RAW_SAVE_IMAGES;

/// A small raw file.
fn dng() -> Vec<u8> {
    let (w, h) = (48, 32);
    let mut spec = DngSpec::cfa(w, h, mosaic(&scene(w, h), w, [0, 1, 1, 2], 0, 30000));
    spec.as_shot_neutral = Some([0.5, 1.0, 0.7]);
    spec.build()
}

fn save(files: Value, options: Value) -> Value {
    crate::session().execute(RAW_SAVE_IMAGES, json!({"files": files, "options": options})).unwrap()
}

#[test]
fn save_as_jpeg_numbers_a_taken_name_and_replaces_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("img01.dng");
    std::fs::write(&raw, dng()).unwrap();
    let taken = dir.path().join("img01.jpg");
    std::fs::write(&taken, b"not ours").unwrap();
    for name in ["img01_1.jpg", "img01_2.jpg"] {
        let report = save(json!([{"path": raw}]), json!({"preset": "saveAsJpeg", "format": "jpeg"}));
        assert_eq!(report["errors"], json!([]), "{report}");
        assert!(report["files"][0].as_str().is_some_and(|file| file.ends_with(name)), "{report}");
        assert!(dir.path().join(name).is_file(), "{report}");
    }
    assert_eq!(std::fs::read(&taken).unwrap(), b"not ours");
}

#[test]
fn a_taken_name_set_in_the_window_is_numbered_too() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("img01.dng");
    std::fs::write(&raw, dng()).unwrap();
    let taken = dir.path().join("set.jpg");
    std::fs::write(&taken, b"not ours").unwrap();
    let options = json!({"preset": "saveAsJpeg", "format": "jpeg", "parts": [{"Text": "set"}, null, null, null]});
    let report = save(json!([{"path": raw}]), options);
    assert_eq!(report["errors"], json!([]), "{report}");
    assert!(dir.path().join("set_1.jpg").is_file(), "{report}");
    assert_eq!(std::fs::read(&taken).unwrap(), b"not ours");
}
