//! #16815, #28277: show the system cursor for painting tools on the blocked layer targets measured in the issues.

use craft::behavior::{Cursor, CursorIcon};
use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::{alerts, rasterize_prompt::Rasterize};
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

const IN_IMAGE: f32 = 100.0;
const ON_PASTEBOARD: f32 = -40.0;
const TOOLS: [Tool; 3] = [Tool::Brush, Tool::Eraser, Tool::PaintBucket];
/// Every tool measured on a Lock All layer (#28277), and Burn, which Alt makes of Dodge.
const PAINTING: [Tool; 22] = [
    Tool::Brush,
    Tool::Pencil,
    Tool::Eraser,
    Tool::PaintBucket,
    Tool::Gradient,
    Tool::CloneStamp,
    Tool::PatternStamp,
    Tool::Healing,
    Tool::SpotHealing,
    Tool::Remove,
    Tool::MixerBrush,
    Tool::HistoryBrush,
    Tool::ArtHistoryBrush,
    Tool::BackgroundEraser,
    Tool::MagicEraser,
    Tool::ColorReplacement,
    Tool::Blur,
    Tool::Sharpen,
    Tool::Smudge,
    Tool::Dodge,
    Tool::Burn,
    Tool::Sponge,
];
/// The tools Lock Image Pixels alone blocks as well.
const PIXEL_LOCKED: [Tool; 5] = [Tool::Brush, Tool::Pencil, Tool::PaintBucket, Tool::Dodge, Tool::CloneStamp];
const BLOCKED: Option<Cursor> = Some(Cursor::System(CursorIcon::NotAllowed));

fn pixel_layer() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = harness(Tool::Brush);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    // Light like the white background, so hiding the layer leaves the brush ring's black-or-white look (#19613) as it was.
    h.state_mut().run("edit.fill", json!({"color": "#ffff00"})).unwrap();
    h
}

fn cursor_at(h: &mut Harness<'static, Box<PhotocraftApp>>, tool: Tool, x: f32, mods: Modifiers) -> Option<Cursor> {
    h.state_mut().ui.tool = tool;
    hover(h, x, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

fn image_cursor(h: &mut Harness<'static, Box<PhotocraftApp>>, tool: Tool) -> Option<Cursor> {
    cursor_at(h, tool, IN_IMAGE, Modifiers::NONE)
}

fn click_image(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let pos = screen(h, IN_IMAGE, 150.0);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

#[test]
fn lock_all_shows_the_blocked_cursor_on_the_image_and_pasteboard() {
    let mut h = pixel_layer();
    let normal = TOOLS.map(|tool| image_cursor(&mut h, tool));
    for (tool, cursor) in TOOLS.into_iter().zip(&normal) {
        assert!(cursor.is_some() && *cursor != BLOCKED, "{tool:?} has a normal cursor before locking");
    }
    let shift_bucket = cursor_at(&mut h, Tool::PaintBucket, ON_PASTEBOARD, Modifiers::SHIFT);
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    for tool in TOOLS {
        for x in [IN_IMAGE, ON_PASTEBOARD] {
            assert_eq!(cursor_at(&mut h, tool, x, Modifiers::NONE), BLOCKED, "{tool:?} at x={x}");
            assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::NotAllowed);
        }
    }
    assert_eq!(cursor_at(&mut h, Tool::PaintBucket, ON_PASTEBOARD, Modifiers::SHIFT), shift_bucket, "Shift changes the pasteboard colour");
    h.state_mut().run("layer.lockLayers", json!({"all": false})).unwrap();
    assert_eq!(TOOLS.map(|tool| image_cursor(&mut h, tool)), normal);
}

#[test]
fn a_type_layer_blocks_brush_and_bucket_and_their_clicks_still_ask_to_rasterize() {
    for tool in [Tool::Brush, Tool::PaintBucket] {
        let mut h = pixel_layer();
        h.state_mut().run("type.create", json!({"x": 40, "y": 60, "text": "Type"})).unwrap();
        let cursor = image_cursor(&mut h, tool);
        let before = h.state().session.active().unwrap().history.past_len();
        click_image(&mut h);
        assert!(alerts::prompt_tagged::<Rasterize>(h.state()).is_some(), "{tool:?}: Rasterize prompt");
        assert_eq!(h.state().session.active().unwrap().history.past_len(), before, "{tool:?}");
        assert_eq!(cursor, BLOCKED, "{tool:?}");
    }
    let mut h = pixel_layer();
    let eraser = image_cursor(&mut h, Tool::Eraser);
    h.state_mut().run("type.create", json!({"x": 40, "y": 60, "text": "Type"})).unwrap();
    assert_eq!(image_cursor(&mut h, Tool::Eraser), eraser);
}

#[test]
fn locked_pixel_clicks_keep_their_refusal_and_history() {
    for tool in TOOLS {
        let mut h = pixel_layer();
        h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
        image_cursor(&mut h, tool);
        let before = h.state().session.active().unwrap().history.past_len();
        click_image(&mut h);
        let app = h.state();
        let dialogs = app.framework.dialogs.open_dialogs();
        let alert = dialogs.iter().any(|dialog| {
            dialog
                .fields
                .as_ref()
                .and_then(|fields| fields.get("message"))
                .and_then(|message| message.as_str())
                .is_some_and(|message| message.contains("layer is locked"))
        });
        assert!(alert || (app.ui.status_error && app.ui.status.contains("locked")), "{tool:?}: {}", app.ui.status);
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "{tool:?}");
    }
}

#[test]
fn lock_all_blocks_every_painting_tool_shown_or_hidden_until_undo() {
    let mut h = pixel_layer();
    let normal = PAINTING.map(|tool| image_cursor(&mut h, tool));
    assert!(normal.iter().all(|cursor| cursor.is_some() && *cursor != BLOCKED), "unlocked: {normal:?}");
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    for tool in PAINTING {
        assert_eq!(image_cursor(&mut h, tool), BLOCKED, "{tool:?}");
    }
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(PAINTING.map(|tool| image_cursor(&mut h, tool)), normal, "the lock undone");

    h.state_mut().run("layer.setProps", json!({"visible": false})).unwrap();
    assert!(PAINTING.iter().all(|tool| image_cursor(&mut h, *tool) != BLOCKED), "hidden without a lock");
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    for tool in PAINTING {
        assert_eq!(image_cursor(&mut h, tool), BLOCKED, "{tool:?} on a hidden layer");
    }
}

#[test]
fn lock_all_blocks_in_a_16_bit_document_and_inside_a_locked_group() {
    let mut h = pixel_layer();
    h.state_mut().run("image.mode.bits16", json!({})).unwrap();
    let layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run("layer.new.groupFromLayers", json!({"layer": layer})).unwrap();
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    h.state_mut().run("layer.select", json!({"layer": layer})).unwrap();
    for tool in [Tool::Brush, Tool::Pencil, Tool::PaintBucket, Tool::CloneStamp] {
        assert_eq!(image_cursor(&mut h, tool), BLOCKED, "{tool:?}");
    }
}

#[test]
fn a_locked_layers_mask_keeps_the_normal_cursor() {
    let mut h = pixel_layer();
    h.state_mut().run("layer.layerMask.revealAll", json!({})).unwrap();
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    for (channel, mask) in [("mask", true), ("composite", false)] {
        h.state_mut().run("channel.target", json!({ "channel": channel })).unwrap();
        h.state_mut().ui.mask_target = mask;
        h.state_mut().sync_mask_targets();
        for tool in [Tool::Pencil, Tool::CloneStamp, Tool::Dodge, Tool::Gradient] {
            assert_eq!(image_cursor(&mut h, tool) == BLOCKED, !mask, "{tool:?}, {channel} targeted");
        }
    }
}

#[test]
fn partial_locks_block_only_the_tools_that_paint_the_locked_pixels() {
    let mut h = pixel_layer();
    let normal = PAINTING.map(|tool| image_cursor(&mut h, tool));
    for lock in ["transparency", "position"] {
        h.state_mut().run("layer.lockLayers", json!({ (lock): true })).unwrap();
        assert_eq!(PAINTING.map(|tool| image_cursor(&mut h, tool)), normal, "{lock}");
        h.state_mut().run("layer.lockLayers", json!({ (lock): false })).unwrap();
    }
    let gradient = image_cursor(&mut h, Tool::Gradient);
    h.state_mut().run("layer.lockLayers", json!({"pixels": true})).unwrap();
    for tool in PIXEL_LOCKED {
        assert_eq!(image_cursor(&mut h, tool), BLOCKED, "{tool:?}");
    }
    assert_eq!(image_cursor(&mut h, Tool::Gradient), gradient, "the Gradient makes its own layer");
    h.state_mut().run("layer.lockLayers", json!({"pixels": false})).unwrap();
    assert_eq!(PAINTING.map(|tool| image_cursor(&mut h, tool)), normal, "unlocked again");
}

#[test]
fn a_live_gradient_is_blocked_on_a_lock_all_group_only() {
    let mut h = pixel_layer();
    h.state_mut().ui.tool_options.gradient_classic = false;
    h.state_mut().run("layer.groupLayers", json!({})).unwrap();
    let normal = image_cursor(&mut h, Tool::Gradient);
    assert_ne!(normal, BLOCKED, "a drag on a group adds a gradient layer");
    h.state_mut().run("layer.lockLayers", json!({"pixels": true})).unwrap();
    assert_eq!(image_cursor(&mut h, Tool::Gradient), normal, "Lock Image Pixels");
    h.state_mut().run("layer.lockLayers", json!({"pixels": false, "all": true})).unwrap();
    assert_eq!(image_cursor(&mut h, Tool::Gradient), BLOCKED, "Lock All");
}

#[test]
fn a_classic_gradient_is_blocked_on_a_lock_all_layer() {
    let mut h = pixel_layer();
    h.state_mut().ui.tool_options.gradient_classic = true;
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(image_cursor(&mut h, Tool::Gradient), BLOCKED);
}

#[test]
fn a_classic_gradient_is_blocked_on_a_lock_all_group() {
    let mut h = pixel_layer();
    h.state_mut().ui.tool_options.gradient_classic = true;
    h.state_mut().run("layer.groupLayers", json!({})).unwrap();
    let normal = image_cursor(&mut h, Tool::Gradient);
    assert_ne!(normal, BLOCKED, "an unlocked group");
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(image_cursor(&mut h, Tool::Gradient), BLOCKED, "Lock All");
}

#[test]
fn a_locked_group_blocks() {
    let mut h = pixel_layer();
    h.state_mut().run("layer.new.group", json!({})).unwrap();
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(TOOLS.map(|tool| image_cursor(&mut h, tool)), [BLOCKED; 3], "locked group itself");
}

#[test]
fn locked_layers_keep_nonpainting_cursors_and_the_stand_ins() {
    let mut h = pixel_layer();
    let tools = [Tool::RectMarquee, Tool::Move];
    let expected = tools.map(|tool| image_cursor(&mut h, tool));
    let eyedropper = image_cursor(&mut h, Tool::Eyedropper);
    let quick_mask = image_cursor(&mut h, Tool::Brush);
    h.state_mut().run("layer.lockLayers", json!({"all": true})).unwrap();
    assert_eq!(tools.map(|tool| image_cursor(&mut h, tool)), expected);
    assert_eq!(image_cursor(&mut h, Tool::MixerBrush), BLOCKED);
    assert_eq!(cursor_at(&mut h, Tool::Brush, IN_IMAGE, Modifiers::ALT), eyedropper);
    assert_eq!(cursor_at(&mut h, Tool::Brush, IN_IMAGE, Modifiers::COMMAND), expected[1]);

    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(image_cursor(&mut h, Tool::Brush), quick_mask);
}
