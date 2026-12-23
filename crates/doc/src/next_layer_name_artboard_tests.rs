//! New Layer counts artboard contents without changing the unmeasured plain-group rule.
use crate::{Artboard, ColorMode, Document, Layer, LayerContent, PixelFormat, Rect, SampleType, Size};

fn layer(name: &str) -> Layer {
    Layer::raster(name, PixelFormat::RGBA8)
}
fn board(name: &str, children: Vec<Layer>) -> Layer {
    let mut layer = Layer::group(name, children);
    let LayerContent::Group(group) = &mut layer.content else { panic!("group fixture") };
    group.artboard = Some(Artboard::new(Rect::new(0, 0, 64, 64)));
    layer
}
fn doc(layers: Vec<Layer>) -> Document {
    let mut doc = Document::new("Original naming fixture", Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    doc.layers = layers.into();
    doc
}

#[test]
fn artboard_children_and_root_layers_share_the_highest_number() {
    let mut d = doc(vec![layer("Out"), board("Artboard 1", vec![layer("Layer 2")]), board("Artboard 2", vec![layer("Layer 5")])]);
    assert_eq!(d.next_layer_suggestion(), "Layer 6");
    d.layers.push(layer("Layer 8"));
    assert_eq!(d.next_layer_suggestion(), "Layer 9", "root numbers still participate");
}

#[test]
fn plain_group_contents_count_at_any_depth() {
    // #22446: numbered layers inside plain groups count too, also inside an artboard.
    let d = doc(vec![Layer::group("Plain root", vec![layer("Layer 9")]), board("Artboard", vec![layer("Layer 5")])]);
    assert_eq!(d.next_layer_suggestion(), "Layer 10", "a plain group's layer counts");
    let inner = Layer::group("Plain inner", vec![Layer::group("Deeper", vec![layer("Layer 12")])]);
    let d = doc(vec![layer("Layer 3"), board("Artboard", vec![layer("Layer 5"), inner])]);
    assert_eq!(d.next_layer_suggestion(), "Layer 13", "a layer two groups down inside an artboard counts");
    let d = doc(vec![Layer::group("Layer 7", vec![layer("Out")])]);
    assert_eq!(d.next_layer_suggestion(), "Layer 8", "a group's own name still counts");
}

#[test]
fn artboard_name_parsing_and_ties_match_the_root_rule() {
    let names = ["Layer 5", "Layer 5", "layer 99", "Layer 7 copy", "Layer 9 ", "Layer 18446744073709551616"];
    let root = doc(names.iter().map(|name| layer(name)).collect());
    let nested = doc(vec![layer("Layer 5"), board("Artboard", names.iter().map(|name| layer(name)).collect())]);
    assert_eq!(root.next_layer_suggestion(), "Layer 6");
    assert_eq!(nested.next_layer_suggestion(), root.next_layer_suggestion());
    assert_eq!(doc(vec![board("Artboard", vec![layer("not numbered")])]).next_layer_suggestion(), "Layer 1");
}

#[test]
fn artboard_number_overflow_keeps_the_existing_saturating_rule() {
    let largest = format!("Layer {}", u64::MAX);
    let d = doc(vec![board("Artboard", vec![layer(&largest)])]);
    assert_eq!(d.next_layer_suggestion(), largest);
    let d = doc(vec![board("Artboard", vec![layer(&format!("Layer {}", u64::MAX - 1))])]);
    assert_eq!(d.next_layer_suggestion(), largest);
}
