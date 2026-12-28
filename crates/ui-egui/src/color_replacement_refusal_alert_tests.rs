//! #11924: when the Color Replacement tool can't paint (a hidden target layer, Lock All, a group, several layers),
//! a press opens the reference application's alert with OK and changes nothing. Lock transparent
//! pixels still recolours. Other tools keep their alerts.

use serde_json::json;

use super::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};
use super::*;
use crate::control::{ControlRequest, Reply, handle};

#[test]
fn a_hidden_target_layer() {
    let mut app = app(Tool::ColorReplacement);
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the target layer is hidden.");
    assert!(app.ui.status.is_empty() || !app.ui.status_error, "no status-bar error as well: {:?}", app.ui.status);
    assert_eq!(photocraft_engine::hidden_target::HIDDEN, "Could not complete your request because the target layer is hidden.", "the shared text is unchanged");
}

/// A targeted layer mask on a hidden layer gets the mask alert, not the hidden one: the target decides first (#17782).
#[test]
fn a_hidden_layer_with_a_mask_target_gets_the_mask_alert() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let id = active(&app);
    app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    app.ui.mask_target = true;
    refused(&mut app, "Could not use the Color Replacement tool because it only works in full color modes.");
}

#[test]
fn lock_all() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the layer is locked.");
}

#[test]
fn a_group_is_active() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the target is a group.");
}

/// #33324: the press recoloured the active one of the selected layers without a word. A targeted mask and
/// a locked layer keep their alerts, an active fill layer its rasterize question.
#[test]
fn several_selected_layers_until_one_is_selected() {
    let mut app = app(Tool::ColorReplacement);
    let target = active(&app);
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let top = active(&app);
    app.run("layer.select", json!({"layers": [top, target]})).unwrap();
    app.ui.mask_target = false;
    app.sync_views();
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    refused(&mut app, "Could not use the Color Replacement tool because more than one layer is selected.");
    app.ui.mask_target = true;
    refused(&mut app, "Could not use the Color Replacement tool because it only works in full color modes.");
    app.ui.mask_target = false;
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing recoloured");
    app.run("layer.setProps", json!({"layer": target, "locks": {"all": true}})).unwrap();
    refused(&mut app, "Could not use the Color Replacement tool because the layer is locked.");
    app.run("layer.setProps", json!({"layer": target, "locks": {"all": false}})).unwrap();

    app.run("layer.select", json!({"layer": target})).unwrap();
    app.sync_views();
    let pixels = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        doc.layer(photocraft_doc::LayerId(target)).unwrap().surface().unwrap().read_region(doc.bounds())
    };
    let red = pixels(&app);
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "one selected layer takes the stroke");
    assert!(pixels(&app) != red, "and is recoloured");

    app.run("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap();
    let fill = active(&app);
    app.run("layer.select", json!({"layers": [fill, target]})).unwrap();
    app.ui.mask_target = false;
    app.sync_views();
    refused(&mut app, "Could not use the Color Replacement tool because more than one layer is selected.");
    app.run("layer.select", json!({"layers": [target, fill]})).unwrap();
    app.ui.mask_target = false;
    app.sync_views();
    stroke(&mut app);
    assert!(crate::dialogs::alerts::prompt_tagged::<crate::dialogs::rasterize_prompt::Rasterize>(&app).is_some(), "the rasterize question opens");
}

/// Which alert these cases get wasn't measured (#33324): the press still recolours the active layer.
#[test]
fn a_hidden_locked_group_or_adjustment_layer_is_selected_too() {
    for (other, props) in [
        ("layer.new.layer", json!({"visible": false})),
        ("layer.new.layer", json!({"locks": {"all": true}})),
        ("layer.new.layer", json!({"locks": {"pixels": true}})),
        ("layer.new.group", json!({})),
        ("layer.newAdjustmentLayer.invert", json!({})),
    ] {
        let mut app = app(Tool::ColorReplacement);
        let target = active(&app);
        app.run(other, json!({})).unwrap();
        let mut set = props.clone();
        set["layer"] = json!(active(&app));
        app.run("layer.setProps", set).unwrap();
        app.run("layer.select", json!({"layers": [active(&app), target]})).unwrap();
        app.ui.mask_target = false;
        app.sync_views();
        assert_eq!(active(&app), target);
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
        let pixels = |app: &PhotocraftApp| {
            let doc = &app.session.active().unwrap().doc;
            doc.layer(photocraft_doc::LayerId(target)).unwrap().surface().unwrap().read_region(doc.bounds())
        };
        let red = pixels(&app);
        stroke(&mut app);
        assert!(alerts(&app).is_empty(), "{other} {props}: {:?}", alerts(&app));
        assert!(pixels(&app) != red, "{other} {props}: recoloured");
    }
}

/// The bit depth decides before the number of selected layers (#33324).
#[test]
fn several_selected_layers_in_a_32_bit_document() {
    let mut app = app(Tool::ColorReplacement);
    let target = active(&app);
    app.run("image.mode.bits32", json!({})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let top = active(&app);
    app.run("layer.select", json!({"layers": [top, target]})).unwrap();
    app.sync_views();
    assert_eq!(app.session.active().unwrap().selected_layers().len(), 2);
    refused(
        &mut app,
        "Could not use the Color Replacement tool because it does not work with 32 bit per channel images (convert image to 8 or 16 bit per channel to edit).",
    );
}

#[test]
fn lock_transparent_pixels_still_recolours() {
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert!(alerts(&app).is_empty(), "no refusal: {:?}", alerts(&app));
    assert_eq!(steps(&app), before + 1, "the stroke was applied");
}

#[test]
fn the_alert_is_listed_and_confirmed_over_the_control_channel() {
    let ctx = egui::Context::default();
    let mut app = app(Tool::ColorReplacement);
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    stroke(&mut app);
    let mut call = |method: &str, params: serde_json::Value| {
        let (req, _rx) = ControlRequest::new(method, params);
        match handle(&mut app, &ctx, &req) {
            Reply::Done(v) => v,
            _ => panic!("{method}: expected an immediate reply"),
        }
    };
    let inspect = call("ui.inspect", json!({}));
    let dialog = &inspect["result"]["dialogs"][0];
    assert_eq!(dialog["fields"]["message"], "Could not use the Color Replacement tool because the layer is locked.", "{inspect}");
    assert_eq!(call("ui.dialog.confirm", json!({"dialog": dialog["id"]}))["ok"], true);
    assert!(alerts(&app).is_empty());
}

#[test]
fn the_brush_keeps_its_group_text() {
    let mut app = app(Tool::Brush);
    app.run("layer.new.group", json!({})).unwrap();
    refused(&mut app, "Could not use the brush tool because the pixels in a group cannot be edited without merging the group.");
}
