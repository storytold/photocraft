//! Clone Stamp and Healing Brush each keep their own Sample, and Gradient and Paint Bucket each
//! keep their own Opacity (#33320): changing, Reset Tool, digit-key shortcuts and tool presets on
//! one tool of a pair leave the other untouched, while legacy saved settings and presets with
//! `clone_sample` and `fill_opacity` still load cleanly.

use craft::ui::canvas::OpacityDigit as D;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::json;

use crate::PhotocraftApp;
use crate::blend_keys::test_fired;
use crate::panels::preset_panels::tool_presets::{new_params, select};
use crate::state::Tool;

type Bar = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app
}

fn bar(tool: Tool) -> Bar {
    let mut app = app();
    app.ui.tool = tool;
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1800.0, 300.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::panels::options_bar(app, ui), app);
    h.run_steps(4);
    h
}

fn switch(h: &mut Bar, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(4);
}

fn type_opacity(h: &mut Bar, text: &str) {
    let at = h
        .query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .expect("Opacity field in the options bar")
        .rect()
        .center();
    h.hover_at(at);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

fn shown_opacity(h: &Bar) -> Option<f64> {
    h.query_all_by_role(Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "Opacity"))
        .and_then(|n| n.accesskit_node().numeric_value())
}

fn shown_sample(h: &Bar) -> Option<String> {
    h.query_all_by_role(Role::ComboBox)
        .find(|n| matches!(n.value().as_deref(), Some("Current Layer" | "Current & Below" | "All Layers")))
        .and_then(|n| n.value())
}

#[test]
fn clone_stamp_and_healing_brush_keep_their_own_sample() {
    let mut h = bar(Tool::CloneStamp);
    h.state_mut().run("cloneSource.set", json!({"source": [12, 12]})).unwrap();
    h.state_mut().ui.tool_options.clone_sample = "all".into();
    h.run_steps(3);
    assert_eq!(shown_sample(&h).as_deref(), Some("All Layers"));
    assert_eq!(crate::retouch_ui::clone_params(h.state()).unwrap()["sampleLayer"], "all");

    switch(&mut h, Tool::Healing);
    assert_eq!(h.state().ui.tool_options.healing_sample, "current");
    assert_eq!(shown_sample(&h).as_deref(), Some("Current Layer"));
    assert_eq!(crate::retouch_ui::clone_params(h.state()).unwrap()["sampleLayer"], "current");
    let ignore = h.get_by_role_and_label(Role::Button, "Ignore adjustment layers");
    assert!(ignore.accesskit_node().is_disabled(), "Healing Brush Ignore adjustment layers follows Healing Sample, not Clone Stamp Sample");

    h.state_mut().ui.tool_options.healing_sample = "currentAndBelow".into();
    h.run_steps(3);
    assert_eq!(shown_sample(&h).as_deref(), Some("Current & Below"));
    assert_eq!(h.state().ui.tool_options.clone_sample, "all");
    assert_eq!(crate::retouch_ui::clone_params(h.state()).unwrap()["sampleLayer"], "currentAndBelow");

    // Reset Tool on Healing Brush resets only Healing Brush Sample.
    let ctx = h.state().ctx().clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    assert_eq!(h.state().ui.tool_options.healing_sample, "current");
    assert_eq!(h.state().ui.tool_options.clone_sample, "all");

    // Tool presets save and restore only their own tool's Sample.
    let app = h.state_mut();
    app.ui.tool_options.clone_sample = "all".into();
    app.ui.tool_options.healing_sample = "currentAndBelow".into();
    let clone_preset = app.run("tool.presets.new", new_params(app, Tool::CloneStamp)).unwrap()["name"].as_str().unwrap().to_owned();
    let heal_preset = app.run("tool.presets.new", new_params(app, Tool::Healing)).unwrap()["name"].as_str().unwrap().to_owned();

    app.ui.tool_options.clone_sample = "current".into();
    app.ui.tool_options.healing_sample = "current".into();
    select(app, &clone_preset);
    assert_eq!(app.ui.tool_options.clone_sample, "all");
    assert_eq!(app.ui.tool_options.healing_sample, "current");

    app.ui.tool_options.clone_sample = "current".into();
    select(app, &heal_preset);
    assert_eq!(app.ui.tool_options.healing_sample, "currentAndBelow");
    assert_eq!(app.ui.tool_options.clone_sample, "current");

    // Reset Tool on Clone Stamp resets only Clone Stamp Sample.
    app.ui.tool_options.clone_sample = "all".into();
    app.ui.tool = Tool::CloneStamp;
    crate::menus::invoke(app, &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    assert_eq!(app.ui.tool_options.clone_sample, "current");
    assert_eq!(app.ui.tool_options.healing_sample, "currentAndBelow");
}

#[test]
fn gradient_and_paint_bucket_keep_their_own_opacity() {
    let mut h = bar(Tool::Gradient);
    h.state_mut().ui.tool_options.gradient_classic = true;
    h.run_steps(3);
    type_opacity(&mut h, "50");
    assert_eq!(h.state().ui.tool_options.fill_opacity, 50.0);
    assert_eq!(h.state().ui.tool_options.bucket_opacity, 100.0);

    switch(&mut h, Tool::PaintBucket);
    assert_eq!(shown_opacity(&h), Some(100.0));
    type_opacity(&mut h, "35");
    assert_eq!(h.state().ui.tool_options.bucket_opacity, 35.0);
    assert_eq!(h.state().ui.tool_options.fill_opacity, 50.0);

    switch(&mut h, Tool::Gradient);
    assert_eq!(shown_opacity(&h), Some(50.0));

    // Digit-key shortcuts only change the active tool's Opacity.
    let mut f = test_fired(D::OpacitySeven.into());
    f.time = 1.0;
    assert!(crate::input::opacity_keys::fired(h.state_mut(), &f));
    assert_eq!(h.state().ui.tool_options.fill_opacity, 70.0);
    assert_eq!(h.state().ui.tool_options.bucket_opacity, 35.0);

    switch(&mut h, Tool::PaintBucket);
    let mut f = test_fired(D::OpacityTwo.into());
    f.time = 5.0;
    assert!(crate::input::opacity_keys::fired(h.state_mut(), &f));
    assert_eq!(h.state().ui.tool_options.bucket_opacity, 20.0);
    assert_eq!(h.state().ui.tool_options.fill_opacity, 70.0);

    // Reset Tool on Paint Bucket resets only Paint Bucket Opacity.
    let ctx = h.state().ctx().clone();
    crate::menus::invoke(h.state_mut(), &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    assert_eq!(h.state().ui.tool_options.bucket_opacity, 100.0);
    assert_eq!(h.state().ui.tool_options.fill_opacity, 70.0);

    // Reset Tool on Gradient resets only Gradient Opacity.
    h.state_mut().ui.tool_options.bucket_opacity = 40.0;
    h.state_mut().ui.tool = Tool::Gradient;
    crate::menus::invoke(h.state_mut(), &ctx, crate::tool_reset::RESET, json!({})).unwrap();
    assert_eq!(h.state().ui.tool_options.fill_opacity, 100.0);
    assert_eq!(h.state().ui.tool_options.bucket_opacity, 40.0);

    // Tool presets save and restore only their own tool's Opacity.
    let app = h.state_mut();
    app.ui.tool_options.fill_opacity = 65.0;
    app.ui.tool_options.bucket_opacity = 25.0;
    let grad_preset = app.run("tool.presets.new", new_params(app, Tool::Gradient)).unwrap()["name"].as_str().unwrap().to_owned();
    let bucket_preset = app.run("tool.presets.new", new_params(app, Tool::PaintBucket)).unwrap()["name"].as_str().unwrap().to_owned();

    app.ui.tool_options.fill_opacity = 100.0;
    app.ui.tool_options.bucket_opacity = 100.0;
    select(app, &grad_preset);
    assert_eq!(app.ui.tool_options.fill_opacity, 65.0);
    assert_eq!(app.ui.tool_options.bucket_opacity, 100.0);

    app.ui.tool_options.fill_opacity = 100.0;
    select(app, &bucket_preset);
    assert_eq!(app.ui.tool_options.bucket_opacity, 25.0);
    assert_eq!(app.ui.tool_options.fill_opacity, 100.0);
}

#[test]
fn legacy_saved_settings_and_presets_with_shared_keys_load_cleanly() {
    // Legacy saved preferences populate both tools in each pair.
    let legacy = json!({
        "toolOptions": {
            "clone_sample": "all",
            "fill_opacity": 45.0,
        }
    });
    let mut session = photocraft_engine::Session::new();
    assert!(session.load_prefs_json(&legacy.to_string()).unwrap().is_empty());
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(app.ui.tool_options.clone_sample, "all");
    assert_eq!(app.ui.tool_options.healing_sample, "all");
    assert_eq!(app.ui.tool_options.fill_opacity, 45.0);
    assert_eq!(app.ui.tool_options.bucket_opacity, 45.0);

    // Legacy tool presets apply only to their own tool.
    for (name, tool, options) in [
        ("Old Clone", Tool::CloneStamp, json!({"toolOptions": {"clone_sample": "currentAndBelow"}})),
        ("Old Heal", Tool::Healing, json!({"toolOptions": {"clone_sample": "current"}})),
        ("Old Grad", Tool::Gradient, json!({"toolOptions": {"fill_opacity": 30.0}})),
        ("Old Bucket", Tool::PaintBucket, json!({"toolOptions": {"fill_opacity": 80.0}})),
    ] {
        app.run("tool.presets.new", json!({"name": name, "tool": tool.id(), "options": options})).unwrap();
    }

    app.ui.tool_options.clone_sample = "current".into();
    app.ui.tool_options.healing_sample = "all".into();
    select(&mut app, "Old Clone");
    assert_eq!(app.ui.tool_options.clone_sample, "currentAndBelow");
    assert_eq!(app.ui.tool_options.healing_sample, "all");

    select(&mut app, "Old Heal");
    assert_eq!(app.ui.tool_options.healing_sample, "current");
    assert_eq!(app.ui.tool_options.clone_sample, "currentAndBelow");

    app.ui.tool_options.fill_opacity = 100.0;
    app.ui.tool_options.bucket_opacity = 55.0;
    select(&mut app, "Old Grad");
    assert_eq!(app.ui.tool_options.fill_opacity, 30.0);
    assert_eq!(app.ui.tool_options.bucket_opacity, 55.0);

    select(&mut app, "Old Bucket");
    assert_eq!(app.ui.tool_options.bucket_opacity, 80.0);
    assert_eq!(app.ui.tool_options.fill_opacity, 30.0);
}
