//! #29741: Edit > Transform > Again is greyed on the Background alone while there is no selection,
//! as the other entries are, and its shortcut then leaves the Background as it is.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

const AGAIN: &str = "edit.transform.again";

/// A pixel layer above the Background, moved once, so Again has a transform to repeat. Returns the
/// layer; the Background is active.
fn app() -> (Box<PhotocraftApp>, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    let layer = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    let background = background(&app);
    app.run("layer.select", json!({"layer": background})).unwrap();
    (app, layer)
}

fn background(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().doc.layers[0].id.0
}

fn enabled(app: &PhotocraftApp) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, AGAIN).expect("Again is in the menu").enabled
}

#[test]
fn again_is_greyed_on_the_background_until_there_is_a_selection() {
    let (mut app, layer) = app();
    assert!(!enabled(&app));
    app.run("select.rect", json!({"x": 20, "y": 10, "width": 10, "height": 10})).unwrap();
    assert!(enabled(&app), "with a selection");
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.select", json!({"layer": layer})).unwrap();
    assert!(enabled(&app), "on the pixel layer");
}

#[test]
fn the_shortcut_keeps_the_background() {
    let mut h = app_harness(app().0);
    let st = h.state().session.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    tap(&mut h, Key::T, Modifiers::COMMAND | Modifiers::SHIFT);
    let st = h.state().session.active().unwrap();
    assert!(st.doc == doc && st.history.past_len() == steps);
}

#[test]
fn another_layer_or_target_keeps_again() {
    for background_active in [false, true] {
        let (mut app, layer) = app();
        let background = background(&app);
        let (first, second) = if background_active { (layer, background) } else { (background, layer) };
        app.run("layer.select", json!({"layer": first})).unwrap();
        app.run("layer.select", json!({"layer": second, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().active_layer.unwrap().0, second);
        assert!(enabled(&app), "both layers selected, the Background active: {background_active}");
    }
    let (mut alpha, _) = app();
    alpha.run("channel.new", json!({})).unwrap();
    alpha.run("channel.target", json!({"channel": 0})).unwrap();
    assert!(enabled(&alpha), "an alpha channel");
    let (mut quick, _) = app();
    quick.run("select.editInQuickMaskMode", json!({})).unwrap();
    assert!(enabled(&quick), "Quick Mask");
}
