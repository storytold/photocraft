//! #26707: a document that still holds a variable for a deleted layer (an older file) opens Image › Variables ›
//! Define… without that row or the data set values that named it, so OK, and OK after a failed Apply, go through.

use super::*;
use crate::{PhotocraftApp, Services};
use photocraft_engine::Session;

/// An app whose document binds `kept` and `stale` to a layer each, with a data set holding a value for both, and
/// then loses the `stale` layer outside a layer delete, as an older file does.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.session.execute("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let kept = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
    let stale = app.session.execute("layer.new.layer", json!({})).unwrap()["layer"].clone();
    app.session
        .execute(
            "image.variables.define",
            json!({"defs": [{"name": "kept", "layer": kept, "type": "visibility"}, {"name": "stale", "layer": stale, "type": "visibility"}]}),
        )
        .unwrap();
    app.session
        .execute(
            "image.variables.dataSets",
            json!({"dataSets": [{"name": "Set 1", "values": [
                {"variable": "kept", "kind": "visibility", "value": false},
                {"variable": "stale", "kind": "visibility", "value": false},
            ]}]}),
        )
        .unwrap();
    let stale = photocraft_doc::LayerId(stale.as_u64().unwrap());
    app.session
        .edit("older file", |doc, _| {
            doc.remove(stale).unwrap();
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

#[test]
fn the_dialog_leaves_out_a_variable_whose_layer_is_gone_and_ok_goes_through() {
    let mut app = app();
    crate::menus::invoke(&mut app, &egui::Context::default(), "image.variables.define", json!({})).unwrap();
    let dialog = app.top_dialog().expect("the Variables dialog is open");
    let state = &app.framework.dialogs.get_mut::<VariablesDialog>().unwrap().state;
    assert_eq!(state.defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["kept"]);
    assert_eq!(state.data_sets[0].values.iter().map(|v| v.variable.as_str()).collect::<Vec<_>>(), ["kept"]);

    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert!(app.ui.status.is_empty(), "OK reports no error: {}", app.ui.status);
    let vars = &app.session.active().unwrap().doc.variables;
    assert_eq!(vars.defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["kept"]);
    assert!(vars.data_sets[0].values.iter().all(|v| v.variable == "kept"), "{:?}", vars.data_sets[0].values);
}
