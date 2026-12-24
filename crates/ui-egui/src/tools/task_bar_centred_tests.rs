//! #28378: the selection's and Free Transform's task bars hang centred under the selection or the box, through the
//! real canvas, as long as there is room; near an edge they stay inside, and a moved or pinned bar keeps its place.

use egui::{Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// An 800 x 600 document that ran `commands`, at 100 % with its centre in the middle of the canvas.
fn harness(commands: &[(&str, Value)]) -> AppHarness {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    for (id, params) in commands {
        app.run(id, params.clone()).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.panels.context_task_bar = true;
    app.ui.tool = Tool::Move;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1400.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    look_at(&mut h, [400.0, 300.0]);
    h
}

/// Puts the document point `center` in the middle of the canvas at 100 %.
fn look_at(h: &mut AppHarness, center: [f64; 2]) {
    let view = &mut h.state_mut().ui.views[0];
    view.zoom = 1.0;
    view.center = center.map(|v| v as _);
    view.clear_pending();
    h.run_steps(4);
}

fn rect_params([x0, y0, x1, y1]: [i32; 4]) -> Value {
    json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})
}

fn selection(rect: [i32; 4]) -> AppHarness {
    harness(&[("select.rect", rect_params(rect))])
}

/// Free Transform on a layer whose pixels fill `rect`.
fn layer_box(rect: [i32; 4]) -> AppHarness {
    let mut h = harness(&[
        ("layer.new.layer", json!({})),
        ("select.rect", rect_params(rect)),
        ("edit.fill", json!({"color": "#ff0000"})),
        ("select.deselect", json!({})),
    ]);
    free_transform(&mut h);
    h
}

fn free_transform(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(6);
    assert!(h.state().ui.transform.is_some(), "the box is open");
}

/// The bar's rect on screen, as `ui.inspect` reports it.
fn bar(h: &mut AppHarness) -> Rect {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.inspect", json!({}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.inspect replies at once") };
    let bar = &reply["result"]["taskBar"];
    assert_eq!(bar["visible"], json!(true), "the task bar shows: {bar}");
    let v: Vec<f32> = bar["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    Rect::from_min_max(pos2(v[0], v[1]), pos2(v[2], v[3]))
}

/// The document rect `rect` on screen.
fn on_screen(h: &AppHarness, [x0, y0, x1, y1]: [i32; 4]) -> Rect {
    let at = |x: i32, y: i32| crate::canvas::testing::to_screen(h.state(), [f64::from(x), f64::from(y)]);
    Rect::from_two_pos(at(x0, y0), at(x1, y1))
}

/// The open Free Transform box's bounds on screen.
fn box_on_screen(h: &AppHarness) -> Rect {
    let view = crate::canvas::testing::view(h.state()).unwrap();
    Rect::from_points(&h.state().ui.transform.as_ref().unwrap().session.quad().map(|p| view.to_screen(p)))
}

fn assert_centred_under(bar: Rect, anchor: Rect, what: &str) {
    assert!((bar.center().x - anchor.center().x).abs() <= 1.0, "{what}: bar {bar:?} centred on {anchor:?}");
    assert!(bar.top() > anchor.bottom(), "{what}: bar {bar:?} below {anchor:?}");
}

#[test]
fn the_selection_bar_is_centred_under_a_narrower_and_a_wider_selection() {
    let (narrow, wide) = ([250, 200, 350, 350], [50, 200, 700, 350]);
    for rect in [narrow, wide] {
        let mut h = selection(rect);
        let (bar, anchor) = (bar(&mut h), on_screen(&h, rect));
        assert_eq!(bar.width() > anchor.width(), rect == narrow, "the fixture has a selection on each side of the bar's width: {bar:?} {anchor:?}");
        assert_centred_under(bar, anchor, "selection");
    }
}

#[test]
fn the_free_transform_bar_is_centred_under_a_layers_box_also_after_a_quarter_turn() {
    let (narrow, wide) = ([450, 200, 550, 300], [100, 200, 700, 300]);
    for rect in [narrow, wide] {
        let mut h = layer_box(rect);
        let shown = bar(&mut h);
        assert_eq!(shown.width() > box_on_screen(&h).width(), rect == narrow, "the fixture has a box on each side of the bar's width: {shown:?}");
        assert_centred_under(shown, box_on_screen(&h), "layer box");
        h.get_by_label("Rotate 90° Clockwise").click();
        h.run_steps(6);
        assert_centred_under(bar(&mut h), box_on_screen(&h), "turned layer box");
    }
}

#[test]
fn the_free_transform_bar_is_centred_under_a_paths_box() {
    let path = json!({"subpaths": [{"closed": true, "knots": [[450, 100], [700, 100], [700, 300], [450, 300]]}]});
    let mut h = harness(&[("path.set", json!({"name": "work", "path": path}))]);
    h.state_mut().ui.tool = Tool::PathSelection;
    h.run_steps(2);
    let edge = crate::canvas::testing::to_screen(h.state(), [450.0, 200.0]);
    h.event(egui::Event::PointerMoved(edge));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: edge, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
    free_transform(&mut h);
    let anchor = box_on_screen(&h);
    assert!((anchor.width() - on_screen(&h, [450, 100, 700, 300]).width()).abs() <= 1.0, "the box is the path's: {anchor:?}");
    assert_centred_under(bar(&mut h), anchor, "path box");
}

#[test]
fn near_the_canvas_edges_the_bars_stay_inside() {
    let rect = [300, 250, 340, 300];
    for mut h in [selection(rect), layer_box(rect)] {
        let area = crate::canvas::testing::view(h.state()).unwrap().rect;
        let half = f64::from(area.width()) / 2.0;
        for (center, edge) in [(320.0 + half, area.left()), (320.0 - half, area.right())] {
            look_at(&mut h, [center, 300.0]);
            let anchor = if h.state().ui.transform.is_some() { box_on_screen(&h) } else { on_screen(&h, rect) };
            assert!(anchor.x_range().contains(edge), "the fixture's anchor lies across the canvas's edge {edge}: {anchor:?}");
            let bar = bar(&mut h);
            assert!(bar.left() >= area.left() && bar.right() <= area.right(), "{bar:?} inside {area:?}");
        }
    }
}

#[test]
fn a_moved_or_pinned_bar_keeps_its_place() {
    let rect = [300, 200, 400, 300];
    for mut h in [selection(rect), layer_box(rect)] {
        let hung = bar(&mut h);
        h.state_mut().ui.panels.task_bar.offset = Some([60.0, 40.0]);
        h.run_steps(4);
        let moved = bar(&mut h);
        assert!(moved.left() > hung.left() && moved.top() > hung.top(), "the bar keeps the user's offset: {hung:?} to {moved:?}");

        let place = &mut h.state_mut().ui.panels.task_bar;
        (place.offset, place.pinned, place.at) = (None, true, Some([30.0, 20.0]));
        h.run_steps(4);
        let pinned = bar(&mut h);
        look_at(&mut h, [420.0, 330.0]);
        assert_eq!(bar(&mut h), pinned, "a pinned bar does not follow its anchor");
    }
}
