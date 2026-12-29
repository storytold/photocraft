use serde_json::json;

use crate::Session;

fn folder(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("pc-exported-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.to_string_lossy().into_owned()
}

fn edited() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

fn last_export(s: &Session) -> Option<(String, bool)> {
    s.active().unwrap().last_export().map(|(path, unchanged)| (path.to_owned(), unchanged))
}

#[test]
fn an_export_is_current_until_the_document_changes() {
    let dir = folder("current");
    let path = format!("{dir}/photo.png");
    let mut s = edited();
    assert_eq!(last_export(&s), None);
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)));
    assert!(s.active().unwrap().is_dirty(), "an export is no save");

    s.execute("select.all", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), true)), "a selection is no change");
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path.clone(), false)));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)), "Undo is back at what was exported");

    s.saved_to(format!("{dir}/photo.psd"));
    assert_eq!(last_export(&s), None, "the save holds everything");
}

#[test]
fn only_a_finished_export_of_the_whole_image_counts() {
    let dir = folder("whole");
    let mut s = edited();
    std::fs::create_dir_all(format!("{dir}/taken.png")).unwrap();
    s.execute("file.export.quickExport", json!({"path": format!("{dir}/taken.png")})).unwrap_err();
    s.execute("file.export.share", json!({"path": format!("{dir}/shared.jpg")})).unwrap();
    s.execute("file.export.saveForWebLegacy", json!({"format": "png24"})).unwrap();
    assert_eq!(last_export(&s), None, "a failed export, a temporary file and an estimate leave nothing to rely on");

    let path = format!("{dir}/web.png");
    s.execute("file.export.saveForWebLegacy", json!({"format": "png24", "path": path})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)));
}

#[test]
fn a_file_exported_over_counts_only_for_the_later_document() {
    let path = format!("{}/photo.png", folder("over"));
    let mut s = edited();
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("file.export.quickExport", json!({"path": path})).unwrap();
    assert_eq!(last_export(&s), Some((path, true)));
    s.set_active(0);
    assert_eq!(last_export(&s), None, "the file no longer holds the first document");
}
