//! #30598: Layer › Rasterize › Layer is enabled on a group that holds a type layer, and changes no layer.

use photocraft_doc::LayerId;
use serde_json::json;

use super::*;

const RASTERIZE: &str = "layer.rasterize.layer";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app
}

fn enabled(app: &mut PhotocraftApp) -> bool {
    menu_rows(app).into_iter().find(|r| r.command.id == RASTERIZE).unwrap().enabled
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

fn group_of(app: &mut PhotocraftApp, layer: u64) -> u64 {
    app.run("layer.select", json!({"layers": [layer]})).unwrap();
    app.run("layer.new.groupFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap()
}

#[test]
fn a_group_holding_a_type_layer_takes_the_command_and_changes_no_layer() {
    let mut app = app();
    let text = app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let group = group_of(&mut app, text);
    app.run("layer.select", json!({"layers": [group]})).unwrap();
    assert!(enabled(&mut app));
    let before = app.session.active().unwrap().doc.layer(LayerId(group)).cloned().unwrap();
    let steps_before = steps(&app);
    app.run(RASTERIZE, json!({})).unwrap();
    assert_eq!(steps(&app), steps_before + 1, "one history state");
    let after = app.session.active().unwrap().doc.layer(LayerId(group)).cloned().unwrap();
    assert!(matches!(after.children().unwrap()[0].content, photocraft_doc::LayerContent::Text(_)), "the type layer is still a type layer");
    let shape = |l: &photocraft_doc::Layer| l.children().unwrap().iter().map(|c| (c.id, c.name.clone(), c.visible, c.content.kind_name())).collect::<Vec<_>>();
    assert_eq!(shape(&before), shape(&after), "nothing in the group changed");
}

#[test]
fn an_empty_group_stays_greyed_and_is_refused() {
    let mut app = app();
    app.run("layer.new.group", json!({})).unwrap();
    assert!(!enabled(&mut app));
    let steps_before = steps(&app);
    assert!(app.run(RASTERIZE, json!({})).is_err());
    assert_eq!(steps(&app), steps_before);
}

#[test]
fn a_group_selected_with_a_pixel_layer_keeps_today_s_state() {
    let mut app = app();
    let text = app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let group = group_of(&mut app, text);
    let pixels = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layers": [group, pixels]})).unwrap();
    assert!(!enabled(&mut app));
}

/// A vector mask on such a group is work the command did before this change: it still becomes a pixel mask, in one
/// history state, and the type layer inside stays a type layer.
#[test]
fn a_group_holding_a_type_layer_still_has_its_vector_mask_rasterized() {
    let mut app = app();
    let text = app.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap()["layer"].as_u64().unwrap();
    let group = group_of(&mut app, text);
    app.run("layer.select", json!({"layers": [group]})).unwrap();
    app.run("layer.vectorMask.revealAll", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.layer(LayerId(group)).unwrap().vector_mask.is_some());
    assert!(enabled(&mut app));
    let steps_before = steps(&app);
    app.run(RASTERIZE, json!({})).unwrap();
    assert_eq!(steps(&app), steps_before + 1, "one history state");
    let after = app.session.active().unwrap().doc.layer(LayerId(group)).cloned().unwrap();
    assert!(after.vector_mask.is_none(), "the vector mask is rasterized");
    assert!(after.mask.is_some(), "into a pixel mask");
    assert!(matches!(after.children().unwrap()[0].content, photocraft_doc::LayerContent::Text(_)), "the type layer is still a type layer");
}
