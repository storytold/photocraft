use std::collections::BTreeMap;

use photocraft_engine::Session;
use serde_json::json;

use crate::{PhotocraftApp, Services, menus};

fn keys(entries: &[(&str, &str)]) -> BTreeMap<String, Vec<String>> {
    entries.iter().map(|(id, key)| ((*id).to_owned(), vec![(*key).to_owned()])).collect()
}

fn save_workspace(app: &mut PhotocraftApp, keyboard_shortcuts: bool) -> String {
    let ctx = app.ctx().clone();
    menus::invoke(app, &ctx, "workspace.new", json!({"name": "Retouch", "keyboardShortcuts": keyboard_shortcuts})).unwrap();
    app.workspaces.set.current.clone()
}

fn set_further_keys(app: &mut PhotocraftApp, further: &BTreeMap<String, Vec<String>>) {
    app.session.prefs.edit(|p| p.alternate_shortcuts = further.clone());
}

#[test]
fn choosing_or_resetting_a_workspace_restores_the_further_keys() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    let saved = keys(&[("edit.paste", "F8")]);
    set_further_keys(&mut app, &saved);
    let id = save_workspace(&mut app, true);

    // `edit.copy` had its default further keys when the workspace was saved.
    let changed = keys(&[("edit.paste", "F6"), ("edit.copy", "F7")]);
    menus::workspace_ui::select(&mut app, "painting").unwrap();
    set_further_keys(&mut app, &changed);
    menus::workspace_ui::select(&mut app, &id).unwrap();
    assert_eq!(app.session.prefs().alternate_shortcuts, saved, "chosen");

    set_further_keys(&mut app, &changed);
    let ctx = app.ctx().clone();
    menus::invoke(&mut app, &ctx, "workspace.reset", json!({})).unwrap();
    assert_eq!(app.session.prefs().alternate_shortcuts, saved, "reset");
}

#[test]
fn a_workspace_without_further_keys_leaves_them_alone() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    let live = keys(&[("edit.paste", "F6")]);

    let unticked = save_workspace(&mut app, false);
    set_further_keys(&mut app, &live);
    menus::workspace_ui::select(&mut app, &unticked).unwrap();
    assert_eq!(app.session.prefs().alternate_shortcuts, live, "saved without the tick");

    // A workspace saved before the further keys were captured has only the main ones.
    let older = save_workspace(&mut app, true);
    app.session.prefs.edit(|p| {
        if let Some(extras) = p.workspace_extras.get_mut(&older).and_then(|extras| extras.as_object_mut()) {
            extras.remove("alternateShortcuts");
        }
    });
    let changed = keys(&[("edit.paste", "F7")]);
    set_further_keys(&mut app, &changed);
    menus::workspace_ui::select(&mut app, &older).unwrap();
    assert_eq!(app.session.prefs().alternate_shortcuts, changed, "saved by an earlier version");
}
