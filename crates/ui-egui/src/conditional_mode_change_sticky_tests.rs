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
    for entry in
        [json!({"from": [1, 2], "to": "lab"}), json!({"from": ["rgb"], "to": "xyz"}), json!({"from": ["rgb"], "to": 5}), json!({"from": ["xyz"], "to": "lab"})]
    {
        let mut file = current.clone();
        file["dialogs"][COMMAND] = entry;
        files.push(("corrupt entry", file));
    }
    for (what, file) in files {
        let (h, id) = restarted(&file.to_string(), "rgb");
        assert_eq!(shown(&h, id), (vec!["RGB Color"], json!("grayscale")), "{what}: {}", file["dialogs"].get(COMMAND).unwrap_or(&Value::Null));
    }
}

/// A recorded step may commit before its action tail refuses a changed action. The successful
/// conversion, rather than continuation success, decides which settings reopen next time.
#[test]
fn a_committed_conversion_is_remembered_when_action_continuation_fails() {
    use craft::automation::actions::ActionStep;
    use photocraft_engine::actions_cmds::{Action, ActionsExt};

    fn deny_mode(id: &str, _: &Value) -> photocraft_engine::Result<()> {
        if id.starts_with("image.mode.") { Err(photocraft_engine::EngineError::Other("mode conversion denied by test policy".into())) } else { Ok(()) }
    }

    for case in ["converted", "no change", "invalid sources", "denied", "cancel"] {
        let mut app = app_on(photocraft_engine::Session::new(), "rgb");
        let before = json!({"from":["grayscale"],"to":"rgb"});
        app.session.prefs.edit(|prefs| prefs.dialogs.insert(COMMAND.into(), before.clone()));
        let mut action = Action::new(
            "Convert then rename",
            vec![ActionStep::new(COMMAND, json!({"from":["rgb"],"to":"lab"})), ActionStep::new("layer.renameLayer", json!({"name":"Tail"}))],
        );
        action.dialogs.insert(0);
        app.session.actions_mut().list.push(action).unwrap();
        let paused = app.run("actions.play", json!({"action":"Convert then rename"})).unwrap();
        let value = paused["paused"]["dialog"].as_u64().expect("the action paused at its recorded conversion");
        let id = app.framework.dialogs.open_dialogs().into_iter().map(|dialog| dialog.id).find(|id| id.value() == value).unwrap();
        assert!(crate::actions::token_of(&app, id).is_some());
        // The standard recorded editor admits its conversion, but resuming must reject the edited tail.
        app.session.actions_mut().list.insert_step(0, 1, ActionStep::new("layer.renameLayer", json!({"name":"Changed tail"}))).unwrap();
        let mut h = crate::warp_text_dialog_tests::harness(app);
        let history = steps(&h);
        if case == "denied" {
            h.state_mut().session.authorize = Some(deny_mode);
        }
        set(&mut h, id, "from", if case == "invalid sources" { json!(5) } else { json!(["rgb"]) });
        set(&mut h, id, "to", json!(if case == "no change" { "rgb" } else { "lab" }));
        if case == "cancel" {
            click(&mut h, Role::Button, "Cancel");
        } else {
            ok(&mut h, id);
        }
        assert!(!is_open(&h, id), "{case}");
        let converted = matches!(case, "converted" | "invalid sources");
        assert_eq!(mode(&h), if converted { ColorMode::Lab } else { ColorMode::Rgb }, "{case}");
        assert_eq!(steps(&h), history + usize::from(converted), "{case}: only the committed conversion adds history");
        assert_eq!(stored(&h), Some(if case == "converted" { json!({"from":["rgb"],"to":"lab"}) } else { before }), "{case}");
        assert!(crate::actions::token_of(h.state(), id).is_none(), "{case}: no abandoned continuation");
        if matches!(case, "converted" | "no change" | "invalid sources") {
            assert!(h.state().ui.status_error, "{case}: continuation error remains visible");
            assert!(h.state().ui.status.contains("the action changed while it was paused"), "{case}: {}", h.state().ui.status);
        }
        if case == "denied" {
            assert!(h.state().ui.status_error);
            assert!(h.state().ui.status.contains("mode conversion denied by test policy"));
        }
        // Read the persisted choice through the actual next dialog, rather than only its backing map.
        let expected = stored(&h).unwrap();
        let id = reopen(&mut h);
        assert_eq!(field(&h, id, "from"), expected["from"], "{case}");
        assert_eq!(field(&h, id, "to"), expected["to"], "{case}");
    }
}
