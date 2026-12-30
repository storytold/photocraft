//! Both Vibrance and Saturation set, Use Legacy off, on an 8-bit RGB document: the current
//! method, Saturation first then Vibrance (the order the measured single-slider tables fit at
//! Vibrance 40, Saturation -20). Other combinations of the two sliders, and both sliders with
//! Temperature or Tint, were not measured; they take the same order here. 16-bit and 32-bit
//! documents keep the older maths when both sliders are set.

use crate::{Buffer, adjust};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Adjustment;
use photocraft_geom::Rect;

fn vibrance(vibrance: f32, saturation: f32, use_legacy: bool) -> Adjustment {
    Adjustment::Vibrance { vibrance, saturation, temperature: 0.0, tint: 0.0, use_legacy }
}

/// `adj` on an 8-bit sRGB colour through the CPU path (0-255 in and out, rounded to the 8-bit
/// level a document stores), in a document of `depth`.
fn run(adj: &Adjustment, c: [f32; 3], depth: Option<SampleType>) -> [f32; 3] {
    let mut buf = Buffer::filled(Rect::new(0, 0, 1, 1), [c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, 1.0]);
    adjust::apply_in(adj, &mut buf, adjust::Transfer::Srgb, depth, ColorMode::Rgb);
    let p = buf.px[0];
    [p[0], p[1], p[2]].map(|x| (x * 255.0).round())
}

fn worst(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
}

/// (source, Use Legacy off, Use Legacy on) at Vibrance 40, Saturation -20, measured on an
/// 8-bit RGB document.
const MEASURED: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
    ([255.0, 0.0, 0.0], [244.0, 42.0, 42.0], [238.0, 68.0, 68.0]),
    ([255.0, 0.0, 255.0], [248.0, 0.0, 248.0], [238.0, 68.0, 238.0]),
    ([255.0, 128.0, 0.0], [246.0, 135.0, 66.0], [242.0, 140.0, 84.0]),
    ([120.0, 120.0, 150.0], [115.0, 115.0, 148.0], [114.0, 114.0, 145.0]),
    ([224.0, 172.0, 140.0], [220.0, 175.0, 149.0], [218.0, 174.0, 148.0]),
    ([255.0, 219.0, 172.0], [253.0, 221.0, 179.0], [250.0, 220.0, 182.0]),
];

#[test]
fn both_sliders_use_the_current_method_at_eight_bits() {
    for (source, current, legacy) in MEASURED {
        let got = run(&vibrance(40.0, -20.0, false), source, Some(SampleType::U8));
        assert!(worst(got, current) <= 3.0, "{source:?} -> {got:?}, measured {current:?}");
        let got_legacy = run(&vibrance(40.0, -20.0, true), source, Some(SampleType::U8));
        assert!(worst(got_legacy, legacy) <= 1.0, "{source:?} legacy -> {got_legacy:?}, measured {legacy:?}");
    }
}

#[test]
fn direct_evaluation_agrees_with_the_shared_rows() {
    let Some(table) = super::rows(0.0, 0.0, 40.0, -20.0) else { panic!("rows did not decode") };
    for (source, want, _) in MEASURED {
        let c = source.map(|v| v / 255.0);
        let direct = super::apply(c, 40.0, -20.0).map(|v| (v * 255.0).round());
        let via_rows = crate::adjust::temperature_tint::sample(&table, c).map(|v| (v * 255.0).round());
        assert!(worst(direct, via_rows) <= 3.0, "{source:?}: direct {direct:?} vs rows {via_rows:?}");
        assert!(worst(direct, want) <= 3.0, "{source:?}: direct {direct:?}, measured {want:?}");
    }
}

#[test]
fn both_sliders_keep_the_older_maths_at_sixteen_and_thirty_two_bits() {
    let red = [200.0, 40.0, 40.0];
    for depth in [Some(SampleType::U16), Some(SampleType::F32)] {
        let got = run(&vibrance(40.0, -20.0, false), red, depth);
        let legacy = run(&vibrance(40.0, -20.0, true), red, depth);
        assert!(worst(got, legacy) <= 1e-3, "{depth:?}: {got:?} vs {legacy:?}");
    }
    // The 16-bit fallback is not the 8-bit current method.
    let sixteen = run(&vibrance(40.0, -20.0, false), [255.0, 0.0, 0.0], Some(SampleType::U16));
    assert!(worst(sixteen, [238.0, 68.0, 68.0]) <= 1.0, "16-bit: {sixteen:?}");
}
