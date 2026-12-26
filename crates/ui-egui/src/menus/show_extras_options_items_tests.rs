//! #31969: the Grid and Artboard Names boxes of Show Extras Options.

use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply, handle};
use crate::menus::{invoke, view_cmds};
use crate::{PhotocraftApp, Services};

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (request, _rx) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(app, &ctx, &request) else { panic!("{method}: expected an immediate reply") };
    assert_eq!(reply["ok"], true, "{method}: {reply}");
    reply["result"].clone()
}

/// Opens the dialog and returns its id and the values of its boxes.
fn open(app: &mut PhotocraftApp) -> (Value, Value) {
    let ctx = app.ctx().clone();
    invoke(app, &ctx, "view.show.showExtrasOptions", json!({})).unwrap();
    let dialog = call(app, "ui.inspect", json!({}))["dialogs"].as_array().and_then(|open| open.last().cloned()).unwrap();
    (dialog["id"].clone(), dialog["fields"].clone())
}

#[test]
fn grid_and_artboard_names_boxes_show_and_set_their_items() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();

    let (id, fields) = open(&mut app);
    assert_eq!((&fields["grid"], &fields["artboard_names"]), (&json!(false), &json!(true)));
    call(&mut app, "ui.dialog.set", json!({"dialog": id, "field": "grid", "value": true}));
    call(&mut app, "ui.dialog.set", json!({"dialog": id, "field": "artboard_names", "value": false}));
    call(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    assert!(app.active_show().grid);
    assert_eq!(view_cmds::checked(&app, "view.show.artboardNames"), Some(false));

    // An OK that changes nothing leaves a grid that Extras hides hidden.
    invoke(&mut app, &ctx, "view.extras", json!({})).unwrap();
    let document = app.session.active().map(|st| st.doc.id);
    assert!(!app.grid_visible(document));
    let (id, fields) = open(&mut app);
    assert_eq!((&fields["grid"], &fields["artboard_names"]), (&json!(true), &json!(false)));
    call(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    assert!(app.active_show().grid && !app.grid_visible(document));
}
