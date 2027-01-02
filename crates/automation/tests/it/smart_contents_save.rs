use photocraft_automation::{AuthorizedWorkspace, Headless};
use photocraft_doc::{Document, LayerContent};
use serde_json::json;

fn new_parent(headless: &mut Headless) {
    headless.handle("doc.new", json!({"width": 8, "height": 4, "background": "#ff0000"})).unwrap();
    headless.handle("engine.execute", json!({"command": "layer.smartObjects.convertToSmartObject", "params": {}})).unwrap();
}

fn edit_contents(headless: &mut Headless) -> usize {
    let opened = headless.handle("engine.execute", json!({"command": "layer.smartObjects.editContents", "params": {}})).unwrap();
    opened["document"].as_u64().unwrap() as usize
}

fn parent_contents(headless: &Headless) -> Document {
    let parent = &headless.session.documents()[0].doc;
    let smart = parent
        .walk()
        .into_iter()
        .find_map(|(_, _, layer)| match &layer.content {
            LayerContent::Smart(smart) => Some(smart),
            _ => None,
        })
        .unwrap();
    let (name, bytes) = photocraft_engine::smart_cmds::source_bytes(&parent.metadata, &smart.source).unwrap();
    photocraft_engine::smart_cmds::decode_source(&name, &bytes, None).unwrap()
}

/// Verifies a pathless smart-child save updates its parent without granting ambient filesystem writes.
#[test]
fn scoped_pathless_save_commits_smart_contents_without_filesystem_authority() {
    let mut headless = Headless::new();
    new_parent(&mut headless);
    let child = edit_contents(&mut headless);
    headless.handle("engine.execute", json!({"command": "image.imageRotation.90cw", "params": {}})).unwrap();
    assert!(headless.handle("engine.execute", json!({"command": "file.save", "params": {}})).is_err());
    let saved = headless.handle("doc.save", json!({})).unwrap();
    assert_eq!(saved["smartContents"], true);
    assert!(!headless.session.documents()[child].is_dirty());
    let committed = parent_contents(&headless);
    assert_eq!((committed.size.width, committed.size.height), (4, 8));
    assert_eq!(photocraft_compose::flatten(&committed).px[0], [1.0, 0.0, 0.0, 1.0]);
    assert!(headless.handle("doc.save", json!({"path": "not-authorized.pcraft"})).is_err());
}

/// Save As gives the editor a second destination. A later Save must update both.
#[test]
fn pathless_save_updates_the_parent_and_the_childs_own_file() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = AuthorizedWorkspace::new(Some(dir.path()), Some(dir.path())).unwrap();
    let mut headless = Headless::with_workspace(workspace.clone());
    new_parent(&mut headless);
    // A kept, unsupported filter on the parent produces a warning only during commit.
    let doc = std::sync::Arc::make_mut(headless.session.active_mut().unwrap().doc_mut());
    let LayerContent::Smart(smart) = &mut doc.layers[0].content else { panic!("smart object") };
    smart.smart_filters.push(photocraft_doc::SmartFilter {
        command: "unsupported".into(),
        params: json!({"name": "Imported effect"}),
        blend: photocraft_color::BlendMode::Normal,
        opacity: 1.0,
        visible: true,
    });
    let child = edit_contents(&mut headless);
    headless.handle("doc.save", json!({"path": "child.pcraft"})).unwrap();
    headless.handle("engine.execute", json!({"command": "image.imageRotation.90cw", "params": {}})).unwrap();
    assert!(headless.session.documents()[child].is_dirty());
    let saved = headless.handle("doc.save", json!({})).unwrap();
    assert_eq!(saved["path"], "child.pcraft");
    assert_eq!(saved["smartContents"], true);
    assert!(saved["warnings"].as_array().unwrap().iter().any(|v| v.as_str().unwrap().contains("Imported effect")), "{saved}");
    assert!(!headless.session.documents()[child].is_dirty());
    let contents = parent_contents(&headless);
    assert_eq!((contents.size.width, contents.size.height), (4, 8));
    let mut reopened = Headless::with_workspace(workspace);
    reopened.handle("doc.open", json!({"path": "child.pcraft"})).unwrap();
    let disk = &reopened.session.active().unwrap().doc;
    assert_eq!(disk.size, contents.size);
    assert_eq!(photocraft_compose::flatten(disk).px, photocraft_compose::flatten(&contents).px);

    // A successful parent commit cannot hide a failed write or clear the child's dirty bit.
    std::fs::remove_file(dir.path().join("child.pcraft")).unwrap();
    std::fs::create_dir(dir.path().join("child.pcraft")).unwrap();
    headless.handle("engine.execute", json!({"command": "image.imageRotation.90cw", "params": {}})).unwrap();
    assert!(headless.handle("doc.save", json!({})).is_err());
    assert!(headless.session.documents()[child].is_dirty());
    assert!(headless.drain_diagnostics().iter().any(|warning| warning.contains("Imported effect")));
}
