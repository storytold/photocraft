//! Layer > New has one separator, before Layer Via Copy (#30568): Group from
//! Layers… flows straight into the artboard and frame items.

use crate::menu_catalog::CATALOG;

#[test]
fn layer_new_has_a_single_separator_before_layer_via_copy() {
    let ids: Vec<&str> = CATALOG.iter().filter(|r| r.0 == ["Layer", "New"]).map(|r| r.3).collect();
    let expected = [
        "layer.new.layer",
        "layer.new.layerFromBackground",
        "layer.new.backgroundFromLayer",
        "layer.new.group",
        "layer.new.groupFromLayers",
        "layer.new.artboard",
        "layer.new.artboardFromGroup",
        "layer.new.artboardFromLayers",
        "layer.new.frameFromLayers",
        "layer.frame.convert",
        "---",
        "layer.new.layerViaCopy",
        "layer.new.layerViaCut",
    ];
    assert_eq!(ids, expected);
}
