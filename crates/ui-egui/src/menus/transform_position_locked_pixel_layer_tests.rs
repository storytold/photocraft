//! #29740: Lock position on the active pixel layer greys Free Transform and the Transform submenu
//! while there is no selection, and the Free Transform shortcut then does nothing.

use egui::{Key, Modifiers};
use serde_json::json;

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

const TRANSFORMS: [&str; 6] =
    ["edit.freeTransform", "edit.transform.again", "edit.transform.scale", "edit.transform.warp", "edit.transform.rotate90Cw", "edit.transform.flipHorizontal"];
const WARPS: [&str; 2] = ["edit.puppetWarp", "edit.perspectiveWarp"];

/// Two pixel layers, the upper one active, painted, moved (so Again has a transform to repeat) and
/// locked in position.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    for _ in 0..2 {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    }
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    app
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

#[test]
fn lock_position_greys_the_items_until_there_is_a_selection() {
    let mut app = app();
    for id in TRANSFORMS {
        assert!(!enabled(&app, id), "{id}");
    }
    for id in WARPS {
        assert!(enabled(&app, id), "{id} was not measured and keeps its state");
    }
    app.run("select.rect", json!({"x": 20, "y": 10, "width": 10, "height": 10})).unwrap();
    for id in TRANSFORMS {
        assert!(enabled(&app, id), "{id} with a selection");
    }
}

#[test]
fn the_shortcut_opens_nothing_and_adds_no_step() {
    let mut h = app_harness(app());
    let st = h.state().session.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    tap(&mut h, Key::T, Modifiers::COMMAND);
    let app = h.state();
    assert!(app.ui.transform.is_none() && !app.dialog_open());
    let st = app.session.active().unwrap();
    assert!(st.doc == doc && st.history.past_len() == steps);
}

#[test]
fn other_locks_and_targets_keep_the_items() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, Setup); 5] = [
        ("Lock image pixels alone", |app| {
            app.run("layer.lockLayers", json!({"position": false, "pixels": true})).unwrap();
        }),
        ("an alpha channel", |app| {
            app.run("channel.new", json!({})).unwrap();
            app.run("channel.target", json!({"channel": 0})).unwrap();
        }),
        ("Quick Mask", |app| drop(app.run("select.editInQuickMaskMode", json!({})).unwrap())),
        ("the layer mask", |app| {
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.ui.mask_target = true;
        }),
        ("two layers", |app| {
            let below = app.session.active().unwrap().doc.layers[1].id.0;
            app.run("layer.select", json!({"layer": below, "mode": "add"})).unwrap();
        }),
    ];
    for (case, setup) in cases {
        let mut app = app();
        setup(&mut app);
        assert!(enabled(&app, "edit.freeTransform"), "{case}");
    }
}
