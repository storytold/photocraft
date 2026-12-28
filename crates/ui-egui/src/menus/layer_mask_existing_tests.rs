//! Layer › Layer Mask adds a mask only to a layer without one (#30510).

use serde_json::{Value, json};

use crate::PhotocraftApp;

const ADD: [&str; 5] = [
    "layer.layerMask.revealAll",
    "layer.layerMask.hideAll",
    "layer.layerMask.revealSelection",
    "layer.layerMask.hideSelection",
    "layer.layerMask.fromTransparency",
];

/// A document with a selection, where all five entries can apply.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app
}

fn select_pixels(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
}

/// The entries the menu shows enabled.
fn enabled(app: &PhotocraftApp) -> Vec<&'static str> {
    let rows = crate::menus::menu_rows(app);
    ADD.into_iter().filter(|id| rows.iter().any(|row| row.command.id == *id && row.path == ["Layer", "Layer Mask"] && row.enabled)).collect()
}

fn active_mask_enabled(app: &PhotocraftApp) -> Option<bool> {
    let st = app.session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().map(|mask| mask.enabled)
}

#[test]
fn a_masked_layer_greys_every_add_entry_until_the_mask_is_gone() {
    for (remove, params) in [("layer.layerMask.delete", json!({})), ("layer.layerMask.apply", json!({}))] {
        let mut app = app();
        select_pixels(&mut app);
        let before = enabled(&app);
        assert!(before.len() >= 4, "{before:?}");
        app.run("layer.layerMask.hideAll", json!({})).unwrap();
        assert_eq!(enabled(&app), [""; 0]);
        select_pixels(&mut app);
        assert_eq!(enabled(&app), [""; 0], "with a selection");
        app.run("layer.layerMask.enabled", json!({"enabled": false})).unwrap();
        app.run("layer.layerMask.linked", json!({"linked": false})).unwrap();
        assert_eq!(active_mask_enabled(&app), Some(false));
        assert_eq!(enabled(&app), [""; 0], "disabled and unlinked");
        app.run(remove, params).unwrap();
        assert_eq!(enabled(&app), before, "after {remove}");
    }
}

#[test]
fn every_layer_kind_follows_the_rule() {
    let makers: [(&str, Value); 5] = [
        ("type.create", json!({"text": "Mask", "size": 12, "x": 4, "y": 20})),
        ("layer.new.group", json!({})),
        ("layer.smartObjects.convertToSmartObject", json!({})),
        ("layer.newAdjustmentLayer.hueSaturation", json!({"hue": 10})),
        ("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})),
    ];
    for (make, params) in makers {
        let mut app = app();
        app.run(make, params).unwrap();
        if active_mask_enabled(&app).is_none() {
            assert!(!enabled(&app).is_empty(), "{make}: without a mask");
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
        }
        select_pixels(&mut app);
        assert_eq!(enabled(&app), [""; 0], "{make}: with a mask");
    }
}

/// From Transparency works on the active layer alone, whatever else is selected.
#[test]
fn from_transparency_follows_the_active_layer_of_a_selection() {
    let mut app = app();
    let plain = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#00ff00"})).unwrap();
    app.run("layer.layerMask.hideAll", json!({})).unwrap();
    let masked = app.session.active().unwrap().active_layer.unwrap();
    for (other, active, allowed) in [(plain, masked, false), (masked, plain, true)] {
        app.run("layer.select", json!({"layer": other.0})).unwrap();
        app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!((st.active_layer, st.selected_layers().len()), (Some(active), 2));
        assert_eq!(crate::menus::can_run(&app, "layer.layerMask.fromTransparency"), allowed);
    }
}

#[test]
fn commands_and_a_mixed_selection_keep_working() {
    let mut app = app();
    app.run("layer.layerMask.hideAll", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    let masked = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.select", json!({"layer": masked.0, "mode": "add"})).unwrap();
    assert!(crate::menus::can_run(&app, "layer.layerMask.revealAll"), "one of the two selected layers has no mask");
}
