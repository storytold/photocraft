//! #28274: with a type layer active and its content targeted, the painting tools are refused, so the canvas shows the
//! not-allowed cursor. The press that follows still asks to rasterize the layer.

use egui::Modifiers;
use serde_json::json;

use super::tests::{blocked, small_app};
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::dialogs::{alerts, rasterize_prompt::Rasterize};
use crate::state::Tool;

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

/// [`small_app`] with an active type layer.
fn type_layer() -> Box<PhotocraftApp> {
    let mut app = small_app();
    add_type(&mut app);
    app
}

fn add_type(app: &mut PhotocraftApp) {
    app.run("type.create", json!({"x": 5, "y": 30, "text": "Type"})).unwrap();
    app.sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(app), json!("pixels"));
}

fn assert_painting(app: &mut PhotocraftApp, what: &str) {
    for tool in MASK_PAINT {
        assert!(!blocked(app, tool), "{tool:?}: {what}");
    }
}

#[test]
fn a_type_layer_blocks_the_painting_tools_and_no_other_in_any_mode_and_depth() {
    for modes in [&[][..], &["bits16"], &["bits16", "cmyk"]] {
        let mut app = small_app();
        for mode in modes {
            app.run(&format!("image.mode.{mode}"), json!({})).unwrap();
        }
        add_type(&mut app);
        for tool in MASK_PAINT.into_iter().chain(OTHERS) {
            assert!(blocked(&mut app, tool), "{tool:?} after {modes:?}");
        }
        for tool in CONTROLS {
            assert!(!blocked(&mut app, tool), "{tool:?} after {modes:?}");
        }
    }
}

/// With Create new layer when brushing on, a Brush press on a type layer paints a new layer above it, locked or not, so
/// the Brush keeps its cursor there (#31702). The Paint Bucket still asks to rasterize.
#[test]
fn the_brush_keeps_its_cursor_where_its_press_paints_a_new_layer_above_the_type() {
    let mut app = type_layer();
    app.run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": true}})).unwrap();
    for locked in [true, false] {
        app.run("layer.setProps", json!({"locks": {"all": locked}})).unwrap();
        assert!(!blocked(&mut app, Tool::Brush), "locked={locked}");
    }
    assert!(blocked(&mut app, Tool::PaintBucket));
}

#[test]
fn the_mask_a_hidden_type_layer_and_the_rasterized_layer_keep_the_painting_cursors() {
    let mut app = type_layer();
    app.run("layer.setProps", json!({"visible": false})).unwrap();
    assert_painting(&mut app, "hidden");
    app.run("layer.setProps", json!({"visible": true})).unwrap();

    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    assert_painting(&mut app, "its mask");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    app.ui.mask_target = false;
    assert!(blocked(&mut app, Tool::Pencil), "its content again");

    app.run("layer.rasterize.type", json!({})).unwrap();
    assert_painting(&mut app, "rasterized");
}

#[test]
fn a_type_layer_in_a_hidden_group_keeps_the_painting_cursors() {
    let mut app = type_layer();
    let text = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.groupLayers", json!({"name": "G"})).unwrap();
    let group = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.select", json!({"layer": text.0})).unwrap();
    assert!(blocked(&mut app, Tool::Pencil), "in a shown group");

    app.run("layer.setProps", json!({"layer": group.0, "visible": false})).unwrap();
    assert_eq!(app.session.active().unwrap().active_layer, Some(text));
    assert_painting(&mut app, "in a hidden group");
}

#[test]
fn an_alpha_channel_and_the_quick_mask_keep_the_painting_cursors() {
    let mut app = type_layer();
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    assert_eq!(crate::canvas::paint_target(&app), json!({"channel": 0}));
    assert_painting(&mut app, "an alpha channel");
    app.run("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(blocked(&mut app, Tool::Pencil), "the content again");

    app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    assert_eq!(crate::canvas::paint_target(&app), json!("quickMask"));
    assert_painting(&mut app, "Quick Mask");
}

#[test]
fn a_click_still_asks_to_rasterize() {
    let mut app = type_layer();
    let before = app.session.active().unwrap().history.past_len();
    for tool in [Tool::Pencil, Tool::Eraser, Tool::PatternStamp, Tool::SpotHealing, Tool::MagicEraser, Tool::Smudge, Tool::Dodge] {
        assert!(blocked(&mut app, tool), "{tool:?}");
        testing::click(&mut app, [30.0, 20.0], Modifiers::NONE);
        let prompt = alerts::prompt_tagged::<Rasterize>(&app).unwrap_or_else(|| panic!("{tool:?}: Rasterize prompt"));
        assert_eq!(app.session.active().unwrap().history.past_len(), before, "{tool:?}");
        // The prompt is modal: the next tool's press reaches the canvas once it is answered.
        let ctx = testing::ctx(&app);
        crate::dialogs::cancel(&mut app, &ctx, prompt).unwrap();
        testing::frame(&mut app);
        assert!(alerts::prompt_tagged::<Rasterize>(&app).is_none(), "{tool:?}: answered");
    }
}
