//! #29454: a Width or Height of 0 in the Paragraph Text Size dialog (Alt+drag with the Horizontal
//! Type tool) makes point text at the mouse release point, with the placeholder selected and in
//! edit mode, in one History state; with the placeholder preference off it starts empty. 1 / 1
//! still makes a 1 × 1 px box, `type.create` still refuses a zero-sized box, and the Vertical Type
//! Mask tool's dialog (not measured for 0) keeps today's refusal.

use craft::ui::dialog::DialogId;
use egui::Modifiers;
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use super::*;
use crate::canvas::testing::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::type_tool::{PARAGRAPH_PLACEHOLDER, PLACEHOLDER};

/// A 400 × 200 document with the Type tool ready.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Type;
    app
}

/// Press at `from` with ⌥ held, drag to `to` and release with ⌥ held.
fn drag_alt(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2]) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, Modifiers::ALT);
    if from != to {
        tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, Modifiers::ALT);
    }
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, Modifiers::ALT);
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// The open hosted dialog: id and fields. Asserts the Alt+drag opened the Paragraph Text Size dialog.
fn only_dialog(app: &PhotocraftApp) -> (DialogId, Value) {
    let open = app.framework.dialogs.open_dialogs();
    assert_eq!(open.len(), 1, "the Alt+drag opens one dialog");
    let d = &open[0];
    assert_eq!(d.key.as_deref(), Some(KEY), "it is the Paragraph Text Size dialog");
    (d.id, d.fields.clone().unwrap_or_default())
}

fn set(app: &mut PhotocraftApp, id: DialogId, fields: [(&str, Value); 2]) {
    let ctx = app.ctx().clone();
    for (field, value) in fields {
        for (field, value) in crate::control::dialogs::map_request(app, id, field, value) {
            app.framework.dialogs.set_json_field(&ctx, id, &field, value).unwrap();
        }
    }
}

fn text(app: &PhotocraftApp, id: u64) -> photocraft_doc::TextLayer {
    let st = app.session.active().unwrap();
    let layer = st.doc.layer(photocraft_doc::LayerId(id)).unwrap();
    let LayerContent::Text(t) = &layer.content else { panic!("not a type layer") };
    t.clone()
}

fn box_rect(app: &PhotocraftApp, id: u64) -> [f64; 4] {
    let t = text(app, id);
    let photocraft_doc::text::TextShape::Box { x, y, width, height } = t.shape else { panic!("not paragraph text") };
    [t.transform.m[4] + f64::from(x), t.transform.m[5] + f64::from(y), f64::from(width), f64::from(height)]
}

fn origin(app: &PhotocraftApp, id: u64) -> [f64; 2] {
    let t = text(app, id);
    [t.transform.m[4], t.transform.m[5]]
}

#[test]
fn zero_width_or_height_makes_point_text_at_the_release_point() {
    for (w, h) in [(0.0, 0.0), (0.0, 100.0), (100.0, 0.0)] {
        let what = format!("{w} / {h}");
        let mut app = app();
        let before_layers = layers(&app);
        let before_steps = history_len(&app);
        // Drag from (400, 300) to (450, 350): the measured drag whose release point is (450, 350).
        drag_alt(&mut app, [400.0, 300.0], [450.0, 350.0]);
        let (d, _) = only_dialog(&app);
        set(&mut app, d, [("width", json!(w)), ("height", json!(h))]);
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, d).unwrap();
        assert!(app.framework.dialogs.open_dialogs().is_empty(), "{what}: OK closes the dialog");
        assert_eq!(layers(&app), before_layers + 1, "{what}: one new layer");
        assert_eq!(history_len(&app), before_steps + 1, "{what}: one History state");
        let ed = app.ui.text_edit.as_ref().unwrap_or_else(|| panic!("{what}: in edit mode"));
        let t = text(&app, ed.layer);
        assert!(matches!(t.shape, photocraft_doc::text::TextShape::Point), "{what}: point text, no box");
        let got = origin(&app, ed.layer);
        assert!((got[0] - 450.0).abs() <= 1.0 && (got[1] - 350.0).abs() <= 1.0, "{what}: origin {got:?} at the release point (450, 350)");
        assert_eq!(t.text, PLACEHOLDER, "{what}: the point text placeholder");
        assert_eq!((ed.anchor, ed.caret), (0, PLACEHOLDER.chars().count()), "{what}: the placeholder is selected");
    }
}

#[test]
fn with_the_placeholder_preference_off_the_point_text_starts_empty() {
    let mut app = app();
    app.run("prefs.set", json!({"path": "type.fillNewTypeLayersWithPlaceholder", "value": false})).unwrap();
    drag_alt(&mut app, [400.0, 300.0], [450.0, 350.0]);
    let (d, _) = only_dialog(&app);
    set(&mut app, d, [("width", json!(0.0)), ("height", json!(0.0))]);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, d).unwrap();
    let ed = app.ui.text_edit.as_ref().expect("in edit mode");
    assert!(matches!(text(&app, ed.layer).shape, photocraft_doc::text::TextShape::Point), "point text");
    assert_eq!(text(&app, ed.layer).text, "", "starts empty, as a click does");
}

#[test]
fn one_by_one_still_makes_a_one_pixel_box() {
    let mut app = app();
    drag_alt(&mut app, [400.0, 300.0], [450.0, 350.0]);
    let (d, _) = only_dialog(&app);
    set(&mut app, d, [("width", json!(1.0)), ("height", json!(1.0))]);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, d).unwrap();
    let ed = app.ui.text_edit.as_ref().expect("in edit mode");
    // The Alt+drag sizes the rectangle from its centre (#29444): (400, 300) to (450, 350) drew 350..450 × 250..350.
    assert_eq!(box_rect(&app, ed.layer), [350.0, 250.0, 1.0, 1.0], "a 1 x 1 px paragraph box");
    let t = text(&app, ed.layer);
    assert_eq!(t.text, PARAGRAPH_PLACEHOLDER, "the paragraph placeholder");
}

#[test]
fn type_create_itself_still_refuses_a_zero_sized_box() {
    let mut app = app();
    for boxed in [json!([10, 10, 0, 50]), json!([10, 10, 50, 0]), json!([10, 10, 0, 0])] {
        let before = layers(&app);
        let e = app.run("type.create", json!({"text": "X", "box": boxed})).unwrap_err();
        assert!(e.contains("box width and height must be positive"), "{boxed}: {e}");
        assert_eq!(layers(&app), before, "{boxed}: nothing created");
    }
}

#[test]
fn a_negative_size_paired_with_zero_keeps_todays_refusal() {
    // The fields hold 0 to 300000 px (#29450), so a negative size never reaches OK: the field refuses
    // it when set, keeps its value, and OK then makes no point text for the negative side.
    for (field, other) in [("width", "height"), ("height", "width")] {
        let what = format!("{field} -5 / {other} 0");
        let mut app = app();
        let before = layers(&app);
        let steps = history_len(&app);
        drag_alt(&mut app, [400.0, 300.0], [450.0, 350.0]);
        let (d, _) = only_dialog(&app);
        let ctx = app.ctx().clone();
        for (name, value) in [(other, json!(0.0)), (field, json!(-5.0))] {
            for (name, value) in crate::control::dialogs::map_request(&app, d, name, value) {
                let set = app.framework.dialogs.set_json_field(&ctx, d, &name, value);
                assert_eq!(set.is_err(), name == field, "{what}: only the negative size is refused: {set:?}");
            }
        }
        let (_, fields) = only_dialog(&app);
        assert_ne!(fields[field].as_f64(), Some(-5.0), "{what}: the negative size is not kept");
        assert_eq!(layers(&app), before, "{what}: no layer is made");
        assert_eq!(history_len(&app), steps, "{what}: no History state");
        assert!(app.ui.text_edit.is_none(), "{what}: no edit session");
    }
}

#[test]
fn a_drag_up_or_to_the_left_keeps_todays_refusal_for_zero() {
    // Not measured: a drag up or to the left (or one axis of each) keeps the box path, which
    // refuses a size of 0, instead of making point text.
    for (from, to) in [([450.0, 350.0], [400.0, 300.0]), ([450.0, 300.0], [400.0, 350.0]), ([400.0, 350.0], [450.0, 300.0])] {
        let what = format!("{from:?} -> {to:?}");
        let mut app = app();
        let before = layers(&app);
        let steps = history_len(&app);
        drag_alt(&mut app, from, to);
        let (d, _) = only_dialog(&app);
        set(&mut app, d, [("width", json!(0.0)), ("height", json!(100.0))]);
        let ctx = app.ctx().clone();
        crate::dialogs::confirm(&mut app, &ctx, d).unwrap();
        assert_eq!(layers(&app), before, "{what}: no layer is made");
        assert_eq!(history_len(&app), steps, "{what}: no History state");
        assert!(app.ui.text_edit.is_none(), "{what}: no edit session");
        assert!(app.ui.status_error, "{what}: the refusal is reported: {}", app.ui.status);
    }
}

#[test]
fn the_vertical_type_mask_dialog_keeps_todays_refusal_for_zero() {
    // Not measured for the Vertical Type Mask tool: 0 keeps today's rule (type.create refuses a
    // zero-sized box), so no layer and no edit session are made.
    let mut app = app();
    app.ui.tool = Tool::VerticalTypeMask;
    let before = layers(&app);
    let steps = history_len(&app);
    drag_alt(&mut app, [100.0, 50.0], [200.0, 150.0]);
    let (d, _) = only_dialog(&app);
    set(&mut app, d, [("width", json!(0.0)), ("height", json!(100.0))]);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, d).unwrap();
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "OK closes the dialog");
    assert_eq!(layers(&app), before, "no layer is made");
    assert_eq!(history_len(&app), steps, "no History state");
    assert!(app.ui.text_edit.is_none(), "no edit session");
    assert!(app.ui.status_error, "the refusal is reported: {}", app.ui.status);
}
