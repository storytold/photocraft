//! The dialog remembers only successfully saved Include Color choices in this app.

use craft::ui::dialog::StackDialog as _;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use super::{open, owns};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app
}

/// The app's dialogs alone, without its window.
fn harness() -> egui_kittest::Harness<'static, Box<PhotocraftApp>> {
    let app = app();
    PhotocraftApp::setup_context(app.ctx(), Default::default());
    let mut h = egui_kittest::Harness::builder()
        .with_context(app.ctx().clone())
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h
}

fn dialog(h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>, tool: Tool) -> craft::ui::dialog::DialogId {
    let id = open(h.state_mut(), tool).unwrap();
    h.run_steps(2);
    assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|d| d.key().is_some_and(owns)));
    id
}

#[test]
fn include_color_follows_successful_saves_only() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let first = dialog(&mut h, Tool::Brush);
    assert_eq!(fields(h.state(), first).bool("includeColor"), Some(true));
    set(h.state_mut(), first, "includeColor", json!(false)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, first).unwrap();

    let cancelled = dialog(&mut h, Tool::Brush);
    assert_eq!(fields(h.state(), cancelled).bool("includeColor"), Some(false));
    set(h.state_mut(), cancelled, "includeColor", json!(true)).unwrap();
    crate::dialogs::cancel(h.state_mut(), &ctx, cancelled).unwrap();

    let refused = dialog(&mut h, Tool::Brush);
    set(h.state_mut(), refused, "includeColor", json!(true)).unwrap();
    let existing = h.state().session.presets().tool_presets[0].name.clone();
    set(h.state_mut(), refused, "name", json!(existing)).unwrap();
    h.run_steps(2);
    assert!(crate::dialogs::confirm(h.state_mut(), &ctx, refused).is_err());
    crate::dialogs::cancel(h.state_mut(), &ctx, refused).unwrap();

    let other = dialog(&mut h, Tool::RectMarquee);
    assert_eq!(fields(h.state(), other).bool("includeColor"), None);
    crate::dialogs::confirm(h.state_mut(), &ctx, other).unwrap();

    let next = dialog(&mut h, Tool::Brush);
    assert_eq!(fields(h.state(), next).bool("includeColor"), Some(false));
    set(h.state_mut(), next, "includeColor", json!(true)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, next).unwrap();

    let last = dialog(&mut h, Tool::Brush);
    assert_eq!(fields(h.state(), last).bool("includeColor"), Some(true));
    crate::dialogs::cancel(h.state_mut(), &ctx, last).unwrap();
}

#[test]
fn fresh_app_and_headless_defaults_are_independent() {
    let mut h = harness();
    let ctx = h.ctx.clone();
    let first = dialog(&mut h, Tool::Brush);
    set(h.state_mut(), first, "includeColor", json!(false)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, first).unwrap();

    let mut fresh = harness();
    let first = dialog(&mut fresh, Tool::Brush);
    assert_eq!(fields(fresh.state(), first).bool("includeColor"), Some(true));

    let app = h.state_mut();
    app.run("tool.presets.new", json!({"name": "Headless default", "tool": "brush"})).unwrap();
    app.run("tool.presets.new", json!({"name": "Headless color", "tool": "brush", "includeColor": true})).unwrap();
    let presets = &app.session.presets().tool_presets;
    let color = |name: &str| presets.iter().find(|p| p.name == name).unwrap().options.get("foreground").is_some();
    assert!(!color("Headless default"));
    assert!(color("Headless color"));
}
