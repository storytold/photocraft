//! Color Sampler points are saved with the document and come back when it opens (#11742).

use super::*;

fn points(s: &Session) -> Vec<[f64; 2]> {
    s.active().unwrap().color_samplers.clone()
}

#[test]
fn a_saved_document_reopens_and_reverts_with_its_samplers() {
    let dir = std::env::temp_dir().join(format!("photocraft-samplers-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.psd").to_string_lossy().into_owned();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 120, "height": 90})).unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 5, "y": 6})).unwrap();
    s.execute("view.colorSamplers.add", json!({"x": 90, "y": 70})).unwrap();
    // The copy holds the points of now, not those of the step before or after.
    s.execute("view.colorSamplers.clear", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("file.saveACopy", json!({"path": path})).unwrap();

    let opened = photocraft_io::import("s.psd", &std::fs::read(&path).unwrap()).unwrap().document;
    s.add_document(opened, Some(path));
    let saved = vec![[5.5, 6.5], [90.5, 70.5]];
    assert_eq!(points(&s), saved);
    let list = s.execute("view.colorSamplers.list", json!({})).unwrap();
    assert_eq!(list["samplers"][1]["position"], json!([90.5, 70.5]));

    s.execute("view.colorSamplers.move", json!({"index": 0, "x": 20, "y": 20})).unwrap();
    let moved = points(&s);
    s.execute("file.revert", json!({})).unwrap();
    assert_eq!(points(&s), saved, "Revert brings the file's points back");
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(points(&s), moved, "undoing Revert");
    std::fs::remove_dir_all(&dir).unwrap();
}
