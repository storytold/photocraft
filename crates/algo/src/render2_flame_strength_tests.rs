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

#[test]
fn low_opacity_flames_have_a_bright_base_and_fading_tips() {
    let surface = draw(25.0);
    let base = surface.rgba(200, 230);
    let middle = surface.rgba(200, 200);
    let tip = surface.rgba(200, 180);
    assert!(base[3] > 0.85 && base[3] > middle[3] && middle[3] > tip[3]);
    assert!(base[0] > base[1] && base[1] > base[2] && base[1] > middle[1]);
    let row = surface.read_region(Rect::new(50, 180, 350, 181));
    let alpha = |p: &[f32]| p[3];
    let (lo, hi) = row.chunks_exact(4).map(alpha).fold((1.0f32, 0.0f32), |(lo, hi), a| (lo.min(a), hi.max(a)));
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
        assert!(before.chunks_exact(4).zip(after.chunks_exact(4)).all(|(a, b)| a[3] <= b[3]));
        previous = next;
    }
}
