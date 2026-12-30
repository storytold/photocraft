//! #19686: the image task bar's Free Transform icon, clicked through the real canvas. On a pixel
//! layer with a path component selected it transforms that path, not the layer's pixels, in one
//! `Transform Path` step; on the Background it is greyed with no path active in the Paths panel and
//! enabled, transforming that path, with one.

use egui::{Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_doc::vector::Path;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A 150 x 200 closed rectangle at 100,50: a quarter turn changes its bounds.
fn rectangle() -> serde_json::Value {
    json!({"subpaths": [{"closed": true, "knots": [[100, 50], [250, 50], [250, 250], [100, 250]]}]})
}

/// `app` (a 400 x 300 document) in the canvas at zoom 1, with `tool`.
fn harness(mut app: Box<PhotocraftApp>, tool: Tool) -> AppHarness {
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = tool;
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    let v = &mut h.state_mut().ui.views[0];
    v.zoom = 1.0;
    v.center = [200.0, 150.0];
    v.clear_pending();
    h.run_steps(4);
    h
}

fn new_doc() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app
}

/// A red pixel layer above the Background and the rectangle as the work path, with Path Selection;
/// the rectangle's component is then selected by a click on its left edge.
fn pixel_layer_with_selected_component() -> (AppHarness, LayerId) {
    let mut app = new_doc();
    let layer = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("path.set", json!({"name": "work", "path": rectangle()})).unwrap();
    let mut h = harness(app, Tool::PathSelection);
    click_canvas(&mut h, [100.0, 150.0]);
    assert!(crate::path_components::selected(h.state()).is_some(), "the click selects the rectangle's component");
    assert_eq!(h.state().session.active().unwrap().active_layer, Some(layer), "the pixel layer stays active");
    (h, layer)
}

fn click_canvas(h: &mut AppHarness, at: [f64; 2]) {
    let p = crate::canvas::testing::to_screen(h.state(), at);
    h.event(egui::Event::PointerMoved(p));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// Whether the bar's Free Transform icon is enabled.
fn icon_enabled(h: &AppHarness) -> bool {
    let icon = h.query_all_by_label("Free Transform").next().expect("the bar shows its Free Transform icon");
    !icon.accesskit_node().is_disabled()
}

fn click_icon(h: &mut AppHarness) {
    h.query_all_by_label("Free Transform").next().expect("the bar shows its Free Transform icon").click();
    h.run_steps(4);
}

fn menu(h: &mut AppHarness, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn work_path(h: &AppHarness) -> Path {
    h.state().session.active().unwrap().doc.work_path.clone().expect("the work path is there")
}

fn saved_path(h: &AppHarness) -> Path {
    h.state().session.active().unwrap().doc.paths.iter().find(|p| p.name == "Path 1").map(|p| p.path.clone()).expect("Path 1 is there")
}

fn pixels(h: &AppHarness, id: LayerId) -> photocraft_raster::Surface {
    h.state().session.active().unwrap().doc.layer(id).unwrap().surface().expect("a pixel layer").clone()
}

fn steps(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

#[test]
fn pixel_layer_icon_transforms_the_selected_path_not_the_pixels() {
    let (mut h, layer) = pixel_layer_with_selected_component();
    let (path_before, pixels_before, n) = (work_path(&h), pixels(&h, layer), steps(&h));
    click_icon(&mut h);
    let t = h.state().ui.transform.as_ref().expect("the icon opens a box");
    assert_eq!(t.path, Some(json!({"name": "work"})), "the box is on the work path");
    assert!(crate::tools::transform_task_bar::eligible(h.state()), "the transform bar shows under the box");
    menu(&mut h, "edit.transform.rotate90Cw");
    crate::transform_tool::commit(h.state_mut());
    assert!(h.state().ui.transform.is_none(), "the box closed: {}", h.state().ui.status);
    assert_ne!(work_path(&h).control_bounds(), path_before.control_bounds(), "the path turned");
    assert!(pixels(&h, layer) == pixels_before, "the layer's pixels are untouched");
    assert_eq!(steps(&h), n + 1, "one history step");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Transform Path"));
}

/// #29037: a layer held in place greys the icon for itself, not for the path the icon transforms instead.
#[test]
fn a_held_pixel_layer_keeps_the_icon_for_the_selected_path() {
    for held in [json!({"locks": {"all": true}}), json!({"locks": {"position": true}}), json!({"visible": false})] {
        let (mut h, layer) = pixel_layer_with_selected_component();
        let mut params = held.clone();
        params["layer"] = json!(layer.0);
        h.state_mut().run("layer.setProps", params).unwrap();
        h.run_steps(4);
        assert!(icon_enabled(&h), "{held}: live for the path");
        click_icon(&mut h);
        let t = h.state().ui.transform.as_ref().expect("the icon opens a box");
        assert_eq!(t.path, Some(json!({"name": "work"})), "{held}: the box is on the work path");
    }
}

#[test]
fn pixel_layer_cancel_leaves_the_path_and_history_alone() {
    let (mut h, _) = pixel_layer_with_selected_component();
    let (before, n) = (work_path(&h), steps(&h));
    click_icon(&mut h);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.path.is_some()), "the icon opens a box on the path");
    menu(&mut h, "edit.transform.rotate90Cw");
    crate::transform_tool::cancel(h.state_mut());
    assert!(h.state().ui.transform.is_none(), "the box closed");
    assert_eq!(work_path(&h), before, "the path is unchanged");
    assert_eq!(steps(&h), n, "no step was added");
}

#[test]
fn background_icon_is_greyed_without_an_active_path_and_transforms_one() {
    let mut app = new_doc();
    app.run("path.set", json!({"name": "Path 1", "path": rectangle()})).unwrap();
    app.ui.selected_path = None;
    let mut h = harness(app, Tool::Move);
    let background = h.state().session.active().unwrap().active_layer.unwrap();
    assert!(h.state().session.active().unwrap().doc.is_background(background));
    assert!(!icon_enabled(&h), "no path active in the Paths panel: greyed");

    h.state_mut().ui.selected_path = Some("Path 1".into());
    h.run_steps(3);
    assert!(icon_enabled(&h), "Path 1 active in the Paths panel: enabled");

    let (path_before, pixels_before, n) = (saved_path(&h), pixels(&h, background), steps(&h));
    click_icon(&mut h);
    let t = h.state().ui.transform.as_ref().expect("the icon opens a box");
    assert_eq!(t.path, Some(json!({"name": "Path 1"})), "the box is on Path 1");
    menu(&mut h, "edit.transform.rotate90Cw");
    crate::transform_tool::commit(h.state_mut());
    assert!(h.state().ui.transform.is_none(), "the box closed: {}", h.state().ui.status);
    assert_ne!(saved_path(&h).control_bounds(), path_before.control_bounds(), "Path 1 turned");
    assert!(pixels(&h, background) == pixels_before, "the Background's pixels are untouched");
    assert_eq!(steps(&h), n + 1, "one history step");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Transform Path"));
}
