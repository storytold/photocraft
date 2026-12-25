use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::document_display::CanvasHost;
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn floating_documents() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1450.0, 850.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.background_jobs = false;
        for name in ["First", "Second", "Drawing"] {
            app.run("file.new", json!({"name": name, "width": 480, "height": 400})).unwrap();
        }
        app.ui.tool = Tool::Lasso;
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatAllInWindows", json!({})).unwrap();
    let windows = &mut h.state_mut().ui.document_windows.floating;
    assert_eq!(windows.len(), 3);
    for ((_, rect), x) in windows.iter_mut().zip([80.0, 490.0, 900.0]) {
        *rect = Rect::from_min_size(pos2(x, 160.0), vec2(380.0, 360.0));
    }
    h.run_steps(4);
    h
}

fn assert_only_one_outline(h: &AppHarness, canvas: Rect) {
    let outlines = h.query_all_by_label("Selection outline").map(|node| node.rect()).collect::<Vec<_>>();
    assert_eq!(outlines.len(), 1, "a live outline is exposed only on its canvas: {outlines:?}");
    assert!(canvas.contains(outlines[0].center()), "the outline is in the window that received the drag");
}

fn start_lasso(h: &mut AppHarness, keep_open: bool) {
    let host = CanvasHost::primary(h.state(), 2);
    let view = ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("the drawing window is shown").view;
    let point = |x, y| view.to_screen(craft::behavior::kurbo::Point::new(x, y));
    let start = point(210.0, 170.0);
    let button = |pos: Pos2, pressed, modifiers| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
    h.hover_at(start);
    h.run_steps(2);
    h.event(button(start, true, Modifiers::NONE));
    h.run_steps(1);
    for at in [point(270.0, 170.0), point(270.0, 230.0), point(210.0, 230.0)] {
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
    }

    assert_only_one_outline(h, view.rect);

    let end = point(210.0, 230.0);
    if keep_open {
        h.event(Event::ModifiersChanged(Modifiers::ALT));
        h.run_steps(1);
        h.event(button(end, false, Modifiers::ALT));
        h.run_steps(2);
        assert_only_one_outline(h, view.rect);
        assert!(h.state().session.documents()[2].doc.selection.is_none(), "holding Alt keeps the outline open");
    } else {
        h.event(button(end, false, Modifiers::NONE));
    }
}

fn assert_lasso_committed(h: &mut AppHarness) {
    h.run_steps(2);
    assert!(h.query_all_by_label("Selection outline").next().is_none(), "the open outline is gone after release");
    let documents = h.state().session.documents();
    assert!(documents[2].doc.selection.is_some(), "the drag commits a selection to its document");
    assert!(documents[..2].iter().all(|state| state.doc.selection.is_none()), "the other documents are unchanged");
}

#[test]
fn lasso_outline_stays_in_the_floating_window_that_received_the_drag() {
    let mut h = floating_documents();
    start_lasso(&mut h, false);
    assert_lasso_committed(&mut h);
}

#[test]
fn lasso_outline_stays_in_the_floating_window_between_straight_segments() {
    let mut h = floating_documents();
    start_lasso(&mut h, true);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    assert_lasso_committed(&mut h);
}

#[test]
fn closing_the_lasso_owner_ends_the_open_outline() {
    let mut h = floating_documents();
    start_lasso(&mut h, true);
    assert!(h.state().canvas_tools.selection.outline_open());

    let owner = h.state().session.documents()[2].doc.id;
    let ctx = h.ctx.clone();
    super::tabs::close_document(h.state_mut(), &ctx, owner);
    h.run_steps(2);

    assert_eq!(h.state().session.documents().len(), 2);
    assert!(!h.state().canvas_tools.selection.outline_open(), "the closed document's draft must no longer block the other canvases");
    assert!(h.query_all_by_label("Selection outline").next().is_none());
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(h.state().session.documents().iter().all(|state| state.doc.selection.is_none()));
}

#[test]
fn arranging_away_the_owning_canvas_ends_the_lasso_without_closing_the_document() {
    let mut h = floating_documents();
    let ctx = h.ctx.clone();
    for command in ["window.arrange.consolidateAllToTabs", "window.arrange.floatAllInWindows"] {
        if h.state().ui.document_windows.floating.is_empty() {
            h.state_mut().session.set_active(2);
            h.run_steps(2);
        }
        start_lasso(&mut h, true);
        assert!(h.state().canvas_tools.selection.outline_open());
        crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
        h.run_steps(2);

        assert_eq!(h.state().session.documents().len(), 3);
        assert!(!h.state().canvas_tools.selection.outline_open(), "{command} removes the canvas that owns the outline");
        assert!(h.query_all_by_label("Selection outline").next().is_none());
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.run_steps(2);
        assert!(h.state().session.documents().iter().all(|state| state.doc.selection.is_none()));
    }
}

#[test]
fn closing_another_document_keeps_the_lasso_on_its_window() {
    let mut h = floating_documents();
    start_lasso(&mut h, true);
    let other = h.state().session.documents()[0].doc.id;
    let ctx = h.ctx.clone();
    super::tabs::close_document(h.state_mut(), &ctx, other);
    h.run_steps(2);

    assert_eq!(h.state().session.documents().len(), 2);
    let owner = CanvasHost::primary(h.state(), 1);
    let view = ToolHost::shown_space(&h.ctx, owner.canvas_id()).expect("the drawing window is still shown").view;
    assert_only_one_outline(&h, view.rect);
}

#[test]
fn hiding_the_owning_canvas_ends_the_open_outline() {
    let mut h = floating_documents();
    start_lasso(&mut h, true);
    assert!(h.state().canvas_tools.selection.outline_open());

    // Full Screen Mode with every document floating shows only the active one, in the main document area.
    h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
    h.run_steps(3);

    assert!(!h.state().canvas_tools.selection.outline_open(), "the outline's canvas is no longer shown");
    assert!(h.query_all_by_label("Selection outline").next().is_none());
}

/// Clicks an open outline with `tool` in the drawing window, then moves the pointer over another window.
fn click_outline(h: &mut AppHarness, tool: Tool) {
    h.state_mut().ui.tool = tool;
    h.run_steps(2);
    let host = CanvasHost::primary(h.state(), 2);
    let view = ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("the drawing window is shown").view;
    let point = |x, y| view.to_screen(craft::behavior::kurbo::Point::new(x, y));
    let button = |pos: Pos2, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    for at in [point(210.0, 170.0), point(300.0, 190.0), point(240.0, 260.0)] {
        h.event(Event::PointerMoved(at));
        h.run_steps(1);
        h.event(button(at, true));
        h.run_steps(1);
        h.event(button(at, false));
        // A step is a quarter of a second, so the next click is not a double-click, which closes the outline.
        h.run_steps(2);
    }
    h.event(Event::PointerMoved(point(200.0, 240.0)));
    h.run_steps(2);
    assert!(h.state().canvas_tools.selection.outline_open(), "{tool:?}: the clicks leave the outline open");
    assert_only_one_outline(h, view.rect);

    let other = CanvasHost::primary(h.state(), 0);
    let other = ToolHost::shown_space(&h.ctx, other.canvas_id()).expect("the first window is shown").view.rect;
    h.event(Event::PointerMoved(other.center()));
    h.run_steps(2);
    assert_only_one_outline(h, view.rect);
}

#[test]
fn click_outlines_stay_in_the_floating_window_that_received_the_clicks() {
    for tool in [Tool::PolygonLasso, Tool::MagneticLasso] {
        let mut h = floating_documents();
        click_outline(&mut h, tool);
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert!(!h.state().canvas_tools.selection.outline_open(), "{tool:?}: Enter closes the outline");
        let documents = h.state().session.documents();
        assert!(documents[2].doc.selection.is_some(), "{tool:?}: Enter selects in the document the outline began in");
        assert!(documents[..2].iter().all(|state| state.doc.selection.is_none()), "{tool:?}: the other documents are unchanged");
    }
}

#[test]
fn hiding_the_owning_canvas_ends_a_click_outline() {
    for tool in [Tool::PolygonLasso, Tool::MagneticLasso] {
        let mut h = floating_documents();
        click_outline(&mut h, tool);
        // Full Screen Mode with every document floating shows only the active one, in the main document area.
        h.state_mut().ui.view.screen_mode = craft::ui::shell::ScreenMode::FullScreen;
        h.run_steps(3);
        assert!(!h.state().canvas_tools.selection.outline_open(), "{tool:?}: the outline's canvas is no longer shown");
        assert!(h.query_all_by_label("Selection outline").next().is_none());
    }
}

/// Outline Fill draws the Lasso's outline, Alt-click segments included, so it keeps to its window too.
#[test]
fn outline_fill_outline_stays_in_the_floating_window_between_straight_segments() {
    let mut h = floating_documents();
    h.state_mut().ui.tool = Tool::OutlineFill;
    h.run_steps(2);
    start_lasso(&mut h, true);
    let steps = |h: &AppHarness| h.state().session.documents().iter().map(|state| state.history.past_len()).collect::<Vec<_>>();
    let before = steps(&h);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(2);
    assert!(h.query_all_by_label("Selection outline").next().is_none(), "letting go of Alt fills and ends the outline");
    let after = steps(&h);
    assert!(after[2] > before[2], "the outline fills its own document");
    assert_eq!(after[..2], before[..2], "the other documents are unchanged");
}

/// #26498: an open Polygonal or Magnetic Lasso outline hides the ants only in the canvas that draws it; another
/// document's window keeps showing its selection.
#[test]
fn an_open_click_outline_hides_the_ants_only_in_its_own_window() {
    use super::document_display::ants_shown;
    for tool in [Tool::PolygonLasso, Tool::MagneticLasso] {
        let mut h = floating_documents();
        click_outline(&mut h, tool);
        let app = h.state();
        let (owner, other) = (CanvasHost::primary(app, 2), CanvasHost::primary(app, 0));
        assert!(owner.window.is_some() && owner.window != other.window, "{tool:?}: the documents float in their own windows");
        assert_eq!(ants_shown(app, owner.idx, owner.window), None, "{tool:?}: the outline's canvas hides the selection it replaces");
        assert!(ants_shown(app, other.idx, other.window).is_some(), "{tool:?}: another document's window keeps its ants");
    }
}
