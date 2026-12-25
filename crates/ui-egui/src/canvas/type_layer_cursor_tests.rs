//! #28274: with a type layer active and its content targeted, the painting tools show the not-allowed cursor over the
//! canvas, through real egui input. The press that follows still asks to rasterize the layer.

use craft::behavior::{Cursor, CursorIcon};
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::{alerts, rasterize_prompt::Rasterize};
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;
const BLOCKED: Option<Cursor> = Some(Cursor::System(CursorIcon::NotAllowed));
/// Tools that paint a layer mask in every document.
const MASK_PAINT: [Tool; 12] = [
    Tool::Brush,
    Tool::Pencil,
    Tool::Eraser,
    Tool::PaintBucket,
    Tool::CloneStamp,
    Tool::PatternStamp,
    Tool::Healing,
    Tool::SpotHealing,
    Tool::MixerBrush,
    Tool::Blur,
    Tool::Smudge,
    Tool::Dodge,
];
const OTHERS: [Tool; 5] = [Tool::Remove, Tool::HistoryBrush, Tool::BackgroundEraser, Tool::MagicEraser, Tool::ColorReplacement];
const CONTROLS: [Tool; 4] = [Tool::Gradient, Tool::Move, Tool::RectMarquee, Tool::Eyedropper];

fn blocked_tools() -> impl Iterator<Item = Tool> {
    MASK_PAINT.into_iter().chain(OTHERS)
}

fn add_type(h: &mut AppHarness) {
    h.state_mut().run("type.create", json!({"x": 40, "y": 60, "text": "Type"})).unwrap();
    h.state_mut().sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(h.state()), json!("pixels"));
}

fn cursor(h: &mut AppHarness, tool: Tool) -> Option<Cursor> {
    h.state_mut().ui.tool = tool;
    hover(h, 100.0, 150.0, Modifiers::NONE);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

fn assert_blocked(h: &mut AppHarness, tools: impl Iterator<Item = Tool>, what: &str) {
    for tool in tools {
        assert_eq!(cursor(h, tool), BLOCKED, "{tool:?} {what}");
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::NotAllowed, "{tool:?} {what}");
    }
}

#[test]
fn a_type_layer_blocks_the_painting_tools_and_no_other() {
    let mut h = harness(Tool::Brush);
    let controls = CONTROLS.map(|tool| cursor(&mut h, tool));
    add_type(&mut h);
    assert_blocked(&mut h, blocked_tools(), "8-bit RGB");
    assert_eq!(CONTROLS.map(|tool| cursor(&mut h, tool)), controls, "the other tools keep their cursors");
}

#[test]
fn a_type_layer_blocks_the_painting_tools_in_16_bit_too() {
    let mut h = harness(Tool::Brush);
    h.state_mut().run("image.mode.bits16", json!({})).unwrap();
    add_type(&mut h);
    assert_blocked(&mut h, blocked_tools(), "16-bit RGB");

    let mut h = harness(Tool::Brush);
    h.state_mut().run("image.mode.bits16", json!({})).unwrap();
    h.state_mut().run("image.mode.cmyk", json!({})).unwrap();
    add_type(&mut h);
    assert_blocked(&mut h, [Tool::Brush, Tool::Pencil, Tool::PaintBucket, Tool::CloneStamp].into_iter(), "16-bit CMYK");
}

/// With Create new layer when brushing on, a Brush press on a type layer paints a new layer above it, locked or not, so
/// the Brush keeps its cursor there (#31702). The Paint Bucket still asks to rasterize.
#[test]
fn the_brush_keeps_its_cursor_where_its_press_paints_a_new_layer_above_the_type() {
    let mut h = harness(Tool::Brush);
    let brush = cursor(&mut h, Tool::Brush);
    h.state_mut().run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": true}})).unwrap();
    add_type(&mut h);
    for locked in [false, true] {
        h.state_mut().run("layer.setProps", json!({"locks": {"all": locked}})).unwrap();
        assert_eq!(cursor(&mut h, Tool::Brush), brush, "locked={locked}");
    }
    h.state_mut().run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
    assert_eq!(cursor(&mut h, Tool::PaintBucket), BLOCKED);
}

#[test]
fn the_mask_a_hidden_type_layer_and_the_rasterized_layer_keep_the_painting_cursors() {
    let mut h = harness(Tool::Brush);
    add_type(&mut h);
    let assert_painting = |h: &mut AppHarness, what: &str| {
        for tool in MASK_PAINT {
            let shown = cursor(h, tool);
            assert!(shown.is_some() && shown != BLOCKED, "{tool:?}: {what}");
        }
    };
    h.state_mut().run("layer.setProps", json!({"visible": false})).unwrap();
    assert_painting(&mut h, "hidden");
    h.state_mut().run("layer.setProps", json!({"visible": true})).unwrap();

    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"));
    assert_painting(&mut h, "its mask");
    h.state_mut().run("channel.target", json!({"channel": "composite"})).unwrap();
    h.state_mut().ui.mask_target = false;
    h.state_mut().sync_mask_targets();
    assert_eq!(cursor(&mut h, Tool::Pencil), BLOCKED, "its content again");

    h.state_mut().run("layer.rasterize.type", json!({})).unwrap();
    assert_painting(&mut h, "rasterized");
}

#[test]
fn a_type_layer_in_a_hidden_group_keeps_the_painting_cursors() {
    let mut h = harness(Tool::Brush);
    add_type(&mut h);
    let text = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.select", json!({"layer": text.0})).unwrap();
    h.state_mut().sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(h.state()), json!("pixels"));
    assert_blocked(&mut h, [Tool::Pencil, Tool::Eraser].into_iter(), "in a shown group");

    h.state_mut().run("layer.setProps", json!({"layer": group.0, "visible": false})).unwrap();
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(text));
    for tool in MASK_PAINT {
        let shown = cursor(&mut h, tool);
        assert!(shown.is_some() && shown != BLOCKED, "{tool:?}: in a hidden group");
    }
}

#[test]
fn an_alpha_channel_and_the_quick_mask_keep_the_painting_cursors() {
    let mut h = harness(Tool::Brush);
    add_type(&mut h);
    h.state_mut().run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    assert_eq!(crate::canvas::paint_target(h.state()), json!({"channel": 0}));
    for tool in MASK_PAINT {
        let shown = cursor(&mut h, tool);
        assert!(shown.is_some() && shown != BLOCKED, "{tool:?}: an alpha channel");
    }
    h.state_mut().run("channel.target", json!({"channel": "composite"})).unwrap();
    assert_eq!(cursor(&mut h, Tool::Pencil), BLOCKED, "the content again");

    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(crate::canvas::paint_target(h.state()), json!("quickMask"));
    for tool in MASK_PAINT {
        let shown = cursor(&mut h, tool);
        assert!(shown.is_some() && shown != BLOCKED, "{tool:?}: Quick Mask");
    }
}

#[test]
fn a_click_still_asks_to_rasterize() {
    for tool in [Tool::Pencil, Tool::Eraser, Tool::PatternStamp, Tool::SpotHealing, Tool::MagicEraser, Tool::Smudge, Tool::Dodge] {
        let mut h = harness(Tool::Brush);
        add_type(&mut h);
        assert_eq!(cursor(&mut h, tool), BLOCKED, "{tool:?}");
        let before = h.state().session.active().unwrap().history.past_len();
        let pos = screen(&h, 100.0, 150.0);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert!(alerts::prompt_tagged::<Rasterize>(h.state()).is_some(), "{tool:?}: Rasterize prompt");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), before, "{tool:?}");
    }
}
