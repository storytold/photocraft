//! A Grain adjustment layer (#1748) survives a `.pcraft` round trip, and a Grain record missing
//! fields loads with a new layer's settings, as `#[serde(default)]` promises.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerContent, Size};
use photocraft_format::*;

#[test]
fn grain_round_trips_and_a_partial_record_takes_the_defaults() {
    let mut doc = Document::new("grain", Size::new(8, 8), ColorMode::Rgb, SampleType::U16);
    let grain = Adjustment::Grain { amount: 64.0, size: 12.5, roughness: 80.0, monochrome: false, seed: Some(-16_777_217) };
    doc.layers.push(Layer::new("Grain 1", LayerContent::Adjustment(grain.clone())));
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert_eq!(load_from_bytes(&bytes).unwrap(), doc);

    let m = read_manifest(&bytes).unwrap();
    let mut v = serde_json::to_value(&m.document).unwrap();
    let fields = v["layers"][0]["content"]["adjustment"]["Grain"].as_object_mut().unwrap();
    fields.retain(|k, _| k == "amount");
    let partial: manifest::DocM = serde_json::from_value(v).unwrap();
    let manifest::ContentM::Adjustment { adjustment } = &partial.layers[0].content else { panic!("not an adjustment layer") };
    let (_, size, roughness, monochrome) = photocraft_doc::adjust::GRAIN_DEFAULTS;
    assert_eq!(*adjustment, Adjustment::Grain { amount: 64.0, size, roughness, monochrome, seed: None });
}
