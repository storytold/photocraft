//! #31302: the editor of an Oil Paint Smart Filter saved without some values opens with the ones it renders with, so OK
//! without an edit keeps its look.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::PhotocraftApp;

#[test]
fn ok_without_an_edit_keeps_the_look_of_a_filter_saved_without_values() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 24, "height": 16})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("filter.render.clouds", json!({"seed": 5})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.stylize.oilPaint", json!({})).unwrap();
    app.run("layer.smartFilter.setParams", json!({"index": 0, "params": {"stylization": 6}, "replace": true})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let pixels = |app: &PhotocraftApp| photocraft_compose::flatten(&app.session.active().unwrap().doc);
    let before = pixels(&app);
    let smart = |app: &PhotocraftApp| {
        let LayerContent::Smart(smart) = app.session.active().unwrap().doc.layer(layer).unwrap().content.clone() else { panic!("a smart object") };
        smart
    };

    let ctx = app.ctx().clone();
    let old = smart(&app);
    crate::smart_ui::open_editor(&mut app, &ctx, layer.0, &old, 0);
    let id = app.framework.dialogs.stack().ids().next().expect("the editor opens");
    let shown: Value = serde_json::to_value(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields().clone()).unwrap();
    let values = |params: &Value| ["stylization", "cleanliness", "scale", "bristleDetail", "shine"].map(|key| params[key].as_f64());
    assert_eq!(values(&shown), [6.0, 5.0, 1.0, 5.0, 1.0].map(Some));

    let _ = crate::dialogs::confirm(&mut app, &ctx, id);
    for _ in 0..3 {
        crate::testing::run_ui(&ctx, Default::default(), |ui| crate::dialogs::run(&mut app, ui));
    }
    assert!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_none(), "OK closes the editor");
    assert_eq!(values(&smart(&app).smart_filters[0].params), values(&shown), "OK stores them");
    assert!(before == pixels(&app));
}
