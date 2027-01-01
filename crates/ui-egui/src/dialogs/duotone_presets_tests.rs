//! #29015: Duotone Options has a Preset list (Default, the shipped presets, the user's presets, Custom) and a gear
//! menu (Save Preset…, Load Preset…, Delete Current Preset) beside it. Picking a preset fills the type and every ink;
//! a change of type, colour or curve shows Custom, a name edit does not. Save, Load and Delete run the engine's
//! `duotone.presets.*` commands; the app's file dialogs are scripted (`craft::host::ScriptedFiles`).

use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::ui::dialog::{DialogId, HostedAlert, PromptChoice, StandardPrompt};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use photocraft_engine::actions_cmds::ActionsExt;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::{CUSTOM, DEFAULT, PRESET, user_entry};
use crate::dialogs::duotone_dialog::{self as rows, InkRow};
use crate::{PhotocraftApp, Services};

const CMD: &str = "image.mode.duotone";

/// The gear button's accessible name.
const GEAR: &str = "Preset options";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A tritone of three named inks, one with a bent curve.
fn tritone_inks() -> Value {
    json!([
        {"name": "Black", "color": "#000000", "curve": [[0.0, 0.0], [100.0, 100.0]]},
        {"name": "Rust", "color": "#b04020", "curve": [[0.0, 0.0], [50.0, 30.0], [100.0, 80.0]]},
        {"name": "Sand", "color": "#e0c080", "curve": [[0.0, 10.0], [100.0, 60.0]]},
    ])
}

/// A temp folder one test owns, named after the test and this process.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("photocraft-duotone-gear-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp folder");
    d
}

/// An app over a Grayscale document, with a scripted file service and a writer that really writes (or always fails).
fn app(files: Arc<ScriptedFiles>, writes: bool) -> Box<PhotocraftApp> {
    let write: crate::services::WriteFn = if writes {
        Box::new(|path: &str, bytes: &[u8]| std::fs::write(path, bytes).map_err(|e| e.to_string()))
    } else {
        Box::new(|_: &str, _: &[u8]| Err("disk full".to_string()))
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services { files: Some(files), write: Some(write), ..Default::default() });
    app.run("file.new", json!({"width": 16, "height": 16, "mode": "gray"})).unwrap();
    app
}

/// A harness running the app's dialogs.
fn harness(app: Box<PhotocraftApp>) -> H {
    let h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

/// Duotone Options, open in a harness over `app`.
fn open_in(app: Box<PhotocraftApp>) -> (H, DialogId) {
    let mut h = harness(app);
    let id = open(&mut h);
    (h, id)
}

fn open(h: &mut H) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), CMD).unwrap();
    h.run_steps(4);
    id
}

fn fields(h: &H, id: DialogId) -> DialogFields {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("Duotone Options is open").fields().clone()
}

fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
    crate::dialogs::take_results(h.state_mut(), &ctx);
    h.run_steps(3);
}

fn shown(h: &H, id: DialogId) -> String {
    fields(h, id).text(PRESET).unwrap_or_default().to_string()
}

/// The list's entries as the user reads them, a separator as "─".
fn list(h: &H, id: DialogId) -> Vec<String> {
    super::entries(&fields(h, id)).iter().map(|entry| if entry.is_separator() { "─".to_string() } else { entry.label().as_str().to_string() }).collect()
}

fn gear(h: &mut H, id: DialogId, action: &str) {
    let ctx = h.ctx.clone();
    crate::dialogs::duotone_dialog::footer(h.state_mut(), &ctx, id, action);
    h.run_steps(3);
}

fn answer(h: &mut H, files: &ScriptedFiles, picked: Picked) {
    files.answer(picked).expect("a file dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
}

fn alert_text(h: &H) -> Option<String> {
    let alert = h.state().framework.dialogs.get::<HostedAlert>()?;
    craft::ui::dialog::StackDialog::json_fields(alert).map(|fields| fields.to_string())
}

fn user_presets(h: &H) -> Vec<String> {
    h.state().session.presets().duotone_presets.iter().map(|p| p.name.clone()).collect()
}

fn ok(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    let _ = crate::dialogs::confirm(h.state_mut(), &ctx, id);
    h.run_steps(4);
}

fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some()
}

/// The rows' inks as `[name, color, curve]`.
fn inks(h: &H, id: DialogId) -> Vec<(String, Option<String>, Vec<[f64; 2]>)> {
    let f = fields(h, id);
    (1..=rows::live(&f)).map(|i| rows::row(&f, i)).map(|ink| (ink.name, ink.color.map(crate::color_picker_ui::hex), ink.curve)).collect()
}

fn save_tritone(app: &mut PhotocraftApp, name: &str) {
    app.run("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": name})).unwrap();
}

#[test]
fn the_preset_list_reads_default_then_user_presets_then_custom() {
    let (h, id) = open_in(app(Arc::new(ScriptedFiles::held()), true));
    assert_eq!(list(&h, id), ["Default", "─", "Custom"], "no shipped and no user presets: one separator");
    assert_eq!(shown(&h, id), CUSTOM, "the dialog opens on Custom");
    assert!(h.query_by_role_and_label(Role::ComboBox, "Preset").is_some(), "the list has a name");
    assert!(h.query_by_label(GEAR).is_some(), "the gear has a name");

    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    save_tritone(&mut app, "Cool");
    let (h, id) = open_in(app);
    assert_eq!(list(&h, id), ["Default", "─", "Warm", "Cool", "─", "Custom"]);
    assert_eq!(shown(&h, id), CUSTOM, "still Custom, though a preset was saved last");
}

#[test]
fn default_gives_monotone_with_one_black_ink_and_a_straight_curve() {
    let (mut h, id) = open_in(app(Arc::new(ScriptedFiles::held()), true));
    set(&mut h, id, "type", json!("quadtone"));
    set(&mut h, id, PRESET, json!(DEFAULT));
    let f = fields(&h, id);
    assert_eq!(f.text("type"), Some("monotone"));
    assert_eq!(rows::row(&f, 1), InkRow { color: Some([0.0, 0.0, 0.0]), name: "Black".into(), curve: rows::straight() });
    for i in 2..=4 {
        assert_eq!(rows::row(&f, i), InkRow::empty(), "row {i} empty");
    }
    assert_eq!(shown(&h, id), DEFAULT);
}

#[test]
fn picking_a_preset_fills_every_row_and_the_gradient_but_not_the_document() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    let gradient_before = rows::gradient(&fields(&h, id), 16);
    let history = h.state().session.active().unwrap().history.past_len();
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    assert_eq!(fields(&h, id).text("type"), Some("tritone"));
    let shown_inks = inks(&h, id);
    assert_eq!(
        shown_inks.iter().map(|(n, c, _)| (n.as_str(), c.as_deref())).collect::<Vec<_>>(),
        [("Black", Some("#000000")), ("Rust", Some("#b04020")), ("Sand", Some("#e0c080"))]
    );
    assert_eq!(shown_inks[1].2, vec![[0.0, 0.0], [50.0, 30.0], [100.0, 80.0]]);
    assert_ne!(rows::gradient(&fields(&h, id), 16), gradient_before, "the gradient bar follows");
    let st = h.state().session.active().unwrap();
    assert_eq!((st.doc.mode, st.history.past_len()), (ColorMode::Grayscale, history), "the document waits for OK");

    ok(&mut h, id);
    assert!(!is_open(&h, id));
    let doc = &h.state().session.active().unwrap().doc;
    let names: Vec<&str> = doc.duotone.as_ref().expect("converted").inks.iter().map(|ink| ink.name.as_str()).collect();
    assert_eq!(names, ["Black", "Rust", "Sand"]);
}

#[test]
fn changing_type_colour_or_curve_shows_custom_but_a_name_edit_keeps_the_preset() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    let pick = |h: &mut H| {
        set(h, id, PRESET, json!(user_entry("Warm")));
        assert_eq!(shown(h, id), user_entry("Warm"));
    };
    pick(&mut h);
    set(&mut h, id, "ink2Name", json!("Copper"));
    assert_eq!(shown(&h, id), user_entry("Warm"), "a name edit keeps the preset");

    set(&mut h, id, "type", json!("duotone"));
    assert_eq!(shown(&h, id), CUSTOM, "a change of type");
    assert_eq!(inks(&h, id)[0].0, "Black", "the remaining inks stay");

    pick(&mut h);
    set(&mut h, id, "ink3Color", json!("#00ff00"));
    assert_eq!(shown(&h, id), CUSTOM, "a change of colour");

    pick(&mut h);
    set(&mut h, id, "ink1Curve", json!([[0.0, 0.0], [50.0, 70.0], [100.0, 100.0]]));
    assert_eq!(shown(&h, id), CUSTOM, "a change of curve");
}

#[test]
fn save_preset_selects_the_new_preset_and_it_survives_a_restart() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), true));
    set(&mut h, id, "type", json!("tritone"));
    set(&mut h, id, "ink3Color", json!("#e0c080"));
    set(&mut h, id, "ink3Name", json!("Sand"));
    gear(&mut h, id, "preset:save");
    let asked = files.requests().pop().expect("a save dialog");
    assert_eq!(asked.file_name.as_deref(), Some("Untitled.pcduo"), "{asked:?}");
    let path = dir("save").join("Sand Tritone.pcduo");
    answer(&mut h, &files, Picked::Paths(vec![path.clone()]));
    assert!(path.is_file(), "the file was written");
    assert_eq!(user_presets(&h), ["Sand Tritone"]);
    assert_eq!(shown(&h, id), user_entry("Sand Tritone"), "the saved preset is selected");
    assert_eq!(list(&h, id), ["Default", "─", "Sand Tritone", "─", "Custom"]);
    let before = inks(&h, id);

    // A restart: the preferences' presets into a new session.
    let saved = h.state().session.presets().to_saved_json(&h.state().session);
    let mut fresh = app(Arc::new(ScriptedFiles::held()), true);
    fresh.session.load_saved_presets_json(saved);
    let (mut h2, id2) = open_in(fresh);
    set(&mut h2, id2, PRESET, json!(user_entry("Sand Tritone")));
    assert_eq!(inks(&h2, id2), before, "listed with the same values");
    assert_eq!(fields(&h2, id2).text("type"), Some("tritone"));
}

#[test]
fn load_preset_fills_the_dialog_and_selects_the_preset() {
    let d = dir("load");
    let path = d.join("Warm.pcduo");
    let mut writer = photocraft_engine::Session::new();
    writer.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).unwrap();

    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), true));
    gear(&mut h, id, "preset:load");
    let asked = files.requests().pop().expect("an open dialog");
    assert!(asked.filters.iter().any(|f| f.extensions.iter().any(|e| e == "pcduo")), "{asked:?}");
    answer(&mut h, &files, Picked::Paths(vec![path.clone()]));
    assert_eq!(user_presets(&h), ["Warm"]);
    assert_eq!(shown(&h, id), user_entry("Warm"));
    assert_eq!(fields(&h, id).text("type"), Some("tritone"));
    assert_eq!(inks(&h, id).iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>(), ["Black", "Rust", "Sand"]);
}

#[test]
fn a_damaged_or_foreign_file_changes_neither_dialog_nor_list() {
    let d = dir("damaged");
    let curve = d.join("curve.pcduo");
    std::fs::write(&curve, br#"{"photoCraftCurvePreset":1,"name":"x","curves":{"points":[[0,0],[255,255]]}}"#).unwrap();
    let short = d.join("short.pcduo");
    std::fs::write(&short, br##"{"photoCraftDuotonePreset":1,"type":"quadtone","inks":[{"name":"B","color":"#000000","curve":[[0,0],[100,100]]}]}"##).unwrap();
    let truncated = d.join("truncated.pcduo");
    std::fs::write(&truncated, br#"{"photoCraftDuotonePreset":1,"type":"mono"#).unwrap();
    let empty = d.join("empty.pcduo");
    std::fs::write(&empty, b"").unwrap();

    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(files.clone(), true);
    save_tritone(&mut app, "Kept");
    let (mut h, id) = open_in(app);
    let before = fields(&h, id);
    for path in [curve, short, truncated, empty] {
        gear(&mut h, id, "preset:load");
        answer(&mut h, &files, Picked::Paths(vec![path.clone()]));
        let text = alert_text(&h).unwrap_or_default();
        assert!(text.contains("not a duotone preset file"), "{path:?} gives a message that names the file problem: {text}");
        assert!(!text.contains("invalid parameters"), "{path:?}: worded as a file problem, not a parameter error: {text}");
        let ctx = h.ctx.clone();
        let alert = h.state().framework.dialogs.get::<HostedAlert>().map(craft::ui::dialog::StackDialog::id).unwrap();
        let _ = crate::dialogs::confirm(h.state_mut(), &ctx, alert);
        h.run_steps(3);
        assert_eq!(user_presets(&h), ["Kept"], "{path:?}: the list stays");
        assert_eq!(fields(&h, id), before, "{path:?}: the dialog stays");
    }
}

/// A file larger than a preset can be is refused by the picker before it is read, with a message naming the file:
/// the engine's `duotone.presets.load` is never asked, and neither the dialog nor the list changes.
#[test]
fn a_file_over_the_preset_limit_is_refused_before_it_is_read() {
    let d = dir("oversized");
    let big = d.join("big.pcduo");
    let over = usize::try_from(photocraft_engine::presets::duotone::MAX_FILE_BYTES).unwrap() + 1;
    std::fs::write(&big, vec![b' '; over]).unwrap();

    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(files.clone(), true);
    save_tritone(&mut app, "Kept");
    let (mut h, id) = open_in(app);
    let before = fields(&h, id);
    gear(&mut h, id, "preset:load");
    answer(&mut h, &files, Picked::Paths(vec![big.clone()]));
    let text = alert_text(&h).unwrap_or_default();
    assert!(text.contains("big.pcduo"), "the message names the file: {text}");
    assert!(!text.contains("duotone.presets.load"), "the picker refused it, not the engine after a full read: {text}");
    assert_eq!(user_presets(&h), ["Kept"], "the list stays");
    assert_eq!(fields(&h, id), before, "the dialog stays");
}

#[test]
fn a_save_that_cannot_write_leaves_no_preset() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), false));
    gear(&mut h, id, "preset:save");
    answer(&mut h, &files, Picked::Paths(vec![dir("unwritable").join("x.pcduo").clone()]));
    assert!(user_presets(&h).is_empty());
    assert_eq!(shown(&h, id), CUSTOM);
    assert!(alert_text(&h).unwrap_or_default().contains("disk full"), "{:?}", alert_text(&h));
}

/// Opens the gear's menu by its name and says whether Delete Current Preset is greyed.
fn delete_greyed(h: &mut H) -> bool {
    h.get_by_label(GEAR).click();
    h.run_steps(3);
    let greyed = h.get_by_label("Delete Current Preset").accesskit_node().is_disabled();
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    greyed
}

#[test]
fn delete_is_greyed_for_default_and_custom() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    assert!(delete_greyed(&mut h), "Custom");
    set(&mut h, id, PRESET, json!(DEFAULT));
    assert!(delete_greyed(&mut h), "Default");
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    assert!(!delete_greyed(&mut h), "a user preset");
}

fn prompt(h: &H) -> Option<DialogId> {
    h.state().framework.dialogs.get::<StandardPrompt>().map(craft::ui::dialog::StackDialog::id)
}

fn answer_prompt(h: &mut H, choice: PromptChoice) {
    let id = prompt(h).expect("a question is open");
    let ctx = h.ctx.clone();
    match choice {
        PromptChoice::Proceed => crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap(),
        _ => crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap(),
    }
    h.run_steps(3);
}

#[test]
fn delete_current_preset_asks_with_its_name_and_keeps_the_values() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    let values = inks(&h, id);

    gear(&mut h, id, "preset:delete");
    assert!(prompt(&h).is_some(), "a question");
    assert!(h.query_by_label_contains("Delete the duotone preset \"Warm\"?").is_some(), "names the preset");
    assert!(h.query_by_label("Yes").is_some() && h.query_by_label("No").is_some());
    answer_prompt(&mut h, PromptChoice::Cancel);
    assert_eq!(user_presets(&h), ["Warm"], "No changes nothing");
    assert_eq!(shown(&h, id), user_entry("Warm"));

    gear(&mut h, id, "preset:delete");
    answer_prompt(&mut h, PromptChoice::Proceed);
    assert!(user_presets(&h).is_empty(), "Yes deletes it");
    assert_eq!(shown(&h, id), CUSTOM, "the list reads Custom");
    assert_eq!(list(&h, id), ["Default", "─", "Custom"]);
    assert_eq!(inks(&h, id), values, "the values stay");

    let saved = h.state().session.presets().to_saved_json(&h.state().session);
    let mut fresh = photocraft_engine::Session::new();
    fresh.load_saved_presets_json(saved);
    assert!(fresh.presets().duotone_presets.is_empty(), "gone after a restart too");
}

#[test]
fn cancel_keeps_the_document_and_the_saved_presets() {
    let files = Arc::new(ScriptedFiles::held());
    let mut app = app(files.clone(), true);
    save_tritone(&mut app, "Old");
    let (mut h, id) = open_in(app);
    set(&mut h, id, PRESET, json!(user_entry("Old")));
    gear(&mut h, id, "preset:delete");
    answer_prompt(&mut h, PromptChoice::Proceed);
    gear(&mut h, id, "preset:save");
    answer(&mut h, &files, Picked::Paths(vec![dir("cancel").join("New.pcduo").clone()]));
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert!(!is_open(&h, id));
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Grayscale, "Cancel leaves the document");
    assert_eq!(user_presets(&h), ["New"], "the save and the delete stay");
}

#[test]
fn the_preset_keys_stay_out_of_the_recorded_step_and_a_reopened_dialog_reads_custom() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    app.run("actions.record", json!({"name": "Tone"})).unwrap();
    let (mut h, id) = open_in(app);
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    let params = crate::filter_dialog::command_params(CMD, &fields(&h, id));
    assert!(params.as_object().unwrap().keys().all(|k| !k.starts_with("__duotonePreset")), "{params}");
    // The dialog's own step removes them itself, whatever the generic step does with `__` keys.
    let mut map = serde_json::Map::new();
    for (key, value) in [(PRESET, json!("custom")), (super::PICKED, json!(true)), ("type", json!("tritone"))] {
        map.insert(key.to_string(), value);
    }
    crate::dialogs::duotone_dialog::command_params(CMD, &fields(&h, id), &mut map);
    assert!(map.keys().all(|k| !k.starts_with("__duotonePreset")), "{map:?}");
    assert_eq!(map["type"], "tritone");
    ok(&mut h, id);
    assert!(!is_open(&h, id));
    h.state_mut().run("actions.stop", json!({})).unwrap();
    let list = &h.state().session.actions().list;
    let tone = (0..64).find_map(|i| list.action(i).filter(|a| a.name == "Tone")).expect("the action was recorded");
    let step = tone.steps.iter().find(|step| step.command == CMD).expect("the Duotone step").params.clone();
    assert!(step.as_object().unwrap().keys().all(|k| !k.starts_with("__")), "{step}");
    assert_eq!(step["type"], "tritone", "{step}");
    // The dialog's remembered fields hold every field (the rows' keys too); opening puts the list back to Custom.
    let id = open(&mut h);
    assert_eq!(shown(&h, id), CUSTOM, "a reopened dialog reads Custom, also after a preset was picked and confirmed");
}

#[test]
fn the_preset_commands_run_without_the_dialog() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    let path = dir("headless").join("Warm.pcduo");
    let saved = app.run("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).unwrap();
    assert_eq!(saved["name"], "Warm");
    let loaded = app.run("duotone.presets.load", json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(loaded["name"], "Warm 2");
    let listed = app.run("duotone.presets.list", json!({})).unwrap();
    assert_eq!(listed["count"], 2);
    app.run("duotone.presets.delete", json!({"name": "Warm"})).unwrap();
    app.run("duotone.presets.delete", json!({})).unwrap();
    assert_eq!(app.run("duotone.presets.list", json!({})).unwrap()["count"], 0);
}

/// Presses Tab until the focused control has the role and name, at most `tries` times.
fn tab_to(h: &mut H, role: Role, label: &str, tries: usize) -> bool {
    for _ in 0..tries {
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        if h.query_by_role_and_label(role, label).is_some_and(|node| node.accesskit_node().is_focused()) {
            return true;
        }
    }
    false
}

#[test]
fn the_preset_list_and_gear_are_keyboard_reachable_and_named() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    // From the dialog's first focus, Tab alone reaches the list and then the gear.
    assert!(tab_to(&mut h, Role::ComboBox, "Preset", 12), "Tab reaches the Preset list");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.query_by_role_and_label(Role::ListBoxOption, "Warm").is_some(), "Enter opens the list");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);

    assert!(tab_to(&mut h, Role::Button, GEAR, 4), "Tab goes on to the gear");
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    for name in ["Save Preset…", "Load Preset…", "Delete Current Preset"] {
        assert!(h.query_by_label(name).is_some(), "the gear menu lists {name}");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(is_open(&h, id));
}

/// A script that picks a preset and presses OK in one go, without a frame between, converts with the preset.
#[test]
fn a_scripted_pick_then_ok_converts_with_the_preset() {
    let (mut h, id) = open_in(app(Arc::new(ScriptedFiles::held()), true));
    let ctx = h.ctx.clone();
    let dialog = json!(id);
    for (method, params) in [("ui.dialog.set", json!({"dialog": dialog, "field": PRESET, "value": DEFAULT})), ("ui.dialog.confirm", json!({"dialog": dialog}))]
    {
        let (request, _reply) = crate::control::ControlRequest::new(method, params);
        match crate::control::handle(h.state_mut(), &ctx, &request) {
            crate::control::Reply::Done(reply) => assert_ne!(reply["ok"], false, "{method}: {reply}"),
            _ => panic!("{method} answers at once"),
        }
    }
    h.run_steps(4);
    let doc = &h.state().session.active().unwrap().doc;
    let inks: Vec<(&str, [f32; 3])> = doc.duotone.as_ref().expect("converted").inks.iter().map(|ink| (ink.name.as_str(), ink.color)).collect();
    assert_eq!(inks, [("Black", [0.0, 0.0, 0.0])], "Default's one black ink");
}

/// A Duotone document whose one ink's curve ends at 99.96: the rows round it to 100, so they read like Default.
fn app_on_a_near_default_duotone() -> Box<PhotocraftApp> {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    app.run(CMD, json!({"type": "monotone", "inks": [{"name": "Black", "color": "#000000"}]})).unwrap();
    // The command keeps a built-in curve for an entry that equals it to a tenth of a percent, so the document's own
    // near-default curve is set on the document.
    app.session
        .edit("near default", |doc, _| {
            doc.duotone.as_mut().expect("a Duotone document").inks[0].curve.last_mut().expect("a point").output = 0.9996;
            Ok(())
        })
        .unwrap();
    app
}

/// Picking Default makes OK send Default's inks even where the rows already read the same as the document's own ink (the
/// rows are rounded, so "unchanged" would keep the document's own inks and nothing of the pick).
#[test]
fn picking_default_sends_its_inks_though_the_rows_read_the_same() {
    let (mut h, id) = open_in(app_on_a_near_default_duotone());
    assert_eq!(inks(&h, id), inks_of_default(), "the rows read like Default");
    set(&mut h, id, PRESET, json!(DEFAULT));
    // What OK would send: Default's inks, not "keep the document's own" (the command itself keeps an ink that equals
    // the document's to a byte and a tenth of a percent, so the document's 99.96 is the same ink to it).
    let params = run_params(&h, id);
    assert!(params.contains_key("inks"), "the pick sends the preset's inks: {params:?}");
}

/// OK on a dialog nothing was picked in still keeps the document's own ink.
#[test]
fn ok_without_a_pick_keeps_the_documents_own_ink() {
    let (mut h, id) = open_in(app_on_a_near_default_duotone());
    assert!(!run_params(&h, id).contains_key("inks"), "OK sends no inks, so the command keeps the document's own");
    ok(&mut h, id);
    let doc = &h.state().session.active().unwrap().doc;
    let end = doc.duotone.as_ref().expect("a Duotone document").inks[0].curve.iter().last().expect("a point").output;
    assert!((end - 0.9996).abs() < 1e-4, "{end}");
}

/// The params OK of the open dialog would run the command with.
fn run_params(h: &H, id: DialogId) -> serde_json::Map<String, Value> {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open").fields().clone();
    let fields = crate::dialogs::duotone_dialog::fields_as_run(h.state(), &fields);
    let mut params = serde_json::Map::new();
    crate::dialogs::duotone_dialog::command_params(CMD, &fields, &mut params);
    params
}

fn inks_of_default() -> Vec<(String, Option<String>, Vec<[f64; 2]>)> {
    vec![("Black".into(), Some("#000000".into()), vec![[0.0, 0.0], [100.0, 100.0]])]
}

/// The rows changed while the file dialog was open are not the preset that was saved: the list shows Custom.
#[test]
fn an_edit_while_the_save_dialog_is_open_shows_custom() {
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), true));
    set(&mut h, id, "ink1Color", json!("#000000"));
    gear(&mut h, id, "preset:save");
    set(&mut h, id, "ink1Color", json!("#ff0000"));
    answer(&mut h, &files, Picked::Paths(vec![dir("edit-while-saving").join("Black.pcduo")]));
    assert_eq!(user_presets(&h), ["Black"], "the file's preset is listed");
    assert_eq!(shown(&h, id), CUSTOM, "the rows no longer match it");
    let saved = &h.state().session.presets().duotone_presets[0];
    assert_eq!(saved.inks[0]["color"], "#000000", "the preset holds what was there when Save was chosen");
}

/// The list follows the session: a preset a command saves meanwhile can be picked, a deleted one falls back to Custom,
/// and a name the list does not have is refused instead of answered as a success.
#[test]
fn the_list_follows_presets_saved_or_deleted_meanwhile_and_refuses_unknown_names() {
    let (mut h, id) = open_in(app(Arc::new(ScriptedFiles::held()), true));
    let ctx = h.ctx.clone();
    h.state_mut().run("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "name": "Late"})).unwrap();
    // Through the control handler, which reads the session's list before the set: no frame has run since the save.
    let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.set", json!({"dialog": json!(id), "field": PRESET, "value": user_entry("Late")}));
    match crate::control::handle(h.state_mut(), &ctx, &request) {
        crate::control::Reply::Done(reply) => assert_ne!(reply["ok"], false, "{reply}"),
        _ => panic!("ui.dialog.set answers at once"),
    }
    h.run_steps(3);
    assert_eq!(shown(&h, id), user_entry("Late"));
    assert_eq!(fields(&h, id).text("type"), Some("tritone"));

    for bad in [json!("Default"), json!("user:Wram"), json!(3), json!(null)] {
        assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, PRESET, bad.clone()).is_err(), "{bad} is refused");
    }
    assert_eq!(shown(&h, id), user_entry("Late"), "a refused set changes nothing");

    h.state_mut().run("duotone.presets.delete", json!({"name": "Late"})).unwrap();
    crate::dialogs::take_results(h.state_mut(), &ctx);
    h.run_steps(3);
    assert_eq!(shown(&h, id), CUSTOM, "a preset deleted meanwhile is no longer shown");
}

/// Picking the entry already shown fills the rows again, so a name edit is undone.
#[test]
fn picking_the_shown_preset_again_undoes_a_name_edit() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    set(&mut h, id, "ink2Name", json!("Copper"));
    assert_eq!(inks(&h, id)[1].0, "Copper");
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    assert_eq!(inks(&h, id)[1].0, "Rust", "the preset's names are back");
}

/// A picker answered after Duotone Options was cancelled leaves no preset and shows no error.
#[test]
fn a_file_picked_after_the_dialog_was_cancelled_is_dropped_quietly() {
    let d = dir("late-load");
    let path = d.join("Warm.pcduo");
    let mut writer = photocraft_engine::Session::new();
    writer.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), true));
    gear(&mut h, id, "preset:load");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    answer(&mut h, &files, Picked::Paths(vec![path]));
    assert!(user_presets(&h).is_empty(), "no preset was added");
    assert!(alert_text(&h).is_none(), "{:?}", alert_text(&h));
}

/// Reset gives back the rows the dialog opened with, and OK after it keeps the document's own inks again: the mark a
/// pick leaves does not outlive Reset.
#[test]
fn ok_after_a_pick_and_reset_keeps_the_documents_own_ink() {
    let (mut h, id) = open_in(app_on_a_near_default_duotone());
    set(&mut h, id, PRESET, json!(DEFAULT));
    assert!(run_params(&h, id).contains_key("inks"));
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.run_steps(2);
    let at = h.get_by_role_and_label(Role::Button, "Reset").rect().center();
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT });
        h.run_steps(1);
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(4);
    assert!(is_open(&h, id), "Reset keeps the dialog open");
    assert!(!run_params(&h, id).contains_key("inks"), "after Reset OK sends no inks: {:?}", run_params(&h, id));
}

/// A file the picker refuses (too large) after Duotone Options was closed is dropped without a message, like a good one.
#[test]
fn a_file_the_picker_refuses_after_the_dialog_was_cancelled_shows_no_alert() {
    let d = dir("late-big");
    let path = d.join("big.pcduo");
    std::fs::write(&path, " ".repeat(photocraft_engine::presets::duotone::MAX_FILE_BYTES as usize + 1)).unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), true));
    gear(&mut h, id, "preset:load");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    answer(&mut h, &files, Picked::Paths(vec![path]));
    assert!(alert_text(&h).is_none(), "{:?}", alert_text(&h));
}

/// A file dialog answered after Duotone Options was closed and opened again belongs to the old opening: nothing is
/// added to the list or put into the new dialog.
#[test]
fn a_file_picked_for_an_earlier_opening_is_dropped_by_the_new_dialog() {
    let d = dir("late-reopened");
    let path = d.join("Warm.pcduo");
    let mut writer = photocraft_engine::Session::new();
    writer.execute("duotone.presets.save", json!({"type": "tritone", "inks": tritone_inks(), "path": path.to_string_lossy()})).unwrap();
    let files = Arc::new(ScriptedFiles::held());
    let (mut h, id) = open_in(app(files.clone(), true));
    gear(&mut h, id, "preset:load");
    let ctx = h.ctx.clone();
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(3);
    let again = open(&mut h);
    assert_eq!(again, id, "the reopened dialog has the same id: only the opening tells the two apart");
    answer(&mut h, &files, Picked::Paths(vec![path]));
    assert!(user_presets(&h).is_empty(), "no preset was added");
    assert_ne!(fields(&h, again).text("type"), Some("tritone"), "the preset's type did not reach the new dialog");
}

/// Picking the entry already shown in the list itself (not through a script) fills the rows again.
#[test]
fn picking_the_shown_entry_in_the_list_undoes_a_name_edit() {
    let mut app = app(Arc::new(ScriptedFiles::held()), true);
    save_tritone(&mut app, "Warm");
    let (mut h, id) = open_in(app);
    set(&mut h, id, PRESET, json!(user_entry("Warm")));
    set(&mut h, id, "ink2Name", json!("Copper"));
    assert_eq!(inks(&h, id)[1].0, "Copper");
    h.get_by_role_and_label(Role::ComboBox, "Preset").click();
    h.run_steps(4);
    h.get_by_label("Warm").click();
    h.run_steps(4);
    assert_eq!(inks(&h, id)[1].0, "Rust", "the rows are the preset's again");
}
