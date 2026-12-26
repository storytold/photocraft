//! #27260: a document whose file another document is saved over no longer counts as that file.

use photocraft_automation::Headless;
use photocraft_automation::workspace::AuthorizedWorkspace;
use serde_json::json;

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
    let replaced = h.session.documents()[0].doc.name.clone();
    let saved = h.handle("doc.save", json!({"path": name})).unwrap();
    let warnings = saved["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().contains(&format!("document 0 ('{replaced}')"))), "{saved}");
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
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let file = dir.join("a.psd");
    let name = file.to_str().unwrap();
    let mut h = two_documents(Headless::trusted_local(), name);
    save_over(&mut h, &file, name);
    let saved = &h.session.documents()[1];
    assert!(saved.path.as_deref() == Some(name) && !saved.is_dirty(), "the saved document is the file now");
}

#[test]
fn a_copy_takes_the_file_from_the_other_document_inside_a_workspace_too() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let file = dir.join("a.png");
    let workspace = AuthorizedWorkspace::new(Some(dir), Some(dir)).unwrap();
    let mut h = two_documents(Headless::with_workspace(workspace), "a.png");
    save_over(&mut h, &file, "a.png");
    let saved = &h.session.documents()[1];
    assert!(saved.path.is_none(), "a flat copy does not become the document's file");
    let reopened = h.handle("doc.open", json!({"path": "a.png"})).unwrap();
    assert_eq!(reopened["width"], json!(4), "opening the file reads the new one, not the old document");
}

/// A workspace save replaces a link, not the file it points to, so the document opened through it lost its file.
#[cfg(unix)]
#[test]
fn a_document_opened_through_a_link_is_not_the_file_that_replaced_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let workspace = AuthorizedWorkspace::new(Some(dir), Some(dir)).unwrap();
    let mut h = Headless::with_workspace(workspace);
    h.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    h.handle("doc.save", json!({"path": "original.psd"})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    std::os::unix::fs::symlink("original.psd", dir.join("alias.psd")).unwrap();
    h.handle("doc.open", json!({"path": "alias.psd"})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    save_over(&mut h, &dir.join("alias.psd"), "alias.psd");
}

/// A write root inside the read root: the open document has no path to lose, but its file is gone all the same.
#[test]
fn a_document_without_a_path_reads_as_unsaved_once_its_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    std::fs::create_dir(dir.join("out")).unwrap();
    let workspace = AuthorizedWorkspace::new(Some(dir), Some(&dir.join("out"))).unwrap();
    let mut h = Headless::with_workspace(workspace);
    h.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    h.handle("doc.save", json!({"path": "a.psd"})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    h.handle("doc.open", json!({"path": "out/a.psd"})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    assert!(h.session.documents()[0].path.is_none() && !h.session.documents()[0].is_dirty());
    save_over(&mut h, &dir.join("out/a.psd"), "a.psd");
}

/// The file behind a replaced link is still the document's editable original, so a lossy export must not take its place.
#[cfg(unix)]
#[test]
fn a_mockup_original_stays_protected_after_the_link_to_it_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut h = Headless::with_workspace(AuthorizedWorkspace::new(Some(dir), Some(dir)).unwrap());
    h.handle("doc.new", json!({"width": 24, "height": 24, "background": "white"})).unwrap();
    let base = h.session.active().unwrap().active_layer.unwrap();
    let mut run = |command: &str, params: serde_json::Value| h.handle("engine.execute", json!({"command": command, "params": params})).unwrap();
    run("layer.new.layer", json!({"name": "Artwork"}));
    run("edit.fill", json!({"contents": "color", "color": "#444444"}));
    let art = h.session.active().unwrap().active_layer.unwrap();
    h.handle("engine.execute", json!({"command": "layer.select", "params": {"layers": [base.0, art.0]}})).unwrap();
    h.handle("engine.execute", json!({"command": "layer.convertToMockup"})).unwrap();
    h.handle("doc.save", json!({"path": "original.pcraft"})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    std::os::unix::fs::symlink("original.pcraft", dir.join("alias.pcraft")).unwrap();
    h.handle("doc.open", json!({"path": "alias.pcraft"})).unwrap();
    h.handle("doc.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    save_over(&mut h, &dir.join("alias.pcraft"), "alias.pcraft");
    let original = std::fs::read(dir.join("original.pcraft")).unwrap();
    let error = h.handle("doc.save", json!({"index": 0, "path": "original.pcraft", "format": "png"})).unwrap_err().to_string();
    assert!(error.contains("preserve the editable original"), "{error}");
    assert!(std::fs::read(dir.join("original.pcraft")).unwrap() == original);
}

/// Taking the file from another document leaves the saved document's Find and Replace round alone.
#[test]
fn a_copy_over_another_documents_file_keeps_the_place_of_find() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let workspace = AuthorizedWorkspace::new(Some(dir), Some(dir)).unwrap();
    let mut h = two_documents(Headless::with_workspace(workspace), "a.png");
    h.handle("engine.execute", json!({"command": "type.create", "params": {"text": "cat cat", "x": 0, "y": 4}})).unwrap();
    let find = json!({"command": "edit.findAndReplaceText", "params": {"find": "cat", "action": "find"}});
    let first = h.handle("engine.execute", find.clone()).unwrap();
    h.handle("doc.save", json!({"path": "a.png"})).unwrap();
    assert!(h.session.documents()[0].path.is_none());
    let second = h.handle("engine.execute", find).unwrap();
    assert_eq!(first["found"]["text"], second["found"]["text"], "{first} {second}");
    assert_ne!(first["found"]["start"], second["found"]["start"], "the search moves on to the next match");
}

/// A copy over the saver's own file leaves the saver as that file: only the other documents lose it.
#[test]
fn a_copy_over_the_savers_own_file_keeps_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.psd");
    let name = file.to_str().unwrap();
    let mut h = Headless::trusted_local();
    h.handle("doc.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    h.handle("doc.save", json!({"path": name})).unwrap();
    h.handle("doc.close", json!({})).unwrap();
    h.handle("doc.open", json!({"path": name})).unwrap();
    let saved = h.handle("doc.save", json!({"path": name, "format": "png"})).unwrap();
    assert!(!saved["warnings"].to_string().contains("no longer has a file"), "{saved}");
    let saver = &h.session.documents()[0];
    assert!(saver.path.as_deref() == Some(name) && !saver.is_dirty(), "{:?}", saver.path);
}
