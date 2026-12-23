//! #28967: a Vibrance layer with Use Legacy off uses the current method in 16-bit RGB documents too.

use crate::{Buffer, adjust};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Adjustment;
use photocraft_geom::Rect;

fn vibrance(vibrance: f32, saturation: f32, use_legacy: bool) -> Adjustment {
    Adjustment::Vibrance { vibrance, saturation, temperature: 0.0, tint: 0.0, use_legacy }
}

/// `adj` on an encoded colour (0..1) through the CPU path, unrounded, in an RGB document of `depth`.
fn run(adj: &Adjustment, c: [f32; 3], depth: SampleType) -> [f32; 3] {
    let mut buf = Buffer::filled(Rect::new(0, 0, 1, 1), [c[0], c[1], c[2], 1.0]);
    adjust::apply_in(adj, &mut buf, adjust::Transfer::Srgb, Some(depth), ColorMode::Rgb);
    let p = buf.px[0];
    [p[0], p[1], p[2]]
}

fn worst_levels(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs() * 255.0).fold(0.0, f32::max)
}

#[test]
fn sixteen_bit_uses_the_current_method_like_eight_bit() {
    let blue = [50.0, 50.0, 200.0].map(|v| v / 255.0);
    for (v, s) in [(40.0, 0.0), (0.0, -100.0)] {
        let current = vibrance(v, s, false);
        let got = run(&current, blue, SampleType::U16);
        assert_eq!(got, run(&current, blue, SampleType::U8), "Vibrance {v}, Saturation {s}");
        let legacy = run(&vibrance(v, s, true), blue, SampleType::U16);
        assert!(worst_levels(got, legacy) > 20.0, "Vibrance {v}, Saturation {s}: {got:?} vs {legacy:?}");
    }
}

#[test]
fn the_white_balance_eyedropper_follows_the_current_method_in_sixteen_bit() {
    // A strong red the two methods balance differently.
    let red = [200.0, 50.0, 50.0].map(|v| v / 255.0);
    let pick = |use_legacy: bool, depth: SampleType| adjust::temperature_tint::white_balance(red, 100.0, 0.0, use_legacy, Some(depth));
    let current = pick(false, SampleType::U16);
    assert!(current.is_some());
    assert_eq!(current, pick(false, SampleType::U8));
    assert_ne!(current, pick(true, SampleType::U16));
}

#[test]
fn sixteen_bit_keeps_more_than_eight_bit_steps() {
    // The 257 16-bit values from one 8-bit level to the next, in red.
    let adj = vibrance(40.0, 0.0, false);
    let outputs: std::collections::HashSet<[u16; 3]> = (0u16..=256)
        .map(|i| {
            let red = f32::from(140 * 257 + i) / 65535.0;
            run(&adj, [red, 120.0 / 255.0, 100.0 / 255.0], SampleType::U16).map(|v| (v * 65535.0).round() as u16)
        })
        .collect();
    assert!(outputs.len() > 64, "{} distinct outputs", outputs.len());
}
