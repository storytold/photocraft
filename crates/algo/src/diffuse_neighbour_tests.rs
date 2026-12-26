//! Diffuse picks one of the 8 neighbours, never the pixel itself.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;

use super::diffuse;

use crate::image::Image;
use crate::{Ctx, DiffuseMode};

const OUT: Rect = Rect { x0: 1, y0: 1, x1: 65, y1: 65 };
const SRC: Rect = Rect { x0: 0, y0: 0, x1: 66, y1: 66 };

/// Every pixel holds its own position, so the result shows where it came from.
fn positions() -> Image {
    let mut src = Image::new(SRC, 3);
    for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        px[0] = (i % 66) as f32;
        px[1] = (i / 66) as f32;
        px[2] = 0.0;
    }
    src
}

#[test]
fn every_pixel_takes_one_of_its_eight_neighbours() {
    let src = positions();
    let ctx = Ctx { bounds: SRC, mode: ColorMode::Rgb, alpha: false };
    let res = diffuse(&src, OUT, &ctx, DiffuseMode::Normal, 1);
    let mut counts = [[0usize; 3]; 3];
    for (i, px) in res.as_chunks::<3>().0.iter().enumerate() {
        let dx = px[0] as i32 - (OUT.x0 + (i % 64) as i32);
        let dy = px[1] as i32 - (OUT.y0 + (i / 64) as i32);
        assert!(dx.abs() <= 1 && dy.abs() <= 1, "offset ({dx}, {dy})");
        counts[(dy + 1) as usize][(dx + 1) as usize] += 1;
    }
    assert_eq!(counts[1][1], 0, "no pixel keeps its value");
    for (k, &n) in counts.iter().flatten().enumerate() {
        assert!(k == 4 || (400..625).contains(&n), "neighbours picked about equally: {counts:?}");
    }
}

#[test]
fn darken_and_lighten_use_the_same_pick() {
    // Grey, and every pixel has its own value.
    let mut src = Image::new(SRC, 3);
    for (i, px) in src.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *px = [i as f32; 3];
    }
    let ctx = Ctx { bounds: SRC, mode: ColorMode::Rgb, alpha: false };
    let own = src.crop(OUT);
    let normal = diffuse(&src, OUT, &ctx, DiffuseMode::Normal, 1);
    let dark = diffuse(&src, OUT, &ctx, DiffuseMode::DarkenOnly, 1);
    let light = diffuse(&src, OUT, &ctx, DiffuseMode::LightenOnly, 1);
    for (i, (&me, &nb)) in own.iter().zip(&normal).enumerate() {
        assert_ne!(me, nb, "sample {i} moved");
        assert_eq!(dark[i], me.min(nb), "sample {i}");
        assert_eq!(light[i], me.max(nb), "sample {i}");
    }
}
