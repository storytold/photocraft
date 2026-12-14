//! Classic gradient Behind is greyed on layers that cannot take transparency paint (#18633).

use photocraft_doc::{Fill, LayerContent};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::brush_mode_menu::{Item, enabled, gradient_behind_enabled};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = true;
    app
}

fn active_id(app: &PhotocraftApp) -> u64 {
    app.session.active().and_then(|st| st.active_layer).expect("layer").0
}

#[test]
fn behind_is_greyed_on_the_background_and_locked_or_solid_fill_layers() {
    let mut app = app();
    let bg =
        app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.id).find(|id| app.session.active().unwrap().doc.is_background(*id)).unwrap();
    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    assert!(!gradient_behind_enabled(&app), "Background");
    assert!(!enabled(&app, Item::Behind));

    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    assert!(gradient_behind_enabled(&app), "plain pixel layer");

    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    assert!(!gradient_behind_enabled(&app), "Lock All");
    app.run("layer.lockLayers", json!({"all": false})).unwrap();

    app.run("layer.lockLayers", json!({"transparency": true})).unwrap();
    assert!(!gradient_behind_enabled(&app), "transparent pixels locked");
    app.run("layer.lockLayers", json!({"transparency": false})).unwrap();

    app.run("layer.lockLayers", json!({"pixels": true})).unwrap();
    assert!(!gradient_behind_enabled(&app), "image pixels locked");
    app.run("layer.lockLayers", json!({"pixels": false})).unwrap();

    // A lock set on an enclosing group counts too, as in the canvas menu (effective locks).
    let inner = active_id(&app);
    app.run("layer.groupLayers", json!({"name": "Locked folder"})).unwrap();
    let group = active_id(&app);
    assert_ne!(group, inner, "the new group is active");
    for lock in ["all", "transparency", "pixels"] {
        app.run("layer.lockLayers", json!({ lock: true })).unwrap();
        app.run("layer.select", json!({"layer": inner})).unwrap();
        assert!(!gradient_behind_enabled(&app), "{lock} locked on the enclosing group");
        app.run("layer.select", json!({"layer": group})).unwrap();
        app.run("layer.lockLayers", json!({ lock: false })).unwrap();
    }
    app.run("layer.select", json!({"layer": inner})).unwrap();
    assert!(gradient_behind_enabled(&app), "the group's locks are off again");

    app.run("layer.newFillLayer.solidColor", json!({"color": "#336699"})).unwrap();
    assert!(!gradient_behind_enabled(&app), "solid colour fill");
    assert!(matches!(
        app.session.active().unwrap().doc.layer(app.session.active().unwrap().active_layer.unwrap()).unwrap().content,
        LayerContent::Fill(Fill::Solid(_))
    ));
}

#[test]
fn behind_stays_enabled_on_pixel_type_group_hidden_and_position_locked() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "P"})).unwrap();
    assert!(gradient_behind_enabled(&app), "pixel");

    app.run("type.create", json!({"text": "Hi", "x": 4.0, "y": 12.0})).unwrap();
    assert!(gradient_behind_enabled(&app), "Type");

    app.run("layer.new.layer", json!({"name": "G"})).unwrap();
    app.run("layer.groupLayers", json!({"name": "Folder"})).unwrap();
    assert!(gradient_behind_enabled(&app), "group");

    app.run("layer.new.layer", json!({"name": "H"})).unwrap();
    app.run("layer.hideLayers", json!({})).unwrap();
    assert!(gradient_behind_enabled(&app), "hidden");

    app.run("layer.showLayers", json!({})).unwrap();
    app.run("layer.lockLayers", json!({"position": true})).unwrap();
    assert!(gradient_behind_enabled(&app), "position lock only");
}

#[test]
fn a_kept_behind_choice_shows_and_paints_as_normal_where_greyed() {
    let mut app = app();
    app.run("layer.new.layer", json!({"name": "Ink"})).unwrap();
    let ink = active_id(&app);
    app.ui.tool_options.gradient_behind = true;
    assert!(gradient_behind_enabled(&app));

    let bg =
        app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.id).find(|id| app.session.active().unwrap().doc.is_background(*id)).unwrap();
    app.run("layer.select", json!({"layer": bg.0})).unwrap();
    assert!(!gradient_behind_enabled(&app));
    assert!(app.ui.tool_options.gradient_behind, "choice kept");
    // The bar shows Normal (Some(blend)), not Behind, while greyed — exercised via behind_ok in bar.rs.

    app.run("layer.select", json!({"layer": ink})).unwrap();
    assert!(gradient_behind_enabled(&app));
    assert!(app.ui.tool_options.gradient_behind, "choice returns");
}
