//! #12744: the Convert Point tool's right-click opens the same path menu as the Delete Anchor
//! Point tool's (#12771), with no Convert Point entry. The shared steps live in
//! `delete_anchor_menu_tests`.

use egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;

use super::delete_anchor_menu_tests::{saved, setup, steps};
use super::tests::{harness, right_click, screen_of};
use crate::canvas::{ToolEvent, tool_event};
use crate::direct_select::PathRef;
use crate::state::Tool;

/// Every anchor selected (a Direct Selection marquee), then Delete Anchor Point from the menu on
/// (300,300): the anchors shift, so no old anchor index stays selected, as after a Delete Anchor
/// Point click: `app.run` drops a Direct Selection whose revision moved on (`cancel_stale`).
#[test]
fn deleting_from_the_menu_leaves_no_shifted_anchor_selected() {
    let mut app = setup(Tool::DirectSelection);
    tool_event(&mut app, ToolEvent::Down { x: 50.0, y: 250.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 750.0, y: 550.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 750.0, y: 550.0 }, Modifiers::NONE);
    assert!(app.ui.direct_selection.anchors.len() > 3, "every anchor is selected");
    app.ui.tool = Tool::ConvertPoint;
    let mut h = harness(app);
    assert!(!h.state().ui.direct_selection.anchors.is_empty(), "Convert Point keeps the selection");
    let p = screen_of(h.state(), [300.0, 300.0]);
    right_click(&mut h, p, Modifiers::NONE);
    // Chosen without a frame after it, which would drop a selection with no owner, as for a click.
    let ctx = h.ctx.clone();
    super::choose(h.state_mut(), &ctx, "path.deleteAnchor");
    assert_eq!(saved(h.state()).subpaths[0].knots.len(), 3, "the anchor is gone");
    let ds = &h.state().ui.direct_selection;
    assert!(ds.target.is_none_or(|t| t == PathRef::Saved(0)), "the selection is on no other path");
    assert!(ds.anchors.is_empty(), "no stale anchor index: {:?}", ds.anchors);
}

/// #33386: the closing menu gives the keyboard back to the deleted anchor's index, which is the next anchor's by then.
/// No anchor is selected after it, by a click on the row or by the control channel's choice, so an arrow moves nothing.
#[test]
fn no_anchor_is_selected_once_the_menu_deleted_one() {
    for (tool, by_click) in [(Tool::ConvertPoint, true), (Tool::ConvertPoint, false), (Tool::DirectSelection, true), (Tool::AddAnchorPoint, false)] {
        let mut app = setup(tool);
        // Direct Selection's menu has the point entry over an unlocked pixel layer only.
        app.run("layer.new.layer", serde_json::json!({})).unwrap();
        crate::canvas::testing::click(&mut app, [300.0, 300.0], Modifiers::NONE);
        assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]], "{tool:?}: the click selects the corner");
        let mut h = harness(app);
        let p = screen_of(h.state(), [300.0, 300.0]);
        right_click(&mut h, p, Modifiers::NONE);
        if by_click {
            h.get_by_label("Delete Anchor Point").click();
        } else {
            let ctx = h.ctx.clone();
            super::choose(h.state_mut(), &ctx, "path.deleteAnchor");
        }
        h.run_steps(3);
        let (path, n) = (saved(h.state()), steps(h.state()));
        assert_eq!(path.subpaths[0].knots.len(), 3, "{tool:?}, click {by_click}: the corner is gone");
        let ds = &h.state().ui.direct_selection;
        assert!(ds.anchors.is_empty(), "{tool:?}, click {by_click}: selected {:?}", ds.anchors);
        h.key_press(Key::ArrowRight);
        h.run_steps(2);
        assert_eq!(saved(h.state()), path, "{tool:?}, click {by_click}: the arrow moves nothing");
        assert_eq!(steps(h.state()), n, "{tool:?}, click {by_click}: and adds no step");
        if tool == Tool::DirectSelection {
            let (command, params) = crate::vector_ui::delete_key_edits_path(h.state()).expect("Delete edits the path");
            h.state_mut().run(command, params).unwrap();
            let square = &saved(h.state()).subpaths[0];
            let left: Vec<_> = square.knots.iter().map(|k| (k.anchor.x, k.anchor.y)).collect();
            assert!(!square.closed, "Delete opens the path where the corner was");
            assert_eq!(left, [(300.0, 500.0), (100.0, 500.0), (100.0, 300.0)], "and keeps the three anchors");
        }
    }
}
