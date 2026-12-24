//! A saved workspace whose id is also a command id.

use super::*;

fn app() -> Box<PhotocraftApp> {
    PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())
}

/// Runs the command that Window › Workspace and the options bar switcher run for workspace `id`: no params.
fn choose(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    let entry = SwitcherPick::Workspace(id.to_owned()).command();
    crate::menus::invoke(app, &ctx, &entry, Value::Null).unwrap();
}

#[test]
fn a_saved_workspace_named_select_can_be_chosen_from_its_entry() {
    for name in ["Select", "SELECT", "Select!"] {
        let mut app = app();
        let id = save(&mut app, name).unwrap();
        assert_eq!(id, "select", "{name}");
        select(&mut app, "painting").unwrap();
        choose(&mut app, &id);
        assert_eq!(app.workspaces.set.current, id, "{name}");
    }
}

#[test]
fn the_entry_goes_by_id_when_another_workspace_has_the_name() {
    let mut app = app();
    save(&mut app, "Select!").unwrap();
    let other = save(&mut app, "select").unwrap();
    delete(&mut app, "Select!").unwrap();
    let id = save(&mut app, "Select!").unwrap();
    assert_eq!((id.as_str(), other.as_str()), ("select", "select-2"));

    select(&mut app, "painting").unwrap();
    choose(&mut app, &id);
    assert_eq!(app.workspaces.set.current, id);
    choose(&mut app, &other);
    assert_eq!(app.workspaces.set.current, other);
}

#[test]
fn the_select_command_still_takes_a_name() {
    let mut app = app();
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, "window.workspace.select", Value::Null).is_err(), "no workspace has the id");

    save(&mut app, "Select").unwrap();
    for (name, id) in [("Painting", "painting"), ("Select", "select")] {
        crate::menus::invoke(&mut app, &ctx, "window.workspace.select", json!({"name": name})).unwrap();
        assert_eq!(app.workspaces.set.current, id);
    }
}

#[test]
fn only_no_params_or_an_empty_object_choose_the_workspace_by_id() {
    let mut app = app();
    let ctx = app.ctx().clone();
    save(&mut app, "Select").unwrap();
    for params in [json!("x"), json!(3), json!([]), json!({"other": 1})] {
        select(&mut app, "painting").unwrap();
        assert!(crate::menus::invoke(&mut app, &ctx, "window.workspace.select", params.clone()).is_err(), "{params}");
        assert_eq!(app.workspaces.set.current, "painting", "{params}");
    }
    for params in [Value::Null, json!({})] {
        select(&mut app, "painting").unwrap();
        crate::menus::invoke(&mut app, &ctx, "window.workspace.select", params).unwrap();
        assert_eq!(app.workspaces.set.current, "select");
    }
}
