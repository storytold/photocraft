//! A pattern stroke's angle, Link with Layer and phase survive a `.pcraft` round trip; older
//! manifests, written before the stroke carried an angle, load at angle 0 (#14998).

use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Effect, FxCommon, FxPaint, Layer, Size, StrokeFill, StrokeFx, StrokePosition};
use photocraft_format::*;

fn paint_of(d: &Document) -> Option<(FxPaint, StrokeFill)> {
    match d.layers.first()?.effects.items.first()? {
        Effect::Stroke(s) => Some((s.paint.clone(), s.fill.clone())),
        _ => None,
    }
}

#[test]
fn stroke_pattern_placement_roundtrips_and_defaults_when_absent() {
    let mut doc = Document::new("a", Size::new(40, 30), ColorMode::Rgb, SampleType::U8);
    let paint = FxPaint::Pattern { name: "Checker".into(), id: "abc".into(), scale: 0.5 };
    let fill = StrokeFill { angle: 45.0, link: false, phase: (4.0, -3.5), ..StrokeFill::default() };
    let mut l = Layer::raster("Shape", PixelFormat::RGBA8);
    l.effects.items.push(Effect::Stroke(StrokeFx {
        common: FxCommon::new(BlendMode::Normal, 1.0),
        size: 20.0,
        position: StrokePosition::Outside,
        paint: paint.clone(),
        overprint: false,
        fill: fill.clone(),
    }));
    doc.layers.push(l);
    let bytes = save_to_bytes(&doc, &SaveOptions::default()).unwrap();
    assert_eq!(paint_of(&load_from_bytes(&bytes).unwrap()), Some((paint.clone(), fill.clone())));

    // A manifest without the angle (older files) loads at angle 0, with its link and phase.
    let m = read_manifest(&bytes).unwrap();
    let mut v = serde_json::to_value(&m.document).unwrap();
    let keys = v["layers"][0]["effects"]["items"][0]["Stroke"]["fill"].as_object_mut().unwrap();
    assert!(keys.remove("angle").is_some(), "angle is written");
    let old: photocraft_format::manifest::DocM = serde_json::from_value(v).unwrap();
    let Some(Effect::Stroke(s)) = old.layers[0].effects.items.first() else { panic!("not a stroke") };
    assert_eq!((&s.paint, &s.fill), (&paint, &StrokeFill { angle: 0.0, ..fill }));
}
