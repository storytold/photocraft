use super::*;

fn selected(ellipse: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 100, "height": 60, "ellipse": ellipse})).unwrap();
    s
}

#[test]
fn crop_to_selection_translates_the_mask_and_undo_restores_it() {
    for ellipse in [false, true] {
        let mut s = selected(ellipse);
        let before = s.active().unwrap().doc.clone();
        let mask = before.selection.as_ref().unwrap();
        s.execute("image.crop", json!({})).unwrap();
        let cropped = &s.active().unwrap().doc;
        let selection = cropped.selection.as_ref().unwrap();
        assert_eq!(cropped.bounds(), Rect::new(0, 0, 100, 60));
        assert_eq!(selection.content_bounds(), cropped.bounds());
        assert_eq!(selection.read_region(cropped.bounds()), mask.read_region(Rect::new(10, 10, 110, 70)));
        assert!(s.undo());
        let restored = &s.active().unwrap().doc;
        assert_eq!(restored.size, before.size);
        assert!(restored.selection == before.selection);
    }
}

#[test]
fn an_explicit_frame_or_resample_still_clears_the_selection() {
    for params in [json!({"x": 10, "y": 10, "width": 100, "height": 60}), json!({"targetWidth": 50, "targetHeight": 30})] {
        let mut s = selected(true);
        s.execute("image.crop", params).unwrap();
        assert!(s.active().unwrap().doc.selection.is_none());
    }
}
