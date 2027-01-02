//! #19627: the Background Eraser, the Magic Eraser and the Color Replacement tool are refused, so the canvas shows the
//! not-allowed cursor before any click, over a single-channel target, as the reference application does: a pixel,
//! adjustment or fill layer's mask, an alpha channel alone and Quick Mask. The other painting tools keep their cursor
//! there, and the Magic Eraser keeps its icon (or the crosshair with Caps Lock or Precise) on a layer's pixels.
//! `paint_cursor_blocked` decides it from the document alone, so only one test here draws the window.

use craft::behavior::{Cursor, CursorIcon, PaintedCursor};
use craft::ui::runtime::windows::WindowHost;
use egui::Modifiers;
use serde_json::{Value, json};

use super::paint_cursor_blocked;
use crate::PhotocraftApp;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const PIXEL_MASK: &str = "a pixel layer's mask";
const ADJUSTMENT_MASK: &str = "an adjustment layer's mask";
const FILL_MASK: &str = "a fill layer's mask";
const ALPHA: &str = "an alpha channel alone";
const QUICK_MASK: &str = "Quick Mask";

fn run(app: &mut PhotocraftApp, id: &str, params: Value) {
    app.run(id, params).unwrap();
    app.sync_views();
}

/// A small document with a red pixel layer and no window, converted with `image.mode.<mode>` first (8-bit RGB when
/// `None`).
fn pixel_layer(mode: Option<&str>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    run(&mut app, "file.new", json!({"width": 60, "height": 40}));
    if let Some(mode) = mode {
        run(&mut app, &format!("image.mode.{mode}"), json!({}));
    }
    run(&mut app, "layer.new.layer", json!({}));
    run(&mut app, "edit.fill", json!({"color": "#ff0000"}));
    app
}

fn blocked(app: &mut PhotocraftApp, tool: Tool) -> bool {
    app.ui.tool = tool;
    paint_cursor_blocked(app)
}

/// Targets each of the reference's measured targets in turn in one document, and calls `check` on it.
fn on_each_target(mode: Option<&str>, mut check: impl FnMut(&mut PhotocraftApp, &str)) {
    let mut app = pixel_layer(mode);
    let mut visit = |app: &mut PhotocraftApp, what: &str, target: Value| {
        assert_eq!(crate::canvas::paint_target(app), target, "{mode:?}: {what} is the target");
        check(app, what);
    };
    run(&mut app, "select.editInQuickMaskMode", json!({}));
    visit(&mut app, QUICK_MASK, json!("quickMask"));
    run(&mut app, "select.editInQuickMaskMode", json!({}));

    run(&mut app, "layer.layerMask.revealAll", json!({}));
    app.ui.mask_target = true;
    visit(&mut app, PIXEL_MASK, json!("mask"));

    // From the layer's pixels, so that the new adjustment layer itself has to target its mask.
    app.ui.mask_target = false;
    run(&mut app, "layer.newAdjustmentLayer.levels", json!({}));
    assert!(app.ui.mask_target, "{mode:?}: a new adjustment layer targets its mask");
    visit(&mut app, ADJUSTMENT_MASK, json!("mask"));

    run(&mut app, "layer.newFillLayer.solidColor", json!({"color": "#336699"}));
    run(&mut app, "channel.target", json!({"channel": "mask"}));
    visit(&mut app, FILL_MASK, json!("mask"));

    run(&mut app, "channel.new", json!({"name": "Alpha", "fill": "white"}));
    run(&mut app, "channel.target", json!({"channel": {"alpha": 0}}));
    visit(&mut app, ALPHA, json!({"channel": 0}));
}

/// The three colour tools are refused on every measured target, and the other painting tools on none.
#[test]
fn single_channel_targets_refuse_the_three_colour_tools_only() {
    on_each_target(None, |app, what| {
        for tool in [Tool::BackgroundEraser, Tool::MagicEraser, Tool::ColorReplacement] {
            assert!(blocked(app, tool), "{tool:?} on {what}");
        }
        for tool in [
            Tool::Brush,
            Tool::Pencil,
            Tool::Eraser,
            Tool::PaintBucket,
            Tool::CloneStamp,
            Tool::Blur,
            Tool::Dodge,
            Tool::Smudge,
            Tool::SpotHealing,
            Tool::MixerBrush,
        ] {
            assert!(!blocked(app, tool), "{tool:?} on {what}");
        }
    });
}

/// #20162: the reference was measured in 8-bit RGB only. In any other mode or depth the targets keep what they had
/// before #19627: the Magic Eraser is refused on none of them, the Background Eraser on a pixel or fill layer's mask
/// only (#18097), and Color Replacement not on a fill layer's mask.
#[test]
fn outside_8_bit_rgb_the_new_targets_are_not_refused() {
    for mode in ["grayscale", "cmyk", "bits16", "bits32"] {
        on_each_target(Some(mode), |app, what| {
            assert!(!blocked(app, Tool::MagicEraser), "{mode}, Magic Eraser on {what}");
            assert_eq!(blocked(app, Tool::BackgroundEraser), matches!(what, PIXEL_MASK | FILL_MASK), "{mode}, Background Eraser on {what}");
            if what == FILL_MASK {
                assert!(!blocked(app, Tool::ColorReplacement), "{mode}, Color Replacement on {what}");
            }
        });
    }
}

/// With real input: the Magic Eraser's not-allowed cursor over a layer's mask, its icon on the layer's pixels and on a
/// group's mask (not measured), and the crosshair with Precise Other Cursors or Caps Lock.
#[test]
fn the_magic_eraser_is_blocked_on_a_mask_and_keeps_its_icon_on_pixels() {
    let mut h = harness(Tool::MagicEraser);
    run(h.state_mut(), "layer.new.layer", json!({}));
    run(h.state_mut(), "layer.layerMask.revealAll", json!({}));
    let mut cursor = |setup: &dyn Fn(&mut PhotocraftApp)| {
        setup(h.state_mut());
        let shown = hover(&mut h, 100.0, 150.0, Modifiers::NONE);
        (h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone()), shown)
    };
    let is_icon = |cursor: &Option<Cursor>| matches!(cursor, Some(Cursor::Painted(PaintedCursor::Tool { .. })));

    let on_mask = cursor(&|app| app.ui.mask_target = true);
    assert_eq!(on_mask, (Some(Cursor::System(CursorIcon::NotAllowed)), egui::CursorIcon::NotAllowed), "a layer's mask");
    let (on_pixels, _) = cursor(&|app| app.ui.mask_target = false);
    assert!(is_icon(&on_pixels), "pixels: the icon, got {on_pixels:?}");

    let crosshair = Some(Cursor::Painted(PaintedCursor::Crosshair));
    let precise = |app: &mut PhotocraftApp, value: &str| run(app, "prefs.set", json!({"path": "cursors.other", "value": value}));
    assert_eq!(cursor(&|app| precise(app, "precise")).0, crosshair, "Precise: the crosshair");
    let caps_lock = |app: &mut PhotocraftApp, on| WindowHost::of(app.ctx()).set_caps_lock(Some(on));
    let with_caps_lock = cursor(&|app| {
        precise(app, "standard");
        caps_lock(app, true);
    });
    assert_eq!(with_caps_lock.0, crosshair, "Caps Lock: the crosshair");

    let (on_group_mask, _) = cursor(&|app| {
        caps_lock(app, false);
        run(app, "layer.new.group", json!({}));
        run(app, "layer.layerMask.revealAll", json!({}));
        app.ui.mask_target = true;
        assert_eq!(crate::canvas::paint_target(app), json!("mask"), "the group's mask is the target");
    });
    assert!(is_icon(&on_group_mask), "group mask: the icon, got {on_group_mask:?}");
}
