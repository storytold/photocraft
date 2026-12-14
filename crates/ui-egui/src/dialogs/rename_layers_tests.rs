//! #11828: Layer › Rename Layer with several layers selected opens Rename Layers, which names every selected layer
//! and, with Number Layers on, counts them top to bottom. One selected layer keeps the in-place rename.

use craft::ui::dialog::DialogId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{set, top};

/// A document with a Background and layers "A", "B", "C" (bottom to top).
fn app() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    for name in ["A", "B", "C"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    PhotocraftApp::new(s, crate::Services::default())
}

/// The layer names bottom to top.
fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
}

fn rename(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "layer.renameLayer", json!({})).unwrap();
    crate::dialogs::testing::show(app);
}

fn ok(app: &mut PhotocraftApp, dialog: DialogId) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, dialog).unwrap();
    for _ in 0..2 {
        crate::dialogs::testing::show(app);
    }
}

fn select(app: &mut PhotocraftApp, names: &[&str]) {
    let ids: Vec<u64> =
        app.session.active().unwrap().doc.walk().into_iter().filter(|(_, _, l)| names.contains(&l.name.as_str())).map(|(_, _, l)| l.id.0).collect();
    for (i, id) in ids.into_iter().enumerate() {
        app.run("layer.select", json!({"layer": id, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

#[test]
fn several_selected_layers_are_numbered_top_to_bottom() {
    let mut app = app();
    select(&mut app, &["A", "B", "C"]);
    rename(&mut app);
    assert_eq!(app.framework.dialogs.open_dialogs().len(), 1, "Rename Layers opened");
    let dialog = top(&app);
    set(&mut app, dialog, "name", json!("Frame")).unwrap();
    set(&mut app, dialog, "number", json!(true)).unwrap();
    let before = app.session.active().unwrap().history.past_len();
    ok(&mut app, dialog);
    assert_eq!(names(&app)[1..], ["Frame 003", "Frame 002", "Frame 001"].map(String::from), "the top layer is first");
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "one history state");
    assert!(app.framework.dialogs.open_dialogs().is_empty());
}

#[test]
fn without_numbers_each_selected_layer_takes_the_name_and_others_keep_theirs() {
    let mut app = app();
    select(&mut app, &["A", "C"]);
    rename(&mut app);
    let dialog = top(&app);
    set(&mut app, dialog, "name", json!("Same")).unwrap();
    ok(&mut app, dialog);
    assert_eq!(names(&app)[1..], ["Same", "B", "Same"].map(String::from));
}

#[test]
fn one_selected_layer_renames_in_place() {
    let mut app = app();
    select(&mut app, &["B"]);
    rename(&mut app);
    assert!(app.framework.dialogs.open_dialogs().is_empty(), "no dialog");
    assert!(app.layers_rename.is_some(), "the Layers panel row starts renaming");
}

#[test]
fn a_selected_group_is_numbered_before_its_selected_layers() {
    let mut app = app();
    select(&mut app, &["A", "B"]);
    app.run("layer.groupLayers", json!({})).unwrap();
    let group = app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.children().is_some()).unwrap().2.name.clone();
    select(&mut app, &[group.as_str(), "B"]);
    rename(&mut app);
    let dialog = top(&app);
    set(&mut app, dialog, "name", json!("Frame")).unwrap();
    set(&mut app, dialog, "number", json!(true)).unwrap();
    ok(&mut app, dialog);
    let walk = app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| (l.children().is_some(), l.name.clone())).collect::<Vec<_>>();
    assert!(walk.contains(&(true, "Frame 001".into())), "the group, listed above its layers, counts first: {walk:?}");
    assert!(walk.contains(&(false, "Frame 002".into())), "{walk:?}");
}
