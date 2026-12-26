//! One Layers panel filter per open document (#10877), and a `ui.set {layerFilter}` whose deselection is refused.

use craft::layers::ui::filter::{FilterBy, LayerFilter};
use photocraft_engine::Session;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = ControlRequest::new(method, params);
    let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} replies at once") };
    reply
}

#[test]
fn each_open_document_keeps_its_own_filter() {
    let mut app = PhotocraftApp::new(Session::new(), Default::default());
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    let sky = call(&mut app, "ui.set", json!({"layerFilter": {"by": "name", "name": "Sky"}}));
    assert_eq!(sky["ok"], true, "{sky}");

    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    assert_eq!(app.ui.layer_filter, LayerFilter::default(), "a new document starts with Kind and nothing on");
    let mode = call(&mut app, "ui.set", json!({"layerFilter": {"by": "mode", "mode": "Multiply"}}));
    assert_eq!(mode["ok"], true, "{mode}");

    app.run("document.activate", json!({"document": 0})).unwrap();
    assert_eq!((app.ui.layer_filter.by, app.ui.layer_filter.name.as_str()), (FilterBy::Name, "Sky"), "the first document's filter is back");
    let inspected = call(&mut app, "ui.inspect", json!({}));
    assert_eq!(inspected["result"]["layerFilter"]["by"], "name", "ui.inspect reports the active document's filter");

    app.run("document.activate", json!({"document": 1})).unwrap();
    assert_eq!((app.ui.layer_filter.by, app.ui.layer_filter.mode.as_str()), (FilterBy::Mode, "multiply"), "and the second's");

    // Closing the active document brings the remaining one's filter back; with none open there is no filter to set.
    app.run("file.close", json!({})).unwrap();
    assert_eq!(app.ui.layer_filter.by, FilterBy::Name);
    app.run("file.close", json!({})).unwrap();
    assert_eq!(app.ui.layer_filter, LayerFilter::default());
    let refused = call(&mut app, "ui.set", json!({"layerFilter": {"by": "name", "name": "Sky"}}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(app.ui.layer_filter, LayerFilter::default());
}

/// The automation policy of the request below: no layer selection changes.
pub(super) fn no_selection_changes(id: &str, _: &Value) -> photocraft_engine::Result<()> {
    match id {
        "layer.select" | "select.deselectLayers" => Err(photocraft_engine::EngineError::Other("selection changes denied".into())),
        _ => Ok(()),
    }
}

/// A filter that would deselect the selected layer is refused with the selection change, and the request's other
/// fields don't change either; without the policy the same request applies every field.
#[test]
fn a_refused_deselection_refuses_the_whole_ui_set() {
    let services = crate::Services { automation_authorize: Some(no_selection_changes), ..Default::default() };
    let mut app = PhotocraftApp::new(Session::new(), services);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({"name": "Keep"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Other"})).unwrap();
    let selected = app.session.active().unwrap().selected_layers().to_vec();
    assert!(!selected.is_empty());
    let tile_grid = app.ui.view.tile_grid;
    let patch = json!({"layerFilter": {"by": "name", "name": "Keep"}, "tileGrid": !tile_grid});

    let refused = call(&mut app, "ui.set", patch.clone());
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(app.ui.layer_filter, LayerFilter::default(), "the filter stays as it was");
    assert_eq!(app.ui.view.tile_grid, tile_grid, "and so does every other field");
    assert_eq!(app.session.active().unwrap().selected_layers(), selected.as_slice());

    app.services.automation_authorize = None;
    let applied = call(&mut app, "ui.set", patch);
    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(app.ui.layer_filter.name, "Keep");
    assert_ne!(app.ui.view.tile_grid, tile_grid);
    assert_ne!(app.session.active().unwrap().selected_layers(), selected.as_slice(), "Other, which the filter hides, is deselected");
}
