//! #13090: with a group active and its pixels targeted, the painting and retouching tools show the not-allowed cursor
//! over the canvas, through real egui input. The press that follows is refused with the tool's own alert.

use craft::behavior::{Cursor, CursorIcon};
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;
const BLOCKED: Option<Cursor> = Some(Cursor::System(CursorIcon::NotAllowed));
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
fn group() -> AppHarness {
    let mut h = harness(Tool::Brush);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("layer.groupLayers", json!({})).unwrap();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    target_mask(&mut h, false);
    let state = h.state().session.active().unwrap();
    assert!(state.doc.layer(state.active_layer.unwrap()).unwrap().is_group());
    h
}

fn target_mask(h: &mut AppHarness, mask: bool) {
    h.state_mut().run("channel.target", json!({"channel": if mask { "mask" } else { "composite" }})).unwrap();
    h.state_mut().ui.mask_target = mask;
    h.state_mut().sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(h.state()), json!(if mask { "mask" } else { "pixels" }));
}

fn cursor(h: &mut AppHarness, tool: Tool) -> Option<Cursor> {
    h.state_mut().ui.tool = tool;
    hover(h, 100.0, 150.0, Modifiers::NONE);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

/// The messages of the open alerts.
fn alerts(app: &PhotocraftApp) -> Vec<String> {
    app.framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_string)).collect()
}

#[test]
fn a_group_blocks_the_painting_tools_until_its_mask_is_targeted() {
    let mut plain = harness(Tool::Brush);
    let controls = CONTROLS.map(|tool| cursor(&mut plain, tool));
    let mut h = group();
    for tool in MASK_PAINT.into_iter().chain(OTHERS) {
        assert_eq!(cursor(&mut h, tool), BLOCKED, "{tool:?} over a group");
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::NotAllowed, "{tool:?}");
    }
    assert_eq!(CONTROLS.map(|tool| cursor(&mut h, tool)), controls, "the other tools keep their cursors");
    target_mask(&mut h, true);
    for tool in MASK_PAINT {
        let shown = cursor(&mut h, tool);
        assert!(shown.is_some() && shown != BLOCKED, "{tool:?} paints the group's mask");
    }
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
        let mut h = group();
        h.state_mut().run(command, params).unwrap();
        let state = h.state().session.active().unwrap();
        assert!(state.doc.layer(state.active_layer.unwrap()).unwrap().is_group(), "a group or artboard is active after {command}");
        for tool in [Tool::Brush, Tool::SpotHealing, Tool::PaintBucket] {
            assert_eq!(cursor(&mut h, tool), BLOCKED, "{tool:?} after {command}");
        }
    }
}

#[test]
fn the_pencil_the_eraser_and_remove_say_their_own_group_alert() {
    let pixels = |name: &str| format!("Could not use the {name} because the pixels in a group cannot be edited without merging the group.");
    for (tool, message) in [
        (Tool::Pencil, pixels("pencil")),
        (Tool::Eraser, pixels("eraser")),
        (Tool::Remove, "The target layer is unsupported. Create a new layer, select Sample all layers, and try again.".to_string()),
    ] {
        let mut h = group();
        assert_eq!(cursor(&mut h, tool), BLOCKED);
        let before = h.state().session.active().unwrap().history.past_len();
        let pos = screen(&h, 100.0, 150.0);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert_eq!(alerts(h.state()), [message], "{tool:?}");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), before, "{tool:?}: nothing painted");
    }
}
