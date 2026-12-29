//! #26707: a document that still holds a variable for a deleted layer (an older file) opens Image › Variables ›
//! Define… without that row or the data set values that named it, so OK, and OK after a failed Apply, go through.

use super::*;
use crate::{PhotocraftApp, Services};
use photocraft_engine::Session;

#[test]
fn retyping_a_variable_gives_every_set_an_editable_value_of_the_new_kind() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 120, "height": 80})).unwrap();
    let layer = app.run("type.create", json!({"x": 5, "y": 50, "text": "Old"})).unwrap()["layer"].as_u64().unwrap();
    let mut state: VariablesState = serde_json::from_value(json!({
        "page": "dataSets", "cur": 0,
        "defs": [{"name": "title", "layer": layer, "type": "visibility"}],
        "dataSets": [{"name": "Front"}, {"name": "Back"}]
    }))
    .unwrap();
    state.sync_values(true);
    let mut dialog = VariablesDialog::new(state, layer_options(&app));
    let ctx = egui::Context::default();
    let defs = |kind: &str| json!([{"name": "title", "layer": layer, "type": kind}]);
    dialog.set_json_field(&ctx, "defs", defs("textReplacement")).unwrap();
    let state = &mut dialog.state;
    for row in &mut state.data_sets {
        let Cell::Text(text) = &mut row.values[0].value else { panic!("expected a text editor") };
        text.clone_from(&row.name);
    }
    state.sync_values(true);
    save(&mut app, state, Some(1)).unwrap();
    let doc = &app.session.active().unwrap().doc;
    let photocraft_doc::LayerContent::Text(title) = &doc.layer(photocraft_doc::LayerId(layer)).unwrap().content else { panic!("expected text") };
    assert_eq!(title.text, "Back");
    dialog.set_json_field(&ctx, "defs", defs("pixelReplacement")).unwrap();
    assert!(dialog.state.data_sets.iter().all(|row| matches!(&row.values[0].value, Cell::Text(path) if path.is_empty())));
    dialog.state.data_sets[0].values[0].value = Cell::Text("cover.png".into());
    let before = dialog.state.data_sets.clone();
    dialog.set_json_field(&ctx, "defs", defs("pixel")).unwrap();
    assert_eq!(dialog.state.data_sets, before);
}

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
