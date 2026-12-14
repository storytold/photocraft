//! #13680: Conditional Mode Change opens with RGB Color to Grayscale and then with the sources and
//! target of the last run that converted a document, also after a restart. Cancel and a run that
//! converted nothing keep the settings from before. Drawn with the real dialog window.

use craft::ui::dialog::DialogId;
use egui::accesskit::Role;
use photocraft_color::ColorMode;
use photocraft_engine::prefs::SavedPrefsExt;
use serde_json::{Value, json};

use super::COMMAND;
use super::tests::{H, LEFT, RIGHT, checked, click, field, is_open, mode, ok, open_dialog, open_in, set, steps};
use crate::PhotocraftApp;

/// A 40 x 20 document in `mode`, in an app on `session`.
fn app_on(session: photocraft_engine::Session, mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(session, crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    if mode != "rgb" {
        app.run(&format!("image.mode.{mode}"), json!({})).unwrap();
    }
    app
}

/// A fresh app (no stored settings) with a document in `mode` and the dialog open.
fn opened_on(mode: &str) -> (H, DialogId) {
    open_in(app_on(photocraft_engine::Session::new(), mode))
}

/// An app whose preferences were loaded from `prefs`, as at start, with the dialog open.
fn restarted(prefs: &str, mode: &str) -> (H, DialogId) {
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(prefs).unwrap();
    open_in(app_on(session, mode))
}

/// The ticked sources and the target of dialog `id`.
fn shown(h: &H, id: DialogId) -> (Vec<&'static str>, Value) {
    let ticked = LEFT.into_iter().chain(RIGHT).filter(|l| checked(h, l)).collect();
    (ticked, field(h, id, "to"))
}

/// Open the dialog again from the File menu, in the same window; its dialog was closed.
fn reopen(h: &mut H) -> DialogId {
    let id = open_dialog(h.state_mut());
    h.run_steps(3);
    id
}

/// What the preferences hold for the dialog.
fn stored(h: &H) -> Option<Value> {
    h.state().session.prefs().dialogs.get(COMMAND).cloned()
}

/// Tick exactly `sources`, pick `target` and press OK.
fn run(h: &mut H, id: DialogId, sources: &[&str], target: &str) {
    click(h, Role::Button, "None");
    for s in sources {
        click(h, Role::CheckBox, s);
    }
    set(h, id, "to", json!(target));
    ok(h, id);
    assert!(!is_open(h, id), "OK closes the dialog");
}

#[test]
fn the_first_open_is_rgb_color_to_grayscale_whatever_the_document_mode() {
    for doc in ["rgb", "grayscale", "lab", "cmyk"] {
        let (h, id) = opened_on(doc);
        assert_eq!(shown(&h, id), (vec!["RGB Color"], json!("grayscale")), "on a {doc} document");
        assert_eq!(field(&h, id, "from"), json!(["rgb"]), "on a {doc} document");
    }
    // OK on it converts an RGB document to Grayscale.
    let (mut h, id) = opened_on("rgb");
    ok(&mut h, id);
    assert_eq!(mode(&h), ColorMode::Grayscale);
}

#[test]
fn a_run_that_converted_opens_next_time_with_its_sources_and_target() {
    let (mut h, id) = opened_on("grayscale");
    run(&mut h, id, &["Grayscale"], "rgb");
    assert_eq!(mode(&h), ColorMode::Rgb);
    let id = reopen(&mut h);
    assert_eq!(shown(&h, id), (vec!["Grayscale"], json!("rgb")), "Grayscale to RGB Color is kept");
    click(&mut h, Role::Button, "All");
    set(&mut h, id, "to", json!("cmyk"));
    ok(&mut h, id);
    assert_eq!(mode(&h), ColorMode::Cmyk);
    let id = reopen(&mut h);
    let every: Vec<&str> = LEFT.into_iter().chain(RIGHT).collect();
    assert_eq!(shown(&h, id), (every, json!("cmyk")), "All to CMYK Color is kept");
}

/// An RGB document converted by RGB Color to Lab Color, with the dialog open again.
fn after_rgb_to_lab() -> (H, DialogId) {
    let (mut h, id) = opened_on("rgb");
    run(&mut h, id, &["RGB Color"], "lab");
    assert_eq!(mode(&h), ColorMode::Lab);
    let id = reopen(&mut h);
    (h, id)
}

#[test]
fn cancel_escape_and_runs_that_converted_nothing_keep_the_settings_from_before() {
    let before = (vec!["RGB Color"], json!("lab"));
    let (mut h, id) = after_rgb_to_lab();
    click(&mut h, Role::Button, "All");
    set(&mut h, id, "to", json!("cmyk"));
    click(&mut h, Role::Button, "Cancel");
    assert!(!is_open(&h, id), "Cancel closes the dialog");
    let id = reopen(&mut h);
    assert_eq!(shown(&h, id), before, "after Cancel");

    click(&mut h, Role::Button, "All");
    set(&mut h, id, "to", json!("cmyk"));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!is_open(&h, id), "Escape closes the dialog");
    let id = reopen(&mut h);
    assert_eq!(shown(&h, id), before, "after Escape");

    // The Lab document is not ticked: OK converts nothing.
    let history = steps(&h);
    run(&mut h, id, &["Grayscale"], "rgb");
    assert_eq!((mode(&h), steps(&h)), (ColorMode::Lab, history), "nothing converted");
    let id = reopen(&mut h);
    assert_eq!(shown(&h, id), before, "after a run that converted nothing");

    // Already in the target mode: nothing converts either.
    run(&mut h, id, &["Lab Color"], "lab");
    assert_eq!((mode(&h), steps(&h)), (ColorMode::Lab, history), "already Lab Color");
    let id = reopen(&mut h);
    assert_eq!(shown(&h, id), before, "after a run already in the target mode");
}

#[test]
fn a_refused_nested_conversion_keeps_the_previous_successful_settings() {
    fn deny_mode(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id.starts_with("image.mode.") { Err(photocraft_engine::EngineError::Other("mode conversion denied by test policy".into())) } else { Ok(()) }
    }
    let (mut h, id) = after_rgb_to_lab();
    let before = stored(&h);
    let history = steps(&h);
    h.state_mut().session.authorize = Some(deny_mode);
    run(&mut h, id, &["Lab Color"], "rgb");
    assert_eq!(mode(&h), ColorMode::Lab);
    assert_eq!(steps(&h), history);
    assert_eq!(stored(&h), before, "an error from the nested conversion is not a successful run");
    let id = reopen(&mut h);
    assert_eq!(shown(&h, id), (vec!["RGB Color"], json!("lab")));
}

/// A target the list does not hold is refused before OK, and a run whose `from` the dialog cannot show stores nothing.
#[test]
fn values_the_dialog_cannot_show_store_nothing() {
    let (mut h, id) = after_rgb_to_lab();
    let before = stored(&h);
    assert_eq!(before, Some(json!({"from": ["rgb"], "to": "lab"})));
    let ctx = h.ctx.clone();
    assert!(h.state_mut().framework.dialogs.set_json_field(&ctx, id, "to", json!("xyz")).is_err(), "the Mode list holds no xyz");

    // `from` as a number runs as "any" in the command and converts, but is not stored.
    set(&mut h, id, "from", json!(5));
    set(&mut h, id, "to", json!("rgb"));
    ok(&mut h, id);
    assert_eq!(mode(&h), ColorMode::Rgb, "the run converted");
    assert_eq!(stored(&h), before, "a from the dialog cannot show is not stored");
}

#[test]
fn the_settings_of_a_converting_run_survive_a_restart() {
    let (mut h, id) = opened_on("rgb");
    run(&mut h, id, &["Grayscale", "RGB Color"], "lab");
    assert_eq!(mode(&h), ColorMode::Lab);
    let saved = h.state().session.prefs_to_json();
    let stored: Value = serde_json::from_str(&saved).unwrap_or_else(|e| panic!("the preferences were saved ({e})"));
    assert_eq!(stored["dialogs"][COMMAND], json!({"from": ["grayscale", "rgb"], "to": "lab"}), "written to the preferences");
    // A restart reads them back, on a document of another mode.
    let (h, id) = restarted(&saved, "grayscale");
    assert_eq!(shown(&h, id), (vec!["Grayscale", "RGB Color"], json!("lab")));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn successful_dialog_settings_survive_the_native_settings_store_restart() {
    use craft::settings::testing::MemoryFiles;
    use craft::settings::{Location, OpenOptions, SettingsStore};
    use photocraft_engine::prefs::SavedPrefs;
    use std::sync::Arc;

    const DIRECTORY: &str = "/memory/conditional-mode-change";
    let files = Arc::new(MemoryFiles::new());
    let services = || {
        let options = OpenOptions::new(Location::Dir(DIRECTORY.into())).debounce(std::time::Duration::ZERO).files(files.clone());
        crate::Services { settings: Some(SettingsStore::<SavedPrefs>::open_with(options)), ..Default::default() }
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services());
    app.run("file.new", json!({"width":40,"height":20})).unwrap();
    let (mut h, id) = open_in(app);
    run(&mut h, id, &["RGB Color", "Grayscale"], "lab");
    crate::prefs_ui::save_preferences(h.state_mut()).unwrap();
    let config = files.text(&std::path::Path::new(DIRECTORY).join("config.toml")).expect("the real settings writer wrote the memory file");
    let saved: Value = toml::from_str(&config).unwrap();
    assert_eq!(saved["dialogs"][COMMAND], json!({"from":["grayscale","rgb"],"to":"lab"}));

    let mut next = PhotocraftApp::new(photocraft_engine::Session::new(), services());
    next.run("file.new", json!({"width":40,"height":20,"mode":"grayscale"})).unwrap();
    let (next, id) = open_in(next);
    assert_eq!(shown(&next, id), (vec!["Grayscale", "RGB Color"], json!("lab")));
    assert_eq!(stored(&next), Some(json!({"from":["grayscale","rgb"],"to":"lab"})), "startup migration retains the successful-run key");
}

#[test]
fn an_older_preferences_file_loads_and_saving_then_loading_keeps_the_settings() {
    let mut session = photocraft_engine::Session::new();
    session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), json!({"from": ["cmyk", "lab"], "to": "rgb"})));
    let current = session.prefs_value();
    let mut reloaded = photocraft_engine::Session::new();
    reloaded.load_prefs_json(&current.to_string()).unwrap();
    assert_eq!(reloaded.prefs_value(), current, "save then load gives the same preferences");
    assert_eq!(reloaded.prefs().dialogs[COMMAND], json!({"from": ["cmyk", "lab"], "to": "rgb"}));

    // A file from before the stored settings (no entry, or no dialogs map at all) and one with a
    // stored entry of the wrong shape load and open with RGB Color to Grayscale.
    let mut older = current.clone();
    older["dialogs"].as_object_mut().unwrap().remove(COMMAND);
    let mut oldest = current.clone();
    oldest.as_object_mut().unwrap().remove("dialogs");
    let mut files = vec![("no entry", older), ("no dialogs map", oldest)];
    for entry in [
        json!({"from": [1, 2], "to": "lab"}),
        json!({"from": ["rgb"], "to": "xyz"}),
        json!({"from": ["rgb"], "to": 5}),
        json!({"from": ["xyz"], "to": "lab"}),
        json!({"from": ["lab", "not-a-mode"], "to": "cmyk"}),
    ] {
        let mut file = current.clone();
        file["dialogs"][COMMAND] = entry;
        files.push(("corrupt entry", file));
    }
    for (what, file) in files {
        let (h, id) = restarted(&file.to_string(), "rgb");
        assert_eq!(shown(&h, id), (vec!["RGB Color"], json!("grayscale")), "{what}: {}", file["dialogs"].get(COMMAND).unwrap_or(&Value::Null));
    }
}

/// Record Again opens the selected recorded command's real editor and owns its confirmation.
fn recorded(mode: &str, params: Value) -> (H, DialogId) {
    use photocraft_engine::actions_cmds::{Action, ActionStep, ActionsExt};
    let mut app = app_on(photocraft_engine::Session::new(), mode);
    let action = Action::new("Conversion", vec![ActionStep::new(COMMAND, params)]);
    app.session.actions_mut().list.push(action).unwrap();
    use craft::automation::ui::actions::{ActionSelection, ActionsPanelCommands};
    use craft::ui::runtime::commands::CommandRef;
    app.ui.actions.panel.selected = Some(ActionSelection::Step(0, 0));
    let ctx = app.ctx().clone();
    assert!(crate::actions::menu::run_fired(&mut app, &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    let id = app.framework.dialogs.stack().top().unwrap();
    (crate::warp_text_dialog_tests::harness(app), id)
}

#[test]
fn record_again_remembers_only_a_conversion_and_cancel_keeps_the_step() {
    for (source, target, converted) in [("rgb", "lab", true), ("cmyk", "lab", false), ("rgb", "rgb", false)] {
        let original = json!({"from":source,"to":target});
        let (mut h, id) = recorded("rgb", original.clone());
        ok(&mut h, id);
        assert!(!is_open(&h, id));
        assert_eq!(mode(&h), if converted { ColorMode::Lab } else { ColorMode::Rgb });
        assert_eq!(stored(&h), converted.then(|| json!({"from":["rgb"],"to":"lab"})));
    }
    let original = json!({"from":"rgb","to":"lab"});
    let (mut h, _) = recorded("rgb", original.clone());
    click(&mut h, Role::Button, "Cancel");
    assert_eq!(mode(&h), ColorMode::Rgb);
    assert_eq!(stored(&h), None);
    use photocraft_engine::actions_cmds::ActionsExt;
    assert_eq!(h.state().session.actions().list.actions()[0].steps[0].params, original);
}

#[test]
fn a_recorded_step_without_sources_keeps_the_engines_any_source_default() {
    let (mut h, id) = recorded("lab", json!({"to":"rgb"}));
    assert_eq!(field(&h, id, "from"), json!("any"));
    ok(&mut h, id);
    assert_eq!(mode(&h), ColorMode::Rgb);
    assert_eq!(stored(&h), Some(json!({"from":["bitmap","grayscale","duotone","indexed","rgb","cmyk","lab","multichannel"],"to":"rgb"})));
    let id = reopen(&mut h);
    assert_eq!(field(&h, id, "from"), json!(["bitmap", "grayscale", "duotone", "indexed", "rgb", "cmyk", "lab", "multichannel"]));
}

#[test]
fn valid_saved_source_aliases_and_mixed_modes_are_retained() {
    for (sources, expected) in [(json!(["gray", "RGB"]), json!(["grayscale", "rgb"])), (json!(["cmyk", "lab"]), json!(["cmyk", "lab"]))] {
        let mut session = photocraft_engine::Session::new();
        session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), json!({"from":sources,"to":"LAB"})));
        let (h, id) = open_in(app_on(session, "rgb"));
        assert_eq!(field(&h, id, "from"), expected);
        assert_eq!(field(&h, id, "to"), json!("lab"));
    }
}

#[test]
fn a_recorded_target_uses_schema_defaults_instead_of_conflicting_menu_memory() {
    for (params, expected) in [(json!({}), "rgb"), (json!({"to":"not-a-mode"}), "rgb"), (json!({"to":"cmyk"}), "cmyk")] {
        let mut app = app_on(photocraft_engine::Session::new(), "lab");
        app.session.prefs.edit(|p| p.dialogs.insert(COMMAND.into(), json!({"from":["lab"],"to":"grayscale"})));
        // Record Again's precheck admits these shapes; the engine requires a target only on execution.
        assert!(app.session.precheck(COMMAND, &params).is_ok());
        let id = crate::actions::open_recorded_editor(&mut app, COMMAND, &params).unwrap();
        let mut h = crate::warp_text_dialog_tests::harness(app);
        assert_eq!(field(&h, id, "from"), json!("any"));
        assert_eq!(field(&h, id, "to"), json!(expected));
        ok(&mut h, id);
        assert_eq!(mode(&h), if expected == "cmyk" { ColorMode::Cmyk } else { ColorMode::Rgb });
    }
}
