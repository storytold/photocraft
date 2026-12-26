//! A right-click outside the image opens the pasteboard colour menu for every tool with the Brush
//! Preset picker; over the image the picker still opens (#25076).

use egui::{Modifiers, vec2};
use serde_json::json;

use super::MenuKind;
use super::tests::{harness, right_click};
use crate::PhotocraftApp;
use crate::state::Tool;

/// The tools whose options bar carries the Brush Preset picker, as measured.
const PICKER_TOOLS: [Tool; 14] = [
    Tool::Brush,
    Tool::Pencil,
    Tool::Eraser,
    Tool::MixerBrush,
    Tool::CloneStamp,
    Tool::PatternStamp,
    Tool::HistoryBrush,
    Tool::ArtHistoryBrush,
    Tool::Blur,
    Tool::Sharpen,
    Tool::Smudge,
    Tool::Dodge,
    Tool::Burn,
    Tool::Sponge,
];

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.ui.tool = tool;
    app
}

#[test]
fn picker_tools_open_the_pasteboard_menu_outside_the_image() {
    for tool in PICKER_TOOLS {
        let mut h = harness(app(tool));
        let pasteboard = h.state().last_canvas_rect.min + vec2(5.0, 5.0);
        right_click(&mut h, pasteboard, Modifiers::NONE);

        let menu = h.state().ui.canvas_tool_menu.as_ref().map(|menu| &menu.kind);
        assert!(matches!(menu, Some(MenuKind::Pasteboard)), "{tool:?}: got {menu:?}");
        assert!(h.state().ui.brush_picker.is_none(), "{tool:?}: the picker must not open on the pasteboard");
    }
}

#[test]
fn picker_tools_still_open_the_picker_over_the_image() {
    for tool in PICKER_TOOLS {
        let mut h = harness(app(tool));
        let image = h.state().last_canvas_rect.center();
        right_click(&mut h, image, Modifiers::NONE);

        assert!(h.state().ui.brush_picker.is_some(), "{tool:?}: the picker must open over the image");
        assert!(h.state().ui.canvas_tool_menu.is_none(), "{tool:?}: no menu over the image");
    }
}
