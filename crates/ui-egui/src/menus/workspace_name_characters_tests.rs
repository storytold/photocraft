//! #29159: New Workspace refuses `&`, `/`, `:`, `\` and `.` and keeps the spaces of a name; a workspace saved under such a
//! name before still works.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::{Value, json};

use super::load;
use crate::{PhotocraftApp, Services, menus};

fn invoke(app: &mut PhotocraftApp, id: &str, params: Value) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, id, params)
}

fn saved(app: &PhotocraftApp) -> Vec<&str> {
    app.workspaces.set.saved.iter().map(|w| w.name.as_str()).collect()
}

#[test]
fn the_command_says_which_characters_it_refuses_and_keeps_spaces() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let mut refusal = |name: &str| invoke(&mut app, "window.workspace.newWorkspace", json!({"name": name})).unwrap_err();
    let (special, period) = (refusal("a&b"), refusal("Painting."));
    assert!(special.contains("& / : \\") && period.contains("period"), "{special} {period}");
    assert_eq!(refusal("a.b/c"), special, "one message, for the first rule");
    assert!(saved(&app).is_empty());

    for name in ["Mine", " Mine ", "a*?\"<>|"] {
        invoke(&mut app, "window.workspace.newWorkspace", json!({"name": name})).unwrap();
    }
    assert_eq!(saved(&app), ["Mine", " Mine ", "a*?\"<>|"]);
    let spaced = app.workspaces.set.saved[1].id.clone();
    invoke(&mut app, "window.workspace.select", json!({"name": " Mine "})).unwrap();
    assert_eq!(app.workspaces.set.current, spaced);
    invoke(&mut app, "window.workspace.select", json!({"name": "Mine"})).unwrap();
    invoke(&mut app, "window.workspace.deleteWorkspace", json!({"name": " Mine \n"})).unwrap();
    assert_eq!(saved(&app), ["Mine", "a*?\"<>|"], "the one with the spaces is deleted; a line break at the end is not part of a name");
}

#[test]
fn a_workspace_saved_under_a_refused_name_loads_shows_its_full_name_and_can_be_deleted() {
    let mut h: Harness<'static, Box<PhotocraftApp>> = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        // The options bar shows the switcher while a document is open.
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app
    });
    // The earliest format of saved workspaces, which `load` moves into the set.
    h.state_mut().session.prefs.edit(|p| {
        p.workspaces.insert("a&b.c".into(), json!({}));
    });
    load(h.state_mut());
    // The second load reads the set the first one stored, as every later start does.
    load(h.state_mut());
    assert_eq!(saved(h.state()), ["a&b.c"]);
    let id = h.state().workspaces.set.saved[0].id.clone();
    invoke(h.state_mut(), &format!("window.workspace.{id}"), json!({})).unwrap();
    assert_eq!(h.state().workspaces.set.current, id);

    h.run_steps(8);
    h.get_by_role_and_label(Role::Button, "Choose a Workspace").click();
    h.run_steps(6);
    let rows: Vec<String> = [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .iter()
        .flat_map(|role| h.query_all_by_role(*role))
        .filter_map(|row| row.accesskit_node().label())
        .collect();
    for shown in ["a&b.c", "Reset a&b.c"] {
        assert!(rows.iter().any(|row| row == shown), "{shown}: {rows:?}");
    }

    invoke(h.state_mut(), "window.workspace.essentials", json!({})).unwrap();
    invoke(h.state_mut(), "window.workspace.deleteWorkspace", json!({"name": "a&b.c"})).unwrap();
    assert!(saved(h.state()).is_empty());
}
