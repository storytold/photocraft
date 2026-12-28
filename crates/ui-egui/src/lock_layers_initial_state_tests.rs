//! #30761: the Lock Layers dialog opens showing the locks of the topmost selected layer, not always "All", so a plain
//! OK keeps what the layer had.

use serde_json::json;

use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, top};

const KEYS: [&str; 5] = ["transparency", "pixels", "position", "artboard", "all"];

/// A document with a Background and layers "A", "B", "C" (bottom to top); "C" is selected.
fn app() -> Box<PhotocraftApp> {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    for name in ["A", "B", "C"] {
        s.execute("layer.new.layer", json!({"name": name})).unwrap();
    }
    PhotocraftApp::new(s, crate::Services::default())
}

fn id_of(app: &PhotocraftApp, name: &str) -> u64 {
    app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).map(|(_, _, l)| l.id.0).unwrap()
}

/// Selects the named layers in this order (the last one is active).
fn select(app: &mut PhotocraftApp, names: &[&str]) {
    for (i, name) in names.iter().enumerate() {
        let layer = id_of(app, name);
        app.run("layer.select", json!({"layer": layer, "mode": if i == 0 { "replace" } else { "add" }})).unwrap();
    }
}

fn lock(app: &mut PhotocraftApp, name: &str, locks: serde_json::Value) {
    let layer = id_of(app, name);
    app.run("layer.setProps", json!({"layer": layer, "locks": locks})).unwrap();
}

/// Opens Lock Layers… and reads the five boxes the dialog shows.
fn opened(app: &mut PhotocraftApp) -> [bool; 5] {
    crate::layers_panel_ui::open_lock_layers(app);
    crate::dialogs::testing::show(app);
    let dialog = top(app);
    KEYS.map(|k| fields(app, dialog).bool(k).unwrap_or(false))
}

#[test]
fn an_unlocked_layer_opens_with_every_box_off() {
    let mut app = app();
    assert_eq!(opened(&mut app), [false; 5]);
}

#[test]
fn a_layer_with_transparency_and_position_opens_with_those_two_ticked() {
    let mut app = app();
    lock(&mut app, "C", json!({"transparency": true, "position": true}));
    assert_eq!(opened(&mut app), [true, false, true, false, false]);
}

#[test]
fn several_layers_show_the_topmost_selected_one_whichever_is_active_and_selected_first() {
    let mut app = app();
    lock(&mut app, "A", json!({"transparency": true}));
    for order in [["A", "C"], ["C", "A"]] {
        select(&mut app, &order);
        assert_eq!(opened(&mut app), [false; 5], "{order:?}: C, the topmost, has no lock");
        let dialog = top(&app);
        crate::dialogs::testing::cancel(&mut app, dialog).unwrap();
    }
    lock(&mut app, "C", json!({"position": true}));
    select(&mut app, &["C", "A"]);
    assert_eq!(opened(&mut app), [false, false, true, false, false]);
}

#[test]
fn ok_keeps_the_locks_the_layer_had() {
    let mut app = app();
    lock(&mut app, "C", json!({"transparency": true, "position": true}));
    crate::layers_panel_ui::open_lock_layers(&mut app);
    crate::dialogs::testing::show(&mut app);
    let dialog = top(&app);
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    let l = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(id_of(&app, "C"))).unwrap().locks;
    assert!(l.transparency && l.position && !l.all, "{l:?}");
}
