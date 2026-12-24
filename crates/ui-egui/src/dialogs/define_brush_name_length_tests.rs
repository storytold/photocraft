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
fn typing_and_paste_keep_the_first_240_utf16_units_and_ok_stores_exactly_them() {
    for paste in [false, true] {
        for (input, expected) in [
            ("A".repeat(600), "A".repeat(240)),
            (format!("{}{}{}", "A".repeat(200), "B".repeat(200), "C".repeat(200)), format!("{}{}", "A".repeat(200), "B".repeat(40))),
            ("ä".repeat(300), "ä".repeat(240)),
            ("字".repeat(300), "字".repeat(240)),
            (format!("{}{}", "😀".repeat(150), "Z".repeat(10)), "😀".repeat(120)),
        ] {
            let app = app();
            let mut h = Harness::builder()
                .with_context(app.ctx().clone())
                .with_size(egui::vec2(900.0, 700.0))
                .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
            PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
            // The test fonts have no CJK face; the budget, not the glyphs, is under test.
            h.ctx.set_missing_glyph_policy(egui::MissingGlyphPolicy::Tofu);
            let id = super::open(h.state_mut(), "edit.defineBrushPreset").unwrap();
            h.run_steps(3);
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Name:").click();
            h.run_steps(2);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            h.run_steps(2);
            if paste {
                h.input_mut().events.push(egui::Event::Paste(input));
                h.run_steps(2);
            } else {
                // Each typed character is a separate input event; one frame keeps the regression quick.
                h.input_mut().events.extend(input.chars().map(|c| egui::Event::Text(c.to_string())));
                h.run_steps(2);
            }
            h.run_steps(2);
            let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
            assert_eq!(fields.text("name"), Some(expected.as_str()), "paste={paste}");
            let ctx = h.ctx.clone();
            crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
            h.run_steps(3);
            assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(expected.as_str()));
        }
    }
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
