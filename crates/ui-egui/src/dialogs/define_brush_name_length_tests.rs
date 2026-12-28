//! #18231: the Name field spends UTF-16 units on insertion; commands accept longer scripted names.
use crate::{PhotocraftApp, Services};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::{Harness, kittest::Queryable};
use serde_json::json;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 2, "height": 2, "background": "#000000"})).unwrap();
    app
}

#[test]
fn a_pasted_name_keeps_its_first_240_utf16_units_and_ok_stores_exactly_them() {
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = super::open(h.state_mut(), "edit.defineBrushPreset").unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Name:").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::Paste(format!("{}{}", "A".repeat(101), "😀".repeat(150))));
    h.run_steps(4);
    // 101 units of A and 69 pairs leave one unit: the first character typed after them fits, the second does not.
    for typed in ["Y", "Z"] {
        h.input_mut().events.push(egui::Event::Text(typed.to_owned()));
        h.run_steps(2);
    }
    let expected = format!("{}{}Y", "A".repeat(101), "😀".repeat(69));
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(fields.text("name"), Some(expected.as_str()));
    let ctx = h.ctx.clone();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(expected.as_str()));
}

#[test]
fn one_remaining_unit_cannot_accept_half_a_surrogate_pair() {
    let app = app();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = super::open(h.state_mut(), "edit.defineBrushPreset").unwrap();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Name:").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::Paste("A".repeat(239)));
    h.run_steps(2);
    h.input_mut().events.push(egui::Event::Text("😀".to_owned()));
    h.run_steps(2);
    assert_eq!(h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().text("name"), Some("A".repeat(239).as_str()));
}

#[test]
fn scripted_define_commands_keep_names_of_5000_characters() {
    for command in ["edit.defineBrushPreset", "brush.defineFromSelection"] {
        let mut app = app();
        let name = "字".repeat(5000);
        app.run(command, json!({"name": name})).unwrap();
        assert_eq!(app.session.tools.current_preset.as_deref(), Some(name.as_str()));
        assert!(app.session.tools.presets.iter().any(|preset| preset.name == name));
    }
}
