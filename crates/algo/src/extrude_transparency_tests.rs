//! Extrude changes colour inside the original outline, including at a soft edge (#29809).

use crate::stylize2::{ExtrudeSpec, extrude};
use crate::{Ctx, ExtrudeType, Image};
use photocraft_color::ColorMode;
use photocraft_geom::Rect;

#[test]
fn faces_keep_each_pixels_coverage_and_never_pull_in_hidden_colour() {
    let bounds = Rect::new(0, 0, 64, 64);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    for (lo, hi, depth) in [(8, 48, 30.0), (40, 60, 100.0), (40, 60, 255.0)] {
        let mut src = Image::new(bounds, 4);
        for (i, px) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % 64, i / 64);
            let alpha = if lo == 40 && x == lo { 0.25 } else { 1.0 };
            let red = (lo..hi).contains(&x) && (lo..hi).contains(&y);
            px.copy_from_slice(&if red { [1.0, 0.0, 0.0, alpha] } else { [0.0, 1.0, 0.0, 0.0] });
        }
        // Even a non-finite hidden blue value must not enter the average of a partly visible cell.
        src.data[2] = f32::NAN;
        for level_based in [true, false] {
            for (kind, solid_front) in [(ExtrudeType::Blocks, false), (ExtrudeType::Blocks, true), (ExtrudeType::Pyramids, false)] {
                let spec = ExtrudeSpec { kind, size: 16.0, depth, level_based, solid_front, mask_incomplete: false, incomplete_bounds: bounds, seed: 17 };
                let result = extrude(&src, bounds, &ctx, &spec);
                assert_eq!(src.data.len(), result.len());
                let mut shaded = false;
                for (i, (p, q)) in src.data.as_chunks::<4>().0.iter().zip(result.as_chunks::<4>().0).enumerate() {
                    assert_eq!(p[3], q[3], "{kind:?}, depth {depth}, pixel {i}");
                    if p[3] > 0.0 {
                        assert!(q[0] > 0.0 && q[1] == 0.0 && q[2] == 0.0, "{kind:?}, depth {depth}, pixel {i}: {q:?}");
                        shaded |= q[0] < p[0];
                    }
                }
                if kind == ExtrudeType::Pyramids {
                    assert!(shaded, "the faces must still shade the red square");
                }
            }
        }
    }
}

/// A one-pixel stripe at an odd column sits between the every-second-pixel samples of a
/// 16 px cell. Its cell must still be painted, with the stripe's own coverage kept.
#[test]
fn thin_feature_between_sparse_samples_still_extrudes() {
    let bounds = Rect::new(0, 0, 16, 32);
    let ctx = Ctx { bounds, mode: ColorMode::Rgb, alpha: true };
    let mut src = Image::new(bounds, 4);
    for (i, px) in src.data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % 16, i / 16);
        px.copy_from_slice(&if x == 1 { [0.2 + y as f32 / 40.0, 0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0, 0.0] });
    }
    for (kind, level_based) in [(ExtrudeType::Blocks, false), (ExtrudeType::Pyramids, false), (ExtrudeType::Pyramids, true)] {
        let spec = ExtrudeSpec { kind, size: 16.0, depth: 30.0, level_based, solid_front: false, mask_incomplete: false, incomplete_bounds: bounds, seed: 0 };
        let result = extrude(&src, bounds, &ctx, &spec);
        let mut changed = false;
        for (p, q) in src.data.as_chunks::<4>().0.iter().zip(result.as_chunks::<4>().0) {
            assert_eq!(p[3], q[3], "{kind:?}: coverage must be kept");
            if p[3] > 0.0 {
                assert!(q[0] > 0.0 && q[1] == 0.0 && q[2] == 0.0, "{kind:?}: {q:?}");
                changed |= q[0] != p[0];
            }
        }
        assert!(changed, "{kind:?}: the stripe must be extruded, not skipped");
    }
}
