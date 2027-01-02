//! #12736: the Convert Point tool's History steps read "Change Anchor Point" (a click or drag on
//! an anchor) and "Corner Drag" (a handle drag), as in the reference. Direct Selection, the Pen's
//! ⌥ conversion and the Curvature Pen's double-click (#12752) have names of their own.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    app
}

/// A square work path; knot 1 at (120, 40) is smooth with handles at (100, 40) and (140, 40).
fn with_path(app: &mut PhotocraftApp) {
    let path = json!({"subpaths": [{"closed": true, "knots": [
        [40, 40],
        {"anchor": [120, 40], "in": [100, 40], "out": [140, 40], "smooth": true},
        [120, 120],
        [40, 120],
    ]}]});
    app.run("path.set", json!({"name": "work", "path": path})).unwrap();
}

pub(super) fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    testing::press(app, from, mods);
    testing::move_to(app, to, mods);
    testing::release(app, to, mods);
}

pub(super) fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    testing::click(app, at, mods);
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// Runs `gesture` and returns the History steps it added.
pub(super) fn added(app: &mut PhotocraftApp, gesture: impl FnOnce(&mut PhotocraftApp)) -> Vec<String> {
    let n = names(app).len();
    gesture(app);
    names(app).split_off(n)
}

/// `tool` with the smooth anchor selected so its handles show: a Direct Selection click, which is a ⌘-click in
/// the other tools (a selection made with another tool is dropped when the Pen is taken).
fn with_shown_handles(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = app(tool);
    with_path(&mut app);
    let mods = if tool == Tool::DirectSelection { Modifiers::NONE } else { Modifiers::COMMAND };
    click(&mut app, [120.0, 40.0], mods);
    assert_eq!(app.ui.direct_selection.anchors, vec![[0, 1]]);
    app
}

#[test]
fn convert_point_handle_drags_are_corner_drag() {
    let mut app = with_shown_handles(Tool::ConvertPoint);
    for mods in [Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(added(&mut app, |a| drag(a, [140.0, 40.0], [140.0, 70.0], mods)), ["Corner Drag"], "{mods:?}");
        assert!(app.session.undo());
        click(&mut app, [120.0, 40.0], Modifiers::COMMAND);
    }
    assert_eq!(added(&mut app, |a| drag(a, [140.0, 40.0], [140.0, 70.0], Modifiers::NONE)), ["Corner Drag"]);
    let k = app.session.active().unwrap().doc.work_path.clone().unwrap().subpaths[0].knots[1];
    assert!(!k.smooth && k.in_ctrl == photocraft_geom::Point::new(100.0, 40.0), "the handle moved alone: {k:?}");
    let click_anchor = added(&mut app, |a| click(a, [120.0, 40.0], Modifiers::NONE));
    assert_eq!(click_anchor, ["Change Anchor Point"], "click on an anchor with broken handles");
}

#[test]
fn other_tools_keep_their_step_names() {
    let mut app = with_shown_handles(Tool::ConvertPoint);
    let direct = added(&mut app, |a| drag(a, [140.0, 40.0], [140.0, 70.0], Modifiers::COMMAND));
    assert_eq!(direct, ["Drag Control Point"], "Convert Point ⌘ is Direct Selection");
    assert!(app.session.undo());
    app.ui.tool = Tool::Pen;
    click(&mut app, [120.0, 40.0], Modifiers::COMMAND);
    assert_eq!(added(&mut app, |a| drag(a, [140.0, 40.0], [140.0, 70.0], Modifiers::ALT)), ["Drag Control Point"], "Pen ⌥ on a handle");

    assert_eq!(added(&mut app, |a| click(a, [120.0, 40.0], Modifiers::ALT)), ["Convert Point"], "Pen ⌥-click");
    assert_eq!(added(&mut app, |a| drag(a, [40.0, 120.0], [40.0, 140.0], Modifiers::ALT)), ["Convert Point"], "Pen ⌥-drag");
    app.ui.tool = Tool::CurvaturePen;
    let toggled = added(&mut app, |a| testing::double_click(a, [120.0, 120.0], Modifiers::NONE));
    assert_eq!(toggled, ["Drag Anchor Point", "Toggle Corner Point"], "Curvature Pen double-click");
}
