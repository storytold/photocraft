//! A right-click outside the image opens the pasteboard colour menu for every tool with the Brush
//! Preset picker; over the image the picker still opens (#25076).

use super::MenuKind;
use super::tests::{app, open_here};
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

/// The route from a real press to either popup is in `context_popup_table`.
#[test]
fn picker_tools_open_the_pasteboard_menu_outside_the_image_and_the_picker_over_it() {
    let mut app = app();
    for tool in PICKER_TOOLS {
        app.ui.tool = tool;
        app.ui.canvas_tool_menu = None;
        app.ui.brush_picker = None;
        assert!(open_here(&mut app, tool, [-4.0, -4.0]), "{tool:?}");
        let menu = app.ui.canvas_tool_menu.take().map(|menu| menu.kind);
        assert!(matches!(menu, Some(MenuKind::Pasteboard)), "{tool:?}: got {menu:?}");
        assert!(app.ui.brush_picker.is_none(), "{tool:?}: the picker must not open on the pasteboard");

        assert!(open_here(&mut app, tool, [16.0, 16.0]), "{tool:?}");
        assert!(app.ui.brush_picker.is_some(), "{tool:?}: the picker must open over the image");
        assert!(app.ui.canvas_tool_menu.is_none(), "{tool:?}: no menu over the image");
    }
}
