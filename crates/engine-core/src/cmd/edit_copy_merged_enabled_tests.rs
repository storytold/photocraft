//! Copy Merged requires a selection; ordinary Copy can still copy a whole layer.

use serde_json::json;

#[test]
fn copy_merged_requires_a_selection_and_leaves_the_clipboard_unchanged_when_refused() {
    let mut session = crate::session();
    assert!(!session.is_enabled("edit.copyMerged"));
    session.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    assert!(session.is_enabled("edit.copy"));
    session.execute("edit.copy", json!({})).unwrap();
    let original = session.clipboard.as_ref().unwrap().surface.rgba(0, 0);

    assert!(!session.is_enabled("edit.copyMerged"));
    assert!(session.execute("edit.copyMerged", json!({})).is_err());
    assert_eq!(session.clipboard.as_ref().unwrap().surface.rgba(0, 0), original);

    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
    assert!(session.is_enabled("edit.copyMerged"));
    session.execute("edit.copyMerged", json!({})).unwrap();
    session.execute("select.deselect", json!({})).unwrap();
    assert!(!session.is_enabled("edit.copyMerged"));
    assert!(session.is_enabled("edit.copy"));
}

#[test]
fn a_selection_allows_copy_merged_with_hidden_and_type_layers_active() {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    session.execute("layer.new.layer", json!({})).unwrap();
    session.execute("layer.setProps", json!({"visible": false})).unwrap();
    session.execute("select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 8})).unwrap();
    assert!(session.is_enabled("edit.copyMerged"));
    session.execute("edit.copyMerged", json!({})).unwrap();

    session.execute("type.create", json!({"text": "Hi", "size": 8, "x": 2, "y": 10})).unwrap();
    assert!(session.is_enabled("edit.copyMerged"));
    session.execute("edit.copyMerged", json!({})).unwrap();
}
