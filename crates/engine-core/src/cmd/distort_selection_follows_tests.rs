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

#[test]
fn empty_mesh_keeps_a_selection_with_default_coverage() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.edit("Setup", |doc, _| {
        doc.selection = Some(Surface::with_default(PixelFormat::GRAY8, &[1.0]));
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.selection.clone();
    s.execute(PUPPET, json!({"pins": [{"src": [30, 25], "dst": [36, 29]}], "expansion": -200})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selection.pixel(30, 25)[0] > 0.99);
    assert!(s.active().unwrap().doc.selection == before);
}

#[test]
fn empty_mesh_keeps_a_selection_over_transparent_pixels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(40, 30, 50, 40)), "#336699");
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
    let before = s.active().unwrap().doc.selection.clone();
    s.execute(PUPPET, json!({"pins": [{"src": [45, 35], "dst": [50, 38]}], "expansion": -200})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selection.pixel(15, 15)[0] > 0.99);
    assert!(s.active().unwrap().doc.selection == before);
}

#[test]
fn a_sub_pixel_warp_with_nearest_sampling_still_follows_the_moved_pixels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(40, 30, 50, 40)), "#336699");
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 60})).unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [45, 35], "dst": [45.2, 35.1]}], "mode": "rigid", "interpolation": "nearest"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selection.pixel(45, 35)[0] > 0.99);
    assert!(selection.pixel(15, 15)[0] < 0.01);
}

#[test]
fn moving_the_selection_off_canvas_does_not_deselect() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60})).unwrap();
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 40, "height": 30})).unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [30, 30], "dst": [130, 30]}], "mode": "rigid"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    assert!(selection.pixel(130, 30)[0] > 0.99);
    assert!(selection.pixel(30, 30)[0] < 0.01);
}

#[test]
fn a_selection_larger_than_the_content_becomes_what_the_moved_pixels_cover() {
    // Measured in the reference application: nothing stays selected where the selection lay over
    // transparent pixels, and half-transparent pixels are half selected afterwards.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1000, "height": 700, "background": "transparent"})).unwrap();
    crate::tests::fill_active(&mut s, Some(Rect::new(400, 150, 600, 450)), "#0000ff");
    crate::tests::fill_active(&mut s, Some(Rect::new(200, 150, 400, 450)), "#ff000080");
    s.execute("select.rect", json!({"x": 150, "y": 100, "width": 350, "height": 300})).unwrap();
    s.execute(PUPPET, json!({"pins": [{"src": [400, 300], "dst": [480, 350]}]})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    for (x, y, expected) in [(160, 110, 0.0), (210, 160, 0.0), (240, 390, 0.0), (300, 220, 0.5), (450, 300, 0.5), (500, 300, 1.0), (590, 300, 0.0)] {
        assert!((selection.pixel(x, y)[0] - expected).abs() < 0.02, "{x},{y}: {}", selection.pixel(x, y)[0]);
    }
}
