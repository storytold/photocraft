//! #30597: Layer › Rasterize › Layer reads Layers with several layers selected, enabled or greyed.

use serde_json::json;

use super::*;

const RASTERIZE: &str = "layer.rasterize.layer";

/// A type layer above two pixel layers, and the ids from the bottom up.
fn app() -> (Box<PhotocraftApp>, [u64; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    let mut add = |command: &str, params| app.run(command, params).unwrap()["layer"].as_u64().unwrap();
    let ids = [add("layer.new.layer", json!({})), add("layer.new.layer", json!({})), add("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20}))];
    (app, ids)
}

/// The entry's label and state in the menu, which `ui.menu.list` must list the same way.
fn entry(app: &mut PhotocraftApp) -> (String, bool) {
    let row = menu_rows(app).into_iter().find(|r| r.command.id == RASTERIZE).unwrap();
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::ControlRequest::new("ui.menu.list", json!({}));
    let crate::control::Reply::Done(answer) = crate::control::handle(app, &ctx, &request) else { panic!("the list replies at once") };
    let listed = answer["result"].as_array().unwrap().iter().find(|r| r["id"] == RASTERIZE).unwrap();
    assert_eq!((&listed["label"], &listed["enabled"]), (&json!(row.label), &json!(row.enabled)));
    (row.label, row.enabled)
}

#[test]
fn the_entry_reads_layers_with_several_layers_selected() {
    let (mut app, [low, high, text]) = app();
    for (layers, label, enabled) in
        [(vec![text], "Layer", true), (vec![high, text], "Layers", true), (vec![low, high], "Layers", false), (vec![low], "Layer", false)]
    {
        app.run("layer.select", json!({"layers": layers})).unwrap();
        assert_eq!(entry(&mut app), (label.to_owned(), enabled), "{layers:?}");
    }
}
