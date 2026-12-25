//! #32059: a layer row's tooltip gives that row's own blend mode, Opacity and Fill. Where it shows is craft-layers'
//! `panel_row_tip` test.

use craft::layers::ui::tree::LayerTree;
use photocraft_color::BlendMode;
use photocraft_doc::Layer;
use serde_json::json;

use super::PhotoLayers;
use crate::PhotocraftApp;

#[test]
fn each_rows_tooltip_gives_its_own_values_whichever_layer_is_active() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16, "background": "transparent"})).unwrap();
    let format = app.session.active().unwrap().doc.pixel_format();
    let mut red = Layer::raster("Red", format);
    red.blend = BlendMode::Multiply;
    red.opacity = 0.5;
    red.fill_opacity = 0.29;
    let group = Layer::group("Group", vec![]);
    let (red_id, group_id) = (red.id, group.id);
    app.session
        .edit("fixture", |doc, _| {
            doc.layers = vec![red, group].into();
            Ok(())
        })
        .unwrap();
    app.run("layer.select", json!({"layer": group_id.0})).unwrap();

    let tree = PhotoLayers::new(&app, app.session.active().unwrap(), &Default::default(), false, None);
    let tip = |id| tree.row_tip(&id).map(|tip| tip.as_str().to_owned());
    assert_eq!(tip(red_id).as_deref(), Some("Blend mode: Multiply\nOpacity: 50%\nFill: 29%"));
    assert_eq!(tip(group_id).as_deref(), Some("Blend mode: Pass Through\nOpacity: 100%\nFill: 100%"));
}
