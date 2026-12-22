//! #17517: a Solid Color row targets its fill, while its mask thumbnail stays a mask target.

use craft::behavior::SelectionChange;
use craft::layers::ui::panel::{LayerSelect, LayersEvent};
use craft::layers::ui::tree::{LayerPart, LayerRowKey};
use egui::Modifiers;
use photocraft_doc::{Fill, LayerContent, LayerId};
use photocraft_engine::mask_view_cmds;
use serde_json::{Value, json};

use super::apply_layers_events;
use crate::PhotocraftApp;
use crate::canvas::testing::{move_to, press, release};
use crate::state::Tool;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 150})).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Gradient;
    app.ui.tool_options.gradient_classic = false;
    app.ui.extras.snap = false;
    app
}

fn add_layer(app: &mut PhotocraftApp, command: &str, params: Value) -> LayerId {
    LayerId(app.run(command, params).unwrap()["layer"].as_u64().unwrap())
}

fn click(app: &mut PhotocraftApp, id: LayerId, part: Option<LayerPart>) {
    let row = LayerRowKey::Layer(id);
    let select = LayerSelect::new(SelectionChange::Set(vec![id]), part).on_row(&row);
    let ctx = app.ctx().clone();
    apply_layers_events(app, &ctx, vec![LayersEvent::Select(select)]);
    assert_eq!(app.session.active().unwrap().active_layer, Some(id));
}

fn drag_gradient(app: &mut PhotocraftApp) {
    press(app, [40.0, 60.0], Modifiers::NONE);
    move_to(app, [100.0, 60.0], Modifiers::NONE);
    move_to(app, [160.0, 60.0], Modifiers::NONE);
    release(app, [160.0, 60.0], Modifiers::NONE);
}

#[test]
fn a_solid_color_row_targets_its_fill_for_the_live_gradient_drag() {
    let mut app = app();
    let solid = add_layer(&mut app, "layer.newFillLayer.solidColor", json!({"color": "#336699"}));
    let above = add_layer(&mut app, "layer.new.layer", json!({"name": "Above"}));
    let doc = &app.session.active().unwrap().doc;
    let original = doc.layer(solid).unwrap().clone();
    assert!(original.mask.is_some());

    click(&mut app, solid, None);
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"));
    click(&mut app, solid, Some(LayerPart::LayerMask));
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    click(&mut app, solid, Some(LayerPart::Pixels));
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"));
    click(&mut app, solid, Some(LayerPart::LayerMask));
    assert_eq!(crate::canvas::paint_target(&app), json!("mask"));
    click(&mut app, solid, None);
    assert_eq!(crate::canvas::paint_target(&app), json!("pixels"), "the selected row name returns to the fill");
    for mode in ["gray", "overlay"] {
        app.run(mask_view_cmds::ID, json!({"layer": solid.0, "mode": mode})).unwrap();
        assert_eq!(crate::canvas::paint_target(&app), json!("mask"), "{mode} view targets the mask");
        click(&mut app, solid, None);
        assert!(mask_view_cmds::current(app.session.active().unwrap()).is_none(), "{mode} view closes on a row name click");
        assert_eq!(crate::canvas::paint_target(&app), json!("pixels"), "{mode} view returns to fill painting");
    }

    let before = app.session.active().unwrap().doc.layers.len();
    drag_gradient(&mut app);
    let st = app.session.active().unwrap();
    assert_eq!(st.doc.layers.len(), before + 1);
    let slot = st.doc.layers.iter().position(|layer| layer.id == solid).unwrap();
    let gradient = &st.doc.layers[slot + 1];
    assert!(matches!(gradient.content, LayerContent::Fill(Fill::Gradient { .. })));
    assert_eq!(st.active_layer, Some(gradient.id));
    assert_eq!(st.doc.layers[slot + 2].id, above);
    assert!(st.doc.layers[slot] == original, "the Solid Color fill and its entire mask are unchanged");

    click(&mut app, solid, Some(LayerPart::LayerMask));
    drag_gradient(&mut app);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layers.len(), before + 1, "the mask drag does not add another layer");
    let solid = doc.layer(solid).unwrap();
    assert!(solid.content == original.content && solid.mask != original.mask, "the mask drag edits only the mask");
}

#[test]
fn other_fill_and_adjustment_rows_keep_targeting_their_pixel_masks() {
    let mut app = app();
    let path = json!({"subpaths": [{"closed": true, "knots": [[10, 10], [20, 10], [20, 20], [10, 20]]}]});
    for (command, params) in [
        ("layer.newAdjustmentLayer.curves", json!({})),
        ("layer.newFillLayer.gradient", json!({})),
        ("layer.newFillLayer.pattern", json!({"pattern": "Checkerboard"})),
        ("layer.newFillLayer.solidColor", json!({"color": "#336699", "path": path})),
    ] {
        let id = add_layer(&mut app, command, params);
        if app.session.active().unwrap().doc.layer(id).unwrap().mask.is_none() {
            app.run("layer.layerMask.revealAll", json!({"layer": id.0})).unwrap();
        }
        click(&mut app, id, Some(LayerPart::Pixels));
        assert!(!app.ui.mask_target, "{command}: the content thumbnail clears the row's mask target");
        click(&mut app, id, None);
        assert!(app.ui.mask_target, "{command}: the row still targets the pixel mask");
        assert_eq!(crate::canvas::paint_target(&app), json!("mask"), "{command}");
    }
}
