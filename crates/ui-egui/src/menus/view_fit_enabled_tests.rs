//! #32389: View › Fit Layer(s) on Screen needs a selected layer, and Fit Artboard on Screen a selected artboard or a
//! selected layer inside one.

use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

const FIT_LAYERS: &str = "view.fitLayersOnScreen";
const FIT_ARTBOARD: &str = "view.fitArtboardOnScreen";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.sync_views();
    app
}

/// Runs a command that makes a layer and returns the new layer, which is the selected one.
fn make(app: &mut PhotocraftApp, id: &str, params: Value) -> u64 {
    app.run(id, params).unwrap();
    app.session.active().unwrap().active_layer.unwrap().0
}

fn select(app: &mut PhotocraftApp, layer: u64) {
    app.run("layer.select", json!({"layer": layer, "mode": "replace"})).unwrap();
}

/// Whether the menu enables Fit Layer(s) and Fit Artboard, which automation must agree with.
fn enabled(app: &mut PhotocraftApp) -> [bool; 2] {
    let ctx = app.ctx().clone();
    [FIT_LAYERS, FIT_ARTBOARD].map(|id| {
        let on = crate::menus::row(&crate::menus::menu_rows(app), id).expect("in the View menu").enabled;
        // A request that passes params is a call for the command, not a bare click: it is refused the same.
        for (method, request_params) in [
            ("ui.menu.invoke", json!({"id": id})),
            ("engine.execute", json!({"id": id})),
            ("ui.menu.invoke", json!({"id": id, "params": {"layer": null}})),
            ("engine.execute", json!({"id": id, "params": {"layer": null}})),
        ] {
            let (request, _) = ControlRequest::new(method, request_params.clone());
            let Reply::Done(reply) = crate::control::handle(app, &ctx, &request) else { panic!("{method} {id} replies immediately") };
            assert_eq!(reply["ok"], on, "{method} {request_params}: {reply}");
            if !on {
                assert_eq!(reply["errorCode"], "command_disabled", "{method} {request_params}: {reply}");
            }
        }
        on
    })
}

#[test]
fn without_a_selected_layer_both_are_greyed_and_refused() {
    let mut app = app();
    make(&mut app, "layer.new.artboard", json!({"rect": [0, 0, 20, 20]}));
    assert_eq!(enabled(&mut app), [true, true], "the board is selected");
    app.run("select.deselectLayers", json!({})).unwrap();
    assert_eq!(enabled(&mut app), [false, false]);
}

#[test]
fn fit_artboard_follows_whether_the_selected_layer_is_in_a_board() {
    let mut app = app();
    let outside = make(&mut app, "layer.new.layer", json!({}));
    assert_eq!(enabled(&mut app), [true, false], "no board in the document, and an empty layer is enough for Fit Layer(s)");
    let board = make(&mut app, "layer.new.artboard", json!({"rect": [0, 0, 20, 20]}));
    let inside = make(&mut app, "layer.new.layer", json!({}));
    assert_eq!(app.session.active().unwrap().doc.artboard_of(photocraft_doc::LayerId(inside)).map(|b| b.0), Some(board));
    assert_eq!(enabled(&mut app), [true, true], "a layer inside the board");
    select(&mut app, outside);
    assert_eq!(enabled(&mut app), [true, false], "a layer outside every board");
    app.run("layer.hideLayers", json!({"layer": outside})).unwrap();
    assert_eq!(enabled(&mut app), [true, false], "a hidden layer is enough for Fit Layer(s)");
}
