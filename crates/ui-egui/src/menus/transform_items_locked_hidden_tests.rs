//! #29665: Lock all on a pixel layer greys Free Transform, the Transform submenu, Puppet Warp and
//! Content-Aware Scale, also without a selection, and a hidden one greys Content-Aware Scale.

use egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::shortcut_dispatch::tests::{app_harness, tap};
use crate::{PhotocraftApp, Services};

const TRANSFORMS: [&str; 6] =
    ["edit.freeTransform", "edit.transform.again", "edit.transform.scale", "edit.transform.warp", "edit.transform.rotate90Cw", "edit.transform.flipHorizontal"];
const PUPPET: &str = "edit.puppetWarp";
const SCALE: &str = "edit.contentAwareScale";

/// A pixel layer with a red square that has been moved, so Again has a transform to repeat.
fn app(selection: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("edit.transform", json!({"matrix": [1, 0, 0, 1, 10, 0]})).unwrap();
    if selection {
        app.run("select.rect", json!({"x": 20, "y": 10, "width": 10, "height": 10})).unwrap();
    }
    app
}

fn lock(app: &mut PhotocraftApp, locks: Value) {
    app.run("layer.lockLayers", locks).unwrap();
}

fn enabled(app: &PhotocraftApp, id: &str) -> bool {
    let rows = crate::menus::menu_rows(app);
    crate::menus::items::row(&rows, id).unwrap_or_else(|| panic!("{id} is in the menu")).enabled
}

#[test]
fn lock_all_greys_the_items_and_opens_nothing() {
    for selection in [false, true] {
        let mut app = app(selection);
        for id in TRANSFORMS.into_iter().chain([PUPPET, SCALE]) {
            assert!(enabled(&app, id), "{id} on an unlocked layer, selection: {selection}");
        }
        lock(&mut app, json!({"all": true}));
        for id in TRANSFORMS.into_iter().chain([PUPPET, SCALE]) {
            assert!(!enabled(&app, id), "{id} with Lock all, selection: {selection}");
        }
        let mut h = app_harness(app);
        let st = h.state().session.active().unwrap();
        let (doc, steps) = (st.doc.clone(), st.history.past_len());
        tap(&mut h, Key::T, Modifiers::COMMAND);
        let ctx = h.ctx.clone();
        for id in [PUPPET, SCALE] {
            assert!(crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).is_err(), "{id} is refused");
        }
        let app = h.state();
        assert!(app.ui.transform.is_none() && app.distort.puppet.is_none() && !app.dialog_open(), "nothing opened");
        let st = app.session.active().unwrap();
        assert!(st.doc == doc && st.history.past_len() == steps);
    }
}

#[test]
fn a_hidden_layer_greys_content_aware_scale_until_it_is_shown() {
    let mut app = app(true);
    app.run("layer.hideLayers", json!({})).unwrap();
    assert!(!enabled(&app, SCALE));
    let ctx = app.ctx().clone();
    assert!(crate::menus::invoke(&mut app, &ctx, SCALE, json!({})).is_err());
    assert!(!app.dialog_open() && app.ui.transform.is_none());
    app.run("layer.showLayers", json!({})).unwrap();
    assert!(enabled(&app, SCALE));
}

#[test]
fn lock_image_pixels_a_locked_group_and_other_targets_keep_the_items() {
    type Setup = fn(&mut PhotocraftApp);
    let cases: [(&str, Setup); 4] = [
        ("Lock image pixels", |app| lock(app, json!({"pixels": true}))),
        ("a locked group", |app| {
            let layer = app.session.active().unwrap().active_layer.unwrap();
            let group = app.run("layer.groupLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
            app.run("layer.setProps", json!({"layer": group, "locks": {"all": true}})).unwrap();
            app.run("layer.select", json!({"layer": layer.0})).unwrap();
        }),
        ("an alpha channel", |app| {
            lock(app, json!({"all": true}));
            app.run("channel.new", json!({})).unwrap();
            app.run("channel.target", json!({"channel": 0})).unwrap();
        }),
        ("Quick Mask", |app| {
            lock(app, json!({"all": true}));
            app.run("select.editInQuickMaskMode", json!({})).unwrap();
        }),
    ];
    for (case, setup) in cases {
        let mut app = app(false);
        setup(&mut app);
        assert!(enabled(&app, "edit.freeTransform"), "{case}");
    }
}
