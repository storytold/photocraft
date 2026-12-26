//! #6740: the Background's lock is a partial lock (it keeps the layer in place and opaque, its pixels still take
//! paint) and a click on it makes a normal layer. The real Layers panel's lock says so in its tooltip and accessible
//! name, after "Unlock Background"; any other layer's lock stays "Unlock {row}" alone.

use craft::layers::ui::tree::LayerTree;
use egui::Modifiers;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, harness};
use crate::panels::layers_tree::PhotoLayers;

/// A new document with its white Background, and above it "Locked", a pixel layer with its pixels locked.
fn document() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Locked"})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s
}

/// What the panel adds to the lock of the bottom layer and of the top one.
fn hints(s: Session) -> [Option<String>; 2] {
    let app = PhotocraftApp::new(s, crate::Services::default());
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(&app, st, &Default::default(), false, None);
    [&st.doc.layers[0], &st.doc.layers[st.doc.layers.len() - 1]].map(|layer| tree.info(&layer.id).lock_hint)
}

#[test]
fn the_background_lock_says_whether_its_pixels_still_take_paint() {
    let [background, locked] = hints(document());
    let hint = background.expect("the Background's lock carries its explanation");
    assert!(hint.contains("can still be painted") && hint.contains("normal layer"), "{hint:?}");
    assert_eq!(locked, None, "another layer's lock keeps its plain name");

    let mut s = document();
    s.edit("lock the Background's pixels", |doc, _| {
        doc.background_mut().unwrap().locks.pixels = true;
        Ok(())
    })
    .unwrap();
    let [background, _] = hints(s);
    let hint = background.expect("the pixel lock keeps the Background");
    assert!(!hint.contains("can still be painted") && hint.contains("normal layer"), "pixels are locked: {hint:?}");

    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().doc.is_multichannel_inks_only(), "the image is in the ink channels");
    let [background, _] = hints(s);
    let hint = background.expect("the Background row stays");
    assert!(!hint.contains("can still be painted") && !hint.contains("pixels are locked"), "the pixels are in the channels: {hint:?}");
    assert!(hint.contains("target a channel") && hint.contains("normal layer"), "it sends the user to a channel: {hint:?}");
}

#[test]
fn a_click_on_the_background_lock_makes_a_normal_layer_whose_lock_is_gone() {
    let mut h = harness(document());
    assert!(h.query_by_label("Unlock Locked").is_some(), "another layer's lock keeps its plain name");
    let lock = h.get_by_label_contains("Unlock Background");
    let name = lock.accesskit_node().label().unwrap();
    assert!(name.contains("can still be painted"), "the lock's name carries the hint: {name:?}");
    let at = lock.rect().center();
    click(&mut h, at, Modifiers::NONE);
    let doc = &h.state().session.active().unwrap().doc;
    let bottom = &doc.layers[0];
    assert!(!doc.is_background(bottom.id), "the Background became a normal layer");
    assert!(h.query_by_label_contains(&format!("Unlock {}", bottom.name)).is_none(), "the normal layer has no lock to explain");
}
