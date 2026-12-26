//! Edit › Paste of a layer copied in the document, without a selection: on the middle of the canvas while the whole
//! canvas shows, at its old place in a view of a part of it (#29661).

use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, Services};

#[test]
fn a_copied_layer_pastes_on_the_canvas_centre_only_while_the_whole_canvas_shows() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    for (id, params) in [("file.new", json!({"width": 400, "height": 300})), ("type.create", json!({"x": 62, "y": 250, "text": "Paste"}))] {
        app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.copy", json!({})).unwrap();
    let copied = app.session.clipboard.as_ref().unwrap().bounds;

    // (zoom, view centre, whether the whole canvas shows)
    for (zoom, centre, whole) in [(1.0, [200.0, 150.0], true), (1.0, [450.0, 150.0], false), (4.0, [100.0, 240.0], false)] {
        app.ui.views[0].zoom = zoom;
        app.ui.views[0].center = centre;
        let r = crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({})).unwrap();
        let st = app.session.active().unwrap();
        let pasted = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().covered_bounds();
        if whole {
            let (across, down) = (pasted.x0 - (400 - pasted.x1), pasted.y0 - (300 - pasted.y1));
            assert!(across.abs() <= 1 && down.abs() <= 1, "in the middle: {pasted:?}, {r}");
        } else {
            assert_eq!(pasted, copied, "zoom {zoom}, centre {centre:?}: {r}");
        }
    }
}
