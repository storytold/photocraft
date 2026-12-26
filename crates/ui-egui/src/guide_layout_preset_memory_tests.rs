//! New Guide Layout reopens with the Preset the last OK used, also after a restart; an edit after the pick, Cancel, a
//! command run without the dialog and an unknown or missing saved preset leave Custom.

use std::sync::Arc;

use craft::settings::testing::MemoryFiles;
use craft::ui::dialog::{DialogId, StackDialog};
use craft::ui::patterns::form_dialogs::HostedGuideLayoutDialog;
use craft::ui::runtime::memory::{saved_value, set_saved_value};
use egui_kittest::Harness;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::guide_layout_ui::{REMEMBERED, open, options_of, params, remembered_json};

type H = Harness<'static, Box<PhotocraftApp>>;

fn launch(files: &Arc<MemoryFiles>) -> Box<PhotocraftApp> {
    let options = craft::settings::OpenOptions::new(craft::settings::Location::Dir("/memory/photocraft-guide-preset".into())).files(files.clone());
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width":1200,"height":800})).unwrap();
    PhotocraftApp::new(session, crate::Services { settings: Some(craft::settings::SettingsStore::open_with(options)), ..Default::default() })
}

/// The app under its own frame, so saved values reach the settings file as in the running app.
fn framed(app: Box<PhotocraftApp>) -> H {
    use crate::app::framework::BuildApp;
    let mut h = Harness::<'static, Box<PhotocraftApp>>::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_app(|ui: &mut egui::Ui, app: &mut PhotocraftApp| crate::dialogs::run(app, ui), app);
    h.run_steps(2);
    h
}

fn open_dialog(h: &mut H) -> DialogId {
    let id = open(h.state_mut()).unwrap();
    h.run_steps(2);
    id
}

fn set(h: &mut H, id: DialogId, field: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
    h.run_steps(2);
}

fn fields(h: &H, id: DialogId) -> Value {
    h.state().framework.dialogs.get_by_id::<HostedGuideLayoutDialog>(id).unwrap().json_fields().unwrap()
}

fn confirm(h: &mut H, id: DialogId) {
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
}

fn cancel(h: &mut H, id: DialogId) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);
}

fn restart(h: &mut H, files: &Arc<MemoryFiles>) -> H {
    crate::prefs_ui::save_preferences(h.state_mut()).unwrap();
    framed(launch(files))
}

fn preset_after_reopen(h: &mut H) -> Value {
    let id = open_dialog(h);
    fields(h, id)["preset"].clone()
}

#[test]
fn a_picked_preset_is_shown_again_in_this_session_and_after_a_restart() {
    let files = Arc::new(MemoryFiles::new());
    let mut h = framed(launch(&files));
    let id = open_dialog(&mut h);
    set(&mut h, id, "preset", json!("twelveColumns"));
    confirm(&mut h, id);

    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    assert_eq!(f["preset"], "twelveColumns");
    assert_eq!(f["columns"]["number"], 12);
    cancel(&mut h, id);

    let mut h = restart(&mut h, &files);
    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    assert_eq!(f["preset"], "twelveColumns");
    assert_eq!(f["columns"]["number"], 12);
}

#[test]
fn every_preset_is_remembered() {
    for name in ["fiveColumnsThreeRows", "eightColumns", "twelveColumns"] {
        let mut h = framed(launch(&Arc::new(MemoryFiles::new())));
        let id = open_dialog(&mut h);
        set(&mut h, id, "preset", json!(name));
        confirm(&mut h, id);
        assert_eq!(preset_after_reopen(&mut h), name);
    }
}

#[test]
fn editing_a_field_after_the_pick_reopens_on_custom_with_the_edited_fields() {
    let files = Arc::new(MemoryFiles::new());
    let mut h = framed(launch(&files));
    let id = open_dialog(&mut h);
    set(&mut h, id, "preset", json!("twelveColumns"));
    let mut columns = fields(&h, id)["columns"].clone();
    columns["number"] = json!(7);
    set(&mut h, id, "columns", columns);
    confirm(&mut h, id);

    let mut h = restart(&mut h, &files);
    let id = open_dialog(&mut h);
    let f = fields(&h, id);
    assert_eq!(f["preset"], "custom");
    assert_eq!(f["columns"]["number"], 7);
}

#[test]
fn cancel_and_a_command_run_without_the_dialog_keep_what_is_remembered() {
    let mut h = framed(launch(&Arc::new(MemoryFiles::new())));
    let id = open_dialog(&mut h);
    set(&mut h, id, "preset", json!("eightColumns"));
    confirm(&mut h, id);

    let id = open_dialog(&mut h);
    set(&mut h, id, "preset", json!("fiveColumnsThreeRows"));
    cancel(&mut h, id);
    assert_eq!(preset_after_reopen(&mut h), "eightColumns");

    let id = open_dialog(&mut h);
    cancel(&mut h, id);
    h.state_mut().run("view.newGuideLayout", json!({"columns": 3, "gutter": 0})).unwrap();
    assert_eq!(preset_after_reopen(&mut h), "eightColumns");
}

#[test]
fn a_command_run_without_the_dialog_on_a_fresh_app_reopens_on_custom() {
    let mut h = framed(launch(&Arc::new(MemoryFiles::new())));
    h.state_mut().run("view.newGuideLayout", json!({"columns": 3, "gutter": 0})).unwrap();
    assert_eq!(preset_after_reopen(&mut h), "custom");
}

/// Saved layouts from an earlier version have no preset; one with a name this version does not know (a preset saved
/// and deleted meanwhile is not measured) is read the same way. Both open as Custom with their fields.
#[test]
fn a_saved_layout_without_or_with_an_unknown_preset_opens_as_custom_with_its_fields() {
    for saved in
        [json!({"columns": 5, "gutter": 4}), json!({"columns": 5, "gutter": 4, "preset": "deletedPreset"}), json!({"columns": 5, "gutter": 4, "preset": 7})]
    {
        let files = Arc::new(MemoryFiles::new());
        let mut first = framed(launch(&files));
        let ctx = first.ctx.clone();
        set_saved_value(&ctx, &REMEMBERED, Some(saved.clone()));
        first.run_steps(2);
        let mut h = restart(&mut first, &files);
        assert_eq!(saved_value::<Option<Value>>(h.state().ctx(), &REMEMBERED), Some(saved.clone()));
        let id = open_dialog(&mut h);
        let f = fields(&h, id);
        assert_eq!(f["preset"], "custom", "{saved}");
        assert_eq!(f["columns"]["number"], 5, "{saved}");
    }
}

#[test]
fn the_preset_never_reaches_the_command() {
    let h = framed(launch(&Arc::new(MemoryFiles::new())));
    let units = crate::dialogs::guide_layout_ui::guide_units(h.state());
    let options = options_of(&json!({"columns": 12, "gutter": 24, "preset": "twelveColumns"}), &units);
    assert_eq!(remembered_json(&options, &units)["preset"], "twelveColumns");
    assert!(params(&options, &units).get("preset").is_none());
}

/// A preset added to the Preset list without a remembered name would reopen as Custom; this fails for it.
#[test]
fn every_preset_in_the_list_keeps_its_name_through_the_remembered_layout() {
    use craft::ui::patterns::form_dialogs::GuideLayoutPreset;
    let h = framed(launch(&Arc::new(MemoryFiles::new())));
    let units = crate::dialogs::guide_layout_ui::guide_units(h.state());
    for preset in GuideLayoutPreset::ALL {
        let mut options = options_of(&json!({}), &units);
        options.preset = preset;
        let remembered = remembered_json(&options, &units);
        assert_eq!(options_of(&remembered, &units).preset, preset, "{preset:?}");
    }
}
