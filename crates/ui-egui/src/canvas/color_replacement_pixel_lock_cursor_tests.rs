//! #17788: the Color Replacement tool is refused, so the canvas shows the not-allowed cursor, on a layer with Lock Image
//! Pixels, inside a group with Lock All or Lock Image Pixels or an artboard with Lock All, on that
//! locked group or artboard itself, and on a hidden Lock All layer. Lock Transparent Pixels, Lock
//! Position, the artboard lock and the Background layer keep the tip.

use serde_json::{Value, json};

use super::tests::{blocked, pixel_layer, small_app};
use crate::PhotocraftApp;
use crate::state::Tool;

fn run(app: &mut PhotocraftApp, id: &str, params: Value) -> Value {
    app.run(id, params).unwrap()
}

fn assert_blocked(app: &mut PhotocraftApp, what: &str) {
    assert!(blocked(app, Tool::ColorReplacement), "{what}");
}

fn assert_tip(app: &mut PhotocraftApp, what: &str) {
    assert!(!blocked(app, Tool::ColorReplacement), "{what}");
}

fn active_layer(app: &PhotocraftApp) -> Option<u64> {
    app.session.active().and_then(|state| state.active_layer).map(|id| id.0)
}

#[test]
fn lock_image_pixels_alone_or_combined_and_back() {
    let mut app = pixel_layer();
    assert_tip(&mut app, "unlocked");
    for locks in [json!({"pixels": true}), json!({"pixels": true, "position": true}), json!({"transparency": true, "pixels": true})] {
        run(&mut app, "layer.lockLayers", locks.clone());
        assert_blocked(&mut app, &format!("{locks}"));
        run(&mut app, "layer.lockLayers", json!({"transparency": false, "pixels": false, "position": false}));
        assert_tip(&mut app, &format!("unlocked after {locks}"));
    }
}

#[test]
fn a_locked_group_around_the_layer_and_the_group_itself() {
    for lock in ["all", "pixels"] {
        let mut app = pixel_layer();
        let layer = active_layer(&app).unwrap();
        let group = run(&mut app, "layer.new.groupFromLayers", json!({"layer": layer}))["layer"].as_u64();
        assert_eq!(active_layer(&app), group, "the new group is active");
        run(&mut app, "layer.lockLayers", json!({ (lock): true }));
        assert_blocked(&mut app, &format!("the group with Lock {lock} itself"));
        run(&mut app, "layer.select", json!({"layer": layer}));
        assert_blocked(&mut app, &format!("a layer in a group with Lock {lock}"));
    }
}

#[test]
fn an_artboard_with_lock_all_and_with_only_its_artboard_lock() {
    let mut app = pixel_layer();
    let layer = active_layer(&app).unwrap();
    let board = run(&mut app, "layer.new.artboardFromLayers", json!({"name": "Board", "background": "transparent"}))["layer"].as_u64();
    let board = board.or_else(|| active_layer(&app)).expect("the artboard's id");
    run(&mut app, "layer.select", json!({"layer": board}));
    run(&mut app, "layer.lockLayers", json!({"artboard": true}));
    run(&mut app, "layer.select", json!({"layer": layer}));
    assert_tip(&mut app, "the artboard lock on the board keeps the tip");

    run(&mut app, "layer.select", json!({"layer": board}));
    run(&mut app, "layer.lockLayers", json!({"artboard": false, "all": true}));
    assert_blocked(&mut app, "the artboard with Lock All itself");
    run(&mut app, "layer.select", json!({"layer": layer}));
    assert_blocked(&mut app, "a layer on an artboard with Lock All");
}

#[test]
fn a_hidden_lock_all_layer() {
    let mut app = pixel_layer();
    run(&mut app, "layer.setProps", json!({"visible": false}));
    assert_tip(&mut app, "hidden, unlocked");
    run(&mut app, "layer.lockLayers", json!({"all": true}));
    assert_blocked(&mut app, "hidden Lock All layer");
    run(&mut app, "layer.lockLayers", json!({"all": false}));
    assert_tip(&mut app, "hidden, unlocked again");
}

#[test]
fn partial_locks_and_the_background_keep_the_tip() {
    let mut app = pixel_layer();
    for lock in ["transparency", "position", "artboard"] {
        run(&mut app, "layer.lockLayers", json!({ (lock): true }));
        assert_tip(&mut app, &format!("Lock {lock}"));
        run(&mut app, "layer.lockLayers", json!({ (lock): false }));
    }

    let mut app = small_app();
    assert!(app.session.active().unwrap().doc.background().is_some(), "the new document has a Background layer");
    assert_tip(&mut app, "Background layer");
}

#[test]
fn tools_not_measured_with_lock_image_pixels_keep_their_cursors() {
    let mut app = pixel_layer();
    run(&mut app, "layer.lockLayers", json!({"pixels": true}));
    for tool in [Tool::Eraser, Tool::MixerBrush, Tool::BackgroundEraser] {
        assert!(!blocked(&mut app, tool), "{tool:?}");
    }
}
