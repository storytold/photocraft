use serde_json::json;

#[test]
fn picture_frame_uses_the_layer_name_for_undo_and_redo() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":160,"height":120,"background":"transparent"})).unwrap();
    let before = s.active().unwrap().history.past_len();
    let result = s.execute("filter.render.pictureFrame", json!({"frame":13, "newLayer":true})).unwrap();
    let d = s.active().unwrap();
    let id = photocraft_doc::LayerId(result["layer"].as_u64().unwrap());
    assert_eq!(d.doc.layer(id).unwrap().name, "Picture Frame");
    assert_eq!(d.history.past_len(), before + 1);
    assert_eq!(d.history.undo_label(), Some("Picture Frame"));
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).is_none());
    assert_eq!(s.active().unwrap().history.redo_label(), Some("Picture Frame"));
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Picture Frame"));
}
