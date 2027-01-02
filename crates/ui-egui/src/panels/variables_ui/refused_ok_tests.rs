//! #26715: what the Variables dialog does about the variables the engine refuses: OK keeps everything entered, and a new
//! row starts with a layer that takes it.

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

    let reason = crate::dialogs::testing::confirm(&mut app, id).unwrap_err();
    assert!(reason.contains("the Pixel layer `Badge` can't have a Text Replacement variable"), "{reason}");
    assert!(reason.starts_with("invalid parameters for `image.variables.define`: "), "the engine's error is kept for automation: {reason}");
    assert_eq!(app.ui.status, "the Pixel layer `Badge` can't have a Text Replacement variable", "the status names the refusal only");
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

/// Add Variable leaves out the Background, and a layer that already has a Visibility variable while another has none.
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
    let mut h = egui_kittest::Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1400.0, 420.0))
        .build_ui_state(move |ui, state| drop(define_page(ui, &layers, state, &mut ValueTable::default())), VariablesState::default());
    for _ in 0..2 {
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Add Variable").click();
        h.run_steps(3);
    }
    assert_eq!(h.state().defs.iter().map(|d| d.layer).collect::<Vec<_>>(), [one, two]);
    app.run("image.variables.define", h.state().params()).unwrap();
}

/// The refusal reaches the status line in the interface language, with the type and the layer kind translated and the
/// layer's name as it is; the error the command returns stays English. Each of the three refusals.
#[test]
fn a_refused_ok_shows_the_refusal_in_the_interface_language() {
    const CATALOG: &str = "\tthe {kind} layer `{layer}` can't have a {type} variable\t{type} est impossible sur le calque {kind} « {layer} »\n\
        \tthe Background layer `{layer}` can't have a {type} variable\tle fond « {layer} » refuse {type}\n\
        \tthe layer `{layer}` already has a {type} variable\t« {layer} » a déjà {type}\n\
        \tPixel\tPixel FR\n\tVisibility\tVisibilité\n\tText Replacement\tTexte FR\n";
    let french = crate::i18n::fixture_lang("fr", CATALOG);
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "white"})).unwrap();
    let background = app.session.active().unwrap().doc.background().unwrap().id.0;
    let layer = app.run("layer.new.layer", json!({"name": "{type} `x`"})).unwrap()["layer"].clone();
    let define = |layer: &Value, types: &[&str]| {
        let defs: Vec<Value> = types.iter().enumerate().map(|(i, ty)| json!({"name": format!("v{i}"), "layer": layer, "type": ty})).collect();
        json!({"defs": defs})
    };
    let cases = [
        (define(&json!(background), &["visibility"]), "le fond « Background » refuse Visibilité".to_string()),
        (define(&layer, &["textReplacement"]), "Texte FR est impossible sur le calque Pixel FR « {type} `x` »".to_string()),
        (define(&layer, &["visibility", "visibility"]), "« {type} `x` » a déjà Visibilité".to_string()),
    ];
    for (params, shown) in cases {
        let error = crate::i18n::with_language(french, || app.run("image.variables.define", params)).unwrap_err();
        assert!(error.contains("can't have a") || error.contains("already has a"), "the engine's error stays English: {error}");
        assert_eq!(app.ui.status, shown);
    }
    let error = app.run("image.variables.define", define(&layer, &["textReplacement"])).unwrap_err();
    assert!(error.ends_with("the Pixel layer `{type} `x`` can't have a Text Replacement variable"), "{error}");
}
