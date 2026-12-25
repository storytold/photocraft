//! #25924, #31693: with Preferences › General › Create new layer when brushing on, a Brush stroke on a Smart Object,
//! type, fill, shape or adjustment layer paints into a new pixel layer directly above it, in one "Brush Tool" history
//! step, instead of asking to rasterize or refusing. Off, the Rasterize question or the alert opens as before.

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
    stroke(&mut app);
    assert_eq!(stack(&app), (after, now), "{target}: painting again after the Undo adds the layer again");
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

/// Whether an alert whose message contains `words` is open.
fn alerted(app: &PhotocraftApp, words: &str) -> bool {
    let open = app.framework.dialogs.open_dialogs();
    open.iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str()).any(|message| message.contains(words))
}

fn lock(app: &mut PhotocraftApp, lock: &str) {
    app.run("layer.lockLayers", json!({ (lock): true })).unwrap();
}

/// A stroke that is refused with an alert saying `words` and leaves the document as it was.
fn assert_refused(mut app: Box<PhotocraftApp>, words: &str) {
    let (before, steps) = (stack(&app), past(&app));
    stroke(&mut app);
    assert!(alerted(&app, words), "an alert says: {words}");
    assert_eq!((stack(&app), past(&app)), (before, steps), "{words}: nothing is added");
}

/// #31702: the stroke does not touch the locked layer, so its own lock does not refuse the press.
#[test]
fn on_a_locked_smart_object_or_type_layer_takes_a_new_layer_above_it_too() {
    for name in ["all", "pixels"] {
        assert_new_layer_above(app_with(true, |app| lock(app, name)), "Smart Object");
        let text = app_with(true, |app| {
            app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 12})).unwrap();
            lock(app, name);
        });
        assert_new_layer_above(text, "Type");
    }
}

#[test]
fn a_locked_layer_keeps_the_locked_alert_with_the_setting_off_or_its_group_locked() {
    assert_refused(app_with(false, |app| lock(app, "all")), "layer is locked");
    let in_locked_group = app_with(true, |app| {
        let smart = app.session.active().unwrap().active_layer.unwrap();
        app.run("layer.groupLayers", json!({})).unwrap();
        lock(app, "all");
        app.run("layer.select", json!({"layer": smart.0})).unwrap();
    });
    assert_refused(in_locked_group, "layer is locked");
}

#[test]
fn on_a_hidden_smart_object_locked_or_not_keeps_the_hidden_alert() {
    for locked in [false, true] {
        let hidden = app_with(true, |app| {
            app.run("layer.setProps", json!({"visible": false})).unwrap();
            if locked {
                lock(app, "all");
            }
        });
        assert_refused(hidden, "target layer is hidden");
    }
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

/// A pen stroke cancelled with Escape paints nothing, so the step that opened with the new layer stays the layer's own:
/// the next stroke is a step of its own, and one Undo of it keeps the layer (CodeRabbit on #26313).
#[test]
fn a_pen_stroke_cancelled_with_escape_leaves_the_next_stroke_a_step_of_its_own() {
    use craft::behavior::PointerSample;
    use craft::ui::runtime::windows::{InjectedPointer, WindowHost};
    let mut app = app(true);
    crate::canvas::testing::shown(&mut app);
    let host = WindowHost::of(&crate::canvas::testing::ctx(&app));
    let at = |app: &PhotocraftApp, x: f64| crate::canvas::testing::to_screen(app, [x, 26.0]);
    let pen = Some(PointerSample::new(0.8));
    let mods = craft::keymap::Mods::NONE;
    let settle = |app: &mut PhotocraftApp, host: &WindowHost| {
        for _ in 0..64 {
            crate::canvas::testing::frame(app);
            if host.injected_idle() {
                return;
            }
        }
        panic!("the injected input was not taken");
    };
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::down(craft::behavior::PointerButton::Primary, at(&app, 14.0), mods, pen));
    settle(&mut app, &host);
    for x in [50.0, 90.0, 140.0] {
        host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::move_to(at(&app, x), mods, pen));
        settle(&mut app, &host);
    }
    assert!(app.stylus.feed.get().is_none(), "no tablet feed: the pen comes only through the pointer");
    crate::canvas::testing::key(&mut app, egui::Key::Escape, NONE);
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::up(at(&app, 140.0), mods));
    settle(&mut app, &host);
    assert_eq!(stack(&app).0.last(), Some(&"Pixel"), "the press added its layer, which the cancel leaves as a step of its own");
    assert_eq!(last_step(&app), "New Layer");
    let (layers, steps) = (stack(&app).0.len(), past(&app));
    press(&mut app, [60.0, 120.0], NONE);
    release(&mut app, [60.0, 120.0], NONE);
    assert_eq!(past(&app), steps + 1, "the next stroke is a step of its own");
    assert!(app.session.undo());
    assert_eq!((stack(&app).0.len(), last_step(&app)), (layers, "New Layer".to_owned()), "Undo takes the stroke away and keeps the layer");
}

/// A document switch while the button is down ends the stroke on the document it began on, which is no longer the
/// active one: that document forgets the open new-layer step too, so its next stroke is a step of its own
/// (CodeRabbit on #26313).
#[test]
fn a_stroke_ended_by_a_document_switch_leaves_its_document_a_step_of_its_own() {
    let mut app = app(true);
    crate::canvas::testing::shown(&mut app);
    press(&mut app, [14.0, 26.0], NONE);
    move_to(&mut app, [60.0, 26.0], NONE);
    let first = app.session.active().map(|st| st.doc.id).unwrap();
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    assert_ne!(app.session.active().map(|st| st.doc.id), Some(first));
    for _ in 0..4 {
        crate::canvas::testing::frame(&mut app);
    }
    let held = app.session.document_mut(first).and_then(|st| st.coalesce.clone());
    assert!(held.as_deref().is_none_or(|key| !key.starts_with("brushNewLayer-")), "the document the stroke began on forgets the step: {held:?}");
}

/// Adds one of the layers of #31693 above the Smart Object, with its content targeted, not its mask.
fn add_content_layer(app: &mut PhotocraftApp, command: &str) {
    let params = match command {
        "layer.newFillLayer.solidColor" => json!({"color": "#00ff00"}),
        "shape.create" => json!({"kind": "rect", "rect": [10, 10, 60, 40]}),
        _ => json!({}),
    };
    app.run(command, params).unwrap();
    app.sync_views();
    // A new shape layer has no mask that could be the target.
    if command != "shape.create" {
        app.run("channel.target.composite", json!({})).unwrap();
    }
}

/// The commands that add those layers.
const CONTENT_LAYERS: [&str; 3] = ["layer.newFillLayer.solidColor", "shape.create", "layer.newAdjustmentLayer.levels"];

#[test]
fn on_a_stroke_on_a_fill_shape_or_adjustment_layer_paints_a_new_layer_above_it() {
    for command in CONTENT_LAYERS {
        let app = app_with(true, |app| add_content_layer(app, command));
        let (kinds, active) = stack(&app);
        let target = kinds[active.unwrap()];
        assert_ne!(target, "Smart Object", "{command}");
        assert_new_layer_above(app, target);
    }
}

#[test]
fn on_the_mask_of_a_fill_or_adjustment_layer_is_still_painted() {
    for command in ["layer.newFillLayer.solidColor", "layer.newAdjustmentLayer.levels"] {
        let mut app = app_with(true, |app| add_content_layer(app, command));
        app.run("channel.target.layerMask", json!({})).unwrap();
        app.run("tools.setColors", json!({"foreground": "#000000"})).unwrap();
        let before = stack(&app);
        stroke(&mut app);
        assert_eq!(stack(&app), before, "{command}: no layer added");
        let st = app.session.active().unwrap();
        let mask = st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
        assert!(mask.surface.pixel(100, 26)[0] < 0.5, "{command}: the mask is painted black");
    }
}

/// These kinds were not measured locked: the alert as before, and nothing is added.
#[test]
fn a_locked_fill_shape_or_adjustment_layer_keeps_its_alert() {
    let locked = |command, name| {
        app_with(true, |app| {
            add_content_layer(app, command);
            lock(app, name);
        })
    };
    for (command, words) in CONTENT_LAYERS.into_iter().zip(["layer is locked", "layer is locked", "not directly editable"]) {
        assert_refused(locked(command, "all"), words);
        // Lock Image Pixels has no alert of its own for the Brush.
        let mut pixels = locked(command, "pixels");
        let before = stack(&pixels);
        stroke(&mut pixels);
        assert_eq!(stack(&pixels), before, "{command}: no layer added");
    }
}
