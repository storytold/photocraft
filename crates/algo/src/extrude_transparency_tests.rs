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
                let spec = ExtrudeSpec { kind, size: 16.0, depth, level_based, solid_front, mask_incomplete: false, seed: 17 };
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
