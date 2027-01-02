//! #16815, #28277: the painting tools are refused on the locked and type layers measured in the issues, so the canvas
//! shows the not-allowed cursor there. Which targets are refused is asked without drawing; the cursor over the canvas,
//! the Gradient's own rule and the refused presses go through real input.

use craft::behavior::{Cursor, CursorIcon};
use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::{alerts, rasterize_prompt::Rasterize};
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

const IN_IMAGE: [f64; 2] = [30.0, 20.0];
const ON_PASTEBOARD: [f64; 2] = [-10.0, 20.0];
const TOOLS: [Tool; 3] = [Tool::Brush, Tool::Eraser, Tool::PaintBucket];
/// Every tool measured on a Lock All layer (#28277) and Burn, which Alt makes of Dodge; the Gradient has a rule of its
/// own.
const PAINTING: [Tool; 21] = [
    Tool::Brush,
    Tool::Pencil,
    Tool::Eraser,
    Tool::PaintBucket,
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

/// The app without a window, a filled pixel layer active in a small document.
fn pixel_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ffff00"})).unwrap();
    app
}

fn lock(app: &mut PhotocraftApp, locks: serde_json::Value) {
    app.run("layer.lockLayers", locks).unwrap();
}

fn target_mask(app: &mut PhotocraftApp, mask: bool) {
    app.run("channel.target", json!({"channel": if mask { "mask" } else { "composite" }})).unwrap();
    app.ui.mask_target = mask;
    app.sync_mask_targets();
}

/// Whether the rule the painting tools' cursor asks refuses `tool` on the current target.
fn blocked(app: &mut PhotocraftApp, tool: Tool) -> bool {
    app.ui.tool = tool;
    app.sync_views();
    app.sync_mask_targets();
    super::paint_cursor_blocked(app)
}

fn assert_blocked(app: &mut PhotocraftApp, tools: &[Tool], expected: bool, what: &str) {
    for tool in tools {
        assert_eq!(blocked(app, *tool), expected, "{tool:?}: {what}");
    }
}

/// The cursor the canvas shows with the pointer at the document point `at`.
fn cursor(app: &mut PhotocraftApp, tool: Tool, at: [f64; 2], mods: Modifiers) -> Option<Cursor> {
    app.ui.tool = tool;
    testing::move_to(app, at, mods);
    app.canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

#[test]
fn the_window_shows_the_not_allowed_pointer_on_a_locked_layer() {
    let mut h = harness(Tool::Brush);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    assert_ne!(hover(&mut h, 100.0, 150.0, Modifiers::NONE), egui::CursorIcon::NotAllowed, "unlocked");
    lock(h.state_mut(), json!({"all": true}));
    assert_eq!(hover(&mut h, 100.0, 150.0, Modifiers::NONE), egui::CursorIcon::NotAllowed);
}

#[test]
fn a_locked_layer_blocks_image_and_pasteboard_but_no_stand_in_and_no_other_tool() {
    let mut app = pixel_layer();
    let others = [Tool::RectMarquee, Tool::Move];
    let expected = others.map(|tool| cursor(&mut app, tool, IN_IMAGE, Modifiers::NONE));
    let eyedropper = cursor(&mut app, Tool::Eyedropper, IN_IMAGE, Modifiers::NONE);
    let brush = cursor(&mut app, Tool::Brush, IN_IMAGE, Modifiers::NONE);
    let shift_bucket = cursor(&mut app, Tool::PaintBucket, ON_PASTEBOARD, Modifiers::SHIFT);
    assert!([&brush, &shift_bucket].into_iter().all(|shown| shown.is_some() && *shown != BLOCKED), "unlocked: {brush:?}, {shift_bucket:?}");

    lock(&mut app, json!({"all": true}));
    for tool in [Tool::Brush, Tool::PaintBucket] {
        for at in [IN_IMAGE, ON_PASTEBOARD] {
            assert_eq!(cursor(&mut app, tool, at, Modifiers::NONE), BLOCKED, "{tool:?} at {at:?}");
        }
    }
    assert_eq!(cursor(&mut app, Tool::PaintBucket, ON_PASTEBOARD, Modifiers::SHIFT), shift_bucket, "Shift changes the pasteboard colour");
    assert_eq!(others.map(|tool| cursor(&mut app, tool, IN_IMAGE, Modifiers::NONE)), expected);
    assert_eq!(cursor(&mut app, Tool::Brush, IN_IMAGE, Modifiers::ALT), eyedropper);
    assert_eq!(cursor(&mut app, Tool::Brush, IN_IMAGE, Modifiers::COMMAND), expected[1]);

    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(cursor(&mut app, Tool::Brush, IN_IMAGE, Modifiers::NONE), brush, "Quick Mask");
}

#[test]
fn a_type_layer_blocks_brush_and_bucket_and_their_clicks_still_ask_to_rasterize() {
    let mut app = pixel_layer();
    app.run("type.create", json!({"x": 5, "y": 30, "text": "Type"})).unwrap();
    let before = app.session.active().unwrap().history.past_len();
    for tool in [Tool::Brush, Tool::PaintBucket] {
        assert!(blocked(&mut app, tool), "{tool:?}");
        testing::click(&mut app, IN_IMAGE, Modifiers::NONE);
        let prompt = alerts::prompt_tagged::<Rasterize>(&app).unwrap_or_else(|| panic!("{tool:?}: Rasterize prompt"));
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "{tool:?}");
        // The prompt is modal: the next tool's press reaches the canvas once it is answered.
        let ctx = testing::ctx(&app);
        crate::dialogs::cancel(&mut app, &ctx, prompt).unwrap();
        testing::frame(&mut app);
        assert!(alerts::prompt_tagged::<Rasterize>(&app).is_none(), "{tool:?}: answered");
    }
}

#[test]
fn locked_pixel_clicks_keep_their_refusal_and_history() {
    for tool in TOOLS {
        let mut app = pixel_layer();
        lock(&mut app, json!({"all": true}));
        app.ui.tool = tool;
        let before = app.session.active().unwrap().history.past_len();
        testing::click(&mut app, IN_IMAGE, Modifiers::NONE);
        let alert = app.framework.dialogs.open_dialogs().iter().any(|dialog| {
            let message = dialog.fields.as_ref().and_then(|fields| fields.get("message")).and_then(|message| message.as_str());
            message.is_some_and(|message| message.contains("layer is locked"))
        });
        assert!(alert || (app.ui.status_error && app.ui.status.contains("locked")), "{tool:?}: {}", app.ui.status);
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "{tool:?}");
    }
}

#[test]
fn lock_all_blocks_every_painting_tool_shown_or_hidden_until_undo() {
    let mut app = pixel_layer();
    assert_blocked(&mut app, &PAINTING, false, "unlocked");
    lock(&mut app, json!({"all": true}));
    assert_blocked(&mut app, &PAINTING, true, "Lock All");
    app.run("edit.undo", json!({})).unwrap();
    assert_blocked(&mut app, &PAINTING, false, "the lock undone");

    app.run("layer.setProps", json!({"visible": false})).unwrap();
    assert_blocked(&mut app, &PAINTING, false, "hidden without a lock");
    lock(&mut app, json!({"all": true}));
    assert_blocked(&mut app, &PAINTING, true, "Lock All on a hidden layer");
}

#[test]
fn lock_all_on_a_group_blocks_the_group_and_a_16_bit_layer_inside() {
    let mut app = pixel_layer();
    app.run("image.mode.bits16", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap().0;
    app.run("layer.new.groupFromLayers", json!({"layer": layer})).unwrap();
    lock(&mut app, json!({"all": true}));
    assert_blocked(&mut app, &TOOLS, true, "the locked group itself");
    app.run("layer.select", json!({"layer": layer})).unwrap();
    assert_blocked(&mut app, &[Tool::Brush, Tool::Pencil, Tool::PaintBucket, Tool::CloneStamp], true, "inside the group");
}

#[test]
fn a_locked_layers_mask_keeps_the_normal_cursor() {
    let mut app = pixel_layer();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    lock(&mut app, json!({"all": true}));
    for mask in [true, false] {
        target_mask(&mut app, mask);
        assert_blocked(&mut app, &[Tool::Pencil, Tool::CloneStamp, Tool::Dodge], !mask, if mask { "mask" } else { "composite" });
    }
}

#[test]
fn partial_locks_block_only_the_tools_that_paint_the_locked_pixels() {
    let mut app = pixel_layer();
    for name in ["transparency", "position"] {
        lock(&mut app, json!({ (name): true }));
        assert_blocked(&mut app, &PAINTING, false, name);
        lock(&mut app, json!({ (name): false }));
    }
    lock(&mut app, json!({"pixels": true}));
    assert_blocked(&mut app, &PIXEL_LOCKED, true, "Lock Image Pixels");
    lock(&mut app, json!({"pixels": false}));
    assert_blocked(&mut app, &PAINTING, false, "unlocked again");
}

/// The Gradient adds a layer of its own, so only Lock All refuses it, live or classic, on a layer or a group (#28277).
#[test]
fn the_gradient_is_blocked_by_lock_all_only() {
    for classic in [false, true] {
        let mut app = pixel_layer();
        app.ui.tool_options.gradient_classic = classic;
        app.run("layer.layerMask.revealAll", json!({})).unwrap();
        target_mask(&mut app, false);
        let shows = |app: &mut PhotocraftApp, expected: bool, what: &str| {
            let shown = cursor(app, Tool::Gradient, IN_IMAGE, Modifiers::NONE);
            assert!(shown.is_some() && (shown == BLOCKED) == expected, "{what}, classic={classic}: {shown:?}");
        };
        shows(&mut app, false, "an unlocked layer");
        for name in ["transparency", "position", "pixels"] {
            lock(&mut app, json!({ (name): true }));
            shows(&mut app, false, name);
            lock(&mut app, json!({ (name): false }));
        }
        lock(&mut app, json!({"all": true}));
        shows(&mut app, true, "Lock All");
        app.run("layer.setProps", json!({"visible": false})).unwrap();
        shows(&mut app, true, "Lock All on a hidden layer");
        app.run("layer.setProps", json!({"visible": true})).unwrap();
        target_mask(&mut app, true);
        shows(&mut app, false, "the locked layer's mask");
        target_mask(&mut app, false);
        lock(&mut app, json!({"all": false}));

        app.run("layer.groupLayers", json!({})).unwrap();
        shows(&mut app, false, "an unlocked group");
        lock(&mut app, json!({"pixels": true}));
        shows(&mut app, false, "Lock Image Pixels on a group");
        lock(&mut app, json!({"pixels": false, "all": true}));
        shows(&mut app, true, "Lock All on a group");
    }
}
