//! #16851: real local edits and publication, without a filesystem or external editor.
use super::*;

fn source(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"name":"Source","width":12,"height":8,"depth":depth,"background":"#c04080"})).unwrap();
    s
}

#[test]
fn untouched_capture_and_local_undo_never_change_source_history() {
    let mut s = source(8);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    s.execute(ENTER, json!({})).unwrap();
    assert!(!s.is_enabled("workspace.image.undo"));
    assert!(!s.is_enabled("image.adjustments.invert"));
    s.execute("workspace.image.rotate", json!({})).unwrap();
    assert_eq!(s.image_workspace_document().unwrap().size.width, 8);
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    s.execute("workspace.image.undo", json!({})).unwrap();
    assert!(!s.image_workspace_dirty());
    assert!(!s.execute(LEAVE, json!({})).unwrap()["changed"].as_bool().unwrap());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
    assert_eq!(s.active().unwrap().history.past_len(), history);
}

#[test]
fn dirty_result_is_a_single_native_embedded_history_step_at_all_depths() {
    for depth in [8, 16, 32] {
        let mut s = source(depth);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        s.execute(ENTER, json!({})).unwrap();
        s.execute("workspace.image.crop", json!({"x":-2,"y":-1,"width":16,"height":10})).unwrap();
        let result = s.execute(LEAVE, json!({})).unwrap();
        assert_eq!(result["changed"], true);
        let st = s.active().unwrap();
        assert_eq!(st.doc.id, before.id);
        assert_eq!((st.doc.mode, st.doc.depth, st.doc.size), (before.mode, before.depth, before.size));
        assert_eq!(st.history.past_len(), history + 1);
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let photocraft_doc::LayerContent::Smart(object) = &layer.content else { panic!("not an embedded smart object") };
        let photocraft_doc::SmartSource::Embedded { file_name, bytes } = &object.source else { panic!("not embedded") };
        let embedded = photocraft_io::import(file_name, bytes).unwrap().document;
        assert_eq!((embedded.mode, embedded.depth), (before.mode, before.depth), "embedded edit retains native samples too");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.layers.len(), before.layers.len());
        s.execute("edit.redo", json!({})).unwrap();
        let steps = s.active().unwrap().history.past_len();
        s.execute(ENTER, json!({})).unwrap();
        assert_eq!(s.image_workspace_document().unwrap().size.width, 16);
        assert_eq!(s.execute(LEAVE, json!({})).unwrap()["changed"], false);
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }
}

#[test]
fn closed_source_identity_cannot_retarget_reopened_saved_document() {
    let mut s = source(16);
    let saved = (*s.active().unwrap().doc).clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    s.close(0).unwrap();
    s.add_document(saved.clone(), None);
    let reopened = s.active().unwrap().doc.clone();
    s.execute(LEAVE, json!({})).unwrap();
    assert_eq!(s.documents().len(), 2);
    assert!(Arc::ptr_eq(&s.documents()[0].doc, &reopened));
    assert_ne!(s.active().unwrap().doc.id, saved.id);
    assert_eq!(s.active().unwrap().doc.size.width, 8);
}

#[test]
fn invalid_crop_leaves_local_result_and_source_untouched() {
    let mut s = source(8);
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    assert!(s.execute("workspace.image.crop", json!({"width":0,"height":8})).is_err());
    assert!(Arc::ptr_eq(s.image_workspace_document().unwrap(), &local));
    assert!(Arc::ptr_eq(&s.active().unwrap().doc, &before));
    assert!(!s.image_workspace_dirty());
}

#[test]
fn a_new_source_resets_versions_but_same_source_and_no_document_keep_the_session() {
    let mut s = source(8);
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 2);
    s.execute(LEAVE, json!({})).unwrap();
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 2);
    s.execute(LEAVE, json!({})).unwrap();
    s.execute("file.new", json!({"name":"Different","width":5,"height":3,"background":"#204080"})).unwrap();
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 1);
    assert_eq!(s.image_workspace_document().unwrap().size.width, 5);
    s.close(1).unwrap();
    s.close(0).unwrap();
    s.execute(LEAVE, json!({})).unwrap();
    let tabs = s.documents().len();
    s.close(0).unwrap();
    // An inactive leave cannot resurrect a tab from its retained image.
    assert_eq!(s.execute(LEAVE, json!({})).unwrap()["changed"], false);
    assert_eq!(s.documents().len(), tabs - 1);
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(info(&s)["versions"], 1);
    assert_eq!(s.image_workspace_document().unwrap().size.width, 5);
}

#[test]
fn cmyk_sixteen_bit_capture_and_centered_native_return_keep_source_identity() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":500,"height":400,"mode":"cmyk","depth":16,"background":"#c02828"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    let captured = s.image_workspace_document().unwrap();
    assert_eq!((captured.mode, captured.depth), (before.mode, before.depth));
    assert_eq!(captured.layers.len(), 1);
    s.execute("workspace.image.crop", json!({"x":50,"y":0,"width":400,"height":400})).unwrap();
    s.execute(LEAVE, json!({})).unwrap();
    let state = s.active().unwrap();
    assert_eq!((state.doc.id, state.doc.mode, state.doc.depth), (before.id, before.mode, before.depth));
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let bounds = photocraft_compose::layer_bounds(layer, state.doc.bounds());
    assert_eq!(bounds, photocraft_geom::Rect::new(50, 0, 450, 400));
}

#[test]
fn explicit_discard_keeps_source_and_clears_only_local_edits() {
    let mut s = source(8);
    let original = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    s.execute("workspace.image.discard", json!({})).unwrap();
    assert!(!s.image_workspace_active());
    assert!(!s.image_workspace_dirty());
    assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
    s.execute(ENTER, json!({})).unwrap();
    assert_eq!(s.image_workspace_document().unwrap().size.width, 12);
}

#[test]
fn malformed_workspace_options_are_errors_without_source_or_local_mutation() {
    let mut s = source(8);
    let original = s.active().unwrap().doc.clone();
    assert!(s.execute(ENTER, json!(false)).is_err());
    assert!(!s.image_workspace_active());
    s.execute(ENTER, json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    for (id, params) in [
        (LEAVE, json!({"unknown":true})),
        ("workspace.image.discard", json!(3)),
        ("workspace.image.rotate", json!({"direction":12})),
        ("workspace.image.flip", json!({"axis":"diagonal"})),
        ("workspace.image.version", json!({"index":u64::MAX})),
        ("workspace.image.crop", json!({"width":-1,"height":0})),
        ("workspace.image.download", json!({"path":"not-a-png.jpg"})),
    ] {
        assert!(s.execute(id, params).is_err(), "{id}");
    }
    assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
    assert!(Arc::ptr_eq(&local, s.image_workspace_document().unwrap()));
    assert!(s.image_workspace_active());
}

#[test]
fn explicit_png_download_preserves_native_working_image_and_source() {
    let mut s = source(32);
    let before = s.active().unwrap().doc.clone();
    s.execute(ENTER, json!({})).unwrap();
    s.execute("workspace.image.rotate", json!({})).unwrap();
    let local = s.image_workspace_document().unwrap().clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.png");
    s.execute("workspace.image.download", json!({"path":path})).unwrap();
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let result = photocraft_io::import("result.png", &bytes).unwrap().document;
    assert_eq!((result.size.width, result.size.height), (8, 12));
    assert!(Arc::ptr_eq(&local, s.image_workspace_document().unwrap()));
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
}
