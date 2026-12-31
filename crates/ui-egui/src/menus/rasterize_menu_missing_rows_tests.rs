//! #30599: Layer › Rasterize lists Generative, Dynamic and 3D, greyed on every layer until their behaviour is specified.

use serde_json::json;

use super::*;

const ROWS: [&str; 3] = ["layer.rasterize.generative", "layer.rasterize.dynamic", "layer.rasterize.threeD"];

/// The entries of Layer › Rasterize with whether each is enabled.
fn rows(app: &PhotocraftApp) -> Vec<(String, bool)> {
    menu_rows(app).into_iter().filter(|r| r.path == ["Layer", "Rasterize"]).map(|r| (r.command.id, r.enabled)).collect()
}

#[test]
fn the_rows_stand_in_their_places_and_stay_greyed_on_every_layer() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    let ids: Vec<String> = rows(&app).into_iter().map(|(id, _)| id).collect();
    let places = ["smartObject", "generative", "dynamic", "video", "threeD", "layerStyle"].map(|name| format!("layer.rasterize.{name}"));
    assert!(ids.windows(places.len()).any(|window| window == places), "{ids:?}");

    let greyed = |app: &PhotocraftApp, on: &str| {
        let enabled: Vec<String> = rows(app).into_iter().filter(|(_, enabled)| *enabled).map(|(id, _)| id).collect();
        assert!(!enabled.iter().any(|id| ROWS.contains(&id.as_str())), "{on}: {enabled:?}");
        enabled
    };
    greyed(&app, "Background");
    for (command, params) in [
        ("layer.new.layer", json!({})),
        ("shape.create", json!({"kind": "rect", "rect": [5, 5, 20, 20], "fill": "#ff0000"})),
        ("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})),
        ("layer.newAdjustmentLayer.invert", json!({})),
        ("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})),
        ("type.dynamicText.block", json!({})),
        ("layer.smartObjects.convertToSmartObject", json!({})),
        ("layer.new.group", json!({})),
    ] {
        app.run(command, params).unwrap();
        greyed(&app, command);
    }

    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app.session
        .edit("Generative", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let shown = layer.surface().unwrap().clone();
            layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("a cloud", vec![shown])));
            Ok(())
        })
        .unwrap();
    assert!(greyed(&app, "a generative layer").contains(&"layer.rasterize.layer".to_owned()), "Rasterize › Layer still takes it");
    for id in ROWS {
        assert!(app.run(id, json!({})).is_err(), "{id} does nothing yet");
    }
}
