//! #30276, #32361: a radius typed with two decimals in Gaussian Blur and Unsharp Mask rounds half up to one.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

const COMMANDS: [&str; 2] = ["filter.blur.gaussianBlur", "filter.sharpen.unsharpMask"];

type App = Harness<'static, Box<PhotocraftApp>>;

fn app() -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 60, "height": 40, "background": "#808080"})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 800.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App, command: &str) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), command).unwrap();
    h.run_steps(4);
    id
}

fn type_radius(h: &mut App, text: &str, end: egui::Key) {
    h.get_by_role_and_label(Role::SpinButton, "Radius").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(end);
    h.run_steps(4);
}

fn shown(h: &App) -> f64 {
    h.get_by_role_and_label(Role::SpinButton, "Radius").accesskit_node().numeric_value().expect("a number")
}

#[test]
fn a_typed_radius_rounds_half_up_to_a_tenth() {
    for command in COMMANDS {
        let mut h = app();
        let id = open(&mut h, command);
        for (typed, want) in [("2.55", 2.6), ("3.15", 3.2), ("4.05", 4.1), ("2.54", 2.5), ("3.67", 3.7), ("7.6", 7.6)] {
            type_radius(&mut h, typed, egui::Key::Tab);
            let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
            let sent = crate::filter_dialog::command_params(command, dialog.fields())["radius"].as_f64().unwrap();
            assert!((shown(&h) - want).abs() < 1e-9 && (sent - want).abs() < 1e-9, "{command}: {typed} shows {} and sends {sent}", shown(&h));
        }
        // The arrow keys still go by a tenth.
        let before = shown(&h);
        h.get_by_role_and_label(Role::SpinButton, "Radius").focus();
        h.run_steps(1);
        h.key_press(egui::Key::ArrowUp);
        h.run_steps(3);
        assert!((shown(&h) - before - 0.1).abs() < 1e-9, "{command}: from {before} to {}", shown(&h));
    }
}

#[test]
fn enter_right_after_typing_runs_with_the_rounded_radius() {
    for command in COMMANDS {
        let mut h = app();
        let id = open(&mut h, command);
        type_radius(&mut h, "2.55", egui::Key::Enter);
        assert!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "{command}: Enter is OK");
        let (ran, params) = h.state().session.journal.last().unwrap();
        assert_eq!((ran.as_str(), params["radius"].as_f64()), (command, Some(2.6)));
    }
}
