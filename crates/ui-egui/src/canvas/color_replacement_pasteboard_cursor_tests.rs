//! #27166: with Lock All on the active layer, the Color Replacement tool shows the not-allowed cursor over the image
//! and the default arrow beside it. The pasteboard cursors of other locks and other tools stay as they were.
//! Driven through real egui input on the real canvas, over a 400 × 300 document.

use craft::behavior::{Cursor, CursorIcon};
use egui::Modifiers;
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

const BLOCKED: Option<Cursor> = Some(Cursor::System(CursorIcon::NotAllowed));
const ARROW: Option<Cursor> = Some(Cursor::System(CursorIcon::Default));
const PASTEBOARD: [f32; 2] = [-40.0, 150.0];

/// A filled pixel layer over the Background, the Color Replacement tool active; returns the layer's id.
fn pixel_layer() -> (H, u64) {
    let mut h = harness(Tool::ColorReplacement);
    let id = h.state_mut().run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    (h, id)
}

fn lock(h: &mut H, lock: &str, on: bool) {
    h.state_mut().run("layer.lockLayers", json!({ (lock): on })).unwrap();
    h.state_mut().sync_views();
}

fn cursor(h: &mut H, tool: Tool, [x, y]: [f32; 2], mods: Modifiers) -> Option<Cursor> {
    h.state_mut().ui.tool = tool;
    hover(h, x, y, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

fn at(h: &mut H, point: [f32; 2]) -> Option<Cursor> {
    cursor(h, Tool::ColorReplacement, point, Modifiers::NONE)
}

#[test]
fn lock_all_shows_the_arrow_on_every_side_of_the_image() {
    let (mut h, _) = pixel_layer();
    lock(&mut h, "all", true);
    for point in [[-40.0, 150.0], [440.0, 150.0], [200.0, -40.0], [20.0, 340.0]] {
        assert_eq!(at(&mut h, point), ARROW, "{point:?}");
        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Default, "{point:?}");
    }
}

#[test]
fn lock_all_changes_from_the_arrow_to_the_no_entry_sign_at_the_image_edge() {
    let (mut h, _) = pixel_layer();
    lock(&mut h, "all", true);
    for (outside, inside) in [([-2.0, 150.0], [2.0, 150.0]), ([402.0, 150.0], [398.0, 150.0]), ([200.0, -2.0], [200.0, 2.0]), ([200.0, 302.0], [200.0, 298.0])]
    {
        assert_eq!(at(&mut h, inside), BLOCKED, "{inside:?}");
        assert_eq!(at(&mut h, outside), ARROW, "{outside:?}");
    }
}

#[test]
fn the_pasteboard_cursor_of_an_unlocked_layer_comes_back_after_lock_all() {
    let (mut h, _) = pixel_layer();
    let tip = at(&mut h, PASTEBOARD);
    assert!(tip != ARROW && tip != BLOCKED, "unlocked: {tip:?}");
    lock(&mut h, "all", true);
    assert_eq!(at(&mut h, PASTEBOARD), ARROW);
    lock(&mut h, "all", false);
    assert_eq!(at(&mut h, PASTEBOARD), tip);
}

#[test]
fn lock_image_pixels_and_a_locked_group_keep_the_no_entry_sign_on_the_pasteboard() {
    let (mut h, layer) = pixel_layer();
    lock(&mut h, "pixels", true);
    assert_eq!(at(&mut h, PASTEBOARD), BLOCKED, "Lock Image Pixels alone");
    lock(&mut h, "pixels", false);

    h.state_mut().run("layer.new.groupFromLayers", json!({"layer": layer})).unwrap();
    lock(&mut h, "all", true);
    assert_eq!(at(&mut h, PASTEBOARD), BLOCKED, "the group with Lock All itself");
    h.state_mut().run("layer.select", json!({"layer": layer})).unwrap();
    assert_eq!(at(&mut h, PASTEBOARD), BLOCKED, "a layer without a lock of its own in that group");
}

#[test]
fn a_quick_mask_over_a_locked_layer_keeps_the_no_entry_sign_on_the_pasteboard() {
    let (mut h, _) = pixel_layer();
    lock(&mut h, "all", true);
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(at(&mut h, PASTEBOARD), BLOCKED, "the refused target, not the lock, decides");
}

#[test]
fn with_only_some_colour_channels_selected_lock_all_shows_the_arrow_too() {
    let (mut h, _) = pixel_layer();
    lock(&mut h, "all", true);
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "green", "extend": true})).unwrap();
    assert_eq!(at(&mut h, [100.0, 150.0]), BLOCKED, "on the image");
    assert_eq!(at(&mut h, PASTEBOARD), ARROW, "the layer's pixels are still the target");
}

#[test]
fn the_brush_the_eraser_and_the_paint_bucket_keep_the_no_entry_sign_on_the_pasteboard() {
    let (mut h, _) = pixel_layer();
    lock(&mut h, "all", true);
    for tool in [Tool::Brush, Tool::Eraser, Tool::PaintBucket, Tool::MixerBrush] {
        assert_eq!(cursor(&mut h, tool, PASTEBOARD, Modifiers::NONE), BLOCKED, "{tool:?}");
    }
}

#[test]
fn alt_still_shows_the_eyedropper_with_lock_all() {
    let (mut h, _) = pixel_layer();
    lock(&mut h, "all", true);
    for point in [[100.0, 150.0], PASTEBOARD] {
        let eyedropper = cursor(&mut h, Tool::Eyedropper, point, Modifiers::NONE);
        assert_eq!(cursor(&mut h, Tool::ColorReplacement, point, Modifiers::ALT), eyedropper, "{point:?}");
    }
}
