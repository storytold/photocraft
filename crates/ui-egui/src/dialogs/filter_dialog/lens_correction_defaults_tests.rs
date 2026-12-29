use super::*;

#[test]
fn ordinary_lens_correction_default_fields_confirm_without_automation_profile_inputs() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let command = photocraft_engine::lens_cmds::LENS;
    let id = open(&mut app, command).unwrap();
    passes(&mut app, 2);
    let values = command_params(command, &fields_of(&app, id));
    for key in ["profilePath", "profileXml", "matchBestProfile"] {
        assert!(values.get(key).is_none(), "ordinary Filter must not invent a value for {key}: {values}");
    }
    assert_eq!(values["profile"], json!("none"));
    assert_eq!(values["scale"].as_f64(), Some(100.0));
    // #30706: Auto Scale and Geometric Distortion on, Vignette and Chromatic Aberration off (these were all three on).
    for (key, on) in [("autoScale", true), ("correctDistortion", true), ("correctVignette", false), ("correctCA", false)] {
        assert_eq!(values[key], json!(on), "{key}: {values}");
    }
    let before = app.session.journal.len();
    let steps = history(&app);
    assert!(ok(&mut app, id), "default OK must close the generated form");
    assert!(app.session.journal[before..].iter().any(|(id, _)| id == command), "the real command must run: {}", app.ui.status);
    assert!(!app.file_dialog_open(), "ordinary Filter needs no profile picker");
    assert_eq!(history(&app), steps + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Lens Correction"));
}

#[test]
fn ordinary_lens_correction_manual_edits_still_apply_in_one_history_state() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let before = history(&app);
    let id = open(&mut app, photocraft_engine::lens_cmds::LENS).unwrap();
    passes(&mut app, 2);
    set(&mut app, id, "distortion", json!(25));
    assert!(ok(&mut app, id), "a manual correction must still be accepted");
    assert_eq!(history(&app), before + 1);
    assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Lens Correction"));
}

#[test]
fn smart_filter_edit_keeps_an_auto_scale_past_the_scale_rows_track() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let command = photocraft_engine::lens_cmds::LENS;
    let resolved = photocraft_engine::lens_cmds::RESOLVED_SCALE;
    // The recorded Scale, and the one the filter renders, which the dialog opens on.
    for (recorded, shown) in [
        (json!({"angle": 45.0, "scale": 171.5, resolved: 171.5}), 171.5),
        (json!({"scale": 1999.0, resolved: 171.5}), 171.5),
        (json!({"scale": 1999.0}), 150.0),
        (json!({"scale": 1.0}), 50.0),
    ] {
        let id = crate::filter_dialog::open_smart_edit(&mut app, command, recorded.as_object().unwrap(), Value::Null).unwrap();
        passes(&mut app, 2);
        let values = command_params(command, &fields_of(&app, id));
        assert_eq!(values["scale"].as_f64(), Some(shown), "{recorded}: {values}");
        assert_eq!(values.get(resolved), recorded.get(resolved), "{values}");
    }
}

/// The three correction rows as the dialog would draw them for the fields it holds now.
fn correction_rows_enabled(app: &mut PhotocraftApp, id: DialogId) -> Vec<bool> {
    let spec = photocraft_engine::commands::find(photocraft_engine::lens_cmds::LENS).unwrap();
    let rows = params(app, photocraft_engine::lens_cmds::LENS, spec.params);
    let fields = fields_of(app, id);
    ["correctDistortion", "correctVignette", "correctCA"].iter().map(|key| rows.iter().find(|p| p.key == *key).unwrap().enabled(&fields)).collect()
}

#[test]
fn lens_correction_rows_are_greyed_while_profile_is_none() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let id = open(&mut app, photocraft_engine::lens_cmds::LENS).unwrap();
    passes(&mut app, 2);
    assert_eq!(correction_rows_enabled(&mut app, id), [false, false, false]);
    for profile in ["auto", "generic"] {
        set(&mut app, id, "profile", json!(profile));
        assert_eq!(correction_rows_enabled(&mut app, id), [true, true, true], "{profile}");
    }
    set(&mut app, id, "profile", json!("none"));
    assert_eq!(correction_rows_enabled(&mut app, id), [false, false, false]);
    // A greyed row keeps its value, so OK sends what the dialog shows.
    let values = command_params(photocraft_engine::lens_cmds::LENS, &fields_of(&app, id));
    assert_eq!(values["correctDistortion"], json!(true));
}

#[test]
fn lens_correction_alt_cancel_gives_the_opening_values_again() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let command = photocraft_engine::lens_cmds::LENS;
    let mut h = harness(app, egui::vec2(900.0, 1000.0));
    let id = open(h.state_mut(), command).unwrap();
    h.run_steps(3);
    set(h.state_mut(), id, "profile", json!("auto"));
    for (key, value) in [("autoScale", false), ("correctDistortion", false), ("correctVignette", true), ("correctCA", true)] {
        set(h.state_mut(), id, key, json!(value));
    }
    h.get_by_label("Cancel").click_modifiers(egui::Modifiers::ALT);
    h.run_steps(3);
    assert!(is_open(h.state(), id), "Alt+Cancel resets and keeps the dialog open");
    let values = command_params(command, &fields_of(h.state(), id));
    for (key, on) in [("autoScale", true), ("correctDistortion", true), ("correctVignette", false), ("correctCA", false)] {
        assert_eq!(values[key], json!(on), "{key}: {values}");
    }
    assert_eq!(values["profile"], json!("none"));
}

#[test]
fn lens_correction_command_defaults_are_unchanged_for_calls_that_leave_the_keys_out() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let spec = photocraft_engine::commands::find(photocraft_engine::lens_cmds::LENS).unwrap();
    for (key, default) in [("autoScale", "false"), ("correctDistortion", "true"), ("correctVignette", "true"), ("correctCA", "true")] {
        assert!(spec.params.contains(&format!("\"{key}\":bool={default}")), "{key} keeps its command default {default}");
    }
}

#[test]
fn smart_filter_edit_without_the_new_keys_opens_on_what_it_renders_with() {
    let mut app = new_app();
    app.run("file.new", json!({"width": 16, "height": 12, "background": "white"})).unwrap();
    let command = photocraft_engine::lens_cmds::LENS;
    // A stored filter leaves these out: it renders with the command's values (Auto Scale off, all three corrections on).
    let id = crate::filter_dialog::open_smart_edit(&mut app, command, json!({"distortion": 10.0, "scale": 100.0}).as_object().unwrap(), Value::Null).unwrap();
    passes(&mut app, 2);
    let values = command_params(command, &fields_of(&app, id));
    for (key, on) in [("autoScale", false), ("correctDistortion", true), ("correctVignette", true), ("correctCA", true)] {
        assert_eq!(values[key], json!(on), "{key}: {values}");
    }
    cancel(&mut app, id);
    // Keys a filter did record stay as recorded.
    let recorded = json!({"autoScale": true, "correctVignette": false, "correctCA": false, "correctDistortion": false});
    let id = crate::filter_dialog::open_smart_edit(&mut app, command, recorded.as_object().unwrap(), Value::Null).unwrap();
    passes(&mut app, 2);
    let values = command_params(command, &fields_of(&app, id));
    for (key, value) in recorded.as_object().unwrap() {
        assert_eq!(&values[key], value, "{key}");
    }
}
