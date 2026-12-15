//! #19825: dragging a new paragraph box snaps its moving corner through the canvas host.

use craft::behavior::Axis;
use craft::behavior::geometry::SnapLine;
use craft::behavior::kurbo::Point;
use craft::ui::canvas::ToolHost;
use egui::{Event, Modifiers, PointerButton, Pos2, Shape};
use egui_kittest::Harness;
use photocraft_doc::text::TextShape;
use serde_json::json;

use super::super::{commit, host::type_text};
use crate::canvas::document_display::CanvasHost;
use crate::canvas::{ToolEvent, testing, tool_event, tool_event_response};
use crate::{PhotocraftApp, Tool};

fn app(tool: Tool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app.ui.views[0].zoom = 1.0;
    app.ui.views[0].clear_pending();
    app.ui.tool = tool;
    app.ui.extras.snap = true;
    app.ui.extras.guides = true;
    app.ui.extras.lock_guides = true;
    app.ui.view.extras = true;
    app.ui.view.show.canvas_guides = true;
    app.ui.view.snap_to.guides = true;
    app.ui.view.snap_to.grid = false;
    app.ui.view.snap_to.layers = false;
    app.ui.view.snap_to.document_bounds = false;
    app
}

fn guide(app: &mut PhotocraftApp, orientation: &str, position: f64) {
    app.session.execute("view.newGuide", json!({"orientation": orientation, "position": position})).unwrap();
}

fn down(app: &mut PhotocraftApp, [x, y]: [f64; 2], modifiers: Modifiers) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, modifiers);
}

fn moved(app: &mut PhotocraftApp, [x, y]: [f64; 2], modifiers: Modifiers) -> Vec<SnapLine> {
    tool_event_response(app, ToolEvent::Move { x, y, pressure: 1.0 }, modifiers).snapped
}

fn up(app: &mut PhotocraftApp, [x, y]: [f64; 2], modifiers: Modifiers) {
    tool_event(app, ToolEvent::Up { x, y }, modifiers);
}

fn text(app: &PhotocraftApp) -> &photocraft_doc::TextLayer {
    let edit = app.ui.text_edit.as_ref().expect("the pointer opened the text editor");
    let st = app.session.active().unwrap();
    super::text_layer(&st.doc, photocraft_doc::LayerId(edit.layer)).expect("the new layer is live Type")
}

fn box_geometry(app: &PhotocraftApp) -> [f64; 4] {
    let text = text(app);
    let TextShape::Box { width, height, .. } = text.shape else { panic!("a paragraph box was expected") };
    [text.transform.m[4], text.transform.m[5], f64::from(width), f64::from(height)]
}

fn has_line(lines: &[SnapLine], axis: Axis, position: f64) -> bool {
    lines.iter().any(|line| line.along == axis && line.position == position)
}

fn paints_outline(shape: &Shape, expected: &[Pos2; 4]) -> bool {
    match shape {
        Shape::Path(path) => {
            path.closed && path.points.len() == expected.len() && path.points.iter().zip(expected).all(|(actual, expected)| actual.distance(*expected) < 0.01)
        }
        Shape::Vec(shapes) => shapes.iter().any(|shape| paints_outline(shape, expected)),
        Shape::PaintChunk(chunk) => chunk.iter().any(|shape| paints_outline(&shape.shape, expected)),
        _ => false,
    }
}

fn draws_box(output: &egui::FullOutput, start: Pos2, end: Pos2) -> bool {
    let corners = [start, Pos2::new(end.x, start.y), end, Pos2::new(start.x, end.y)];
    output.shapes.iter().any(|shape| paints_outline(&shape.shape, &corners))
}

fn assert_preview(app: &mut PhotocraftApp, [x0, y0]: [f64; 2], [x1, y1]: [f64; 2]) {
    app.canvas_tools.frames.as_mut().unwrap().record_paint();
    testing::frame(app);
    let mut paint = app.canvas_tools.frames.as_mut().unwrap().take_paint().unwrap();
    paint.textures_delta.clear();
    let expected = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|point| testing::to_screen(app, point));
    assert!(paint.shapes.iter().any(|shape| paints_outline(&shape.shape, &expected)), "the held outline has corners {expected:?}");
}

#[test]
fn paragraph_drag_keeps_its_document_anchor_through_autoscroll() {
    use crate::app::framework::BuildApp;

    let mut app = app(Tool::Type);
    app.ui.extras.snap = false;
    app.ui.views[0].zoom = 8.0;
    app.ui.views[0].center = [200.0, 150.0];
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(640.0, 480.0)).with_step_dt(1.0 / 60.0).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let view = testing::view(h.state()).unwrap();
    let anchor = Point::new(190.0, 140.0);
    let start = view.to_screen(anchor);
    let edge = view.rect.max + egui::vec2(25.0, 25.0);
    h.hover_at(start);
    h.run_steps(1);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    h.hover_at(edge);
    h.run_steps(5);
    let end = view.rect.center() + egui::vec2(120.0, 80.0);
    h.hover_at(end);
    h.run_steps(2);
    let scrolled = testing::view(h.state()).unwrap();
    assert_ne!(scrolled.center, view.center, "the edge drag must pan the camera");
    assert!(draws_box(h.output(), scrolled.to_screen(anchor), end));
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let span = scrolled.to_doc(end) - anchor;
    assert_eq!(box_geometry(h.state()), [anchor.x, anchor.y, span.x.round(), span.y.round()]);
}

#[test]
fn fractional_press_keeps_its_anchor_and_the_released_edge_matches_the_guides() {
    let mut app = app(Tool::Type);
    guide(&mut app, "vertical", 26.0);
    guide(&mut app, "vertical", 150.25);
    guide(&mut app, "horizontal", 144.75);
    let start = [22.625, 30.625];
    let states = app.session.active().unwrap().history.entries().len();
    down(&mut app, start, Modifiers::NONE);
    let free = [120.0, 120.0];
    assert!(moved(&mut app, free, Modifiers::NONE).is_empty());
    assert_preview(&mut app, start, free);
    let lines = moved(&mut app, [145.0, 140.0], Modifiers::NONE);
    assert!(has_line(&lines, Axis::Y, 150.25) && has_line(&lines, Axis::X, 144.75), "{lines:?}");
    assert!(!has_line(&lines, Axis::Y, 26.0), "the press does not snap");

    assert_preview(&mut app, start, [150.25, 144.75]);
    let held = &app.canvas_tools.last_response.as_ref().unwrap().snapped;
    assert!(has_line(held, Axis::Y, 150.25) && has_line(held, Axis::X, 144.75), "the held preview also reports its guides");
    assert!(moved(&mut app, free, Modifiers::NONE).is_empty());
    assert_preview(&mut app, start, free);
    // The release itself finds the same guides again, even after leaving their reach.
    up(&mut app, [146.0, 141.0], Modifiers::NONE);
    assert_eq!(box_geometry(&app), [22.625, 30.625, 127.625, 114.125]);
    testing::frame(&mut app);
    assert!(app.canvas_tools.last_response.as_ref().unwrap().snapped.is_empty(), "no guide remains without the drag");

    let layer = photocraft_doc::LayerId(app.ui.text_edit.as_ref().unwrap().layer);
    type_text(&mut app, "Hi");
    commit(&mut app);
    let history = app.session.active().unwrap().history.entries();
    assert_eq!(history.len(), states + 1);
    assert_eq!(history.last().map(String::as_str), Some("New Type Layer"));
    app.run("edit.undo", json!({})).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!(super::text_layer(doc, layer).is_none(), "one undo removes the new box");
}

#[test]
fn paragraph_box_in_a_new_document_window_snaps_to_its_guides() {
    let mut app = app(Tool::Type);
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = false;
    guide(&mut app, "vertical", 150.25);
    guide(&mut app, "horizontal", 144.75);
    guide(&mut app, "vertical", 214.0);
    guide(&mut app, "horizontal", 174.0);
    guide(&mut app, "vertical", 22.625);
    // Run the whole app so the main canvas can apply View > 200% before New Window takes over the document.
    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .with_pixels_per_point(1.0)
        .with_context(app.ctx().clone())
        .with_max_steps(64)
        .build_eframe(move |_cc| app);
    h.run_steps(4);
    let ctx = h.ctx.clone();
    let primary = CanvasHost::primary(h.state(), 0);
    crate::menus::invoke(h.state_mut(), &ctx, "view.twoHundredPercent", json!({})).unwrap();
    h.run_steps(6);
    let primary_view = ToolHost::shown_space(&h.ctx, primary.canvas_id()).expect("the primary canvas was shown").view;
    assert_eq!(primary_view.zoom, 2.0);

    // A second view of the document in a window of its own, as the primary view keeps its camera.
    let document = h.state().session.documents()[0].doc.id;
    let key = h.state_mut().ui.extra_views.mint(document);
    let window = h.state_mut().ui.document_windows.new_window_for(&key, egui::Rect::from_min_size(egui::pos2(100.0, 80.0), egui::vec2(600.0, 500.0)));
    let mut window_view = h.state().ui.views[0].clone();
    window_view.center = [200.0, 150.0];
    window_view.zoom = 1.0;
    window_view.clear_pending();
    h.state_mut().ui.extra_views.insert(key, window_view);
    let host = CanvasHost { idx: 0, window: Some(window), view: key.view };
    assert!(!host.is_primary(h.state()));

    h.run_steps(6);
    let view = ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("the secondary canvas was shown").view;
    assert_eq!(view.zoom, 1.0);
    // The main area no longer draws this document while the extra window shows it.
    assert_eq!(h.state().ui.views[0].zoom, 2.0, "the primary view keeps its camera");
    let anchor = Point::new(100.0, 80.0);
    let (start, end) = (view.to_screen(anchor), view.to_screen(Point::new(145.0, 140.0)));
    assert!(view.rect.contains(start) && view.rect.contains(end));
    let layers = h.state().session.active().unwrap().doc.walk().len();

    h.event(Event::PointerMoved(start));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(ToolHost::in_gesture(&h.ctx, host.canvas_id()), "the press reached the secondary Type canvas");
    assert!(!ToolHost::in_gesture(&h.ctx, primary.canvas_id()), "the primary canvas did not take the press");
    let press = h.state().canvas_tools.type_tool.press.expect("Type kept the secondary press");
    assert!((press.point.x - anchor.x).abs() < 0.01 && (press.point.y - anchor.y).abs() < 0.01, "{press:?} should match {anchor:?}");

    h.event(Event::PointerMoved(end));
    h.run_steps(1);
    assert!(ToolHost::in_gesture(&h.ctx, host.canvas_id()), "the secondary canvas still owns the drag");
    assert_eq!(h.state().canvas_tools.type_tool.press, Some(press), "moving preserves the original press");
    assert!(h.state().ui.text_edit.is_none(), "the box only creates a layer at release");
    assert!(draws_box(h.output(), start, view.to_screen(Point::new(150.25, 144.75))), "the preview follows the guides in the receiving window");

    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    assert!(!ToolHost::in_gesture(&h.ctx, host.canvas_id()), "the secondary gesture ended on release");
    assert_eq!(h.state().session.active().unwrap().doc.walk().len(), layers + 1, "the release created one text layer");

    let [x, y, width, height] = box_geometry(h.state());
    for (actual, expected) in [(x, 100.0), (y, 80.0), (x + width, 150.25), (y + height, 144.75)] {
        assert!((actual - expected).abs() < 0.01, "{actual} should match {expected}");
    }

    commit(h.state_mut());
    h.run_steps(2);
    let view = ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("the secondary canvas was shown").view;
    assert_eq!(view.zoom, 1.0);
    let start = view.to_screen(Point::new(210.0, 170.0));
    let end = view.to_screen(Point::new(213.0, 173.0));
    assert!(view.rect.contains(start) && view.rect.contains(end));
    h.event(Event::PointerMoved(start));
    h.run_steps(2);
    h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    assert!(ToolHost::in_gesture(&h.ctx, host.canvas_id()));
    h.event(Event::PointerMoved(end));
    h.run_steps(1);
    assert!(ToolHost::in_gesture(&h.ctx, host.canvas_id()));
    // Three points on each axis stays below the threshold even though the diagonal exceeds four.
    for corner in [Point::new(213.0, 173.0), Point::new(214.0, 173.0), Point::new(213.0, 174.0), Point::new(214.0, 174.0)] {
        assert!(!draws_box(h.output(), start, view.to_screen(corner)), "a small drag has no raw or snapped outline");
    }
    h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    let point = text(h.state());
    assert_eq!(point.shape, TextShape::Point);
    assert_eq!([point.transform.m[4], point.transform.m[5]], [210.0, 170.0], "a click keeps its press point");

    assert_fractional_box_drags(&mut h, host, key);
}

fn assert_fractional_box_drags(h: &mut Harness<'static, Box<PhotocraftApp>>, host: CanvasHost, key: crate::state::ViewKey) {
    for (zoom, snap, anchor, raw, corner) in [
        (8.0, true, Point::new(22.0, 30.0), Point::new(22.75, 31.0), Point::new(22.625, 31.0)),
        // Five screen points on each axis draw a 0.3125 × 0.3125 box at 1600%.
        (16.0, false, Point::new(40.25, 50.125), Point::new(40.5625, 50.4375), Point::new(40.5625, 50.4375)),
    ] {
        commit(h.state_mut());
        h.state_mut().ui.extras.snap = snap;
        // Wherever the window's view is kept: working in the window made it the document's front view.
        let window_view = crate::canvas::document_windows::view_mut(h.state_mut(), key).unwrap();
        window_view.center = [anchor.x as f32, anchor.y as f32];
        window_view.zoom = zoom;
        window_view.clear_pending();
        h.run_steps(6);
        let view = ToolHost::shown_space(&h.ctx, host.canvas_id()).expect("the secondary canvas was shown").view;
        assert_eq!(view.zoom, f64::from(zoom));
        let main = crate::canvas::document_windows::view_of(h.state(), crate::state::ViewKey::first(key.doc)).expect("the main view");
        assert_eq!(main.zoom, 2.0, "the main view keeps its zoom");

        let (start, end) = (view.to_screen(anchor), view.to_screen(raw));
        assert!(view.rect.contains(start) && view.rect.contains(end));
        h.event(Event::PointerMoved(start));
        h.run_steps(2);
        h.event(Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        assert!(ToolHost::in_gesture(&h.ctx, host.canvas_id()));
        h.event(Event::PointerMoved(end));
        h.run_steps(1);
        assert!(draws_box(h.output(), start, view.to_screen(corner)), "the fractional preview at zoom {zoom} keeps its drawn box");

        h.event(Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
        let expected = [anchor.x, anchor.y, corner.x - anchor.x, corner.y - anchor.y];
        for (actual, expected) in box_geometry(h.state()).into_iter().zip(expected) {
            assert!((actual - expected).abs() < 0.01, "at zoom {zoom}, {actual} should match {expected}");
        }
    }
}

#[test]
fn ctrl_during_drag_and_vertical_type_and_snap_off_keep_their_raw_box() {
    use craft::host::target::Os;
    use craft::ui::testing::windows::set_os;

    // Control suspends snapping live while dragging on every platform (on macOS a Control press is
    // a secondary click, and on Windows/Linux Ctrl at press is the Move stand-in once no text
    // session is open).
    for (os, ctrl) in [(Os::Mac, Modifiers::CTRL), (Os::Linux, Modifiers::COMMAND), (Os::Windows, Modifiers::COMMAND)] {
        let mut app = app(Tool::Type);
        set_os(app.ctx(), os);
        guide(&mut app, "vertical", 150.0);
        guide(&mut app, "horizontal", 144.0);
        down(&mut app, [22.0, 30.0], Modifiers::NONE);
        let lines = moved(&mut app, [145.0, 140.0], ctrl);
        assert!(lines.is_empty(), "{os:?}: holding Control during the drag suspends snapping: {lines:?}");
        assert_preview(&mut app, [22.0, 30.0], [145.0, 140.0]);
        up(&mut app, [145.0, 140.0], ctrl);
        assert_eq!(box_geometry(&app), [22.0, 30.0, 123.0, 110.0], "{os:?}: raw box while Control is held");

        // Releasing Control before mouse-up resumes snapping live.
        let mut resume = app_with_guides(Tool::Type, true);
        set_os(resume.ctx(), os);
        down(&mut resume, [22.0, 30.0], Modifiers::NONE);
        assert!(moved(&mut resume, [145.0, 140.0], ctrl).is_empty(), "{os:?}: Control suppresses guides");
        let lines = moved(&mut resume, [145.0, 140.0], Modifiers::NONE);
        assert!(has_line(&lines, Axis::Y, 150.0) && has_line(&lines, Axis::X, 144.0), "{os:?}: releasing Control restores guides: {lines:?}");
        up(&mut resume, [145.0, 140.0], Modifiers::NONE);
        assert_eq!(box_geometry(&resume), [22.0, 30.0, 128.0, 114.0], "{os:?}: snapped box after releasing Control");

        // Holding Cmd/Ctrl at press with no text edit open hands off to the Move stand-in, not a new text box.
        let mut stand_in = app_with_guides(Tool::Type, true);
        set_os(stand_in.ctx(), os);
        down(&mut stand_in, [22.0, 30.0], Modifiers::COMMAND);
        let _ = moved(&mut stand_in, [145.0, 140.0], Modifiers::COMMAND);
        up(&mut stand_in, [145.0, 140.0], Modifiers::COMMAND);
        assert!(stand_in.ui.text_edit.is_none(), "{os:?}: Cmd/Ctrl press does not open a new text box");
    }

    for (tool, enabled) in [(Tool::Type, false), (Tool::VerticalType, true)] {
        let mut app = app_with_guides(tool, enabled);
        down(&mut app, [22.0, 30.0], Modifiers::NONE);
        let lines = moved(&mut app, [145.0, 140.0], Modifiers::NONE);
        assert!(lines.is_empty(), "{tool:?}, snap={enabled}: {lines:?}");
        up(&mut app, [145.0, 140.0], Modifiers::NONE);
        assert_eq!(box_geometry(&app), [22.0, 30.0, 123.0, 110.0], "{tool:?}, snap={enabled}");
    }
}

fn app_with_guides(tool: Tool, enabled: bool) -> Box<PhotocraftApp> {
    let mut app = app(tool);
    guide(&mut app, "vertical", 150.0);
    guide(&mut app, "horizontal", 144.0);
    app.ui.extras.snap = enabled;
    app
}

#[test]
fn nearby_targets_cannot_turn_a_raw_click_into_a_box_or_collapse_a_raw_box() {
    let mut click = app(Tool::Type);
    guide(&mut click, "vertical", 28.0);
    guide(&mut click, "horizontal", 38.0);
    down(&mut click, [22.0, 30.0], Modifiers::NONE);
    assert!(moved(&mut click, [24.0, 32.0], Modifiers::NONE).is_empty());
    up(&mut click, [24.0, 32.0], Modifiers::NONE);
    let text = text(&click);
    assert_eq!(text.shape, TextShape::Point);
    assert_eq!([text.transform.m[4], text.transform.m[5]], [22.0, 30.0]);

    for target in [22.0, 21.75] {
        let mut drag = app(Tool::Type);
        guide(&mut drag, "vertical", target);
        guide(&mut drag, "horizontal", 144.0);
        down(&mut drag, [22.0, 30.0], Modifiers::NONE);
        let lines = moved(&mut drag, [27.0, 140.0], Modifiers::NONE);
        assert!(!has_line(&lines, Axis::Y, target) && has_line(&lines, Axis::X, 144.0), "{lines:?}");
        up(&mut drag, [27.0, 140.0], Modifiers::NONE);
        assert_eq!(box_geometry(&drag), [22.0, 30.0, 5.0, 114.0]);
    }
}

#[test]
fn alt_drag_keeps_the_size_dialog_and_control_drag_still_snaps_with_smart_guides_hidden() {
    let mut alt = app(Tool::Type);
    guide(&mut alt, "vertical", 150.0);
    down(&mut alt, [22.0, 30.0], Modifiers::ALT);
    assert!(moved(&mut alt, [145.0, 140.0], Modifiers::ALT).is_empty());
    up(&mut alt, [145.0, 140.0], Modifiers::ALT);
    assert!(alt.ui.text_edit.is_none());
    assert!(alt.framework.dialogs.open_dialogs().iter().any(|dialog| dialog.key.as_deref().is_some_and(crate::paragraph_text_size::owns)));

    let mut control = app(Tool::Type);
    control.run("layer.new.layer", json!({"name": "Snap target"})).unwrap();
    control.run("select.rect", json!({"x": 150, "y": 80, "width": 30, "height": 170})).unwrap();
    control.run("edit.fill", json!({"contents": "black"})).unwrap();
    control.run("select.deselect", json!({})).unwrap();
    control.ui.view.snap_to.layers = true;
    control.ui.view.show.smart_guides = false;
    // The moving corner is near the target layer's left edge and centre, outside the Background's snap reach.
    let reply = testing::control(
        &mut control,
        "ui.pointer",
        json!({"events":[{"kind":"down","x":22,"y":30},{"kind":"move","x":145,"y":161},{"kind":"up","x":145,"y":161}]}),
    );
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(box_geometry(&control), [22.0, 30.0, 128.0, 135.0]);
}
