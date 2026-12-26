//! Edit › Paste of a layer copied in the document, without a selection: on the middle of the canvas while the whole
//! canvas shows, at its old place in a view of a part of it (#29661).

use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, Services};

#[test]
fn a_copied_layer_pastes_on_the_canvas_centre_only_while_the_whole_canvas_shows() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    for (id, params) in [("file.new", json!({"width": 400, "height": 300})), ("type.create", json!({"x": 62, "y": 280, "text": "Paste"}))] {
        app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.copy", json!({})).unwrap();
    let copied = app.session.clipboard.as_ref().unwrap().bounds;

    // Zoom, view centre, rotation, and the middle of the paste (`None`: at the copied place).
    for (zoom, centre, rotation, middle) in [
        (1.0, [200.0, 150.0], 0.0, Some([200, 150])),
        // The turned canvas shows whole, though the copy lies outside the same view without the turn.
        (1.45, [200.0, 25.0], 90.0, Some([200, 150])),
        (1.0, [450.0, 150.0], 0.0, None),
        (4.0, [100.0, 240.0], 0.0, None),
        // The copy is out of view: the view's centre.
        (4.0, [300.0, 80.0], 0.0, Some([300, 80])),
    ] {
        let view = &mut app.ui.views[0];
        (view.zoom, view.center, view.rotation) = (zoom, centre, rotation);
        let r = crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({})).unwrap();
        let st = app.session.active().unwrap();
        let pasted = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().covered_bounds();
        match middle {
            Some([x, y]) => {
                let off = [pasted.x0 + pasted.x1 - 2 * x, pasted.y0 + pasted.y1 - 2 * y];
                assert!(off.iter().all(|d| d.abs() <= 2), "zoom {zoom}, turned {rotation}: {pasted:?}, {r}");
            }
            None => assert_eq!(pasted, copied, "zoom {zoom}, centre {centre:?}: {r}"),
        }
    }
}
