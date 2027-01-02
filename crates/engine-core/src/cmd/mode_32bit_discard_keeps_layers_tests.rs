//! 32 Bits/Channel with `"flatten": false`, as OK in the mode prompt sends it (#28452).

use super::*;

const BITS_32: &str = "image.mode.bits32";

fn vibrance() -> Layer {
    Layer::new("Vibrance", LayerContent::Adjustment(Adjustment::Vibrance { vibrance: 0.0, saturation: -100.0, temperature: 0.0, tint: 0.0, use_legacy: true }))
}

fn document(top: Layer) -> Document {
    let mut doc = Document::new("Mode conversion", Size::new(4, 2), ColorMode::Rgb, SampleType::U8);
    let mut layers = Vec::new();
    for (name, area, color) in [("Base", doc.bounds(), [0.2, 0.5, 0.8, 1.0]), ("Spot", Rect::new(1, 0, 2, 1), [0.8, 0.1, 0.2, 1.0])] {
        let mut layer = Layer::raster(name, PixelFormat::RGBA8);
        layer.surface_mut().unwrap().fill_rect(area, &color);
        layers.push(layer);
    }
    layers.push(top);
    doc.layers = layers.into();
    doc
}

fn convert(doc: Document, params: Value) -> Session {
    let mut s = crate::session();
    s.add_document(doc, None);
    s.execute(BITS_32, params).unwrap();
    s
}

#[test]
fn flatten_keeps_the_slice_of_a_shown_layer_as_a_user_slice() {
    let source = document(vibrance());
    let spot = source.layers[1].id;
    let mut s = crate::session();
    s.add_document(source, None);
    s.execute("layer.select", json!({"layer": spot.0})).unwrap();
    s.execute("layer.newLayerBasedSlice", json!({})).unwrap();
    let before = s.active().unwrap().doc.slices.list.clone();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].origin, photocraft_doc::slices::SliceOrigin::Layer);

    s.execute(BITS_32, json!({"flatten": true})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.depth, SampleType::F32);
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.slices.list.len(), 1, "the slice outlives the layer it followed");
    let kept = &doc.slices.list[0];
    assert_eq!((kept.origin, kept.layer, kept.rect), (photocraft_doc::slices::SliceOrigin::User, None, before[0].rect));

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.slices.list, before);
}

#[test]
fn a_declined_merge_discards_the_layer_and_keeps_the_others() {
    let source = document(vibrance());
    let mut without = source.clone();
    without.remove(source.layers[2].id);
    let control = convert(without, json!({}));
    let control = &control.active().unwrap().doc;

    let mut s = convert(source.clone(), json!({"flatten": false}));
    let state = s.active().unwrap();
    let ids = |doc: &Document| doc.layers.iter().map(|layer| layer.id).collect::<Vec<_>>();
    assert_eq!(state.doc.depth, SampleType::F32);
    assert_eq!(ids(&state.doc), ids(&source)[..2]);
    assert_eq!(photocraft_compose::flatten(&state.doc).px, photocraft_compose::flatten(control).px);
    assert_eq!(state.history.past_len(), 1);
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(ids(&s.active().unwrap().doc), ids(&source));

    // In a group, which was not measured, the declined merge changes nothing yet.
    let grouped = document(Layer::group("Group", vec![vibrance()]));
    let [declined, unsaid] = [json!({"flatten": false}), json!({})].map(|params| convert(grouped.clone(), params));
    let [declined, unsaid] = [&declined, &unsaid].map(|s| &s.active().unwrap().doc);
    assert_eq!(declined.layer_count(), unsaid.layer_count());
    assert_eq!(photocraft_compose::flatten(declined).px, photocraft_compose::flatten(unsaid).px);
}
