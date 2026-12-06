//! The Photomerge option that fills transparent areas leaves a top layer named after the first
//! source plus " (merged)", and keeps the merged area selected (#14096).

#![cfg(not(target_arch = "wasm32"))]

use super::*;

use super::photomerge_layer_order_tests::three_tiles;

/// The three overlapping tiles of the layer-order tests, merged with or without the fill.
fn merged(fill: bool) -> Session {
    let mut s = three_tiles();
    s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "contentAwareFill": fill})).unwrap();
    s
}

#[test]
fn the_filled_layer_is_named_after_the_first_source_and_the_merged_area_is_selected() {
    let s = merged(true);
    let d = &s.active().unwrap().doc;
    let top = d.layers.last().unwrap();
    assert_eq!(top.name, "t1.tif (merged)");
    assert!(top.mask.is_none(), "the merged layer has no mask");
    let sel = d.selection.as_ref().expect("a selection stays active");
    // The merged area is selected: the middle of the canvas is inside it.
    let b = d.bounds();
    assert!(sel.rgba((b.x0 + b.x1) / 2, (b.y0 + b.y1) / 2)[0] > 0.5, "the middle is selected");
}

#[test]
fn without_the_fill_there_is_no_merged_layer_and_no_selection() {
    let s = merged(false);
    let d = &s.active().unwrap().doc;
    assert!(d.layers.iter().all(|l| !l.name.ends_with("(merged)")));
    assert!(d.selection.is_none());
}
