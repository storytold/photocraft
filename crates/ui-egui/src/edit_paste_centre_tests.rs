//! Edit › Paste of a layer copied in the document, without a selection: on the middle of the canvas while the whole
//! canvas shows, at its old place in a view of a part of it (#29661).

use photocraft_engine::Session;
use photocraft_engine::actions_cmds::ActionsExt;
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
                assert!(off.iter().all(|d| d.abs() <= 1), "zoom {zoom}, turned {rotation}: {pasted:?}, {r}");
            }
            None => assert_eq!(pasted, copied, "zoom {zoom}, centre {centre:?}: {r}"),
        }
    }
}

fn shown(width: f32, height: f32, centre: [f64; 2], zoom: f64, rotation: f64) -> craft::behavior::CanvasView {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
    craft::behavior::CanvasView::new(rect, craft::behavior::kurbo::Point::new(centre[0], centre[1]), zoom).rotation(rotation)
}

#[test]
fn a_turned_view_does_not_count_the_corner_of_its_bounding_box_as_shown() {
    use crate::menus::invoke::shows_any_of;
    use photocraft_geom::Rect;

    // 200 x 200 points at 45 degrees: a diamond whose points reach 500 +- 141 on the axes, while its bounding box also
    // takes in the empty corners.
    let view = shown(200.0, 200.0, [500.0, 500.0], 1.0, 45.0);
    assert!(shows_any_of(&view, &Rect::new(495, 495, 505, 505)));
    assert!(!shows_any_of(&view, &Rect::new(620, 620, 630, 630)), "the box corner is off screen");
    assert!(shows_any_of(&view, &Rect::new(570, 500, 580, 510)), "the diamond's side is drawn");
}

#[test]
fn a_pixel_drawn_by_a_fraction_counts_as_shown() {
    use crate::menus::invoke::shows_any_of;
    use photocraft_geom::Rect;

    // 90 degrees at 4x over 800 x 400 points: the view ends 0.25 past the pixel's left edge at 550.
    let turned = shown(800.0, 400.0, [500.25, 500.0], 4.0, 90.0);
    assert!(shows_any_of(&turned, &Rect::new(550, 500, 551, 501)));
    let straight = shown(800.0, 400.0, [500.25, 500.0], 4.0, 0.0);
    assert!(shows_any_of(&straight, &Rect::new(400, 450, 401, 451)));
}

#[test]
fn rectangles_that_only_touch_or_are_empty_are_not_shown() {
    use crate::menus::invoke::shows_any_of;
    use photocraft_geom::Rect;

    let view = shown(100.0, 100.0, [50.0, 50.0], 1.0, 0.0);
    assert!(shows_any_of(&view, &Rect::new(0, 0, 1, 1)));
    assert!(!shows_any_of(&view, &Rect::new(100, 0, 110, 10)));
    assert!(!shows_any_of(&view, &Rect::new(-10, 0, 0, 10)));
    assert!(!shows_any_of(&view, &Rect::new(10, 10, 10, 20)));
}

/// In a view of a part of the canvas the paste asks to keep its place only where that decides it: with a selection the
/// recorded step is a plain Paste, which an action file can hold.
#[test]
fn a_partial_view_records_keep_position_only_without_a_selection() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    app.run("select.rect", json!({"x": 90, "y": 230, "width": 20, "height": 20})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "edit.copy", json!({})).unwrap();
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (4.0, [100.0, 240.0]);

    app.run("actions.record", json!({"name": "Paste"})).unwrap();
    // The first paste goes onto the selection and drops it.
    for _ in 0..2 {
        crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({})).unwrap();
    }
    app.run("actions.stop", json!({})).unwrap();
    let list = &app.session.actions().list;
    let action = (0..64).filter_map(|i| list.action(i)).find(|a| a.name == "Paste").unwrap();
    let kept: Vec<bool> = action.steps.iter().map(|step| step.params.get("keepPosition") == Some(&json!(true))).collect();
    assert_eq!(kept, [false, true]);
}

/// Where a plain Paste is not centred on the canvas anyway (a document with artboards), the partial view has no
/// origin to keep: the recorded step stays a plain Paste, which an action file can hold.
#[test]
fn a_partial_view_records_a_plain_paste_where_the_canvas_does_not_centre() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    for (id, params) in [
        ("file.new", json!({"width": 400, "height": 300})),
        ("layer.new.artboard", json!({"name": "Board", "rect": [0, 0, 400, 300]})),
        ("type.create", json!({"x": 62, "y": 280, "text": "Paste"})),
    ] {
        app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.copy", json!({})).unwrap();
    let view = &mut app.ui.views[0];
    (view.zoom, view.center) = (4.0, [100.0, 240.0]);

    app.run("actions.record", json!({"name": "Paste"})).unwrap();
    crate::menus::invoke(&mut app, &ctx, "edit.paste", json!({})).unwrap();
    app.run("actions.stop", json!({})).unwrap();
    let list = &app.session.actions().list;
    let action = (0..64).filter_map(|i| list.action(i)).find(|a| a.name == "Paste").unwrap();
    assert_eq!(action.steps.len(), 1);
    assert_eq!(action.steps[0].params.get("keepPosition"), None, "{}", action.steps[0].params);
}
