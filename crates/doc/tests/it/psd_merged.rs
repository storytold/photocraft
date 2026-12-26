use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{CompositeState, Document, Layer, LayerContent, Size};

fn nested() -> Document {
    let mut doc = Document::new("d", Size::new(4, 4), ColorMode::Rgb, SampleType::U8);
    let inner = Layer::group("inner", Vec::new());
    doc.layers.push(Layer::group("outer", vec![inner]));
    doc
}

fn set_expanded(layer: &mut Layer, value: bool) {
    if let LayerContent::Group(g) = &mut layer.content {
        g.expanded = value;
        for child in &mut g.children {
            set_expanded(child, value);
        }
    }
}

#[test]
fn opening_or_closing_a_group_keeps_the_state() {
    let mut doc = nested();
    let state = CompositeState::of(&doc);
    assert!(state.matches(&doc));
    for layer in doc.layers.iter_mut() {
        set_expanded(layer, false);
    }
    assert!(state.matches(&doc), "expanded flags at every level are not part of the state");
}

#[test]
fn a_change_inside_a_group_breaks_the_state() {
    let mut doc = nested();
    let state = CompositeState::of(&doc);
    if let LayerContent::Group(g) = &mut doc.layers[0].content {
        g.children[0].opacity = 0.5;
    }
    assert!(!state.matches(&doc));
}
