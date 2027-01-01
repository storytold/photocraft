//! #32157: a swatch dragged onto a shape layer's row in the Layers panel colours that layer; other rows take nothing.

use craft::layers::ui::panel::LayerPosition;
use photocraft_doc::{Fill, LayerContent, LayerId};
use serde_json::json;

use super::LayerRowDrop;
use crate::PhotocraftApp;

fn made(reply: &serde_json::Value) -> LayerId {
    LayerId(reply["layer"].as_u64().unwrap())
}

#[test]
fn only_a_shape_row_takes_a_swatch_and_the_drop_colours_it() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    let background = app.session.active().unwrap().active_layer.unwrap();
    let shape = made(&app.run("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "fill": "#00ff00"})).unwrap());
    let pixels = made(&app.run("layer.new.layer", json!({})).unwrap());
    let (doc, view) = (app.session.active().unwrap().doc.clone(), app.session.active().unwrap().channel_view.clone());
    let drop = LayerRowDrop::Swatch("RGB Red".into());

    assert!(drop.taken(&doc, &view, shape, LayerPosition::Into));
    for (id, position) in [(shape, LayerPosition::Before), (shape, LayerPosition::After), (pixels, LayerPosition::Into), (background, LayerPosition::Into)] {
        assert!(!drop.taken(&doc, &view, id, position), "{id:?} {position:?}");
        assert_eq!(drop.command(&doc, &view, id, position, false), None);
    }
    assert_eq!(drop.command(&doc, &view, shape, LayerPosition::Into, true), None, "a copy drop was not measured");

    let (id, params) = drop.command(&doc, &view, shape, LayerPosition::Into, false).unwrap();
    assert_eq!(app.run(&id, params).unwrap()["layer"], shape.0);
    let st = app.session.active().unwrap();
    let LayerContent::Shape(filled) = &st.doc.layer(shape).unwrap().content else { panic!("a shape layer") };
    assert!(matches!(filled.fill, Some(Fill::Solid(c)) if c.to_rgb() == [1.0, 0.0, 0.0]));
    assert_eq!((st.active_layer, st.history.undo_label()), (Some(shape), Some("Set Shape Layer Fill")));

    // A locked shape's row takes nothing, as the command would change nothing there.
    app.run("layer.select", json!({"layer": shape.0})).unwrap();
    app.run("layer.lockLayers", json!({"all": true})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    assert!(!drop.taken(&doc, &view, shape, LayerPosition::Into), "a locked shape");

    // Nor does a row with one channel targeted, where the command changes nothing either.
    app.run("layer.lockLayers", json!({"all": false})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    assert!(drop.taken(&doc, &view, shape, LayerPosition::Into), "unlocked again");
    let channel = photocraft_engine::channel_cmds::ChannelView { target: photocraft_engine::channel_cmds::ChannelTarget::Color(0), ..view.clone() };
    assert!(!drop.taken(&doc, &channel, shape, LayerPosition::Into), "a channel targeted");
}

#[test]
fn a_drop_that_goes_through_clears_an_earlier_refusal_and_only_that() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.ui.status = crate::i18n::fmt(tl!("The swatch was not applied: {reason}"), &[("reason", "a selection is active")]);
    super::swatches_ui::clear_refusal(&mut app);
    assert!(app.ui.status.is_empty());
    app.ui.status = "Saved.".into();
    super::swatches_ui::clear_refusal(&mut app);
    assert_eq!(app.ui.status, "Saved.");
}
