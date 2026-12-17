//! #25373: Free Transform over several layers frames the union of the layers, not the part of it
//! inside the selection. One layer with a selection keeps the selection's frame.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;

/// A 1000 x 700 document with layer A (100,100-300,300) and layer B (500,300-800,500), a rectangular
/// selection 150,150-700,450, and the layers of `selected` (by index) selected.
fn document(selected: &[usize]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    app.sync_views();
    let mut ids: Vec<LayerId> = Vec::new();
    for rect in [Rect::new(100, 100, 300, 300), Rect::new(500, 300, 800, 500)] {
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("paint", |doc, l| {
                doc.layer_mut(l.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        ids.push(app.session.active().unwrap().active_layer.unwrap());
    }
    app.session.execute("select.rect", json!({"x": 150, "y": 150, "width": 550, "height": 300})).unwrap();
    for (n, &i) in selected.iter().enumerate() {
        let params = if n == 0 { json!({"layer": ids[i].0}) } else { json!({"layer": ids[i].0, "mode": "add"}) };
        app.session.execute("layer.select", params).unwrap();
    }
    app
}

/// Edit > Free Transform, and the box it opens: `[x0, y0, x1, y1]`.
fn opened_box(app: &mut PhotocraftApp) -> [f64; 4] {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    crate::tools::transform_tool::preview::finish_preview(app, &ctx, true);
    app.ui.transform.as_ref().unwrap().rect_array()
}

#[test]
fn several_layers_box_is_the_union_of_the_layers() {
    let mut app = document(&[0, 1]);
    assert_eq!(opened_box(&mut app), [100.0, 100.0, 800.0, 500.0]);
}

/// The Move tool's transform controls show the box a press on them opens.
#[test]
fn several_layers_controls_frame_the_union_too() {
    let mut app = document(&[0, 1]);
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    let b = crate::canvas::transform_controls_frame(&app).unwrap();
    assert_eq!([b.x0, b.y0, b.x1, b.y1], [100.0, 100.0, 800.0, 500.0]);
}

#[test]
fn one_layer_box_is_still_the_selection() {
    let mut app = document(&[0]);
    assert_eq!(opened_box(&mut app), [150.0, 150.0, 700.0, 450.0]);
}
