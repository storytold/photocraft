//! #26738: Image › Adjustments › Vibrance and the Vibrance adjustment's stored params take Vibrance and Saturation
//! as whole numbers: a fraction rounds half away from zero after the clamp to -100..100, as the reference
//! application runs 12.7 / -3.2 as 13 / -3. Temperature and Tint (not measured) keep their fractions.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Document, Layer, LayerId};
use photocraft_geom::{Rect, Size};
use serde_json::{Value, json};

use crate::adjust_params::from_params;

/// The (200, 50, 50) pixel the issue measured.
const RED: [f32; 4] = [200.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0];

fn stored(p: Value) -> Adjustment {
    from_params("vibrance", &p, None, ColorMode::Rgb).unwrap()
}

/// Image › Adjustments › Vibrance with `params` on a red 8-bit layer: the pixel that results.
fn applied(mut params: Value) -> Vec<f32> {
    let mut doc = Document::new("Vibrance", Size::new(2, 2), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("Base", PixelFormat::RGBA8);
    base.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &RED);
    let id: LayerId = base.id;
    doc.layers = vec![base].into();
    let mut s = crate::session();
    s.add_document(doc, None);
    params["layer"] = json!(id.0);
    s.execute("image.adjustments.vibrance", params).unwrap();
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().pixel(0, 0)
}

#[test]
fn fractions_run_as_the_nearest_whole_numbers() {
    let (fraction, whole) = (json!({"vibrance": 12.7, "saturation": -3.2}), json!({"vibrance": 13, "saturation": -3}));
    assert_eq!(stored(fraction.clone()), stored(whole.clone()), "the stored params");
    assert_eq!(applied(fraction), applied(whole), "the pixels");
}

#[test]
fn whole_numbers_missing_keys_and_clamping_are_unchanged() {
    let Adjustment::Vibrance { vibrance, saturation, temperature, .. } = stored(json!({"vibrance": 250.4, "temperature": 7.5})) else { panic!("not Vibrance") };
    assert_eq!((vibrance, saturation), (100.0, 0.0), "clamped, and a missing key is 0");
    assert_eq!(temperature, 7.5, "Temperature keeps its fraction");
    // A stored fraction (from a file) that the command does not touch stays as it was.
    let base = Adjustment::Vibrance { vibrance: 12.5, saturation: -3.25, temperature: 0.0, tint: 0.0, use_legacy: false };
    let kept = from_params("vibrance", &json!({"saturation": -3.2}), Some(&base), ColorMode::Rgb).unwrap();
    let Adjustment::Vibrance { vibrance, saturation, .. } = kept else { panic!("not Vibrance") };
    assert_eq!((vibrance, saturation), (12.5, -3.0));
}
