//! #27260: a document whose file another document is saved over no longer counts as that file.

use photocraft_automation::Headless;
use photocraft_automation::workspace::AuthorizedWorkspace;
use serde_json::json;

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pc-save-over-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Document 0 opened from `name`, and an active document 1 of another size.
fn two_documents(mut h: Headless, name: &str) -> Headless {
    h.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    h.handle("doc.save", json!({"path": name})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    h.handle("doc.open", json!({"path": name})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    assert!(h.session.documents()[0].path.is_some() && !h.session.documents()[0].is_dirty());
    h
}

/// Saves document 1 over document 0's file `name`: document 0 has no file then, and can't write over the new one.
fn save_over(h: &mut Headless, file: &std::path::Path, name: &str) {
    h.handle("doc.save", json!({"path": name})).unwrap();
    assert_eq!(h.session.active_index(), Some(1), "the saved document is still the active one");
    let written = std::fs::read(file).unwrap();
    let old = &h.session.documents()[0];
    assert!(old.path.is_none() && old.is_dirty(), "{name}: {:?}", old.path);
    let error = h.handle("doc.save", json!({"index": 0})).unwrap_err().to_string();
    assert!(error.contains("document has no path"), "{name}: {error}");
    assert!(std::fs::read(file).unwrap() == written, "{name}: the new file is untouched");
}

#[test]
fn a_full_save_takes_the_file_from_the_other_document() {
    let dir = tmp("full");
    let file = dir.join("a.psd");
    let name = file.to_str().unwrap();
    let mut h = two_documents(Headless::trusted_local(), name);
    save_over(&mut h, &file, name);
    let saved = &h.session.documents()[1];
    assert!(saved.path.as_deref() == Some(name) && !saved.is_dirty(), "the saved document is the file now");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_copy_takes_the_file_from_the_other_document_inside_a_workspace_too() {
    let dir = tmp("copy");
    let file = dir.join("a.png");
    let workspace = AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap();
    let mut h = two_documents(Headless::with_workspace(workspace), "a.png");
    save_over(&mut h, &file, "a.png");
    let saved = &h.session.documents()[1];
    assert!(saved.path.is_none(), "a flat copy does not become the document's file");
    let reopened = h.handle("doc.open", json!({"path": "a.png"})).unwrap();
    assert_eq!(reopened["width"], json!(4), "opening the file reads the new one, not the old document");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A workspace save replaces a link, not the file it points to, so the document opened through it lost its file.
#[cfg(unix)]
#[test]
fn a_document_opened_through_a_link_is_not_the_file_that_replaced_the_link() {
    let dir = tmp("link");
    let workspace = AuthorizedWorkspace::new(Some(&dir), Some(&dir)).unwrap();
    let mut h = Headless::with_workspace(workspace);
    h.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    h.handle("doc.save", json!({"path": "original.psd"})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    std::os::unix::fs::symlink("original.psd", dir.join("alias.psd")).unwrap();
    h.handle("doc.open", json!({"path": "alias.psd"})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    save_over(&mut h, &dir.join("alias.psd"), "alias.psd");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A write root inside the read root: the open document has no path to lose, but its file is gone all the same.
#[test]
fn a_document_without_a_path_reads_as_unsaved_once_its_file_is_replaced() {
    let dir = tmp("nested");
    std::fs::create_dir(dir.join("out")).unwrap();
    let workspace = AuthorizedWorkspace::new(Some(&dir), Some(&dir.join("out"))).unwrap();
    let mut h = Headless::with_workspace(workspace);
    h.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    h.handle("doc.save", json!({"path": "a.psd"})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    h.handle("doc.open", json!({"path": "out/a.psd"})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    assert!(h.session.documents()[0].path.is_none() && !h.session.documents()[0].is_dirty());
    save_over(&mut h, &dir.join("out/a.psd"), "a.psd");
    std::fs::remove_dir_all(dir).unwrap();
}
