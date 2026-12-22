//! #14998: `layer.layerStyle.stroke` with Fill Type Pattern takes `patternScale`, `patternAngle`,
//! `link` and `phaseX` / `phaseY`, and a new linked pattern stroke tiles from the document origin
//! and follows the layer when it moves. Rows on the issue's test
//! document (see `photocraft-compose`'s `stroke_pattern_tests`): row y = 60 from x 76 to 135.

use super::*;
use photocraft_color::PixelFormat;
use photocraft_doc::{Pattern, StrokeFill};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use std::sync::Arc;

fn checker() -> Pattern {
    let mut tile = Surface::new(PixelFormat::RGBA8);
    tile.fill_rect(Rect::new(0, 0, 16, 16), &[1.0, 1.0, 1.0, 1.0]);
    tile.fill_rect(Rect::new(0, 0, 8, 8), &[0.0, 0.0, 0.0, 1.0]);
    tile.fill_rect(Rect::new(8, 8, 16, 16), &[0.0, 0.0, 0.0, 1.0]);
    Pattern::new("Checker", tile, 16, 16)
}

/// The test document: 400 x 300, grey Background, active layer "Shape" with the orange rectangle,
/// and the checker pattern in the document.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "#808080"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    let doc = Arc::make_mut(s.active_mut().unwrap().doc_mut());
    doc.patterns.push(checker());
    doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::from_xywh(100, 75, 200, 150), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
    s
}

fn layer(s: &Session) -> photocraft_doc::Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().clone()
}

fn stroke(s: &Session) -> StrokeFx {
    layer(s)
        .effects
        .items
        .iter()
        .find_map(|e| match e {
            Effect::Stroke(st) => Some(st.clone()),
            _ => None,
        })
        .unwrap()
}

fn stroke_paint(s: &Session) -> FxPaint {
    stroke(s).paint
}

/// A pattern stroke's scale, angle, link and phase.
fn placement(s: &Session) -> (f32, f32, bool, (f32, f32)) {
    let st = stroke(s);
    let FxPaint::Pattern { scale, .. } = st.paint else { panic!("not a pattern stroke: {:?}", st.paint) };
    (scale, st.fill.angle, st.fill.link, st.fill.phase)
}

fn row60(s: &Session) -> String {
    let doc = &s.active().unwrap().doc;
    let buf = photocraft_compose::render(doc, doc.bounds());
    let grey = 128.0 / 255.0;
    let close = |v: f32, t: f32| (v - t).abs() <= 2.0 / 255.0;
    (76..136)
        .map(|x| {
            let p = buf.get(x, 60);
            if p[..3].iter().all(|v| close(*v, 0.0)) {
                '#'
            } else if p[..3].iter().all(|v| close(*v, 1.0)) {
                '.'
            } else if p[..3].iter().all(|v| close(*v, grey)) {
                'g'
            } else {
                '?'
            }
        })
        .collect()
}

fn assert_row(s: &Session, expected: &str, what: &str) {
    let actual = row60(s);
    let ok = actual.len() == expected.len() && actual.chars().zip(expected.chars()).all(|(a, e)| e == '?' || a == e);
    assert!(ok, "{what}\n  got      {actual}\n  expected {expected}");
}

const OUTSIDE_20: &str = r#"{"fillType": "pattern", "pattern": "Checker", "size": 20, "position": "outside"}"#;

fn params(extra: Value) -> Value {
    let mut p: Value = serde_json::from_str(OUTSIDE_20).unwrap();
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    p
}

#[test]
fn a_pattern_stroke_takes_the_pattern_with_the_factory_placement() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", params(json!({}))).unwrap();
    let FxPaint::Pattern { name, id, .. } = stroke_paint(&s) else { panic!("not a pattern stroke") };
    assert_eq!((name.as_str(), id.as_str()), ("Checker", checker().id.as_str()));
    assert_eq!(placement(&s), (1.0, 0.0, true, (0.0, 0.0)));
    assert_eq!(layer(&s).effects.reference, Some((0.0, 0.0)));
    assert_row(&s, "gggggggggg??########........########........########........", "pBase");
}

#[test]
fn a_linked_pattern_stroke_follows_the_layer_and_an_unlinked_one_stays() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", params(json!({}))).unwrap();
    s.execute("layer.translate", json!({"dx": 5, "dy": 3})).unwrap();
    assert_row(&s, "ggggggggggggggggggg??####........########........########...", "pLinkMv");
    s.execute("layer.layerStyle.stroke", params(json!({"link": false}))).unwrap();
    assert_row(&s, "ggggggggggggggggggg??.......########........########........", "pNoLinkMv");
    // Phase stays 0 / 0 in both cases.
    assert_eq!(placement(&s), (1.0, 0.0, false, (0.0, 0.0)));
}

#[test]
fn scale_and_phase_place_the_pattern() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", params(json!({"patternScale": 50}))).unwrap();
    assert_row(&s, "gggggggggg??....####....####....####....####....####....####", "pScale50");
    s.execute("layer.layerStyle.stroke", params(json!({"phaseX": 4, "phaseY": 0}))).unwrap();
    assert_row(&s, "gggggggggg??....########........########........########....", "pPhase");
    s.execute("layer.layerStyle.stroke", params(json!({"position": "inside"}))).unwrap();
    assert_row(&s, &"g".repeat(60), "pIn");
}

#[test]
fn out_of_range_scale_and_angle_are_clamped() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", params(json!({"patternScale": 0, "patternAngle": 400}))).unwrap();
    assert_eq!(placement(&s).0, 0.01);
    assert_eq!(placement(&s).1, 360.0);
    s.execute("layer.layerStyle.stroke", params(json!({"patternScale": 5000, "patternAngle": -400}))).unwrap();
    assert_eq!(placement(&s).0, 10.0);
    assert_eq!(placement(&s).1, -360.0);
}

#[test]
fn editing_a_pattern_stroke_through_replace_keeps_its_placement() {
    let mut s = session();
    s.execute("layer.layerStyle.stroke", params(json!({"patternAngle": 30, "phaseX": 2, "phaseY": 7, "link": false}))).unwrap();
    let fx = serde_json::to_value(&layer(&s).effects.items[0]).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute(
        "layer.layerStyle.replace",
        json!({"layer": id, "effects": [{"kind": "stroke", "params": {"fillType": "pattern", "patternScale": 200}, "fx": fx}]}),
    )
    .unwrap();
    assert_eq!(placement(&s), (2.0, 30.0, false, (2.0, 7.0)));
    // A colour turns it back into a colour stroke.
    s.execute("layer.layerStyle.stroke", json!({"color": "#ff0000"})).unwrap();
    assert!(matches!(stroke_paint(&s), FxPaint::Color(_)));
}

#[test]
fn a_pattern_stroke_leaves_a_linked_pattern_overlays_anchor_alone() {
    let mut s = session();
    s.execute("layer.layerStyle.patternOverlay", json!({"pattern": "Checker"})).unwrap();
    assert_eq!(layer(&s).effects.reference, None);
    s.execute("layer.layerStyle.stroke", params(json!({}))).unwrap();
    assert_eq!(layer(&s).effects.reference, None, "the overlay keeps tiling from where it did");
}

#[test]
fn bad_pattern_params_are_errors_not_panics() {
    let mut s = session();
    assert!(s.execute("layer.layerStyle.stroke", params(json!({"pattern": "no such pattern"}))).is_err());
    assert!(layer(&s).effects.items.is_empty(), "nothing is added");
    for bad in [json!({"phaseX": "x"}), json!({"link": 3}), json!({"patternAngle": null}), json!({"patternScale": [1]}), json!({"pattern": 7})] {
        let _ = s.execute("layer.layerStyle.stroke", params(bad));
    }
    assert!(s.execute("layer.layerStyle.stroke", params(json!({"phaseX": 1e39}))).is_err() || matches!(stroke_paint(&s), FxPaint::Pattern { .. }));
}

#[test]
fn a_pattern_stroke_snapshot_with_no_id_passes_replace_as_on_main() {
    // A stroke pattern with an empty id (as some PSD writers leave it) that `replace` carries
    // as a snapshot is accepted and kept as it is, found or not: only `"pattern"` with Fill Type
    // Pattern looks one up.
    let mut s = session();
    let id = s.active().unwrap().active_layer.unwrap().0;
    for name in ["no such pattern", "Checker"] {
        let paint = FxPaint::Pattern { name: name.into(), id: String::new(), scale: 1.0 };
        let fx = Effect::Stroke(StrokeFx {
            common: FxCommon::new(BlendMode::Normal, 1.0),
            size: 3.0,
            position: StrokePosition::Outside,
            paint: paint.clone(),
            overprint: false,
            fill: StrokeFill::default(),
        });
        let fx = serde_json::to_value(&fx).unwrap();
        s.execute("layer.layerStyle.replace", json!({"layer": id, "effects": [{"kind": "stroke", "params": {"size": 4}, "fx": fx}]})).unwrap();
        assert_eq!(stroke_paint(&s), paint, "{name}");
    }
    // Naming the pattern still looks it up, and an unknown one is still refused.
    let fx = serde_json::to_value(&layer(&s).effects.items[0]).unwrap();
    assert!(
        s.execute(
            "layer.layerStyle.replace",
            json!({"layer": id, "effects": [{"kind": "stroke", "params": {"fillType": "pattern", "pattern": "nope"}, "fx": fx.clone()}]})
        )
        .is_err()
    );
    s.execute(
        "layer.layerStyle.replace",
        json!({"layer": id, "effects": [{"kind": "stroke", "params": {"fillType": "pattern", "pattern": "Checker"}, "fx": fx}]}),
    )
    .unwrap();
    assert!(matches!(stroke_paint(&s), FxPaint::Pattern { id, .. } if id == checker().id));
}

#[test]
fn relinking_an_existing_unlinked_pattern_stroke_keeps_it_in_place() {
    // The Layer Style dialog's Link with Layer tick on an unlinked pattern stroke: it moves the
    // phase into linked space against the layer's effects frame corner (no reference point) and
    // sends the stroke through `replace`. The pattern must not jump by that corner.
    let mut s = session();
    s.execute("layer.layerStyle.stroke", params(json!({"link": false}))).unwrap();
    assert_eq!(layer(&s).effects.reference, None);
    let unlinked = row60(&s);
    let doc = &s.active().unwrap().doc;
    let frame = photocraft_compose::effects_frame(&layer(&s), doc.bounds());
    let (px, py) = (-f64::from(frame.x0), -f64::from(frame.y0));
    let mut st = stroke(&s);
    st.fill.link = true;
    st.fill.phase = (px as f32, py as f32);
    let fx = serde_json::to_value(Effect::Stroke(st)).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute(
        "layer.layerStyle.replace",
        json!({"layer": id, "effects": [{"kind": "stroke", "params": {"fillType": "pattern", "link": true, "phaseX": px, "phaseY": py}, "fx": fx}]}),
    )
    .unwrap();
    assert!(placement(&s).2, "the stroke is linked now");
    assert_eq!(layer(&s).effects.reference, None, "an existing pattern stroke keeps its anchor");
    assert_row(&s, &unlinked, "relinked");
}
