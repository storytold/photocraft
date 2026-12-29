//! #30522: Layer › Layer Style on a layer with Lock All of its own greys Paste, Clear, Create Layer, Global Light… and
//! Blending Options…. Copy Layer Style and Hide All Effects stay live.

use serde_json::{Value, json};

use crate::PhotocraftApp;

const GREYED: [&str; 5] = ["pasteLayerStyle", "clear", "createLayer", "globalLight", "blendingOptions"];
const LIVE: [&str; 2] = ["copyLayerStyle", "hideAllEffects"];

/// Two layers with a drop shadow, whose style is on the style clipboard; the upper one is active and has `locks`.
fn app(locks: &Value) -> (Box<PhotocraftApp>, [u64; 2]) {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
    let mut styled_layer = || {
        let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("paint.stroke", json!({"points": [[10, 10]], "size": 6})).unwrap();
        s.execute("layer.layerStyle.dropShadow", json!({})).unwrap();
        id
    };
    let ids = [styled_layer(), styled_layer()];
    s.execute("layer.layerStyle.copyLayerStyle", json!({})).unwrap();
    s.execute("layer.setProps", json!({"layer": ids[1], "locks": locks})).unwrap();
    (PhotocraftApp::new(s, crate::Services::default()), ids)
}

fn is_enabled(app: &PhotocraftApp, entry: &str) -> bool {
    crate::menus::is_enabled(app, &format!("layer.layerStyle.{entry}"))
}

#[test]
fn lock_all_greys_the_five_entries_and_keeps_copy_and_hide() {
    let (app, _) = app(&json!({"all": true}));
    for entry in GREYED {
        assert!(!is_enabled(&app, entry), "{entry}");
    }
    for entry in LIVE {
        assert!(is_enabled(&app, entry), "{entry}");
    }
}

#[test]
fn a_partial_lock_greys_none_of_them() {
    for locks in [json!({}), json!({"transparency": true}), json!({"pixels": true}), json!({"position": true})] {
        let (app, _) = app(&locks);
        for entry in GREYED.iter().chain(&LIVE) {
            assert!(is_enabled(&app, entry), "{entry} with {locks}");
        }
    }
}

#[test]
fn a_locked_layer_selected_with_an_open_one_keeps_paste_and_clear() {
    let (mut app, [open, _]) = app(&json!({"all": true}));
    app.session.execute("layer.select", json!({"layer": open, "mode": "add"})).unwrap();
    for entry in ["pasteLayerStyle", "clear"] {
        assert!(is_enabled(&app, entry), "{entry}");
    }
}

/// Only the menu greys these two: a script, and the panel's own ways to open the dialog, keep the state they had.
#[test]
fn blending_options_and_global_light_still_run_from_a_script() {
    let (mut app, _) = app(&json!({"all": true}));
    for (entry, params) in [("blendingOptions", json!({"opacity": 50})), ("globalLight", json!({"angle": 30}))] {
        let id = format!("layer.layerStyle.{entry}");
        assert!(crate::menus::can_run(&app, &id), "{entry}");
        app.session.execute(&id, params).unwrap();
    }
}
