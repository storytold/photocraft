//! #28377: with the Move tool on a pixel layer, the image task bar's Free Transform icon opens the
//! box on the path active in the Paths panel, though no component of it was clicked on the canvas.
//! With no active path it transforms the layer, and Edit › Free Transform always does here.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_doc::LayerId;
use photocraft_doc::vector::Path;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::app::framework::BuildApp as _;
use crate::direct_select::PathRef;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// The canvas with the Move tool on a red 300 x 200 pixel layer at 100,100 in an 800 x 600 document.
/// The rectangle 450,100-700,300 is the path `name`, and `active` is picked in the Paths panel.
fn harness(name: &str, active: Option<PathRef>) -> (AppHarness, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    let layer = LayerId(app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap());
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let rectangle = json!({"subpaths": [{"closed": true, "knots": [[450, 100], [700, 100], [700, 300], [450, 300]]}]});
    app.run("path.set", json!({"name": name, "path": rectangle})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.tool = Tool::Move;
    crate::vector_ui::apply_paths_event(&mut app, craft::draw::ui::paths::PathsEvent::Select(active));
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1200.0, 900.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            egui::CentralPanel::default().show(ui, |ui| crate::canvas::testing::document_area(app, ui));
        },
        app,
    );
    h.run_steps(4);
    assert!(crate::path_components::selected(h.state()).is_none(), "no component is selected");
    (h, layer)
}

fn click_icon(h: &mut AppHarness) {
    h.query_all_by_label("Free Transform").next().expect("the bar shows its Free Transform icon").click();
    h.run_steps(4);
}

fn menu(h: &mut AppHarness, id: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// What the open box transforms: a path's params, or `None` for the layer.
fn box_path(h: &AppHarness) -> Option<Value> {
    h.state().ui.transform.as_ref().expect("a box is open").path.clone()
}

/// The rectangle, the layer's pixels and the number of history steps.
fn state(h: &AppHarness, layer: LayerId) -> (Path, photocraft_raster::Surface, usize) {
    let st = h.state().session.active().unwrap();
    let path = st.doc.work_path.clone().or_else(|| st.doc.paths.first().map(|p| p.path.clone())).expect("the path is there");
    (path, st.doc.layer(layer).unwrap().surface().expect("a pixel layer").clone(), st.history.past_len())
}

#[test]
fn icon_transforms_the_active_path_and_leaves_the_layer() {
    for (name, active) in [("work", PathRef::Work), ("Path 1", PathRef::Saved(0))] {
        let (mut h, layer) = harness(name, Some(active));
        let (path, pixels, steps) = state(&h, layer);
        click_icon(&mut h);
        assert_eq!(box_path(&h), Some(json!({"name": name})), "the box is on the path");
        assert!(crate::tools::transform_task_bar::eligible(h.state()), "{name}: the transform bar shows under the box");
        menu(&mut h, "edit.transform.rotate90Cw");
        crate::transform_tool::commit(h.state_mut());
        let after = state(&h, layer);
        assert_ne!(after.0.control_bounds(), path.control_bounds(), "{name}: the path turned");
        assert!(after.1 == pixels, "{name}: the layer's pixels are untouched");
        assert_eq!(after.2, steps + 1, "{name}: one history step");
        assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Transform Path"));
    }
}

#[test]
fn cancel_leaves_the_path_and_history_alone() {
    let (mut h, layer) = harness("work", Some(PathRef::Work));
    let before = state(&h, layer);
    click_icon(&mut h);
    assert!(box_path(&h).is_some(), "the box is on the path");
    menu(&mut h, "edit.transform.rotate90Cw");
    crate::transform_tool::cancel(h.state_mut());
    assert!(h.state().ui.transform.is_none(), "the box closed");
    assert!(state(&h, layer) == before, "path, pixels and history are unchanged");
}

#[test]
fn icon_transforms_the_layer_with_no_path_active() {
    let (mut h, _) = harness("work", None);
    click_icon(&mut h);
    assert_eq!(box_path(&h), None, "the box is on the layer");
}

#[test]
fn menu_free_transform_keeps_transforming_the_layer_with_the_move_tool() {
    let (mut h, _) = harness("work", Some(PathRef::Work));
    menu(&mut h, "edit.freeTransform");
    h.run_steps(2);
    assert_eq!(box_path(&h), None, "the box is on the layer");
}
