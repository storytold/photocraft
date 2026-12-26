use serde_json::json;

#[test]
fn canvas_turns_drop_the_selection_in_the_same_undoable_step() {
    for (command, label) in [
        ("image.imageRotation.180", "Rotate Canvas"),
        ("image.imageRotation.90cw", "Rotate Canvas"),
        ("image.imageRotation.90ccw", "Rotate Canvas"),
        ("image.imageRotation.flipCanvasHorizontal", "Flip Canvas Horizontal"),
        ("image.imageRotation.flipCanvasVertical", "Flip Canvas Vertical"),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 401, "height": 301})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 50, "height": 30})).unwrap();
        let before = s.active().unwrap();
        let selection = before.doc.selection.clone().unwrap();
        let steps = before.history.past_len();

        s.execute(command, json!({})).unwrap();
        let after = s.active().unwrap();
        assert!(after.doc.selection.is_none(), "{command}");
        assert_eq!(after.history.past_len(), steps + 1, "{command}");
        assert_eq!(after.history.undo_label(), Some(label), "{command}");
        assert!(s.undo());
        assert!(s.active().unwrap().doc.selection.as_ref() == Some(&selection), "{command}");
    }
}
