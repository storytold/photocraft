//! #29131: New Workspace takes OK for any name, and a refused one opens an alert that says why.

use craft::behavior::dock::{WorkspaceChrome, WorkspaceKeeps};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::dock::HostedNewWorkspace;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::{delete, load, save, select, store};
use crate::dialogs::alerts::alerts;
use crate::{PhotocraftApp, Services, menus};

type H = Harness<'static, Box<PhotocraftApp>>;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), Services::default())
}

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params)
}

/// The app's dialog pass with New Workspace open.
fn new_workspace() -> H {
    let mut app = app();
    invoke(&mut app, "workspace.new", json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(900.0, 640.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    // The dialog opens on a free "Untitled-N" name, selected: Backspace leaves it empty.
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    assert_eq!(shown_name(&h), Some(json!("")), "the name is cleared");
    h
}

fn press_ok(h: &mut H) {
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
}

/// The name New Workspace shows, while it is open.
fn shown_name(h: &H) -> Option<Value> {
    h.state().framework.dialogs.get::<HostedNewWorkspace<String>>().and_then(|dialog| dialog.json_fields()).map(|fields| fields["name"].clone())
}

/// The open alert's message; its OK is pressed and it closes.
fn dismiss_alert(h: &mut H) -> String {
    let id: DialogId = *alerts(h.state()).first().expect("an alert is open");
    let open = h.state().framework.dialogs.open_dialogs();
    let fields = open.iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields.clone()).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    h.run_steps(6);
    assert!(alerts(h.state()).is_empty(), "OK closes the alert");
    fields["message"].as_str().unwrap().to_owned()
}

#[test]
fn ok_on_a_refused_name_says_why_and_returns_to_the_selected_name() {
    let mut h = new_workspace();
    press_ok(&mut h);
    let empty = dismiss_alert(&mut h);
    let mut reasons = vec![empty];
    // Each name is typed over the refused one without a click or Select All: it is focused and selected.
    for name in ["Painting", "Select and Mask"] {
        h.event(egui::Event::Text(name.into()));
        h.run_steps(2);
        press_ok(&mut h);
        let reason = dismiss_alert(&mut h);
        assert!(reason.contains(&format!("\"{name}\"")), "the alert shows the name as typed: {reason}");
        assert_eq!(shown_name(&h), Some(json!(name)), "the dialog stays open with the name");
        let command = invoke(&mut app(), "window.workspace.newWorkspace", json!({"name": name})).unwrap_err();
        assert_eq!(command, reason, "the command gives the alert's reason");
        assert!(h.state().workspaces.set.saved.is_empty(), "{name}: nothing is saved");
        reasons.push(reason);
    }
    assert_ne!(reasons[0], reasons[1], "an empty name has its own reason");
    h.event(egui::Event::Text("Mine".into()));
    h.run_steps(2);
    press_ok(&mut h);
    let saved: Vec<&str> = h.state().workspaces.set.saved.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(saved, ["Mine"]);
}

#[test]
fn the_dialog_does_not_offer_to_replace_an_older_save_under_a_reserved_name() {
    let mut app = app();
    let live = craft::behavior::dock::Workspace::clone(&app.ui.docking);
    app.workspaces.set.reserved.clear();
    app.workspaces.set.save("Select and Mask", live, WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    store(&mut app);
    load(&mut app);
    assert!(app.workspaces.set.reserved.is_empty(), "a loaded set has no reserved names yet");
    invoke(&mut app, "workspace.new", json!({})).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(900.0, 640.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    h.event(egui::Event::Text("Select and Mask".into()));
    h.run_steps(4);
    assert_eq!(shown_name(&h), Some(json!("Select and Mask")), "the name is typed");
    assert!(h.query_by_label_contains("OK replaces it").is_none(), "no hint offers to replace a name the app refuses");
}

#[test]
fn the_command_refuses_the_names_in_words_and_an_older_save_under_one_still_works() {
    let mut app = app();
    for name in ["", "  ", "painting", "select and mask"] {
        let error = invoke(&mut app, "window.workspace.newWorkspace", json!({"name": name})).unwrap_err();
        assert!(error.contains(' '), "{name:?} is refused in words: {error}");
        assert!(app.workspaces.set.saved.is_empty(), "{name:?}");
    }
    // A workspace an earlier version saved under the name loads, can be picked and deleted.
    let live = craft::behavior::dock::Workspace::clone(&app.ui.docking);
    app.workspaces.set.reserved.clear();
    let id = app.workspaces.set.save("Select and Mask", live, WorkspaceChrome::default(), WorkspaceKeeps::NONE).unwrap();
    store(&mut app);
    load(&mut app);
    select(&mut app, &id).unwrap();
    assert_eq!(app.workspaces.set.current, id);
    assert!(save(&mut app, "Select and Mask").is_err(), "it is not saved over");
    select(&mut app, "painting").unwrap();
    delete(&mut app, "Select and Mask").unwrap();
    assert!(app.workspaces.set.saved.is_empty());
}
