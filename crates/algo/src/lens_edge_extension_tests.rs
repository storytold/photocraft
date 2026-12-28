//! #30696: Edge Extension of Lens Correction repeats the border pixels over the whole uncovered area.

use photocraft_geom::Rect;
use photocraft_raster::Surface;

use super::*;

const FRAME: Rect = Rect { x0: 0, y0: 0, x1: 800, y1: 600 };

/// An opaque picture whose rows differ, with a frame of its own colour at each side.
fn picture() -> Surface {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    for y in 0..600 {
        let row = y as f32 / 600.0;
        surface.fill_rect(Rect::new(0, y, 800, y + 1), &[row, 0.5, 1.0 - row, 1.0]);
        surface.fill_rect(Rect::new(0, y, 6, y + 1), &[row, 1.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(794, y, 800, y + 1), &[row, 0.0, 1.0, 1.0]);
    }
    surface
}

fn corrected(edge: EdgeMode, settings: LensCorrection) -> Surface {
    correct(&picture(), FRAME, &LensCorrection { edge, ..settings })
}

#[test]
fn edge_extension_leaves_nothing_transparent() {
    for scale in [50.0, 80.0, 20.0] {
        let out = corrected(EdgeMode::Extension, LensCorrection { scale, ..Default::default() });
        let pixels = out.to_interleaved(FRAME);
        assert_eq!(pixels.as_chunks::<4>().0.iter().filter(|px| px[3] < 255).count(), 0, "scale {scale}");
    }
}

#[test]
fn the_border_pixels_go_on_outward() {
    // At half size the picture covers 200..600 by 150..450.
    let out = corrected(EdgeMode::Extension, LensCorrection { scale: 50.0, ..Default::default() });
    let same = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.01 / 255.0);
    for y in (150..450).step_by(7) {
        let (left, right) = (out.rgba(201, y), out.rgba(598, y));
        for past in [0, 60, 190] {
            assert!(same(out.rgba(past, y), left), "({past}, {y}): {:?}, not {left:?}", out.rgba(past, y));
            assert!(same(out.rgba(799 - past, y), right), "({}, {y}): {:?}, not {right:?}", 799 - past, out.rgba(799 - past, y));
        }
    }
    for x in (210..590).step_by(11) {
        assert!(same(out.rgba(x, 3), out.rgba(x, 150)) && same(out.rgba(x, 596), out.rgba(x, 449)), "column {x}");
    }
    // Each corner takes the corner pixel.
    assert!(same(out.rgba(0, 0), out.rgba(200, 150)) && same(out.rgba(799, 599), out.rgba(599, 449)));
}

#[test]
fn the_other_edges_stay_empty_or_plain() {
    let far = [(0, 0), (60, 300), (190, 140), (799, 599), (400, 20)];
    for color in [[0.0, 0.0, 0.0, 1.0], [1.0; 4]] {
        let out = corrected(EdgeMode::Color(color), LensCorrection { scale: 50.0, ..Default::default() });
        assert!(far.iter().all(|(x, y)| out.rgba(*x, *y) == color), "{color:?}");
    }
    let out = corrected(EdgeMode::Transparency, LensCorrection { scale: 50.0, ..Default::default() });
    assert!(far.iter().all(|(x, y)| out.rgba(*x, *y)[3] == 0.0));
}
