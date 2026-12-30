//! #32114: a style dropped on the canvas adds its effects when Shift is held or latched at both press and release.
//! Other drops replace the effects. The Background alone refuses every drop (#32106).

use craft::keymap::Mods;
use egui::Modifiers;
use photocraft_doc::Effect;
use serde_json::json;

use super::{PresetEvent, PresetKey, STYLES, apply, note_press};
use crate::PhotocraftApp;

/// The measured case: a layer with a 3 px red Stroke and a Bevel & Emboss, and a style "Mix" with three Drop Shadows and a
/// 1 px black Stroke.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.run("layer.new.layer", json!({"name": "Model"})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 1, "color": "#000000"})).unwrap();
    for distance in [2, 4, 6] {
        app.run("layer.layerStyle.dropShadow", json!({"distance": distance, "add": true})).unwrap();
    }
    app.run("style.presets.new", json!({"name": "Mix"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Target"})).unwrap();
    app.run("layer.layerStyle.stroke", json!({"size": 3, "color": "#ff0000"})).unwrap();
    app.run("layer.layerStyle.bevelEmboss", json!({"size": 5})).unwrap();
    app
}

/// Presses the pointer with Shift held or not, and drops "Mix" on the canvas with Shift held or not.
fn drag(app: &mut PhotocraftApp, press: bool, release: bool) {
    let ctx = app.ctx().clone();
    let shift = |on: bool| Modifiers { shift: on, ..Modifiers::NONE };
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::ModifiersChanged(shift(press)));
    let pos = egui::pos2(5.0, 5.0);
    input.events.push(egui::Event::PointerMoved(pos));
    input.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: shift(press) });
    // Shift pressed right after the button, in the same frame.
    input.events.push(egui::Event::ModifiersChanged(shift(press || release)));
    app.framework_before_input(&ctx);
    crate::testing::run_ui(&ctx, input, |ui| note_press(ui.ctx()));

    let at = egui::pos2(40.0, 40.0);
    let mut input = egui::RawInput::default();
    input.events.push(egui::Event::PointerMoved(at));
    input.events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: shift(release) });
    let mut mods = Mods::NONE;
    app.framework_before_input(&ctx);
    crate::testing::run_ui(&ctx, input, |ui| mods = craft::ui::runtime::drag::drop_modifiers(ui.ctx()));
    apply(app, &ctx, STYLES, &[], &[], vec![PresetEvent::drop_at(PresetKey::Item("Mix".into()), at, mods)]);
}

/// The numbers of the active layer's Drop Shadows and other effects, and the sizes of its Strokes.
fn effects(app: &PhotocraftApp) -> (usize, usize, Vec<f32>) {
    let st = app.session.active().unwrap();
    let items = &st.doc.layer(st.active_layer.unwrap()).unwrap().effects.items;
    let strokes = items.iter().filter_map(|effect| if let Effect::Stroke(stroke) = effect { Some(stroke.size) } else { None }).collect::<Vec<_>>();
    let shadows = items.iter().filter(|effect| matches!(effect, Effect::DropShadow(_))).count();
    (shadows, items.len() - shadows - strokes.len(), strokes)
}

#[test]
fn a_shift_drag_adds_the_effects_and_replaces_the_stroke() {
    let mut app = app();
    drag(&mut app, true, true);
    assert_eq!(effects(&app), (3, 1, vec![1.0]), "three Drop Shadows, the layer's Bevel & Emboss and the style's Stroke");
    // A second time: Drop Shadows are added again, the Stroke stays one.
    drag(&mut app, true, true);
    assert_eq!(effects(&app), (6, 1, vec![1.0]));
}

#[test]
fn a_drag_without_shift_at_the_press_replaces() {
    for release in [false, true] {
        let mut app = app();
        drag(&mut app, false, release);
        assert_eq!(effects(&app), (3, 0, vec![1.0]), "Shift at the release: {release}");
    }
}

#[test]
fn a_drag_with_shift_latched_adds_the_effects() {
    let mut app = app();
    app.ui.shell.latched = Mods::SHIFT;
    drag(&mut app, false, false);
    assert_eq!(effects(&app), (3, 1, vec![1.0]));
}

/// The Background alone takes no style (#32106), also from a drag with Shift.
#[test]
fn a_shift_drag_onto_the_background_alone_changes_nothing() {
    let mut app = app();
    let document = |app: &PhotocraftApp| app.session.active().unwrap().doc.clone();
    let background = document(&app).layers[0].id;
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    let before = document(&app);
    for shift in [false, true] {
        app.ui.status.clear();
        app.ui.status_error = false;
        drag(&mut app, shift, shift);
        assert!(std::sync::Arc::ptr_eq(&before, &document(&app)), "Shift: {shift}");
        assert!(app.ui.status_error && app.ui.status.contains("the Background can't have a style; nothing was applied"), "Shift: {shift}: {}", app.ui.status);
    }
}
