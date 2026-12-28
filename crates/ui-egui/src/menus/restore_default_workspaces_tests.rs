//! #26020: Delete Workspace… also deletes built-in workspaces, after a question, and Preferences › Workspace › Restore
//! Default Workspaces brings them back.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use craft::ui::patterns::dock::HostedDeleteWorkspace;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::{Value, json};

use super::{DeleteAsk, save, switcher_entries};
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::alerts;
use crate::panels::panel_docking;
use crate::{PhotocraftApp, Services, menus, prefs_ui};

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        app
    });
    h.run_steps(5);
    h
}

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params)
}

/// The workspaces Window › Workspace lists, by id.
fn listed(app: &PhotocraftApp) -> Vec<String> {
    menus::base_rows(app).iter().filter_map(|row| row.command.id.strip_prefix("window.workspace.").map(str::to_owned)).collect()
}

fn lists(app: &PhotocraftApp, id: &str) -> bool {
    let menu = listed(app).iter().any(|listed| listed == id);
    let command = format!("window.workspace.{id}");
    let switcher = switcher_entries(&app.workspaces).iter().any(|entry| entry.value().is_some_and(|pick| pick.command() == command));
    assert_eq!(menu, switcher, "{id}: the menu and the switcher list the same workspaces");
    menu
}

/// The app after a restart with the preferences of `app`.
fn restarted(app: &PhotocraftApp) -> Box<PhotocraftApp> {
    let mut session = photocraft_engine::Session::new();
    session.load_prefs_json(&app.session.prefs_to_json()).unwrap();
    PhotocraftApp::new(session, Services::default())
}

fn chosen(h: &H) -> Option<Value> {
    h.state().framework.dialogs.get::<HostedDeleteWorkspace<String>>().and_then(|dialog| dialog.json_fields())
}

/// Opens Delete Workspace…, picks `name` and presses OK.
fn delete_with_dialog(h: &mut H, name: &str) {
    invoke(h.state_mut(), "workspace.delete", json!({})).unwrap();
    let ctx = h.ctx.clone();
    let dialog = h.state_mut().framework.dialogs.get_mut::<HostedDeleteWorkspace<String>>().expect("the dialog is open");
    dialog.set_json_field(&ctx, "name", json!(name)).unwrap();
    h.run_steps(4);
    // The dialog's default button: "Delete" in newer craft-libs, "OK" in older ones.
    let button = h.query_by_role_and_label(Role::Button, "Delete").unwrap_or_else(|| h.get_by_role_and_label(Role::Button, "OK"));
    button.click();
    h.run_steps(4);
}

fn asked(h: &H) -> bool {
    alerts::prompt_tagged::<DeleteAsk>(h.state()).is_some()
}

#[test]
fn the_dialog_deletes_a_built_in_workspace_after_yes_and_it_stays_deleted() {
    let mut h = harness();
    delete_with_dialog(&mut h, "Motion");
    assert!(asked(&h) && lists(h.state(), "motion"), "nothing is deleted before the answer");
    h.key_press(egui::Key::Y);
    h.run_steps(4);
    assert!(!asked(&h) && chosen(&h).is_none(), "both windows closed");
    assert!(!lists(h.state(), "motion") && lists(h.state(), "painting"));
    assert_eq!(h.state().workspaces.set.current, "essentials");
    assert!(invoke(h.state_mut(), "window.workspace.motion", json!({})).is_err(), "a deleted workspace cannot be chosen");
    let again = restarted(h.state());
    assert!(!lists(&again, "motion") && lists(&again, "painting"), "after a restart");
}

#[test]
fn no_and_escape_return_to_the_dialog_with_the_same_workspace_chosen() {
    for key in [egui::Key::N, egui::Key::Escape] {
        let mut h = harness();
        delete_with_dialog(&mut h, "Painting");
        assert!(asked(&h));
        h.key_press(key);
        h.run_steps(4);
        assert!(!asked(&h) && lists(h.state(), "painting"), "{key:?}");
        assert_eq!(chosen(&h), Some(json!({"name": "Painting"})), "{key:?}");
    }
}

#[test]
fn the_current_built_in_workspace_is_not_deletable() {
    let mut app = app();
    assert!(invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Essentials"})).is_err());
    assert!(lists(&app, "essentials"));
}

#[test]
fn the_button_restores_at_once_and_cancel_does_not_undo_it() {
    let mut h = harness();
    let custom = save(h.state_mut(), "Retouch").unwrap();
    for name in ["Essentials", "Pixel Art"] {
        invoke(h.state_mut(), "window.workspace.deleteWorkspace", json!({"name": name})).unwrap();
    }
    assert!(!lists(h.state(), "essentials") && !lists(h.state(), "pixelArt"));
    prefs_ui::open_preferences(h.state_mut(), "workspace");
    h.run_steps(5);
    h.get_by_role_and_label(Role::Button, "Restore Default Workspaces").click();
    h.run_steps(4);
    assert_eq!(alerts::alerts(h.state()).len(), 1, "a message says it is done");
    assert!(lists(h.state(), "essentials") && lists(h.state(), "pixelArt"));
    // Escape closes the message, then cancels Preferences.
    for _ in 0..2 {
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
    }
    assert!(!prefs_ui::window_open(h.state()));
    assert!(lists(h.state(), "essentials") && lists(h.state(), "pixelArt") && lists(h.state(), &custom));
    assert_eq!(h.state().workspaces.set.current, custom, "the custom workspace stays active");
    assert!(lists(&restarted(h.state()), "essentials"), "after a restart");
}

#[test]
fn restore_keeps_a_changed_layout_but_a_deleted_workspace_comes_back_as_it_was_built() {
    let mut app = app();
    // Painting and Motion are both left with Character open, which neither shows by itself.
    for id in ["painting", "motion"] {
        invoke(&mut app, &format!("window.workspace.{id}"), json!({})).unwrap();
        assert!(!panel_docking::is_shown(&app, "character"), "{id}");
        panel_docking::show_panel(&mut app, "character", Some(true)).unwrap();
    }
    invoke(&mut app, "window.workspace.essentials", json!({})).unwrap();
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Motion"})).unwrap();
    assert_eq!(invoke(&mut app, "workspace.restoreDefaults", json!({})), Ok(json!({"restored": ["motion"]})));
    for (id, changed) in [("painting", true), ("motion", false)] {
        invoke(&mut app, &format!("window.workspace.{id}"), json!({})).unwrap();
        assert_eq!(panel_docking::is_shown(&app, "character"), changed, "{id}");
    }
}

#[test]
fn a_deleted_workspace_keeps_its_name_taken() {
    let mut app = app();
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Motion"})).unwrap();
    assert!(save(&mut app, "Motion").is_err(), "the restore would list two of that name");
}

#[test]
fn keyboard_shortcuts_lists_a_deleted_workspace_only_while_it_has_a_key() {
    let mut app = app();
    let listed = |app: &PhotocraftApp| prefs_ui::shortcuts::dialog_keymap(app).catalog().iter().any(|row| row.command.id == "window.workspace.motion");
    assert!(listed(&app));
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Motion"})).unwrap();
    assert!(!listed(&app));
    app.session.prefs.edit(|prefs| {
        prefs.shortcuts.insert("window.workspace.motion".into(), "Cmd+Alt+Shift+M".into());
    });
    assert!(listed(&app));
}

#[test]
fn the_restore_command_refuses_any_params() {
    let mut app = app();
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Motion"})).unwrap();
    for params in [json!({"name": "motion"}), json!(["motion"]), json!("motion"), json!(1), json!(false)] {
        assert!(invoke(&mut app, "workspace.restoreDefaults", params.clone()).is_err(), "{params}");
        assert!(!lists(&app, "motion"), "{params}");
    }
}

/// The reply of the control request `method`, after a frame.
fn control(h: &mut H, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} should reply immediately") };
    h.run_steps(4);
    reply
}

/// Runs Delete Workspace… with no name over control and picks `name`; returns the dialog's id.
fn pick_over_control(h: &mut H, name: &str) -> Value {
    let dialog = control(h, "ui.menu.invoke", json!({"id": "window.workspace.deleteWorkspace"}))["result"]["dialog"].clone();
    let set = control(h, "ui.dialog.set", json!({"dialog": dialog, "field": "name", "value": name}));
    assert_eq!(set["ok"], true, "{set}");
    dialog
}

#[test]
fn a_confirm_over_control_names_the_question_and_the_reopened_dialog() {
    let mut h = harness();
    let dialog = pick_over_control(&mut h, "Motion");
    // With another question open the dialog cannot ask, so it stays.
    alerts::ask_reset_warning_dialogs(h.state_mut(), None);
    h.run_steps(4);
    let refused = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}));
    assert!(refused["ok"] == false && chosen(&h) == Some(json!({"name": "Motion"})), "{refused}");
    let other = h.state().framework.dialogs.get::<StandardPrompt>().unwrap().id().value().to_string();
    control(&mut h, "ui.dialog.cancel", json!({"dialog": other}));
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": dialog}))["result"]["dialog"].clone();
    assert!(question.is_string() && lists(h.state(), "motion"), "{question}");
    let reopened = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "no"}))["result"]["dialog"].clone();
    assert!(reopened.is_string() && chosen(&h) == Some(json!({"name": "Motion"})), "{reopened}");
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": reopened}))["result"]["dialog"].clone();
    let reopened = control(&mut h, "ui.dialog.cancel", json!({"dialog": question}))["result"]["dialog"].clone();
    let question = control(&mut h, "ui.dialog.confirm", json!({"dialog": reopened}))["result"]["dialog"].clone();
    // Yes is refused while its workspace is the current one, and judged by the policy as the deletion.
    invoke(h.state_mut(), "window.workspace.motion", json!({})).unwrap();
    let refused = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"}));
    assert!(refused["ok"] == false && asked(&h), "{refused}");
    invoke(h.state_mut(), "window.workspace.essentials", json!({})).unwrap();
    h.state_mut().services.automation_command = Some(Box::new(|command, params| {
        let judged = command == "window.workspace.deleteWorkspace" && params == &json!({"name": "Motion"});
        if judged { Err(photocraft_engine::EngineError::Other("denied".into())) } else { Ok(()) }
    }));
    let denied = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"}));
    assert!(denied["ok"] == false && lists(h.state(), "motion"), "{denied}");
    h.state_mut().services.automation_command = None;
    let yes = control(&mut h, "ui.dialog.confirm", json!({"dialog": question, "choice": "yes"}));
    assert!(yes["ok"] == true && yes["result"].is_null() && !lists(h.state(), "motion"), "{yes}");
}

#[test]
fn moving_the_earlier_format_in_keeps_the_deleted_list() {
    let mut app = app();
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": "Motion"})).unwrap();
    // A damaged set beside the old lock flag: loading rebuilds the set and stores it.
    app.session.prefs.edit(|prefs| {
        prefs.workspace_set = json!("damaged");
        prefs.workspace_locked = true;
    });
    let moved = restarted(&app);
    assert!(!lists(&moved, "motion"));
    assert!(!lists(&restarted(&moved), "motion"), "the stored list outlives the move");
}

#[test]
fn a_deletion_merged_from_another_instance_is_the_live_list_and_survives_the_next_switch() {
    use craft::settings::testing::MemoryFiles;
    use craft::settings::{Location, OpenOptions, SettingsStore};
    use photocraft_engine::prefs::SavedPrefs;

    // Whether the receiving instance is in the workspace the other one deletes.
    for in_use in [false, true] {
        let files = std::sync::Arc::new(MemoryFiles::new());
        let open = || {
            let options = OpenOptions::new(Location::Dir("/memory/photocraft".into())).files(files.clone());
            let services = Services { settings: Some(SettingsStore::<SavedPrefs>::open_with(options)), ..Default::default() };
            PhotocraftApp::new(photocraft_engine::Session::new(), services)
        };
        let mut first = open();
        let mut second = open();
        // The second instance changes Motion: its layout and its options bar's place.
        invoke(&mut second, "window.workspace.motion", json!({})).unwrap();
        panel_docking::show_panel(&mut second, "character", Some(true)).unwrap();
        invoke(&mut second, "window.optionsBar.float", json!({"x": 10, "y": 20})).unwrap();
        if !in_use {
            invoke(&mut second, "window.workspace.photography", json!({})).unwrap();
        }
        invoke(&mut first, "window.workspace.deleteWorkspace", json!({"name": "Motion"})).unwrap();
        prefs_ui::save_preferences(&mut first).unwrap();
        // The second instance has changes of its own, so the store merges the first one's save into them.
        assert!(lists(&second, "motion"));
        prefs_ui::save_preferences(&mut second).unwrap();
        assert!(deleted(&second, "motion"), "the store merged the deletion");
        assert_eq!(lists(&second, "motion"), in_use, "only the workspace in use stays listed");
        if in_use {
            assert!(panel_docking::is_shown(&second, "character"));
            invoke(&mut second, "window.workspace.motion", json!({})).expect("the current workspace can be chosen");
            // It is still in use after a restart, and leaving it then drops it too.
            let mut again = restarted(&second);
            assert!(lists(&again, "motion"));
            invoke(&mut again, "window.workspace.essentials", json!({})).unwrap();
            assert!(!lists(&again, "motion") && deleted(&again, "motion") && !keeps_layout(&again, "motion"));
        }
        // A switch writes the live list; it must not undo the deletion made in the first instance.
        invoke(&mut second, "window.workspace.essentials", json!({})).unwrap();
        prefs_ui::save_preferences(&mut second).unwrap();
        assert!(deleted(&second, "motion") && !keeps_layout(&second, "motion"), "in use: {in_use}");
        assert!(!lists(&second, "motion") && !lists(&restarted(&second), "motion"));
        assert!(invoke(&mut second, "window.workspace.motion", json!({})).is_err());
        // The first instance still has it deleted after it merges what the second one saved.
        invoke(&mut first, "window.workspace.painting", json!({})).unwrap();
        prefs_ui::save_preferences(&mut first).unwrap();
        assert!(deleted(&first, "motion") && !lists(&first, "motion"), "in use: {in_use}");
        // Restore Default Workspaces in the second instance brings it back as it was built.
        assert_eq!(invoke(&mut second, "workspace.restoreDefaults", json!({})), Ok(json!({"restored": ["motion"]})));
        invoke(&mut second, "window.workspace.motion", json!({})).unwrap();
        assert!(!panel_docking::is_shown(&second, "character") && !second.workspaces.options_place.floating, "in use: {in_use}");
    }
}

#[test]
fn two_instances_that_each_delete_a_workspace_keep_both_deletions() {
    use craft::settings::testing::MemoryFiles;
    use craft::settings::{Location, OpenOptions, SettingsStore};
    use photocraft_engine::prefs::SavedPrefs;

    let files = std::sync::Arc::new(MemoryFiles::new());
    let open = || {
        let options = OpenOptions::new(Location::Dir("/memory/photocraft".into())).files(files.clone());
        let services = Services { settings: Some(SettingsStore::<SavedPrefs>::open_with(options)), ..Default::default() };
        PhotocraftApp::new(photocraft_engine::Session::new(), services)
    };
    let (mut first, mut second) = (open(), open());
    for (app, name) in [(&mut first, "Motion"), (&mut second, "Painting")] {
        invoke(app, "window.workspace.deleteWorkspace", json!({"name": name})).unwrap();
        prefs_ui::save_preferences(app).unwrap();
    }
    for id in ["motion", "painting"] {
        assert!(!lists(&second, id) && !lists(&open(), id), "{id}");
    }
}

#[test]
fn a_merged_deletion_takes_only_that_layout_out_of_the_stored_set() {
    let mut app = app();
    invoke(&mut app, "window.workspace.motion", json!({})).unwrap();
    panel_docking::show_panel(&mut app, "character", Some(true)).unwrap();
    invoke(&mut app, "window.workspace.essentials", json!({})).unwrap();
    assert!(keeps_layout(&app, "motion"));
    // What the store merged from another instance: a workspace it saved, and the deletion.
    app.session.prefs.edit(|prefs| {
        prefs.workspace_set["saved"] = json!(["theirs"]);
        prefs.deleted_workspaces.insert("motion".into(), true);
    });
    super::adopt_deleted(&mut app);
    assert!(!keeps_layout(&app, "motion"));
    assert_eq!(app.session.prefs().workspace_set["saved"], json!(["theirs"]));
}

#[test]
fn a_yes_by_synthetic_input_is_judged_as_the_deletion() {
    let mut h = harness();
    delete_with_dialog(&mut h, "Motion");
    h.state_mut().services.automation_command =
        Some(Box::new(
            |command, _| {
                if command == "window.workspace.deleteWorkspace" { Err(photocraft_engine::EngineError::Other("denied".into())) } else { Ok(()) }
            },
        ));
    let ctx = h.ctx.clone();
    let question = alerts::prompt_tagged::<DeleteAsk>(h.state()).unwrap();
    h.state_mut().framework.dialogs.set_json_field(&ctx, question, "choice", json!("proceed")).unwrap();
    h.state_mut().automation_input = true;
    let _ = crate::dialogs::confirm(h.state_mut(), &ctx, question);
    h.state_mut().automation_input = false;
    assert!(lists(h.state(), "motion") && asked(&h), "refused, and asked again");
    assert!(h.state().ui.status.contains("denied"), "{}", h.state().ui.status);
}

#[test]
fn a_restore_while_the_deleted_workspace_is_in_use_keeps_its_floating_options_bar() {
    let mut app = app();
    invoke(&mut app, "window.workspace.motion", json!({})).unwrap();
    invoke(&mut app, "window.optionsBar.float", json!({"x": 10, "y": 20})).unwrap();
    // What a merged deletion of another instance leaves: the id in the list, the extras gone.
    app.session.prefs.edit(|prefs| {
        prefs.deleted_workspaces.insert("motion".into(), true);
        prefs.workspace_extras.remove("motion");
    });
    super::adopt_deleted(&mut app);
    // Also when a restart comes between the two.
    let mut app = restarted(&app);
    assert!(app.workspaces.options_place.floating);
    invoke(&mut app, "workspace.restoreDefaults", json!({})).unwrap();
    for id in ["essentials", "motion"] {
        invoke(&mut app, &format!("window.workspace.{id}"), json!({})).unwrap();
    }
    assert!(app.workspaces.options_place.floating);
}

/// Whether the preferences of `app` list `id` as deleted.
fn deleted(app: &PhotocraftApp, id: &str) -> bool {
    app.session.prefs().deleted_workspaces.contains_key(id)
}

/// Whether the preferences of `app` still hold a changed layout of workspace `id`, or anything kept for it.
fn keeps_layout(app: &PhotocraftApp, id: &str) -> bool {
    let prefs = app.session.prefs();
    let set = &prefs.workspace_set;
    !set["edited"][id].is_null() || !set["overrides"][id].is_null() || prefs.workspace_extras.contains_key(id)
}
