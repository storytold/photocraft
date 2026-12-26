//! #19628: the History Brush is refused where its selected source lacks the target, so the canvas shows the not-allowed
//! cursor there.

use serde_json::{Value, json};

use super::tests::{blocked, small_app};
use crate::PhotocraftApp;
use crate::state::Tool;

fn run(app: &mut PhotocraftApp, id: &str, params: Value) -> Value {
    app.run(id, params).unwrap()
}

fn source_here(app: &mut PhotocraftApp) -> u64 {
    let result = run(app, "history.newSnapshot", json!({}));
    let id = result["snapshot"].as_u64().unwrap();
    run(app, "history.setSource", json!({"snapshot": id}));
    id
}

fn assert_blocked(app: &mut PhotocraftApp, target: &str) {
    assert!(blocked(app, Tool::HistoryBrush), "{target}");
}

fn assert_tip(app: &mut PhotocraftApp, target: &str) {
    assert!(!blocked(app, Tool::HistoryBrush), "{target}");
}

#[test]
fn history_brush_mask_cursor_follows_the_selected_source() {
    for make_layer in ["layer.new.layer", "layer.newAdjustmentLayer.levels", "layer.newFillLayer.solidColor"] {
        let mut app = small_app();
        let params = if make_layer == "layer.newFillLayer.solidColor" { json!({"color": "#336699"}) } else { json!({}) };
        run(&mut app, make_layer, params);
        let before_mask = if make_layer == "layer.new.layer" {
            assert_tip(&mut app, "pixels of a layer absent from the opening source");
            run(&mut app, "edit.fill", json!({"color": "#ff0000"}));
            let snapshot = run(&mut app, "history.newSnapshot", json!({}))["snapshot"].as_u64().unwrap();
            run(&mut app, "layer.layerMask.revealAll", json!({}));
            Some(snapshot)
        } else {
            None
        };
        run(&mut app, "channel.target", json!({"channel": "mask"}));
        assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
        assert_blocked(&mut app, make_layer);
        if let Some(snapshot) = before_mask {
            run(&mut app, "history.setSource", json!({"snapshot": snapshot}));
            assert_blocked(&mut app, "the pixel layer exists in the source, but its mask does not");
        }
        source_here(&mut app);
        assert_tip(&mut app, make_layer);
    }
}

#[test]
fn history_brush_alpha_cursor_follows_the_source_slot() {
    let mut app = small_app();
    run(&mut app, "channel.new", json!({"name": "First", "fill": "white"}));
    run(&mut app, "channel.target", json!({"channel": {"alpha": 0}}));
    assert_eq!(crate::canvas::paint_target(&app), json!({"channel": 0}));
    assert_blocked(&mut app, "no alpha in the opening source");
    source_here(&mut app);
    assert_tip(&mut app, "source with the selected alpha");

    run(&mut app, "channel.new", json!({"name": "Later", "fill": "black"}));
    run(&mut app, "channel.move", json!({"channel": "Later", "to": 0}));
    run(&mut app, "channel.target", json!({"channel": {"alpha": 0}}));
    assert_tip(&mut app, "the reordered first slot still exists in the source");
    run(&mut app, "channel.target", json!({"channel": {"alpha": 1}}));
    assert_blocked(&mut app, "the second slot does not exist in the source, even when its channel name does");
}

#[test]
fn history_brush_quick_mask_cursor_follows_the_enter_quick_mask_source() {
    let mut app = small_app();
    run(&mut app, "select.editInQuickMaskMode", json!({"on": true}));
    assert_eq!(crate::canvas::paint_target(&app), json!("quickMask"));
    assert_blocked(&mut app, "opening source predates Quick Mask");
    let row = app.session.active().unwrap().history.past_len();
    run(&mut app, "history.setSource", json!({"state": row}));
    assert_tip(&mut app, "the Enter Quick Mask state has Quick Mask");
}

#[test]
fn other_history_brush_modes_group_masks_and_other_tools_keep_the_tip() {
    let mut app = small_app();
    run(&mut app, "layer.new.group", json!({}));
    run(&mut app, "layer.layerMask.revealAll", json!({}));
    run(&mut app, "channel.target", json!({"channel": "mask"}));
    assert_tip(&mut app, "a group mask");

    run(&mut app, "select.editInQuickMaskMode", json!({"on": true}));
    assert!(!blocked(&mut app, Tool::Brush), "the Brush tool on Quick Mask");

    for mode in ["cmyk", "lab", "indexedColor", "bits16", "bits32"] {
        let mut app = small_app();
        run(&mut app, &format!("image.mode.{mode}"), json!({}));
        source_here(&mut app);
        run(&mut app, "select.editInQuickMaskMode", json!({"on": true}));
        assert_tip(&mut app, mode);
    }
}
