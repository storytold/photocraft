//! #30710: Filter > Lens Correction's Settings dropdown (Lens Default, Previous Correction,
//! Custom, Default Correction).

use egui::accesskit::Role;
use photocraft_engine::lens_cmds::LENS;

use super::*;

fn new_photo(app: &mut PhotocraftApp) {
    app.run("file.new", json!({"width": 24, "height": 18, "background": "white"})).unwrap();
    // Draw a high-contrast mark so Lens Correction's distortion preview visibly changes pixels.
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 16, "height": 10})).unwrap();
    app.run("edit.fill", json!({"color": "#204080"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = crate::control::ControlRequest::new(method, params);
    let crate::control::Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else {
        panic!("{method} answers at once");
    };
    reply
}

fn preview_pixels(app: &mut PhotocraftApp) -> Vec<[f32; 4]> {
    let ctx = app.ctx().clone();
    let idx = app.session.active_index().unwrap();
    passes(app, 2);
    crate::canvas::ensure_filter_preview(app, idx, &ctx).expect("inline filter preview");
    let doc = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    let surface = doc.layers[0].surface().unwrap();
    let mut pixels = Vec::new();
    for y in 0..doc.size.height {
        for x in 0..doc.size.width {
            pixels.push(surface.rgba(x as i32, y as i32));
        }
    }
    pixels
}

#[test]
fn settings_lists_four_entries_in_order_defaults_to_default_correction_and_greys_unavailable() {
    let mut app = new_app();
    new_photo(&mut app);
    let spec = photocraft_engine::commands::find(LENS).unwrap();
    let rows = crate::i18n::with_language(crate::i18n::Lang::EN, || params(&mut app, LENS, spec.params));
    let settings = rows.iter().find(|p| p.key == "settings").expect("settings row");
    assert_eq!(settings.label.as_str(), "Settings");
    let ParamKind::Choice { options, default, .. } = &settings.kind else {
        panic!("Settings must be a choice row");
    };
    let entries: Vec<(&str, &str)> = options.iter().map(|(id, l)| (id.as_str(), l.as_str())).collect();
    assert_eq!(
        entries,
        [("lensDefault", "Lens Default"), ("previousCorrection", "Previous Correction"), ("custom", "Custom"), ("defaultCorrection", "Default Correction"),]
    );
    assert_eq!(default.as_deref(), Some("defaultCorrection"));
    assert!(!settings.option_enabled("lensDefault"), "Lens Default is greyed");
    assert!(!settings.option_enabled("previousCorrection"), "Previous Correction is greyed before any OK");
    assert!(settings.option_enabled("custom"));
    assert!(settings.option_enabled("defaultCorrection"));

    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    assert_eq!(fields_of(&app, id).text("settings"), Some("defaultCorrection"));
    assert!(try_set(&mut app, id, "settings", json!("lensDefault")).is_err(), "disabled Lens Default is refused");
    assert!(try_set(&mut app, id, "settings", json!("previousCorrection")).is_err(), "disabled Previous Correction is refused before any OK");
    let sent = command_params(LENS, &fields_of(&app, id));
    assert!(sent.get("settings").is_none(), "settings choice must not be sent to the command: {sent}");
}

#[test]
fn manual_edit_switches_to_custom_and_profile_change_does_not() {
    let mut app = new_app();
    new_photo(&mut app);
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    assert_eq!(fields_of(&app, id).text("settings"), Some("defaultCorrection"));

    // Changing profile alone leaves Settings on Default Correction.
    set(&mut app, id, "profile", json!("generic"));
    assert_eq!(fields_of(&app, id).text("settings"), Some("defaultCorrection"));

    // Changing any manual field switches Settings to Custom.
    set(&mut app, id, "distortion", json!(20.0));
    assert_eq!(fields_of(&app, id).text("settings"), Some("custom"));

    // Switching back to Default Correction restores manual defaults but keeps profile.
    set(&mut app, id, "settings", json!("defaultCorrection"));
    assert_eq!(fields_of(&app, id).text("settings"), Some("defaultCorrection"));
    assert_eq!(fields_of(&app, id).number("distortion"), Some(0.0));
    assert_eq!(fields_of(&app, id).text("profile"), Some("generic"));

    // Other manual fields (bool, choice, angle) also switch Settings to Custom.
    set(&mut app, id, "edge", json!("black"));
    assert_eq!(fields_of(&app, id).text("settings"), Some("custom"));
    set(&mut app, id, "settings", json!("defaultCorrection"));
    assert_eq!(fields_of(&app, id).text("edge"), Some("transparency"));
    set(&mut app, id, "autoScale", json!(true));
    assert_eq!(fields_of(&app, id).text("settings"), Some("custom"));
}

#[test]
fn previous_correction_restores_last_ok_including_defaults_and_ignores_scripted_runs() {
    let mut app = new_app();
    new_photo(&mut app);

    // Cancel must not create a Previous Correction.
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "distortion", json!(35.0));
    cancel(&mut app, id);

    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    assert!(try_set(&mut app, id, "settings", json!("previousCorrection")).is_err(), "Cancel must not enable Previous Correction");

    // Confirm a dialog with some manual fields changed and others left at defaults.
    set(&mut app, id, "profile", json!("generic"));
    set(&mut app, id, "distortion", json!(40.0));
    set(&mut app, id, "vignetteAmount", json!(-25.0));
    set(&mut app, id, "edge", json!("black"));
    // Leave scale (100.0), angle (0.0), redCyan (0.0) at their defaults.
    assert!(ok(&mut app, id));

    // Confirm that the journaled command did not receive `settings`.
    let (_, last_params) = app.session.journal.iter().rev().find(|(cmd, _)| cmd == LENS).expect("journaled LENS");
    assert!(last_params.get("settings").is_none(), "settings must not be sent on OK: {last_params}");

    // A scripted run must not change what Previous Correction loads.
    app.run(LENS, json!({"distortion": -75.0, "scale": 130.0, "edge": "white"})).unwrap();

    // Reopen: opens at Default Correction, Previous Correction is now enabled, Lens Default still greyed.
    let spec = photocraft_engine::commands::find(LENS).unwrap();
    let rows = params(&mut app, LENS, spec.params);
    let settings_row = rows.iter().find(|p| p.key == "settings").unwrap();
    assert!(!settings_row.option_enabled("lensDefault"), "Lens Default stays greyed");
    assert!(settings_row.option_enabled("previousCorrection"), "Previous Correction is enabled after OK");

    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    assert_eq!(fields_of(&app, id).text("settings"), Some("defaultCorrection"));

    // Dirty fields that were left at their defaults on the last OK, and pick a different profile.
    set(&mut app, id, "profile", json!("auto"));
    set(&mut app, id, "scale", json!(125.0));
    set(&mut app, id, "angle", json!(30.0));
    set(&mut app, id, "redCyan", json!(15.0));
    assert_eq!(fields_of(&app, id).text("settings"), Some("custom"));

    // Pick Previous Correction: restores both the edited values AND the fields left at defaults on OK,
    // while leaving the chosen profile alone.
    set(&mut app, id, "settings", json!("previousCorrection"));
    let f = fields_of(&app, id);
    assert_eq!(f.text("settings"), Some("previousCorrection"));
    assert_eq!(f.number("distortion"), Some(40.0));
    assert_eq!(f.number("vignetteAmount"), Some(-25.0));
    assert_eq!(f.text("edge"), Some("black"));
    assert_eq!(f.number("scale"), Some(100.0), "default-left field from OK is restored");
    assert_eq!(f.number("angle"), Some(0.0), "default-left field from OK is restored");
    assert_eq!(f.number("redCyan"), Some(0.0), "default-left field from OK is restored");
    assert_eq!(f.text("profile"), Some("auto"), "profile choice stays");

    // Pick Default Correction: resets all manual fields, still leaving profile alone.
    set(&mut app, id, "settings", json!("defaultCorrection"));
    let f = fields_of(&app, id);
    assert_eq!(f.text("settings"), Some("defaultCorrection"));
    assert_eq!(f.number("distortion"), Some(0.0));
    assert_eq!(f.number("vignetteAmount"), Some(0.0));
    assert_eq!(f.text("edge"), Some("transparency"));
    assert_eq!(f.text("profile"), Some("auto"), "profile choice stays on Default Correction too");
}

#[test]
fn preview_follows_previous_and_default_correction_and_automation_works() {
    let mut app = new_app();
    app.background_jobs = false;
    new_photo(&mut app);

    // Save a strong distortion as Previous Correction.
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "distortion", json!(80.0));
    assert!(ok(&mut app, id));

    // Reopen on a fresh photo and drive through the automation interface (`ui.dialog.set` / `ui.dialog.inspect`).
    new_photo(&mut app);
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);

    let default_preview = preview_pixels(&mut app);

    // Set Previous Correction via automation `ui.dialog.set` and verify via `ui.inspect`.
    let reply = control(&mut app, "ui.dialog.set", json!({"dialog": id.value().to_string(), "field": "settings", "value": "previousCorrection"}));
    assert_eq!(reply["ok"], json!(true), "automation set previousCorrection: {reply}");
    let inspected = control(&mut app, "ui.inspect", json!({}));
    let dialog_fields = inspected["result"]["dialogs"].as_array().and_then(|d| d.last()).map(|d| &d["fields"]).expect("inspected dialog");
    assert_eq!(dialog_fields["settings"], json!("previousCorrection"));
    assert_eq!(dialog_fields["distortion"].as_f64(), Some(80.0));

    let prev_preview = preview_pixels(&mut app);
    assert_ne!(prev_preview, default_preview, "live preview must follow Previous Correction at once");

    // Set Default Correction via automation `ui.dialog.set`.
    let reply = control(&mut app, "ui.dialog.set", json!({"dialog": id.value().to_string(), "field": "settings", "value": "defaultCorrection"}));
    assert_eq!(reply["ok"], json!(true), "automation set defaultCorrection: {reply}");
    let reset_preview = preview_pixels(&mut app);
    assert_eq!(reset_preview, default_preview, "live preview must follow Default Correction at once");
}

#[test]
fn settings_dropdown_works_by_keyboard() {
    let mut app = new_app();
    new_photo(&mut app);

    // First OK so Previous Correction is enabled.
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "distortion", json!(50.0));
    assert!(ok(&mut app, id));

    let id = open(&mut app, LENS).unwrap();
    let mut h = harness(app, egui::vec2(640.0, 720.0));
    h.run_steps(3);

    // Edit a field so Settings is Custom, then Tab to the Settings combo box and pick Previous Correction by keyboard.
    set(h.state_mut(), id, "distortion", json!(10.0));
    h.run_steps(2);
    assert_eq!(fields_of(h.state(), id).text("settings"), Some("custom"));

    let mut focused = h.get_by_role_and_label(Role::ComboBox, "Settings").is_focused();
    for _ in 0..16 {
        if focused {
            break;
        }
        h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
        h.run_steps(2);
        focused = h.get_by_role_and_label(Role::ComboBox, "Settings").is_focused();
    }
    assert!(focused, "Shift+Tab must reach the Settings dropdown");

    h.key_press(egui::Key::Space);
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(2);

    assert_eq!(fields_of(h.state(), id).text("settings"), Some("previousCorrection"), "keyboard pick must select Previous Correction");
    assert_eq!(fields_of(h.state(), id).number("distortion"), Some(50.0), "keyboard pick must load Previous Correction");
}

#[test]
fn previous_and_default_correction_leave_the_target_and_focal_length_alone() {
    let mut app = new_app();
    new_photo(&mut app);

    // A confirmed dialog whose fields also hold a captured mask target and a Focal Length.
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "distortion", json!(40.0));
    let mut confirmed = fields_of(&app, id).clone();
    confirmed.set("target", FieldValue::Json(json!("mask")));
    confirmed.set("focalLength", FieldValue::Text("80".to_owned()));
    cancel(&mut app, id);
    remember_lens_previous_correction(app.ctx(), &confirmed);

    // A later dialog has no target and its own Focal Length.
    let id = open(&mut app, LENS).unwrap();
    passes(&mut app, 2);
    let focal = field_json(&app, id, "focalLength");
    set(&mut app, id, "settings", json!("previousCorrection"));
    let f = fields_of(&app, id);
    assert_eq!(f.number("distortion"), Some(40.0));
    assert!(f.get("target").is_none(), "the saved target must not come back");
    assert_eq!(field_json(&app, id, "focalLength"), focal, "Focal Length stays with the profile");
    assert!(command_params(LENS, &f).get("target").is_none());
}
