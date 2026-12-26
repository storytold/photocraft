use super::*;

#[test]
fn puppet_warp_moves_the_selection_and_undo_restores_both_surfaces() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(200, 150, 600, 450)), "#336699");
    s.execute("select.rect", json!({"x": 250, "y": 200, "width": 200, "height": 200})).unwrap();
    let before = s.active().unwrap().doc.clone();
    s.execute(PUPPET, json!({"pins": [{"src": [300, 250], "dst": [300, 250]}, {"src": [400, 350], "dst": [480, 400]}]})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    let b = selection.content_bounds();
    for (actual, expected) in [(b.x0, 257), (b.y0, 208), (b.x1, 522), (b.y1, 441)] {
        assert!(actual.abs_diff(expected) <= 8, "{b:?}");
    }
    s.execute("edit.undo", json!({})).unwrap();
    let after = &s.active().unwrap().doc;
    assert!(after.selection == before.selection);
    assert!(after.layers[0].surface() == before.layers[0].surface());
}

#[test]
fn puppet_warp_preserves_partial_coverage_in_a_moved_selection() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 30})).unwrap();
    s.edit("Setup", |doc, _| {
        doc.selection.as_mut().unwrap().fill_rect(Rect::new(25, 25, 35, 35), &[0.5]);
        Ok(())
    })
    .unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [30, 30], "dst": [40, 35]}], "mode": "rigid"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!((selection.pixel(40, 35)[0] - 0.5).abs() < 0.01);
    assert!(selection.pixel(20, 20)[0] < 0.01);
}
