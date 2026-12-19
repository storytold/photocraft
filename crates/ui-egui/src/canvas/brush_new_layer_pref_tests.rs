//! #25924: with Preferences › General › Create new layer when brushing on, a Brush stroke on a Smart Object or type
//! layer paints into a new pixel layer directly above it, in one "Brush Tool" history step, instead of asking to
//! rasterize. Off, the Rasterize question opens as before.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, release};
use crate::dialogs::alerts;
use crate::rasterize_prompt::Rasterize;
use crate::state::Tool;

const NONE: Modifiers = Modifiers::NONE;

/// A white document with a painted pixel layer turned into a Smart Object (the active layer), the Brush chosen and the
/// preference set to `on`.
fn app(on: bool) -> Box<PhotocraftApp> {
    app_with(on, |_| {})
}

/// [`app`] with `more` run before the document is shown.
fn app_with(on: bool, more: impl FnOnce(&mut PhotocraftApp)) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 200, "height": 150, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("paint.stroke", json!({"points": [[20, 20], [40, 20]], "size": 10, "hardness": 1.0, "color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    more(&mut app);
    app.run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": on}})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 30.0, "hardness": 1.0, "opacity": 1.0, "smoothing": {"amount": 0.0}}})).unwrap();
    app.ui.tool = Tool::Brush;
    app
}

/// A drag that starts on the type layer's text (a press beside the text of a type layer is not refused today, with or
/// without the setting) and on the Smart Object's content.
fn stroke(app: &mut PhotocraftApp) {
    press(app, [14.0, 26.0], NONE);
    move_to(app, [140.0, 26.0], NONE);
    release(app, [140.0, 26.0], NONE);
}

/// The kind of each top-level layer, bottom first, and the index of the active one.
fn stack(app: &PhotocraftApp) -> (Vec<&'static str>, Option<usize>) {
    let st = app.session.active().unwrap();
    let kinds = st.doc.layers.iter().map(|l| l.content.kind_name()).collect();
    (kinds, st.doc.layers.iter().position(|l| Some(l.id) == st.active_layer))
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn last_step(app: &PhotocraftApp) -> String {
    app.session.active().unwrap().history.undo_label().unwrap_or_default().to_owned()
}

fn active_alpha(app: &PhotocraftApp, x: i32, y: i32) -> f32 {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().map_or(0.0, |s| s.rgba(x, y)[3])
}

/// The press paints a new pixel layer right above the layer that was active, which becomes active, in one step named
/// Brush Tool that one Undo takes away whole.
fn assert_new_layer_above(mut app: Box<PhotocraftApp>, target: &str) {
    let (before, active) = stack(&app);
    let active = active.unwrap();
    assert_eq!(before[active], target);
    let steps = past(&app);
    stroke(&mut app);
    assert!(alerts::prompt_tagged::<Rasterize>(&app).is_none(), "{target}: no Rasterize question");
    let (after, now) = stack(&app);
    assert_eq!(after.len(), before.len() + 1, "{target}: one layer added");
    assert_eq!(now, Some(active + 1), "{target}: the new layer is directly above and active");
    assert_eq!(after[active + 1], "Pixel");
    assert_eq!(after[active], target, "{target}: the layer itself is left as it was");
    assert!(active_alpha(&app, 100, 26) > 0.5, "{target}: the stroke is on the new layer");
    assert_eq!(past(&app), steps + 1, "{target}: one history step");
    assert_eq!(last_step(&app), "Brush Tool");
    assert!(app.session.undo());
    assert_eq!(stack(&app), (before, Some(active)), "{target}: one Undo takes the layer and the stroke away");
}

#[test]
fn on_a_stroke_on_a_smart_object_paints_a_new_layer_above_it_in_one_brush_tool_step() {
    assert_new_layer_above(app(true), "Smart Object");
}

#[test]
fn on_a_stroke_on_a_type_layer_does_the_same() {
    // Made before the document is shown, so no type editing session is open on the canvas.
    let app = app_with(true, |app| {
        app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 12})).unwrap();
    });
    assert_new_layer_above(app, "Type");
}

#[test]
fn on_with_a_pixel_layer_already_above_the_new_layer_still_goes_directly_above_the_smart_object() {
    let mut app = app(true);
    let smart = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": smart.0})).unwrap();
    assert_new_layer_above(app, "Smart Object");
}

#[test]
fn on_the_next_stroke_on_the_new_layer_is_a_step_of_its_own() {
    let mut app = app(true);
    stroke(&mut app);
    let (layers, steps) = (stack(&app).0.len(), past(&app));
    press(&mut app, [60.0, 120.0], NONE);
    release(&mut app, [60.0, 120.0], NONE);
    assert_eq!(stack(&app).0.len(), layers, "painting the new pixel layer adds no layer");
    assert_eq!(past(&app), steps + 1, "a step of its own");
    assert!(app.session.undo());
    assert!(active_alpha(&app, 100, 26) > 0.5, "Undo keeps the first stroke");
}

#[test]
fn off_the_rasterize_question_opens_and_nothing_is_added() {
    let mut app = app(false);
    let (before, steps) = (stack(&app), past(&app));
    stroke(&mut app);
    assert!(alerts::prompt_tagged::<Rasterize>(&app).is_some(), "the Rasterize question opens");
    assert_eq!(stack(&app), before);
    assert_eq!(past(&app), steps);
}

#[test]
fn the_setting_is_stored_under_general_and_off_by_default() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let values = app.run("prefs.get", json!({})).unwrap();
    assert_eq!(values.pointer("/general/createNewLayerWhenBrushing"), Some(&json!(false)), "{values}");
    app.run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": true}})).unwrap();
    assert!(app.session.prefs().general.create_new_layer_when_brushing);
}
