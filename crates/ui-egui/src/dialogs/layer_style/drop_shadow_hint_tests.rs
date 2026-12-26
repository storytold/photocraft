//! #14895: the options bar shows how to reposition a Drop Shadow. Drawing the hint in the bar is
//! `gradient_overlay_hint_replaces_the_hand_options`.
use super::canvas_drag_hint;
use super::tests::{app_with_layer, cancel};
use crate::dialogs::canvas_input::{self, DialogPick};
use crate::state::Tool;

#[test]
fn the_drop_shadow_page_gives_its_hint_under_the_hand_and_move_tools_until_it_closes() {
    let mut app = app_with_layer(64);
    let id = super::open(&mut app, Some("dropShadow")).unwrap();
    for tool in [Tool::Hand, Tool::Move] {
        app.ui.tool = tool;
        assert_eq!(canvas_drag_hint(&app), Some("Click and drag to reposition the effect."), "{tool:?}");
        assert!(matches!(canvas_input::armed(&app), Some(DialogPick::ShadowDrag)));
    }
    app.ui.tool = Tool::Brush;
    assert_eq!(canvas_drag_hint(&app), None, "the Brush keeps its own options");
    app.ui.tool = Tool::Move;
    cancel(&mut app, id);
    assert_eq!(app.ui.tool, Tool::Move, "the active tool is kept");
    assert_eq!(canvas_drag_hint(&app), None, "the hint goes with the dialog");
}
