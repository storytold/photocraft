//! #31888: below full strength the special blend modes scale the brush colour before the blend.
//! The expected values were measured in the reference application: brush 60,140,220 over
//! 200,120,60 unless a test says otherwise, dab centred on the read pixel.

use photocraft_color::{BlendMode, PixelFormat};
use photocraft_geom::Rect;
use photocraft_raster::Surface;

use crate::{BrushSettings, StrokePoint, render_stroke};

const BASE: [f32; 3] = [200.0, 120.0, 60.0];
const PAINT: [f32; 3] = [60.0, 140.0, 220.0];

struct Dab {
    mode: BlendMode,
    opacity: f32,
    flow: f32,
    hardness: f32,
    paint: [f32; 3],
}

impl Dab {
    fn hard(mode: BlendMode) -> Self {
        Self { mode, opacity: 1.0, flow: 1.0, hardness: 1.0, paint: PAINT }
    }

    /// One 61 px dab centred on pixel (100, 100) over `base` (levels) at `alpha`.
    fn over(&self, format: PixelFormat, base: [f32; 3], alpha: f32, lock: bool) -> Surface {
        let mut surface = Surface::new(format);
        surface.fill_rect(Rect::new(0, 0, 200, 200), &[base[0] / 255.0, base[1] / 255.0, base[2] / 255.0, alpha]);
        let [r, g, b] = self.paint.map(|v| v / 255.0);
        let brush = BrushSettings {
            size: 61.0,
            mode: self.mode,
            opacity: self.opacity,
            flow: self.flow,
            hardness: self.hardness,
            color: [r, g, b, 1.0],
            ..BrushSettings::default()
        };
        render_stroke(&mut surface, &brush, &[StrokePoint::new(100.5, 100.5, 1.0)], None, lock, 1.0);
        surface
    }
}

#[track_caller]
fn assert_levels(surface: &Surface, x: i32, expected: [f32; 3], what: &str) {
    let got = surface.rgba(x, 100).map(|v| v * 255.0);
    for i in 0..3 {
        assert!((got[i] - expected[i]).abs() <= 2.0, "{what} at x={x}: {got:?}, measured {expected:?}");
    }
}

#[test]
fn opacity_scales_the_colour_inside_the_blend() {
    let cases = [
        (BlendMode::ColorBurn, [153.0, 70.0, 42.0]),
        (BlendMode::ColorDodge, [233.0, 179.0, 124.0]),
        (BlendMode::LinearDodge, [236.0, 204.0, 192.0]),
        (BlendMode::VividLight, [174.0, 127.0, 106.0]),
        (BlendMode::HardMix, [208.0, 126.0, 97.0]),
        (BlendMode::Difference, [164.0, 36.0, 72.0]),
    ];
    for (mode, expected) in cases {
        let dab = Dab { opacity: 0.6, ..Dab::hard(mode) };
        for format in [PixelFormat::RGBA8, PixelFormat::RGBA16] {
            for lock in [false, true] {
                assert_levels(&dab.over(format, BASE, 1.0, lock), 100, expected, &format!("{mode:?} lock {lock}"));
            }
        }
    }
    // Linear Burn and Linear Light only show the difference where the blend clips.
    for (mode, expected) in [(BlendMode::LinearBurn, [0.0, 31.0, 0.0]), (BlendMode::LinearLight, [18.0, 114.0, 0.0])] {
        let dab = Dab { opacity: 0.6, paint: [60.0, 140.0, 20.0], ..Dab::hard(mode) };
        assert_levels(&dab.over(PixelFormat::RGBA8, [100.0; 3], 1.0, false), 100, expected, &format!("{mode:?}"));
    }
}

#[test]
fn flow_scales_the_colour_inside_the_blend() {
    let cases = [(BlendMode::ColorDodge, [227.0, 165.0, 106.0]), (BlendMode::LinearDodge, [230.0, 190.0, 170.0]), (BlendMode::Difference, [170.0, 50.0, 50.0])];
    for (mode, expected) in cases {
        let dab = Dab { flow: 0.5, ..Dab::hard(mode) };
        assert_levels(&dab.over(PixelFormat::RGBA8, BASE, 1.0, false), 100, expected, &format!("{mode:?}"));
    }
}

#[test]
fn a_soft_edge_shows_the_measured_ring() {
    let soft = |mode| Dab { hardness: 0.0, ..Dab::hard(mode) }.over(PixelFormat::RGBA8, BASE, 1.0, false);
    let cases = [
        (
            BlendMode::Difference,
            [
                [193.0, 105.0, 36.0],
                [187.0, 90.0, 13.0],
                [178.0, 68.0, 22.0],
                [165.0, 39.0, 67.0],
                [153.0, 10.0, 113.0],
                [144.0, 12.0, 147.0],
                [140.0, 20.0, 160.0],
            ],
        ),
        (
            BlendMode::ColorDodge,
            [[206.0, 128.0, 66.0], [211.0, 136.0, 74.0], [219.0, 151.0, 88.0], [232.0, 176.0, 120.0], [245.0, 211.0, 187.0], [255.0, 249.0, 255.0], [255.0; 3]],
        ),
    ];
    for (mode, expected) in cases {
        let surface = soft(mode);
        for (x, expected) in (70..=100).step_by(5).zip(expected) {
            assert_levels(&surface, x, expected, &format!("{mode:?}"));
        }
    }
}

#[test]
fn a_half_transparent_pixel_takes_the_scaled_colour_over_its_own_alpha() {
    for (mode, expected) in [(BlendMode::Difference, [125.0, 75.0, 127.0]), (BlendMode::LinearDodge, [170.0, 180.0, 202.0])] {
        let surface = Dab { opacity: 0.6, ..Dab::hard(mode) }.over(PixelFormat::RGBA8, BASE, 0.5, false);
        assert_levels(&surface, 100, expected, &format!("{mode:?}"));
        assert!((surface.rgba(100, 100)[3] - 0.8).abs() < 0.01);
    }
}

#[test]
fn a_32_bit_target_still_fades_the_finished_blend() {
    let dab = Dab { opacity: 0.6, paint: [60.0, 140.0, 20.0], ..Dab::hard(BlendMode::Difference) };
    assert_levels(&dab.over(PixelFormat::RGBA32F, [100.0; 3], 1.0, false), 100, [64.0, 64.0, 88.0], "32-bit Difference");
}
