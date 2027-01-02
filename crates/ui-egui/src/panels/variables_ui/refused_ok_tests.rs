//! #26715: what the Variables dialog does about the variables the engine refuses: OK keeps everything entered, Apply
//! refuses them whether or not anything was edited, and a new row starts with a layer that takes it.

use super::*;
use crate::Services;
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;

/// Two variables, one of them a type that a pixel layer has no use for, and a data set with a value for each.
#[test]
fn a_refused_ok_brings_the_dialog_back_with_every_entry() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let layer = app.run("layer.new.layer", json!({"name": "Badge"})).unwrap()["layer"].clone();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "image.variables.define", json!({})).unwrap();
    let id = app.top_dialog().expect("the Variables dialog is open");
    let flag = json!({"name": "show", "layer": layer, "type": "visibility"});
    let title = json!({"name": "title", "layer": layer, "type": "textReplacement"});
    let sets = json!([{"name": "Set 1", "values": [
        {"variable": "show", "kind": "visibility", "value": false},
        {"variable": "title", "kind": "text", "value": "Sale"},
    ]}]);
    app.framework.dialogs.set_json_field(&ctx, id, "defs", json!([flag, title])).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "dataSets", sets).unwrap();
    let entered = app.framework.dialogs.get::<VariablesDialog>().unwrap().state.clone();

    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(app.ui.status.contains("the Pixel layer `Badge` can't have a Text Replacement variable"), "{}", app.ui.status);
    assert!(app.session.active().unwrap().doc.variables.defs.is_empty(), "nothing is stored");
    let again = app.framework.dialogs.get::<VariablesDialog>().expect("the dialog is open again");
    assert_eq!(again.state, entered);
    assert_eq!(again.opening.as_ref().map(|s| s.defs.len()), Some(0), "Reset goes back to what the document holds");

    // Without the refused one, OK stores the rest.
    let id = app.top_dialog().unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "defs", json!([flag])).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(app.framework.dialogs.get::<VariablesDialog>().is_none());
    let stored = &app.session.active().unwrap().doc.variables;
    assert_eq!(stored.defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["show"]);
    assert_eq!(stored.data_sets.len(), 1);
}

/// Add Variable starts with the lowest layer that has no Visibility variable yet and leaves out the Background.
#[test]
fn a_new_row_starts_with_a_layer_that_takes_it() {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let mut add = || app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let (one, two) = (add(), add());
    let layers = layer_options(&app);
    assert_eq!(layers.iter().map(|l| l.2).collect::<Vec<_>>(), [true, false, false], "the Background is the lowest row");
    let ctx = egui::Context::default();
    PhotocraftApp::setup_context(&ctx, Default::default());
    let mut table = ValueTable::default();
    let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(1400.0, 420.0)).build_ui_state(
        move |ui, state| {
            define_page(ui, &layers, state, &mut table);
        },
        VariablesState::default(),
    );
    for _ in 0..2 {
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Add Variable").click();
        h.run_steps(3);
    }
    assert_eq!(h.state().defs.iter().map(|d| d.layer).collect::<Vec<_>>(), [one, two]);
    app.run("image.variables.define", h.state().params()).unwrap();
}

/// An older file can hold a variable Define refuses now (here Visibility on the Background layer). The dialog keeps it
/// while its layer exists, and Apply refuses the list as OK does, also when nothing was edited: no layer changes and
/// no History step is added. Image > Apply Data Set, which defines nothing, still applies it.
#[test]
fn apply_without_edits_refuses_what_define_refuses() {
    use photocraft_doc::variables::{DataSet, DataValue, Value as VarValue, VarKind, VariableDef};
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    app.session
        .edit("older file", |doc, _| {
            let background = doc.background().unwrap().id;
            doc.variables.defs.push(VariableDef { name: "show".into(), layer: background, kind: VarKind::Visibility });
            doc.variables
                .data_sets
                .push(DataSet { name: "Set 1".into(), values: vec![DataValue { variable: "show".into(), value: VarValue::Visibility(false) }] });
            Ok(())
        })
        .unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "image.variables.dataSets", json!({})).unwrap();
    assert_eq!(app.framework.dialogs.get::<VariablesDialog>().unwrap().state.defs.len(), 1, "the dialog keeps the variable");
    let visible = |app: &PhotocraftApp| app.session.active().unwrap().doc.background().unwrap().visible;
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let before = steps(&app);

    app.framework.dialogs.get_mut::<VariablesDialog>().unwrap().apply = Some(0);
    take(&mut app, &ctx);
    assert!(app.ui.status.contains("the Background layer") && app.ui.status.contains("can't have a Visibility variable"), "{}", app.ui.status);
    assert!(visible(&app), "the layer is not hidden");
    assert_eq!(steps(&app), before, "no History step");

    app.run("image.applyDataSet", json!({"index": 0})).unwrap();
    assert!(!visible(&app), "Image > Apply Data Set still applies it");
}
