use super::*;

#[test]
fn reveal_all_moves_the_selection_with_the_original_canvas() {
    for (paint, shift) in [
        (Rect::new(-20, 10, 10, 30), 20),
        (Rect::new(190, 10, 220, 30), 0),
        (Rect::new(10, 90, 30, 120), 0),
    ] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, Some(paint), "#ff0000");
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let old = before.selection.as_ref().unwrap();
        let original = old.content_bounds();
        let steps = s.active().unwrap().history.past_len();

        s.execute("image.revealAll", json!({})).unwrap();
        let after = s.active().unwrap();
        let moved = after.doc.selection.as_ref().unwrap();
        assert_eq!(moved.content_bounds(), original.translate(shift, 0));
        assert_eq!(moved.read_region(moved.content_bounds()), old.read_region(original));
        assert_eq!(after.history.past_len(), steps + 1);
        assert!(s.undo());
        let restored = &s.active().unwrap().doc;
        assert_eq!(restored.size, before.size);
        assert!(restored.selection == before.selection);
    }
}

#[test]
fn reveal_all_still_clears_feathered_selections_and_on_top_growth() {
    for (paint, feather) in [(Rect::new(10, -20, 30, 10), 0), (Rect::new(-20, 10, 10, 30), 3)] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        crate::tests::fill_active(&mut s, Some(paint), "#ff0000");
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20, "feather": feather})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_some());
        s.execute("image.revealAll", json!({})).unwrap();
        assert!(s.active().unwrap().doc.selection.is_none());
    }
}
