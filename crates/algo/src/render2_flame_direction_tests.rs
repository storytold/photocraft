use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn alpha(s: &Surface, rect: Rect) -> f32 {
    s.read_region(rect).as_chunks::<4>().0.iter().map(|p| p[3]).sum::<f32>()
}

fn draw(kind: FlameType, path: Vec<(f32, f32)>) -> Surface {
    let spec = FlameSpec { flame_type: kind, length: 150.0, width: 20.0, interval: 60.0, ..Default::default() };
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &[path]), Rect::new(0, 0, 400, 300), None);
    surface
}

#[test]
fn horizontal_flames_follow_the_path_or_rise_above_it() {
    let line = vec![(50.0, 250.0), (350.0, 250.0)];
    let along = draw(FlameType::MultipleFlamesAlongPath, line.clone()).content_bounds();
    let directed = draw(FlameType::MultipleFlamesPathDirections, line).content_bounds();
    assert!(along.width() > along.height() * 3 && along.y0 < 250 && along.y1 > 250, "{along:?}");
    assert!(!directed.is_empty() && directed.y0 < along.y0 && 250 - directed.y0 > directed.y1 - 250, "{directed:?}");
}

#[test]
fn flames_follow_a_bend_or_point_to_the_left_of_each_segment() {
    let path = vec![(50.0, 250.0), (150.0, 250.0), (150.0, 50.0)];
    let along = draw(FlameType::MultipleFlamesAlongPath, path.clone());
    let directed = draw(FlameType::MultipleFlamesPathDirections, path);
    let on_bend = Rect::new(140, 160, 160, 210);
    let away_from_bend = Rect::new(200, 230, 250, 270);
    assert!(alpha(&along, on_bend) > alpha(&along, away_from_bend));
    // Flames based past the corner also cover the bend, so check that none cuts across it.
    assert_eq!(alpha(&along, Rect::new(100, 190, 125, 220)), 0.0);
    assert!(alpha(&directed, Rect::new(60, 110, 125, 150)) > alpha(&along, Rect::new(60, 110, 125, 150)));
}

#[test]
fn one_segment_of_a_multi_flame_path_can_turn_a_corner() {
    let path = vec![(50.0, 250.0), (100.0, 250.0), (100.0, 50.0)];
    let spec = FlameSpec { flame_type: FlameType::MultipleFlamesAlongPath, interval: 300.0, length: 150.0, width: 10.0, ..Default::default() };
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &[path]), Rect::new(0, 0, 400, 300), None);
    let bounds = surface.content_bounds();
    assert!(!bounds.is_empty() && bounds.y0 < 200 && bounds.x1 < 130, "{bounds:?}");
    // The flame covers both the horizontal run and the vertical run past the corner, and
    // nothing rises straight up from the path start.
    // Both samples sit clear of the glow at the base and of a straight line from base to tip.
    assert!(alpha(&surface, Rect::new(75, 240, 95, 260)) > 0.0);
    assert!(alpha(&surface, Rect::new(90, 200, 110, 225)) > 0.0);
    assert_eq!(alpha(&surface, Rect::new(30, 100, 65, 200)), 0.0);
}
