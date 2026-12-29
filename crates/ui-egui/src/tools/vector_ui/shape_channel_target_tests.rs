//! #33437: while the Quick Mask or an alpha channel is edited, a shape tool in Shape mode paints its shape there, as
//! one History step named after the tool and without a layer; back on the layers it draws shape layers again.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// Inside the ring's band and inside its hole, for the drag of [`drag`].
const BAND: [i32; 2] = [54, 100];
const HOLE: [i32; 2] = [100, 100];

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.ui.presets_ui.custom_shape = "Ring".into();
    app.ui.tool = Tool::CustomShape;
    app
}

fn drag(app: &mut PhotocraftApp) {
    testing::press(app, [50.0, 50.0], Modifiers::NONE);
    testing::move_to(app, [150.0, 150.0], Modifiers::NONE);
    testing::release(app, [150.0, 150.0], Modifiers::NONE);
    assert!(!app.ui.status_error, "{}", app.ui.status);
}

fn state(app: &PhotocraftApp) -> &photocraft_engine::DocState {
    app.session.active().unwrap()
}

#[test]
fn a_drag_in_quick_mask_paints_the_mask_and_leaves_the_layers() {
    let mut app = app();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    // After entering, which brings the mask's own colours, white in front.
    app.run("tools.setColors", json!({"foreground": [0, 0, 0], "background": [1, 1, 1]})).unwrap();
    let (layers, steps) = (state(&app).doc.layers.len(), state(&app).history.past_len());
    drag(&mut app);
    let masked = |app: &PhotocraftApp| [BAND, HOLE].map(|[x, y]| state(app).doc.quick_mask.as_ref().unwrap().surface.sample_channel(x, y, 0));
    assert_eq!(masked(&app), [0.0, 1.0], "the shape is painted, its hole is not");
    assert_eq!((state(&app).doc.layers.len(), state(&app).history.past_len()), (layers, steps + 1));
    assert_eq!(state(&app).history.undo_label(), Some("Custom Shape Tool"));

    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(masked(&app), [1.0, 1.0]);
    app.run("edit.redo", json!({})).unwrap();

    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    let selection = state(&app).doc.selection.as_ref().expect("the mask is a selection now");
    assert_eq!([BAND, HOLE].map(|[x, y]| selection.sample_channel(x, y, 0)), [0.0, 1.0]);
    drag(&mut app);
    assert_eq!(state(&app).doc.layers.len(), layers + 1, "a shape layer again");
}

#[test]
fn a_drag_with_an_alpha_channel_targeted_paints_the_grey_of_the_foreground() {
    let mut app = app();
    app.run("channel.new", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": [1, 0, 0], "background": [0, 0, 0]})).unwrap();
    let layers = state(&app).doc.layers.len();
    drag(&mut app);
    assert_eq!(state(&app).doc.layers.len(), layers);
    // The recorded drag replays in the colour it painted, not the foreground at playback.
    let band = |app: &PhotocraftApp| state(app).doc.channels[0].surface.sample_channel(BAND[0], BAND[1], 0);
    let painted = band(&app);
    let (id, params) = app.session.journal.last().cloned().unwrap();
    app.run("edit.undo", json!({})).unwrap();
    assert_ne!(band(&app), painted);
    app.run("tools.setColors", json!({"foreground": [0, 0, 1]})).unwrap();
    app.run(&id, params).unwrap();
    assert_eq!(band(&app), painted);
    app.run("tools.setColors", json!({"foreground": [1, 0, 0]})).unwrap();
    // The Pencil's grey for the same colour, painted into the ring's hole.
    let points = json!([[HOLE[0], HOLE[1]], [HOLE[0] + 1, HOLE[1]]]);
    let level = |app: &PhotocraftApp, [x, y]: [i32; 2]| state(app).doc.channels[0].surface.sample_channel(x, y, 0);
    assert_eq!(level(&app, HOLE), 0.0);
    app.run("paint.pencil", json!({"points": points, "size": 9})).unwrap();
    assert!(level(&app, BAND) > 0.0);
    assert_eq!(level(&app, BAND), level(&app, HOLE));
}

#[test]
fn every_shape_tool_and_the_dialog_paint_one_named_step() {
    use craft::draw::geometry::shape::ShapeGeometry;
    // The drag's middle is on every shape and on the Line's stroke (its pixel only partly covered); its corner is on none.
    let (middle, corner) = ([100, 100], [20, 20]);
    let tools = [
        (Tool::Rectangle, "Rectangle Tool", true),
        (Tool::EllipseShape, "Ellipse Tool", true),
        (Tool::Triangle, "Triangle Tool", true),
        (Tool::Polygon, "Polygon Tool", true),
        (Tool::Star, "Star Tool", true),
        (Tool::Line, "Line Tool", false),
    ];
    for (tool, name, solid) in tools {
        // A fresh mask for each, so one tool's painting cannot stand for another's.
        let mut app = app();
        app.run("select.editInQuickMaskMode", json!({})).unwrap();
        app.run("tools.setColors", json!({"foreground": [0, 0, 0], "background": [1, 1, 1]})).unwrap();
        let (layers, steps) = (state(&app).doc.layers.len(), state(&app).history.past_len());
        app.ui.tool = tool;
        drag(&mut app);
        let level = |[x, y]: [i32; 2]| state(&app).doc.quick_mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
        let (inside, outside) = (level(middle), level(corner));
        assert!(if solid { inside == 0.0 } else { inside < 1.0 }, "{name} paints the mask where it is drawn: {inside}");
        assert_eq!(outside, 1.0, "{name} paints nothing outside its shape");
        assert_eq!(state(&app).doc.layers.len(), layers, "{name} makes no layer");
        assert_eq!((state(&app).history.past_len(), state(&app).history.undo_label()), (steps + 1, Some(name)));
    }
    // The dialog's OK on a fresh mask, so no drag above can stand for its painting.
    let mut app = app();
    app.run("select.editInQuickMaskMode", json!({})).unwrap();
    app.run("tools.setColors", json!({"foreground": [0, 0, 0], "background": [1, 1, 1]})).unwrap();
    let (layers, steps) = (state(&app).doc.layers.len(), state(&app).history.past_len());
    let ellipse = ShapeGeometry::Ellipse { rect: craft::behavior::kurbo::Rect::new(20.0, 20.0, 60.0, 60.0) };
    crate::vector_ui::create_geometry(&mut app, &ellipse, crate::vector_ui::kind_of(Tool::EllipseShape), None).unwrap();
    let level = |app: &PhotocraftApp, [x, y]: [i32; 2]| state(app).doc.quick_mask.as_ref().unwrap().surface.sample_channel(x, y, 0);
    assert_eq!([level(&app, [40, 40]), level(&app, [100, 100])], [0.0, 1.0], "the ellipse is painted, nothing else");
    assert_eq!((state(&app).doc.layers.len(), state(&app).history.past_len()), (layers, steps + 1));
    assert_eq!(state(&app).history.undo_label(), Some("Ellipse Tool"));
}
