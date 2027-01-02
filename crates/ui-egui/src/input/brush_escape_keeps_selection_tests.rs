//! With the Brush (#17609), the Content-Aware Move tool (#33338), a marquee (#33060) or the Lasso (#34073) and
//! nothing in progress, Escape leaves the selection alone and adds no History state. It still resets a rotated
//! view and leaves Full Screen Mode first; tools not in `keeps_selection` (`shortcuts.rs`) keep the idle
//! Escape deselect (#2674).

use egui::{Key, Modifiers};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

/// A 60x50 document with a selection of 10,10 - 50,40 and `tool` active, its canvas shown.
pub(super) fn selected(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 50})).unwrap();
    select(&mut app);
    app.ui.tool = tool;
    testing::shown(&mut app);
    app
}

fn select(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 40, "height": 30})).unwrap();
}

pub(super) fn selection_bounds(app: &PhotocraftApp) -> Option<photocraft_geom::Rect> {
    app.session.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

pub(super) fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

pub(super) fn escape(app: &mut PhotocraftApp) {
    testing::key(app, Key::Escape, Modifiers::NONE);
}

pub(super) const SELECTED: photocraft_geom::Rect = photocraft_geom::Rect { x0: 10, y0: 10, x1: 50, y1: 40 };

#[test]
fn brush_escape_keeps_the_selection_and_adds_no_history_state() {
    let mut app = selected(Tool::Brush);
    let steps = history(&app);
    escape(&mut app);
    assert_eq!(selection_bounds(&app), Some(SELECTED), "the selection stays");
    assert_eq!(history(&app), steps, "no Deselect state");
    escape(&mut app);
    assert_eq!(selection_bounds(&app), Some(SELECTED), "a second Escape changes nothing either");
    // #33404: the Blur tool too.
    app.ui.tool = Tool::Blur;
    testing::frame(&mut app);
    escape(&mut app);
    assert_eq!(selection_bounds(&app), Some(SELECTED), "Blur keeps the selection");
    assert_eq!(history(&app), steps, "Blur adds no Deselect state");
    // #33338: the Content-Aware Move tool too.
    app.ui.tool = Tool::ContentAwareMove;
    testing::frame(&mut app);
    escape(&mut app);
    assert_eq!(selection_bounds(&app), Some(SELECTED), "Content-Aware Move keeps the selection");
    assert_eq!(history(&app), steps, "Content-Aware Move adds no Deselect state");
    assert!(!app.ui.status_error, "no error: {}", app.ui.status);
    // #33502: the Dodge tool too.
    app.ui.tool = Tool::Dodge;
    testing::frame(&mut app);
    escape(&mut app);
    assert_eq!(selection_bounds(&app), Some(SELECTED), "Dodge keeps the selection");
    assert_eq!(history(&app), steps, "Dodge adds no Deselect state");
}

#[test]
fn brush_escape_still_resets_a_rotated_view_and_leaves_full_screen() {
    let mut app = selected(Tool::Brush);
    app.ui.views[0].rotation = 40.0;
    escape(&mut app);
    assert_eq!(app.ui.views[0].rotation, 0.0, "the rotated view is reset");
    app.ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    testing::frame(&mut app);
    escape(&mut app);
    assert_eq!(app.ui.view.screen_mode, craft::ui::shell::ScreenMode::Standard, "full screen is left");
    assert_eq!(selection_bounds(&app), Some(SELECTED), "the selection stays");
}

/// #33060, #34073: an idle Escape with a marquee tool or the Lasso changes nothing.
#[test]
fn marquee_and_lasso_escape_keeps_the_selection_and_adds_no_history_state() {
    let mut app = selected(Tool::RectMarquee);
    let steps = history(&app);
    for tool in [Tool::RectMarquee, Tool::EllipseMarquee, Tool::SingleRowMarquee, Tool::SingleColumnMarquee, Tool::Lasso] {
        app.ui.tool = tool;
        testing::frame(&mut app);
        escape(&mut app);
        assert_eq!(selection_bounds(&app), Some(SELECTED), "{tool:?}: the selection stays");
        assert_eq!(history(&app), steps, "{tool:?}: no Deselect state");
    }
}

#[test]
fn other_tools_still_deselect_on_escape() {
    // The Polygonal and the Magnetic Lasso are not on the list: only the Lasso was measured (#34073).
    let mut app = selected(Tool::Eyedropper);
    for tool in [Tool::Eyedropper, Tool::PolygonLasso, Tool::MagneticLasso] {
        select(&mut app);
        app.ui.tool = tool;
        testing::frame(&mut app);
        assert_eq!(selection_bounds(&app), Some(SELECTED), "{tool:?}: selected before Escape");
        escape(&mut app);
        assert_eq!(selection_bounds(&app), None, "{tool:?}: Escape deselects as before");
    }
}
