//! The Hue/Saturation dialog's gear menu (#14756): Save Preset…, Load Preset… and a greyed
//! Delete Current Preset, with `.ahu` files behind the two file rows. The app is driven through
//! its own dialog host with real clicks; its file dialogs are scripted
//! (`craft::host::ScriptedFiles`), as the Curves gear tests do. A saved preset carries a
//! Colorize set edited in the dialog and then turned off (#14747's two sets).

use craft::host::{FileFilter, PickKind, PickRequest, Picked, ScriptedFiles};
use egui::accesskit::Role;
use egui::{Event, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::hue_saturation;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::control::{ControlRequest, Reply};
use crate::dialogs::adjust_dialog::{self, open_params};
use crate::{PhotocraftApp, Services};

/// The gear button's accessible name.
const GEAR: &str = "Preset options";
/// The menu's three rows, in the reference application's order.
const SAVE: &str = "Save Preset…";
const LOAD: &str = "Load Preset…";
const DELETE: &str = "Delete Current Preset";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A temp folder one test owns, named after the test and this process.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("photocraft-hue-sat-gear-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp folder");
    d
}

/// Values away from every default: a master shift, a hidden Colorize set and an edited range.
fn values() -> Value {
    json!({
        "colorize": false,
        "masterValues": {"hue": -35, "saturation": 40, "lightness": 10},
        "colorizeValues": {"hue": 200, "saturation": 60, "lightness": -15},
        "greens": {"hue": 12, "saturation": -30, "lightness": 20, "range": [65, 95, 135, 165]},
    })
}

/// Hue/Saturation values as the engine parses them, so two spellings of one adjustment compare equal.
fn parsed(values: &Value) -> photocraft_doc::Adjustment {
    photocraft_engine::adjust_params::from_params("hueSaturation", values, None, photocraft_doc::ColorMode::Rgb).expect("the values parse")
}

/// A harness running the dialogs of an app with an RGB document, the scripted file service and a
/// writer that really writes, with the Hue/Saturation dialog open.
fn hue_saturation_dialog(files: Arc<ScriptedFiles>) -> (H, craft::ui::dialog::DialogId) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 64, "height": 48})).expect("a document");
    s.execute("edit.fill", json!({"color": "#b04020"})).expect("a fill");
    let services = Services {
        files: Some(files),
        write: Some(Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))),
        ..Default::default()
    };
    let app = PhotocraftApp::new(s, services);
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(Vec2::new(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    let id = adjust_dialog::open(h.state_mut(), "image.adjustments.hueSaturation").expect("the Hue/Saturation dialog opens");
    h.run_steps(4);
    (h, id)
}

/// The newest request the file service was given.
fn last_request(files: &ScriptedFiles) -> PickRequest {
    files.requests().pop().expect("a file dialog was asked")
}

/// The user answers the newest open dialog with `picked`; the app polls it on the next pass.
fn answer(h: &mut H, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).expect("a dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

/// Opens the gear's menu.
fn open_gear(h: &mut H) {
    h.get_by_label(GEAR).click();
    h.run_steps(3);
}

/// Picks one row of the open menu.
fn pick(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::MenuItem, label).click();
    h.run_steps(2);
}

/// The dialog's values now, as the engine parses them.
fn shown(h: &H) -> photocraft_doc::Adjustment {
    parsed(&open_params(h.state()).expect("the Hue/Saturation dialog is open"))
}

#[test]
fn the_gear_lists_save_load_and_a_greyed_delete() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _id) = hue_saturation_dialog(files);
    assert_eq!(h.get_by_label(GEAR).accesskit_node().role(), Role::Button, "the gear is a button");
    open_gear(&mut h);
    let rows: Vec<(String, bool)> =
        h.query_all_by_role(Role::MenuItem).map(|n| (n.accesskit_node().label().unwrap_or_default().to_string(), !n.accesskit_node().is_disabled())).collect();
    let rows: Vec<(&str, bool)> = rows.iter().map(|(label, on)| (label.as_str(), *on)).collect();
    assert_eq!(rows, [(SAVE, true), (LOAD, true), (DELETE, false)], "the three rows in order, Delete greyed with no saved preset current");
}

#[test]
fn save_preset_writes_the_dialog_values_to_a_preset_file() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = hue_saturation_dialog(files.clone());
    adjust_dialog::apply_params(h.state_mut(), id, &values());
    h.run_steps(2);
    assert_eq!(shown(&h), parsed(&values()), "the dialog holds the edited values");

    open_gear(&mut h);
    pick(&mut h, SAVE);
    let asked = last_request(&files);
    assert_eq!(asked.kind, PickKind::Save, "Save Preset… asks where to save");
    let suggested = asked.file_name.clone().unwrap_or_default();
    assert!(suggested.ends_with("Untitled.ahu"), "Save Preset… suggests a Hue/Saturation preset file: {suggested}");
    let path = dir("save").join("Tint.ahu");
    answer(&mut h, &files, Picked::Paths(vec![path.clone()]));

    let bytes = std::fs::read(&path).expect("the preset file was written");
    assert_eq!(bytes.len(), 100, "the file has the 100-byte layout");
    let read = hue_saturation::from_bytes("test", &bytes).expect("the file is a Hue/Saturation preset");
    assert_eq!(parsed(&read), parsed(&values()), "every value of the dialog is in the file, ranges and the hidden Colorize set included");
    assert!(!h.state().ui.status_error, "the save is reported as done");
}

#[test]
fn load_preset_writes_the_file_values_into_the_dialog() {
    let path = dir("load").join("Tint.ahu");
    let bytes = hue_saturation::to_bytes("test", &values()).expect("a preset writes");
    std::fs::write(&path, &bytes).expect("the test can write");
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = hue_saturation_dialog(files.clone());
    // The dialog already holds another hidden Colorize set, which the preset's must replace.
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"colorizeValues": {"hue": 90, "saturation": 30, "lightness": 5}}));
    h.run_steps(2);
    assert_ne!(shown(&h), parsed(&values()), "the dialog starts elsewhere");

    open_gear(&mut h);
    pick(&mut h, LOAD);
    let asked = last_request(&files);
    assert_eq!(asked.kind, PickKind::Open, "Load Preset… asks for a file");
    assert_eq!(asked.filters, [FileFilter::new("Supported Files", &[hue_saturation::EXT])], "the picker offers Hue/Saturation preset files");
    answer(&mut h, &files, Picked::Contents(vec![(path.to_string_lossy().to_string(), bytes)]));

    assert_eq!(shown(&h), parsed(&values()), "the file's values are the dialog's now, ranges and the hidden Colorize set included");
    assert!(!h.state().ui.status_error, "the load is reported as done");
}

#[test]
fn a_bad_preset_file_shows_an_error_and_changes_nothing() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _id) = hue_saturation_dialog(files.clone());
    let before = shown(&h);
    let good = hue_saturation::to_bytes("test", &values()).expect("a preset writes");
    for bytes in [Vec::new(), good[..99].to_vec(), vec![0xFF; 100], b"not a preset at all".to_vec()] {
        open_gear(&mut h);
        pick(&mut h, LOAD);
        last_request(&files);
        answer(&mut h, &files, Picked::Contents(vec![("Broken.ahu".into(), bytes.clone())]));
        assert!(h.state().ui.status_error, "a {}-byte file is reported", bytes.len());
        assert!(h.state().ui.status.contains("Broken.ahu"), "the report names the file: {}", h.state().ui.status);
        assert_eq!(shown(&h), before, "the dialog keeps its values");
    }
}

#[test]
fn reset_drops_a_loaded_preset_hidden_set() {
    let path = dir("reset").join("Tint.ahu");
    let bytes = hue_saturation::to_bytes("test", &values()).expect("a preset writes");
    std::fs::write(&path, &bytes).expect("the test can write");
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _id) = hue_saturation_dialog(files.clone());
    open_gear(&mut h);
    pick(&mut h, LOAD);
    answer(&mut h, &files, Picked::Contents(vec![(path.to_string_lossy().to_string(), bytes)]));
    assert_eq!(shown(&h), parsed(&values()), "the preset is loaded, its hidden Colorize set included");

    // Alt turns Cancel into Reset.
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(3);
    let reset = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(Event::PointerMoved(reset));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: reset, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(shown(&h), photocraft_doc::Adjustment::default_hue_saturation(), "Reset gives a new adjustment's values, with no hidden set");
}

/// Master 20/10/-5 with Colorize 100/50/0 hidden (`colorize` false), or the other way round.
fn two_sets(colorize: bool) -> Value {
    json!({
        "colorize": colorize,
        "masterValues": {"hue": 20, "saturation": 10, "lightness": -5},
        "colorizeValues": {"hue": 100, "saturation": 50, "lightness": 0},
    })
}

/// Clicks the dialog's Colorize box.
fn click_colorize(h: &mut H) {
    h.get_by_role_and_label(Role::CheckBox, "Colorize").click();
    h.run_steps(3);
}

/// `ui.dialog.set`, as a script sends it.
fn dialog_set(h: &mut H, id: craft::ui::dialog::DialogId, field: &str, value: Value) {
    let app = h.state_mut();
    let ctx = app.ctx().clone();
    let (request, _) = ControlRequest::new("ui.dialog.set", json!({"dialog": id.value().to_string(), "field": field, "value": value}));
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("ui.dialog.set should finish immediately") };
    assert_eq!(reply["ok"], true, "{field} = {value}: {reply}");
    h.run_steps(2);
}

#[test]
fn a_colorize_edit_turned_off_is_saved_and_comes_back_from_the_file() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = hue_saturation_dialog(files.clone());
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"hue": 20, "saturation": 10, "lightness": -5}));
    h.run_steps(2);
    click_colorize(&mut h);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"colorize": true, "hue": 100, "saturation": 50, "lightness": 0}));
    h.run_steps(2);
    click_colorize(&mut h);
    assert_eq!(shown(&h), parsed(&two_sets(false)), "turning Colorize off shows the master values again and keeps the Colorize edit");

    open_gear(&mut h);
    pick(&mut h, SAVE);
    last_request(&files);
    let path = dir("colorize-off").join("Tint.ahu");
    answer(&mut h, &files, Picked::Paths(vec![path.clone()]));
    let bytes = std::fs::read(&path).expect("the preset file was written");
    let read = hue_saturation::from_bytes("test", &bytes).expect("the file is a Hue/Saturation preset");
    assert_eq!(parsed(&read), parsed(&two_sets(false)), "the Colorize slots hold the edited values, not the defaults");

    // A new dialog loads the file; Colorize on shows the edit.
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, _id) = hue_saturation_dialog(files.clone());
    open_gear(&mut h);
    pick(&mut h, LOAD);
    answer(&mut h, &files, Picked::Contents(vec![(path.to_string_lossy().to_string(), bytes)]));
    click_colorize(&mut h);
    assert_eq!(shown(&h), parsed(&two_sets(true)), "the loaded preset's Colorize set is the edited one");
}

#[test]
fn a_script_switching_colorize_swaps_the_sets_as_the_box_does() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = hue_saturation_dialog(files);
    adjust_dialog::apply_params(h.state_mut(), id, &json!({"hue": 20, "saturation": 10, "lightness": -5}));
    h.run_steps(2);
    dialog_set(&mut h, id, "colorize", json!(true));
    for (key, value) in [("hue", 100), ("saturation", 50), ("lightness", 0)] {
        dialog_set(&mut h, id, key, json!(value));
    }
    dialog_set(&mut h, id, "colorize", json!(false));
    assert_eq!(shown(&h), parsed(&two_sets(false)), "off shows the master values again");
    dialog_set(&mut h, id, "colorize", json!(true));
    assert_eq!(shown(&h), parsed(&two_sets(true)), "on again shows the Colorize values");
}

#[test]
fn a_script_turning_colorize_on_carries_a_negative_hue_over_as_the_box_does() {
    let master = json!({"hue": -35, "saturation": 10, "lightness": -5});
    let mut turned_on = Vec::new();
    for by_script in [false, true] {
        let (mut h, id) = hue_saturation_dialog(Arc::new(ScriptedFiles::held()));
        adjust_dialog::apply_params(h.state_mut(), id, &master);
        h.run_steps(2);
        if by_script {
            dialog_set(&mut h, id, "colorize", json!(true));
        } else {
            click_colorize(&mut h);
        }
        turned_on.push(shown(&h));
    }
    assert_eq!(turned_on[1], turned_on[0], "a script's Colorize on shows what the box shows, the hue wrapped rather than clamped");
}
