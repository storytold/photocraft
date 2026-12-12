//! A pattern stroke's angle, Link with Layer and phase survive a `.pcraft` round trip; older
//! manifests, written before the stroke carried them, load linked at angle 0 and phase 0 / 0
//! (#14998).

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Effect, FxCommon, FxPaint, Layer, Size, StrokeFx, StrokePosition};
use photocraft_format::*;

fn paint_of(d: &Document) -> Option<FxPaint> {
    match d.layers.first()?.effects.items.first()? {
        Effect::Stroke(s) => Some(s.paint.clone()),
        _ => None,
    }
}

#[test]
fn stroke_pattern_placement_roundtrips_and_defaults_when_absent() {
    let mut doc = Document::new("a", Size::new(40, 30), ColorMode::Rgb, SampleType::U8);
    let paint = FxPaint::Pattern { name: "Checker".into(), id: "abc".into(), scale: 0.5, angle: 45.0, link: false, phase: (4.0, -3.5) };
    let mut l = Layer::raster("Shape", PixelFormat::RGBA8);
    l.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 20.0,
        position: StrokePosition::Outside,
        paint: paint.clone(),
        overprint: false,
    }));
    doc.layers.push(l);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert_eq!(paint_of(&load_from_bytes(&bytes).unwrap()), Some(paint));

    // A manifest without the keys (older files) loads linked, at angle 0 and phase 0 / 0.
    let m = read_manifest(&bytes).unwrap();
    let mut v = serde_json::to_value(&m.document).unwrap();
    let pattern = &mut v["layers"][0]["effects"]["items"][0]["Stroke"]["paint"]["Pattern"];
    let keys = pattern.as_object_mut().unwrap();
    for k in ["angle", "link", "phase"] {
        assert!(keys.remove(k).is_some(), "{k} is written");
    }
    let old: photocraft_format::manifest::DocM = serde_json::from_value(v).unwrap();
    let Some(Effect::Stroke(s)) = old.layers[0].effects.items.first() else { panic!("not a stroke") };
    assert_eq!(s.paint, FxPaint::pattern("Checker", "abc", 0.5));
}
