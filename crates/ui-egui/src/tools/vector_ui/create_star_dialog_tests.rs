//! #16871: semantic Star click fields, exact outline, session prefill and unchanged short-drag placement.

use crate::{PhotocraftApp, canvas::testing, state::Tool};
use craft::draw::ui::shape_drag::CreateShapeDialog;
use craft::ui::dialog::{DialogId, StackDialog as _};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.ui.tool = Tool::Star;
    app
}
fn click(app: &mut PhotocraftApp, at: [f64; 2]) -> DialogId {
    testing::click(app, at, egui::Modifiers::NONE);
    app.framework.dialogs.get::<CreateShapeDialog>().unwrap().id()
}
fn set(app: &mut PhotocraftApp, id: DialogId, outer: f64, inner: f64, points: u32) {
    let ctx = app.ctx().clone();
    for (key, value) in [("outerRadius", json!(outer)), ("innerRadius", json!(inner)), ("points", json!(points))] {
        app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    }
}
fn fields(app: &PhotocraftApp) -> Value {
    app.framework.dialogs.get::<CreateShapeDialog>().unwrap().json_fields().unwrap()
}
fn anchors(app: &PhotocraftApp) -> Vec<[f64; 2]> {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!(layer.name, "Star 1");
    let LayerContent::Shape(shape) = &layer.content else { panic!("expected shape") };
    assert!(shape.fill.is_some(), "the existing tool paint is retained");
    shape.path.subpaths[0].knots.iter().map(|k| [k.anchor.x, k.anchor.y]).collect()
}
fn near(actual: [f64; 2], expected: [f64; 2]) {
    assert!((actual[0] - expected[0]).hypot(actual[1] - expected[1]) < 0.5, "{actual:?} vs {expected:?}");
}
#[test]
fn click_lists_only_star_fields_and_matches_the_measured_five_point_outline() {
    for at in [[400.0, 300.0], [200.0, 450.0]] {
        let mut app = app();
        let id = click(&mut app, at);
        let values = fields(&app);
        assert_eq!(values.as_object().unwrap().len(), 3);
        for key in ["outerRadius", "innerRadius", "points"] {
            assert!(values.get(key).is_some());
        }
        set(&mut app, id, 100.0, 38.0, 5);
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        let observed = [
            [450.0, 200.0],
            [472.34, 269.26],
            [545.11, 269.10],
            [486.14, 311.74],
            [508.78, 380.90],
            [450.0, 338.0],
            [391.22, 380.90],
            [413.86, 311.74],
            [354.89, 269.10],
            [427.66, 269.26],
        ];
        let actual = anchors(&app);
        assert_eq!(actual.len(), 10);
        for (actual, expected) in actual.into_iter().zip(observed) {
            near(actual, [expected[0] + at[0] - 400.0, expected[1] + at[1] - 300.0]);
        }
    }
}
#[test]
fn equal_zero_and_inverted_radii_keep_all_anchors_and_points_write_back() {
    for (outer, inner, points) in [(50.0, 50.0, 6), (100.0, 0.0, 5), (100.0, 200.0, 5), (100.0, 38.0, 4)] {
        let mut app = app();
        let id = click(&mut app, [400.0, 300.0]);
        set(&mut app, id, outer, inner, points);
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        assert_eq!(app.ui.tool_options.star_points, points);
        let actual = anchors(&app);
        assert_eq!(actual.len(), 2 * points as usize);
        let center = [400.0 + outer / 2.0, 300.0];
        for (index, at) in actual.iter().enumerate() {
            let radius = if index.is_multiple_of(2) { outer } else { inner };
            assert!(((at[0] - center[0]).hypot(at[1] - center[1]) - radius).abs() < 0.01);
        }
        if points == 4 {
            near(actual[0], [520.71, 229.29]);
        }
    }
}
#[test]
fn session_prefill_survives_documents_and_reset_but_points_follow_the_tool() {
    let mut app = app();
    let id = click(&mut app, [400.0, 300.0]);
    set(&mut app, id, 101.0, 38.38, 6);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    crate::tool_reset::reset_options(&mut app.ui.tool_options, Tool::Star);
    app.run("file.new", json!({"width":800,"height":600})).unwrap();
    click(&mut app, [200.0, 200.0]);
    assert_eq!(fields(&app), json!({"outerRadius":101.0,"innerRadius":38.38,"points":5}));
}
#[test]
fn cancel_creates_no_layer_or_history_and_does_not_remember_pending_values() {
    let mut app = app();
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    let id = click(&mut app, [400.0, 300.0]);
    let initial = fields(&app);
    set(&mut app, id, 101.0, 38.38, 6);
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc, before);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    click(&mut app, [400.0, 300.0]);
    assert_eq!(fields(&app), initial);
}
#[test]
fn a_one_pixel_drag_keeps_the_old_top_left_box_placement() {
    let mut app = app();
    testing::press(&mut app, [400.0, 300.0], egui::Modifiers::NONE);
    testing::move_to(&mut app, [401.0, 300.0], egui::Modifiers::NONE);
    testing::release(&mut app, [401.0, 300.0], egui::Modifiers::NONE);
    let id = app.framework.dialogs.get::<CreateShapeDialog>().unwrap().id();
    set(&mut app, id, 100.0, 38.0, 5);
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    // The old 200x200 box starts at the rounded press; it is not the measured true-click placement.
    near(anchors(&app)[0], [500.0, 300.0]);
}
#[test]
fn a_successful_star_drag_prefills_the_next_dialog_without_changing_drag_geometry() {
    let mut app = app();
    testing::press(&mut app, [200.0, 200.0], egui::Modifiers::NONE);
    testing::move_to(&mut app, [400.0, 400.0], egui::Modifiers::NONE);
    testing::release(&mut app, [400.0, 400.0], egui::Modifiers::NONE);
    click(&mut app, [500.0, 300.0]);
    assert_eq!(fields(&app), json!({"outerRadius":100.0,"innerRadius":50.0,"points":5}));
}

#[test]
fn successful_star_drags_remember_radii_when_shape_and_path_history_are_full() {
    for mode in [craft::draw::ui::VectorMode::Shape, craft::draw::ui::VectorMode::Path] {
        let mut app = app();
        app.run("prefs.set", json!({"values": {"performance.historyStates": 1}})).unwrap();
        app.ui.tool_options.shape_mode = mode;
        for end in [[260.0, 260.0], [400.0, 400.0]] {
            testing::press(&mut app, [200.0, 200.0], egui::Modifiers::NONE);
            testing::move_to(&mut app, end, egui::Modifiers::NONE);
            testing::release(&mut app, end, egui::Modifiers::NONE);
            assert_eq!(app.session.active().unwrap().history.past_len(), 1, "{mode:?}: a full list evicts its oldest state");
        }
        crate::dialogs::shape_dialog::open(&mut app, craft::draw::ui::shape_drag::ShapeKind::Star, craft::behavior::kurbo::Point::new(500.0, 300.0)).unwrap();
        assert_eq!(fields(&app), json!({"outerRadius":100.0,"innerRadius":50.0,"points":5}), "{mode:?}");
    }
}

#[test]
fn aborted_and_degenerate_star_drags_keep_previous_radii() {
    use craft::behavior::kurbo::Rect;
    use craft::draw::geometry::shape::ShapeGeometry;
    use craft::draw::ui::shape_drag::ShapeKind;
    use craft::keymap::Mods;

    let mut app = app();
    crate::dialogs::shape_dialog::remember_star_radii(&app, (27.0, 9.0));
    let before = app.session.active().unwrap().doc.clone();
    let steps = app.session.active().unwrap().history.past_len();
    testing::press(&mut app, [200.0, 200.0], egui::Modifiers::NONE);
    testing::move_to(&mut app, [400.0, 400.0], egui::Modifiers::NONE);
    testing::key(&mut app, egui::Key::Escape, egui::Modifiers::NONE);
    testing::release(&mut app, [400.0, 400.0], egui::Modifiers::NONE);
    let degenerate = ShapeGeometry::Polygon { rect: Rect::new(200.0, 200.0, 200.0, 400.0), sides: 5, star_ratio: 0.5 };
    super::super::shapes::finish_drag(&mut app, ShapeKind::Star, &degenerate, Mods::NONE);
    assert_eq!(app.session.active().unwrap().doc, before);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps);
    click(&mut app, [500.0, 300.0]);
    assert_eq!(fields(&app), json!({"outerRadius":27.0,"innerRadius":9.0,"points":5}));
}

#[test]
fn a_rejected_star_command_does_not_remember_the_drag_radii() {
    use craft::behavior::kurbo::{Point, Rect};
    use craft::draw::geometry::shape::ShapeGeometry;
    use craft::draw::ui::shape_drag::ShapeKind;
    use craft::keymap::Mods;

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.ui.tool = Tool::Star;
    crate::dialogs::shape_dialog::remember_star_radii(&app, (27.0, 9.0));
    let geometry = ShapeGeometry::Polygon { rect: Rect::new(200.0, 200.0, 400.0, 400.0), sides: 5, star_ratio: 0.5 };
    super::super::shapes::finish_drag(&mut app, ShapeKind::Star, &geometry, Mods::NONE);
    assert!(app.ui.status_error, "no active document rejects the command");
    assert!(app.session.active().is_none());
    crate::dialogs::shape_dialog::open(&mut app, ShapeKind::Star, Point::new(500.0, 300.0)).unwrap();
    assert_eq!(fields(&app), json!({"outerRadius":27.0,"innerRadius":9.0,"points":5}));
}
#[test]
fn polygon_keeps_its_width_height_sides_ratio_and_center_fields() {
    let mut app = app();
    app.ui.tool = Tool::Polygon;
    click(&mut app, [400.0, 300.0]);
    let values = fields(&app);
    for key in ["width", "height", "sides", "starRatio", "fromCenter"] {
        assert!(values.get(key).is_some());
    }
    assert!(values.get("outerRadius").is_none());
}
