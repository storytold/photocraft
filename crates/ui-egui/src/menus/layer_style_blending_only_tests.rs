use crate::PhotocraftApp;
use serde_json::json;

const COPY: &str = "layer.layerStyle.copyLayerStyle";
const CLEAR: &str = "layer.layerStyle.clear";

fn check(app: &PhotocraftApp, available: bool) {
    for id in [COPY, CLEAR] {
        assert_eq!(crate::menus::is_enabled(app, id), available, "{id}");
    }
    assert!(!crate::menus::is_enabled(app, "layer.layerStyle.createLayer"));
}

#[test]
fn copy_and_clear_follow_blending_even_without_effects() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":32,"height":32,"background":"white"})).unwrap();
    check(&app, false);
    app.run("layer.new.layer", json!({})).unwrap();
    check(&app, false);
    for options in [
        json!({"opacity":50}),
        json!({"fillOpacity":60}),
        json!({"blend":"Multiply"}),
        json!({"channels":[true,false,true]}),
        json!({"blendIf":{"channel":"gray","thisLayer":[50,255]}}),
        json!({"knockout":"shallow","blendInteriorEffectsAsGroup":true,"transparencyShapesLayer":false}),
    ] {
        app.run("layer.layerStyle.blendingOptions", options).unwrap();
        check(&app, true);
        let style = |app: &PhotocraftApp| {
            let st = app.session.active().unwrap();
            let l = st.doc.layer(st.active_layer.unwrap()).unwrap();
            (l.opacity, l.fill_opacity, l.blend, l.excluded_channels, l.blend_if.clone(), l.advanced)
        };
        let source = style(&app);
        app.run(COPY, json!({})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("layer.layerStyle.pasteLayerStyle", json!({})).unwrap();
        assert_eq!(style(&app), source);
        app.run(CLEAR, json!({})).unwrap();
        check(&app, false);
    }
    app.run("layer.groupLayers", json!({})).unwrap();
    check(&app, false);
}
