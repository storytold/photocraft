//! The canvas tool host's cursor and existing paint-press behavior on generated layers.

use craft::behavior::{Cursor, CursorIcon};
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::{alerts, rasterize_prompt::Rasterize};
use crate::guide_cursor_tests::{harness, hover, screen};
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;
const BLOCKED: Option<Cursor> = Some(Cursor::System(CursorIcon::NotAllowed));
const MASK_PAINT: [Tool; 10] =
    [Tool::Brush, Tool::Pencil, Tool::Eraser, Tool::PaintBucket, Tool::CloneStamp, Tool::Blur, Tool::Dodge, Tool::Smudge, Tool::SpotHealing, Tool::MixerBrush];
const MASK_REFUSED: [Tool; 3] = [Tool::BackgroundEraser, Tool::MagicEraser, Tool::ColorReplacement];
const RETOUCH: [Tool; 6] = [Tool::Healing, Tool::PatternStamp, Tool::Sharpen, Tool::Burn, Tool::Sponge, Tool::ArtHistoryBrush];
const CONTROLS: [Tool; 4] = [Tool::Gradient, Tool::Move, Tool::RectMarquee, Tool::Eyedropper];

fn pixel_layer() -> AppHarness {
    let mut h = harness(Tool::Brush);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#00ff00"})).unwrap();
    h
}

fn content_layer(h: &mut AppHarness, smart: bool) {
    if smart {
        h.state_mut().run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    } else {
        h.state_mut().run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    }
    h.state_mut().ui.mask_target = false;
    h.state_mut().sync_mask_targets();
    assert_eq!(crate::canvas::paint_target(h.state()), json!("pixels"));
}

fn cursor(h: &mut AppHarness, tool: Tool) -> Option<Cursor> {
    h.state_mut().ui.tool = tool;
    hover(h, 100.0, 150.0, Modifiers::NONE);
    h.state().canvas_tools.last_response.as_ref().and_then(|response| response.cursor.clone())
}

#[test]
fn smart_object_and_fill_content_show_the_blocked_cursor_for_the_measured_tools() {
    for smart in [true, false] {
        let mut h = pixel_layer();
        let controls = CONTROLS.map(|tool| cursor(&mut h, tool));
        content_layer(&mut h, smart);
        for tool in MASK_PAINT.into_iter().chain(MASK_REFUSED).chain(RETOUCH).chain([Tool::HistoryBrush]) {
            assert_eq!(cursor(&mut h, tool), BLOCKED, "{tool:?}, smart={smart}");
            assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::NotAllowed);
        }
        assert_eq!(CONTROLS.map(|tool| cursor(&mut h, tool)), controls, "the other tools keep their cursors");
    }
}

#[test]
fn the_blocked_cursor_does_not_depend_on_the_mode_or_depth() {
    for (command, smart) in [("image.mode.bits16", true), ("image.mode.cmyk", true), ("image.mode.bits32", false)] {
        let mut h = pixel_layer();
        h.state_mut().run(command, json!({})).unwrap();
        content_layer(&mut h, smart);
        for tool in [Tool::Brush, Tool::Healing] {
            assert_eq!(cursor(&mut h, tool), BLOCKED, "{tool:?}, smart={smart}, after {command}");
        }
    }
}

/// With Create new layer when brushing on, a Brush press on a smart object or fill layer paints a new layer above it, so
/// the Brush keeps its cursor there, also when the smart object is locked (#31702). The other tools and a locked fill
/// layer stay refused, and so does the locked smart object with the setting off.
#[test]
fn the_brush_keeps_its_cursor_where_its_press_paints_a_new_layer() {
    for (command, smart) in [(None, true), (None, false), (Some("image.mode.bits16"), true), (Some("image.mode.bits16"), false)] {
        let mut h = pixel_layer();
        if let Some(command) = command {
            h.state_mut().run(command, json!({})).unwrap();
        }
        h.state_mut().run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": true}})).unwrap();
        let brush = cursor(&mut h, Tool::Brush);
        assert_ne!(brush, BLOCKED);
        content_layer(&mut h, smart);
        let shown = cursor(&mut h, Tool::Brush);
        assert!(matches!(shown, Some(Cursor::Painted(_))), "the brush tip, smart={smart}, after {command:?}: {shown:?}");
        // The fill covers the canvas with its own colour, which may turn the tip's outline from dark to light.
        assert!(!smart || shown == brush, "after {command:?}");
        assert_eq!(cursor(&mut h, Tool::Pencil), BLOCKED, "the Pencil asks to rasterize, smart={smart}, after {command:?}");
        h.state_mut().run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
        let locked = if smart { shown } else { BLOCKED };
        assert_eq!(cursor(&mut h, Tool::Brush), locked, "only a locked smart object gets a new layer too, smart={smart}, after {command:?}");
        assert_eq!(cursor(&mut h, Tool::Pencil), BLOCKED, "the Pencil is refused on the locked layer, smart={smart}, after {command:?}");
        h.state_mut().run("prefs.set", json!({"values": {"general.createNewLayerWhenBrushing": false}})).unwrap();
        assert_eq!(cursor(&mut h, Tool::Brush), BLOCKED, "locked with the setting off, smart={smart}, after {command:?}");
    }
}

#[test]
fn targeting_the_fill_mask_keeps_the_existing_mask_cursor_rules() {
    let mut h = pixel_layer();
    content_layer(&mut h, false);
    h.state_mut().run("channel.target", json!({"channel": "mask"})).unwrap();
    assert_eq!(crate::canvas::paint_target(h.state()), json!("mask"));
    for tool in MASK_PAINT {
        let shown = cursor(&mut h, tool);
        assert!(shown.is_some() && shown != BLOCKED, "{tool:?} keeps a painting cursor");
    }
    for tool in MASK_REFUSED {
        assert_eq!(cursor(&mut h, tool), BLOCKED, "{tool:?} still refuses the mask");
    }
}

#[test]
fn brush_press_still_opens_rasterize_and_escape_preserves_the_layer() {
    for smart in [true, false] {
        let mut h = pixel_layer();
        content_layer(&mut h, smart);
        assert_eq!(cursor(&mut h, Tool::Brush), BLOCKED);
        let state = h.state().session.active().unwrap();
        let (layer, before) = (state.active_layer.unwrap(), state.history.past_len());
        let kind = state.doc.layer(layer).unwrap().content.kind_name();
        let pos = screen(&h, 100.0, 150.0);
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(2);
        }
        assert!(alerts::prompt_tagged::<Rasterize>(h.state()).is_some());
        h.key_press(Key::Escape);
        h.run_steps(3);
        assert!(alerts::prompt_tagged::<Rasterize>(h.state()).is_none());
        let state = h.state().session.active().unwrap();
        assert_eq!(state.active_layer, Some(layer));
        assert_eq!(state.doc.layer(layer).unwrap().content.kind_name(), kind);
        assert_eq!(state.history.past_len(), before);
    }
}
