use photocraft_color::ColorMode;
use photocraft_doc::{Adjustment, Layer, Size};

use super::*;

fn run_healing(sample: &str, ignore: Option<bool>, adjustment_visible: bool, replace: bool, wrap: bool) -> Vec<f32> {
    let mut s = crate::session();
    let mut doc = Document::new("Healing samples", Size::new(64, 32), ColorMode::Rgb, SampleType::U8);
    let bounds = doc.bounds();
    let mut layer = Layer::raster("Texture", doc.pixel_format());
    let base = layer.id;
    let values: Vec<_> = (bounds.y0..bounds.y1).flat_map(|_| (bounds.x0..bounds.x1).flat_map(|x| [if x < 18 { 0.25 } else { 0.4 }, 0.3, 0.15, 1.0])).collect();
    layer.surface_mut().unwrap().write_region(bounds, &values);
    let mut invert = Layer::new("Invert", LayerContent::Adjustment(Adjustment::Invert));
    invert.visible = adjustment_visible;
    let adjustment = invert.id;
    doc.layers.push(Layer::group("Source group", vec![layer, invert]));
    let paint_layer = Layer::raster("Healing target", doc.pixel_format());
    let target = paint_layer.id;
    doc.layers.push(paint_layer);
    s.add_document(doc, None);
    // A repeating stroke actually crosses the destination seam.
    let x = if wrap { 2 } else { 46 };
    let mut p = json!({
        "points": [[x, 16]],
        "source": [18, 16],
        "sourceLayer": base.0,
        "size": 10,
        "hardness": 100,
        "sampleLayer": sample,
        "mode": if replace { "replace" } else { "normal" },
        "wrap": wrap,
    });
    if let Some(ignore) = ignore {
        p["ignoreAdjustments"] = json!(ignore);
    }
    s.execute("paint.healingBrush", p).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.layer(adjustment).unwrap().visible, adjustment_visible);
    doc.layer(target).unwrap().surface().unwrap().read_region(Rect::new(x - 5, 11, x + 5, 21))
}

#[test]
fn healing_with_adjustments_ignored_matches_a_document_with_the_adjustment_hidden() {
    for sample in ["currentAndBelow", "all"] {
        for (replace, wrap) in [(false, false), (false, true), (true, false), (true, true)] {
            let hidden = run_healing(sample, None, false, replace, wrap);
            let adjusted = run_healing(sample, None, true, replace, wrap);
            assert_ne!(adjusted, hidden, "{sample}, replace {replace}, wrap {wrap}");
            assert_eq!(run_healing(sample, Some(false), true, replace, wrap), adjusted);
            assert_eq!(run_healing(sample, Some(true), true, replace, wrap), hidden);
        }
    }
}

#[test]
fn ignoring_adjustments_does_not_change_current_layer_sampling() {
    for replace in [false, true] {
        let current = run_healing("current", None, true, replace, false);
        assert_eq!(run_healing("current", Some(true), true, replace, false), current);
    }
}

#[test]
fn healing_rejects_non_boolean_ignore_adjustments_even_when_sampling_current_layer() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 32})).unwrap();
    let revision = s.active().unwrap().revision;
    for invalid in [Value::Null, json!("true"), json!(1), json!([]), json!({})] {
        let error = s.execute("paint.healingBrush", json!({"points": [[20, 16]], "source": [10, 16], "ignoreAdjustments": invalid})).unwrap_err();
        assert!(error.to_string().contains("ignoreAdjustments"));
        assert_eq!(s.active().unwrap().revision, revision);
    }
}
