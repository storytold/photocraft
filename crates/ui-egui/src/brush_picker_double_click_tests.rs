//! #25071: a double click on a preset in the Brush Preset picker applies it and closes the picker; a single click
//! applies it and keeps the picker open.

use crate::app::framework::BuildApp as _;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The canvas picker open on the Soft Round brush.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tools.setBrush", json!({"preset": "Soft Round"})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    // The tests click presets of the built-in groups, which start closed (#27093).
    app.ui.brush_picker_state.browser.toggled.clear();
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            // The canvas shows the picker itself (`canvas_tool_menu::run`).
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    let c = h.state().last_canvas_rect.center();
    crate::brush_picker::open(h.state_mut(), [c.x, c.y]);
    h.run_steps(3);
    h
}

fn preset(h: &Harness<'static, Box<PhotocraftApp>>) -> Option<String> {
    h.state().session.tools.current_preset.clone()
}

#[test]
fn a_double_click_applies_the_preset_and_closes_the_picker() {
    let mut h = harness();
    let at = h.query_all_by_label_contains("Hard Round").next().expect("the preset shows").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(4);
    assert_eq!(preset(&h).as_deref(), Some("Hard Round"), "the preset is applied");
    assert_eq!(h.state().ui.brush_picker, None, "and the picker closes");
}

#[test]
fn a_single_click_applies_the_preset_and_keeps_the_picker_open() {
    let mut h = harness();
    h.get_by_label("Hard Round, 30 px").click();
    h.run_steps(4);
    assert_eq!(preset(&h).as_deref(), Some("Hard Round"));
    assert!(h.state().ui.brush_picker.is_some(), "the picker stays open");
}

/// The options bar's brush field with its popover open.
fn field_harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.run("tools.setBrush", json!({"preset": "Soft Round"})).unwrap();
    app.ui.tool = Tool::Brush;
    app.sync_views();
    // The tests click presets of the built-in groups, which start closed (#27093).
    app.ui.brush_picker_state.browser.toggled.clear();
    let mut h = Harness::builder().with_size(vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).with_context(app.ctx().clone()).build_app(
        |ui, app: &mut PhotocraftApp| {
            if !ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                return;
            }
            egui::CentralPanel::default().show(ui, |ui| {
                crate::brush_picker::show_field(ui, app, true);
                crate::canvas::testing::document_area(app, ui);
            });
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h.get_all_by_role(egui::accesskit::Role::ComboBox).next().expect("the brush picker field").click();
    h.run_steps(4);
    h
}

fn popover_open(h: &Harness<'static, Box<PhotocraftApp>>) -> bool {
    h.query_all_by_role(egui::accesskit::Role::Dialog).next().is_some()
}

#[test]
fn a_double_click_in_the_options_bar_picker_applies_the_preset_and_closes_it() {
    let mut h = field_harness();
    assert!(popover_open(&h), "the field opens the picker");
    let at = h.query_all_by_label_contains("Hard Round").next().expect("the preset shows").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
            h.run_steps(1);
        }
    }
    h.run_steps(4);
    assert_eq!(preset(&h).as_deref(), Some("Hard Round"), "the preset is applied");
    assert!(!popover_open(&h), "and the picker closes");
}

#[test]
fn a_single_click_in_the_options_bar_picker_keeps_it_open() {
    let mut h = field_harness();
    h.query_all_by_label_contains("Hard Round").next().expect("the preset shows").click();
    h.run_steps(4);
    assert_eq!(preset(&h).as_deref(), Some("Hard Round"));
    assert!(popover_open(&h), "the picker stays open");
}
