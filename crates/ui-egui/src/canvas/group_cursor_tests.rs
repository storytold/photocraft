//! #13090: with a group active and its pixels targeted, the painting and retouching tools are refused, so the canvas
//! shows the not-allowed cursor. The press that follows is refused with the tool's own alert.

use craft::behavior::{Cursor, CursorIcon};
use egui::Modifiers;
use serde_json::json;

use super::tests::{blocked, small_app};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// Tools that keep a painting cursor on a group's targeted mask.
const MASK_PAINT: [Tool; 10] =
    [Tool::Brush, Tool::Pencil, Tool::Eraser, Tool::PaintBucket, Tool::CloneStamp, Tool::Blur, Tool::Dodge, Tool::Smudge, Tool::SpotHealing, Tool::MixerBrush];
const OTHERS: [Tool; 12] = [
    Tool::HistoryBrush,
    Tool::ArtHistoryBrush,
    Tool::PatternStamp,
    Tool::Healing,
    Tool::Remove,
    Tool::RedEye,
    Tool::Sharpen,
    Tool::Burn,
    Tool::Sponge,
    Tool::BackgroundEraser,
    Tool::MagicEraser,
    Tool::ColorReplacement,
];
const CONTROLS: [Tool; 5] = [Tool::AdjustmentBrush, Tool::Gradient, Tool::Move, Tool::RectMarquee, Tool::Eyedropper];

/// A pixel layer inside a group with a mask; the group is active and its pixels are targeted.
fn group() -> Box<PhotocraftApp> {
    let mut app = small_app();
    make_group(&mut app);
    app
}

fn make_group(app: &mut PhotocraftApp) {
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.groupLayers", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    target_mask(app, false);
    assert_group(app, "layer.groupLayers");
}

fn assert_group(app: &PhotocraftApp, command: &str) {
    let state = app.session.active().unwrap();
    assert!(state.doc.layer(state.active_layer.unwrap()).unwrap().is_group(), "a group or artboard is active after {command}");
}

fn target_mask(app: &mut PhotocraftApp, mask: bool) {
    app.run("channel.target", json!({"channel": if mask { "mask" } else { "composite" }})).unwrap();
    app.ui.mask_target = mask;
    app.sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(app), json!(if mask { "mask" } else { "pixels" }));
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

#[test]
fn a_group_blocks_the_painting_tools_until_its_mask_is_targeted() {
    let mut app = group();
    for tool in MASK_PAINT.into_iter().chain(OTHERS) {
        assert!(blocked(&mut app, tool), "{tool:?} over a group");
    }
    for tool in CONTROLS {
        assert!(!blocked(&mut app, tool), "{tool:?} over a group");
    }
    target_mask(&mut app, true);
    for tool in MASK_PAINT {
        assert!(!blocked(&mut app, tool), "{tool:?} paints the group's mask");
    }
}

/// The Red Eye tool is no brush: it asks the rule for its own cursor.
#[test]
fn the_red_eye_tool_shows_the_not_allowed_cursor_over_a_group() {
    let mut h = harness(Tool::RedEye);
    make_group(h.state_mut());
    hover(&mut h, 100.0, 150.0, Modifiers::NONE);
    let cursor = h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone());
    assert_eq!(cursor, Some(Cursor::System(CursorIcon::NotAllowed)));
}

#[test]
fn a_hidden_or_locked_group_and_an_artboard_block_in_other_modes_too() {
    for (command, params) in [
        ("layer.setProps", json!({"visible": false})),
        ("layer.lockLayers", json!({"all": true})),
        ("image.mode.bits16", json!({})),
        ("image.mode.cmyk", json!({})),
        ("layer.new.artboardFromLayers", json!({"name": "Board"})),
    ] {
        let mut app = group();
        app.run(command, params).unwrap();
        assert_group(&app, command);
        for tool in [Tool::Brush, Tool::SpotHealing, Tool::PaintBucket] {
            assert!(blocked(&mut app, tool), "{tool:?} after {command}");
        }
    }
}

/// The other tools' alerts are in `paint_tool`'s `painting_a_group_is_refused_at_the_press_with_a_message`.
#[test]
fn the_remove_tool_says_its_own_group_alert() {
    let mut app = group();
    app.ui.tool = Tool::Remove;
    let before = app.session.active().unwrap().history.past_len();
    testing::click(&mut app, [30.0, 20.0], Modifiers::NONE);
    assert_eq!(alerts(&app), ["The target layer is unsupported. Create a new layer, select Sample all layers, and try again."]);
    assert_eq!(app.session.active().unwrap().history.past_len(), before, "nothing painted");
}
