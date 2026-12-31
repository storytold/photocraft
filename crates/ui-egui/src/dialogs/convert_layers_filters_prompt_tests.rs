//! #18469: the menu's Convert to Layers on a smart object with smart filters asks whether to keep them first. Escape
//! changes nothing, Enter answers Yes (the filters are baked in, the composite stays), No drops them, a smart object
//! without filters never asks, and a ticked "Don't show again" keeps the answer it was given.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui_kittest::Harness;
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use super::alerts;
use super::convert_layers_filters_prompt::ConvertLayersFilters;
use crate::PhotocraftApp;

/// A document whose active layer is a smart object made from a red block; with `filtered`, blurred by a smart filter.
fn app(filtered: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 8, "width": 16, "height": 12})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    convert_to_smart_object(app, filtered)
}

fn convert_to_smart_object(mut app: Box<PhotocraftApp>, filtered: bool) -> Box<PhotocraftApp> {
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    if filtered {
        app.run("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    }
    app
}

/// A smart object made from two red blocks, blurred by a smart filter: Yes can't keep the blur.
fn two_layer_app() -> Box<PhotocraftApp> {
    two_layer_app_with(crate::Services::default())
}

fn two_layer_app_with(services: crate::Services) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    let mut layers = Vec::new();
    for x in [4, 22] {
        layers.push(app.run("layer.new.layer", json!({})).unwrap()["layer"].clone());
        app.run("select.rect", json!({"x": x, "y": 8, "width": 12, "height": 12})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    }
    app.run("layer.select", json!({"layers": layers})).unwrap();
    convert_to_smart_object(app, true)
}

fn menu(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.smartObjects.convertToLayers", json!({})).unwrap()
}

fn asking(app: &PhotocraftApp) -> bool {
    alerts::prompt_tagged::<ConvertLayersFilters>(app).is_some()
}

fn answer(app: &mut PhotocraftApp, choice: &str, skip: bool) {
    let id = alerts::prompt_tagged::<ConvertLayersFilters>(app).unwrap();
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "skip", json!(skip)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn flat(app: &PhotocraftApp) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&app.session.active().unwrap().doc).into_px()
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn smart(app: &PhotocraftApp) -> bool {
    app.session.active().unwrap().doc.walk().into_iter().any(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)))
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn harness(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

#[test]
fn escape_closes_the_question_with_nothing_changed() {
    let mut h = harness(app(true));
    let before = steps(h.state());
    menu(h.state_mut());
    h.run_steps(4);
    assert!(asking(h.state()), "the question");
    let fields = h.state().framework.dialogs.get::<StandardPrompt>().and_then(|p| p.json_fields()).unwrap();
    assert_eq!(fields["skip"], json!(false), "Don't show again starts unticked");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!asking(h.state()), "Escape closes it");
    assert_eq!(steps(h.state()), before);
    assert!(smart(h.state()));
}

#[test]
fn enter_answers_yes_and_keeps_the_look() {
    let mut h = harness(app(true));
    let before = flat(h.state());
    menu(h.state_mut());
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(!asking(h.state()));
    assert!(!smart(h.state()), "converted");
    assert!(max_diff(&flat(h.state()), &before) < 2.0 / 255.0, "the blur is baked in");
}

#[test]
fn no_drops_the_filters() {
    let mut app = app(true);
    let before = flat(&app);
    menu(&mut app);
    answer(&mut app, "alternate", false);
    assert!(!smart(&app), "converted");
    assert!(max_diff(&flat(&app), &before) > 0.1, "the blur is gone");
}

#[test]
fn a_smart_object_without_filters_converts_without_asking() {
    let mut app = app(false);
    menu(&mut app);
    assert!(!asking(&app));
    assert!(!smart(&app), "converted");
}

#[test]
fn dont_show_again_keeps_the_answer() {
    let mut app = app(true);
    let before = flat(&app);
    menu(&mut app);
    answer(&mut app, "alternate", true);
    app.run("edit.undo", json!({})).unwrap();
    assert!(smart(&app), "the smart object is back");
    menu(&mut app);
    assert!(!asking(&app), "no second question");
    assert!(!smart(&app), "converted again");
    assert!(max_diff(&flat(&app), &before) > 0.1, "the remembered No dropped the filters again");
}

#[test]
fn reset_all_warning_dialogs_asks_again() {
    let mut app = app(true);
    menu(&mut app);
    answer(&mut app, "alternate", true);
    app.run("edit.undo", json!({})).unwrap();
    app.run(photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    menu(&mut app);
    assert!(asking(&app), "Reset All Warning Dialogs brings the question back");
}

#[test]
fn yes_that_cannot_keep_the_filters_says_so() {
    for remembered in [false, true] {
        let mut app = two_layer_app();
        if remembered {
            app.session.edit_prefs(|prefs| {
                prefs.dialogs.insert(super::convert_layers_filters_prompt::PREF.into(), json!({"skip": true, "retainFilters": true}));
            });
            menu(&mut app);
        } else {
            menu(&mut app);
            answer(&mut app, "proceed", false);
        }
        assert!(!smart(&app), "remembered {remembered}: converted");
        assert!(app.ui.status_error && !app.ui.status.is_empty(), "remembered {remembered}: the dropped blur is reported");
    }
}

#[test]
fn yes_remembered_after_a_failed_save_still_reports_the_dropped_filters() {
    let files = std::sync::Arc::new(craft::settings::testing::MemoryFiles::new());
    let mut app = two_layer_app_with(crate::testing::services_over(&files));
    // An earlier preferences write failed: the next successful save says "Preferences saved".
    crate::notices::post(&mut app, crate::prefs_ui::SAVE_FAILED_TITLE, Vec::new(), craft::theme::variant::Tone::Bad, None);
    menu(&mut app);
    answer(&mut app, "proceed", true);
    assert!(!smart(&app), "converted");
    assert!(app.ui.status_error, "the dropped blur is still reported after the answer is saved: {}", app.ui.status);
}
