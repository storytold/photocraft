use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn draw(opacity: f32) -> Surface {
    let spec = FlameSpec {
        flame_type: FlameType::MultipleFlamesOneDirection,
        length: 100.0,
        width: 70.0,
        interval: 30.0,
        turbulent: 15.0,
        jag: 0.0,
        opacity,
        flame_lines: 10.0,
        flame_bottom_alignment: 30.0,
        ..Default::default()
    };
    let path = vec![(50.0, 250.0), (350.0, 250.0)];
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &[path]), Rect::new(0, 0, 400, 300), None);
    surface
}

/// Mean RGBA and the share of pixels whose alpha exceeds `strong`, over a band of rows spanning the flames.
fn band(surface: &Surface, y: i32, strong: f32) -> ([f32; 4], f32) {
    let pixels = surface.read_region(Rect::new(100, y, 300, y + 10));
    let (pixels, _) = pixels.as_chunks::<4>();
    let count = pixels.len() as f32;
    let mut mean = [0.0f32; 4];
    for p in pixels {
        for (m, v) in mean.iter_mut().zip(p) {
            *m += v / count;
        }
    }
    let share = pixels.iter().filter(|p| p[3] > strong).count() as f32 / count;
    (mean, share)
}

#[test]
fn low_opacity_flames_have_a_bright_base_and_fading_tips() {
    let surface = draw(25.0);
    let (base, base_strong) = band(&surface, 225, 0.7);
    let (middle, middle_strong) = band(&surface, 195, 0.7);
    let (tip, _) = band(&surface, 175, 0.7);
    // The whole lower body is strong, not a single bright strand.
    assert!(base[3] > 0.8 && base_strong > 0.9);
    assert!(base[3] > middle[3] + 0.2 && middle[3] > tip[3] + 0.2);
    assert!(middle_strong < 0.5);
    // Yellow at the bottom, more orange above.
    assert!(base[0] > base[1] && base[1] > base[2] && base[1] > middle[1] && middle[1] > tip[1]);
    // Single tongues can be told apart.
    let row = surface.read_region(Rect::new(50, 180, 350, 181));
    let alpha = |p: &[f32; 4]| p[3];
    let (lo, hi) = row.as_chunks::<4>().0.iter().map(alpha).fold((1.0f32, 0.0f32), |(lo, hi), a| (lo.min(a), hi.max(a)));
    assert!(hi - lo > 0.15);
}

#[test]
fn opacity_increases_coverage_from_an_empty_image() {
    let area = Rect::new(0, 0, 400, 300);
    let mut previous = draw(0.0);
    assert!(previous.content_bounds().is_empty());
    for opacity in [10.0, 25.0, 50.0, 100.0] {
        let next = draw(opacity);
        let before = previous.read_region(area);
        let after = next.read_region(area);
        assert!(before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0).all(|(a, b)| a[3] <= b[3]));
        previous = next;
    }
}
