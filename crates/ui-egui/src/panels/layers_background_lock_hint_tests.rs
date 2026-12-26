//! #6740: the Background's lock is a partial lock (it keeps the layer in place and opaque, its pixels still take
//! paint) and a click on it makes a normal layer. The real Layers panel's lock says so in its tooltip and accessible
//! name, after "Unlock Background"; any other layer's lock stays "Unlock {row}" alone.

use egui::Modifiers;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, click, harness};

/// The accessible names of the panel's nodes that start with `Unlock {row}`.
fn unlock_names(h: &H, row: &str) -> Vec<String> {
    let start = format!("Unlock {row}");
    h.query_all_by_label_contains(&start).filter_map(|node| node.accesskit_node().label()).filter(|label| label.starts_with(&start)).collect()
}

/// A new document with its white Background, and above it "Locked", a pixel layer with its pixels locked.
fn document() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Locked"})).unwrap();
    s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
    s
}

#[test]
fn the_background_lock_explains_that_its_pixels_still_take_paint_and_a_click_makes_a_normal_layer() {
    let h = harness(document());
    let names = unlock_names(&h, "Background");
    let [name] = names.as_slice() else { panic!("one lock on the Background row, found {names:?}") };
    assert!(name.len() > "Unlock Background".len(), "the Background's lock carries its explanation: {name:?}");
    assert!(name.contains("painted"), "it says the pixels still take paint: {name:?}");
    assert!(name.contains("normal layer"), "it says what unlocking does: {name:?}");
    assert_eq!(unlock_names(&h, "Locked"), ["Unlock Locked"], "another layer's lock keeps its plain name");
}

#[test]
fn a_background_with_its_pixels_locked_does_not_claim_they_take_paint() {
    let mut s = document();
    let background = s.active().unwrap().doc.layers[0].id;
    s.edit("lock the Background's pixels", |doc, _| {
        if let Some(b) = doc.background_mut() {
            b.locks.pixels = true;
        }
        Ok(())
    })
    .unwrap();
    assert!(s.active().unwrap().doc.is_background(background), "the pixel lock keeps the Background");
    let h = harness(s);
    let names = unlock_names(&h, "Background");
    let [name] = names.as_slice() else { panic!("one lock on the Background row, found {names:?}") };
    assert!(!name.contains("can still be painted"), "pixels are locked: {name:?}");
    assert!(name.contains("normal layer"), "it still says what unlocking does: {name:?}");
}

#[test]
fn a_click_on_the_background_lock_makes_a_normal_layer_whose_lock_is_gone() {
    let mut h = harness(document());
    let lock = h.get_by_label_contains("Unlock Background").rect();
    click(&mut h, lock.center(), Modifiers::NONE);
    let app = h.state();
    let doc = &app.session.active().unwrap().doc;
    let bottom = &doc.layers[0];
    assert!(!doc.is_background(bottom.id), "the Background became a normal layer");
    assert!(unlock_names(&h, &bottom.name).is_empty(), "the normal layer has no lock to explain");
}

#[test]
fn a_multichannel_background_lock_sends_the_user_to_a_channel_instead_of_claiming_it_takes_paint() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 32, "height": 24, "mode": "cmyk", "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(doc.is_multichannel_inks_only(), "the image is in the ink channels");
    assert!(doc.background().is_some(), "the Background row stays");
    let h = harness(s);
    let names = unlock_names(&h, "Background");
    let [name] = names.as_slice() else { panic!("one lock on the Background row, found {names:?}") };
    assert!(!name.contains("can still be painted"), "painting the row is refused: {name:?}");
    assert!(!name.contains("pixels are locked"), "the pixels are not locked, they are in the channels: {name:?}");
    assert!(name.contains("channel"), "it sends the user to a channel: {name:?}");
    assert!(name.contains("normal layer"), "it still says what unlocking does: {name:?}");
}
