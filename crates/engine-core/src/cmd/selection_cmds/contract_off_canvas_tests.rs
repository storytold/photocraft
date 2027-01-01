use photocraft_geom::Rect;
use serde_json::json;

const CONTRACT: &str = "select.modify.contract";

#[test]
fn contract_follows_a_lasso_crossing_each_canvas_edge_only_when_checked() {
    for bounds in [Rect::new(300, -30, 380, 40), Rect::new(300, 260, 380, 330), Rect::new(-30, 100, 40, 180), Rect::new(360, 100, 430, 180)] {
        let Rect { x0, y0, x1, y1 } = bounds;
        for checked in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
            s.execute("select.lasso", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]})).unwrap();
            assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds(), bounds);
            s.execute(CONTRACT, json!({"radius": 10, "applyAtCanvasBounds": checked})).unwrap();
            let doc = &s.active().unwrap().doc;
            let inset = bounds.inflate(-10);
            let expected = if checked { inset } else { inset.intersect(&doc.bounds()) };
            assert_eq!(doc.selection.as_ref().unwrap().content_bounds(), expected, "{bounds:?} checked={checked}");
        }
    }
}

#[test]
fn contract_refuses_an_oversized_off_canvas_window_before_reading_it() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 100, "width": 200, "height": 100})).unwrap();
    s.edit("Distant selection", |doc, _| {
        doc.selection.as_mut().unwrap().write_pixel(-50000, -50000, &[1.0]);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds();
    let steps = s.active().unwrap().history.past_len();
    let error = s.execute(CONTRACT, json!({"radius": 10, "applyAtCanvasBounds": true})).unwrap_err();
    assert!(error.to_string().contains("too large to modify"), "{error}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.selection.as_ref().unwrap().content_bounds(), before);
    assert_eq!(st.history.past_len(), steps);

    // Unchecked still reads the canvas alone and leaves the flush edge in place.
    s.execute(CONTRACT, json!({"radius": 10, "applyAtCanvasBounds": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().content_bounds(), Rect::new(0, 110, 190, 190));
}
