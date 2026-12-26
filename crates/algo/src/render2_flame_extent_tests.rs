use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn draw(angle: f32, alignment: f32) -> Surface {
    let spec = FlameSpec {
        flame_type: FlameType::MultipleFlamesOneDirection,
        length: 100.0,
        width: 70.0,
        interval: 30.0,
        angle,
        turbulent: 15.0,
        jag: 0.0,
        opacity: 25.0,
        flame_lines: 10.0,
        flame_bottom_alignment: alignment,
        ..Default::default()
    };
    let path = vec![(50.0, 250.0), (350.0, 250.0)];
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &[path]), Rect::new(-100, 0, 500, 400), None);
    surface
}

#[test]
fn the_glow_stays_near_the_base_in_either_direction() {
    let up = draw(0.0, 30.0);
    let bounds = up.content_bounds();
    assert!(bounds.y1 <= 258 && bounds.y0 < 200, "{bounds:?}");
    assert!(bounds.x0 < 50 && bounds.x1 > 350, "{bounds:?}");
    let right = draw(90.0, 30.0).content_bounds();
    assert!(right.x0 >= 42 && right.x1 > 400, "{right:?}");
}

#[test]
fn bottom_alignment_still_changes_the_lower_edge() {
    let edge = Rect::new(0, 235, 400, 260);
    assert_ne!(draw(0.0, 0.0).read_region(edge), draw(0.0, 100.0).read_region(edge));
}

#[test]
fn the_glow_leaves_no_gap_along_a_wide_flame() {
    let spec = FlameSpec {
        flame_type: FlameType::MultipleFlamesOneDirection,
        length: 200.0,
        width: 200.0,
        angle: 0.0,
        turbulent: 0.0,
        jag: 0.0,
        opacity: 100.0,
        flame_lines: 1.0,
        ..Default::default()
    };
    let path = vec![(100.0, 300.0), (101.0, 300.0)];
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &[path]), Rect::new(-200, 0, 600, 400), None);
    let (x, top) = (100, 300 - 150);
    for y in top..295 {
        let alpha = surface.pixel(x, y)[3];
        assert!(alpha > 0.0, "transparent pixel at y={y}");
    }
}

#[test]
fn the_glow_leaves_no_gap_along_narrower_flames() {
    for width in [120.0, 140.0] {
        let spec = FlameSpec {
            flame_type: FlameType::MultipleFlamesOneDirection,
            length: 1000.0,
            width,
            angle: 0.0,
            turbulent: 0.0,
            jag: 0.0,
            opacity: 100.0,
            flame_lines: 1.0,
            ..Default::default()
        };
        let path = vec![(100.0, 1200.0), (101.0, 1200.0)];
        let mut surface = Surface::new(PixelFormat::RGBA8);
        composite(&mut surface, &flame(&spec, &[path]), Rect::new(-300, 0, 700, 1300), None);
        for dist in 24..300 {
            let alpha = surface.pixel(100, 1200 - dist)[3];
            assert!(alpha > 0.0, "width {width}: transparent pixel {dist} px from the base");
        }
    }
}
