use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

fn draw(spec: &FlameSpec) -> Surface {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    let path = vec![(50.0, 250.0), (350.0, 250.0)];
    composite(&mut surface, &flame(spec, &[path]), Rect::new(0, 0, 400, 300), None);
    surface
}

#[test]
fn candle_tapers_along_the_path_and_uses_width_instead_of_length() {
    let spec = FlameSpec { flame_type: FlameType::CandleLight, ..Default::default() };
    let candle = draw(&spec);
    let width = |s: &Surface, x| (200..300).filter(|&y| s.rgba(x, y)[3] > 0.1).count();
    assert!(candle.content_bounds().x1 > 320);
    assert!(width(&candle, 70) > width(&candle, 200) && width(&candle, 200) > width(&candle, 310));
    assert!(candle == draw(&FlameSpec { length: 10.0, ..spec.clone() }));
    assert!(width(&draw(&FlameSpec { width: 80.0, ..spec.clone() }), 70) > width(&candle, 70));

    let peak = |s: &Surface, x| (200..300).map(|y| s.rgba(x, y)[3]).fold(0.0f32, f32::max);
    assert!(peak(&candle, 300) < 0.5 * peak(&candle, 80));

    let ordinary = draw(&FlameSpec { flame_type: FlameType::OneFlameAlongPath, ..spec });
    let changes = |s: &Surface| (60..340).map(|x| width(s, x).abs_diff(width(s, x + 1))).sum::<usize>();
    assert!(changes(&candle) < changes(&ordinary));
}

#[test]
fn candle_keeps_the_corners_of_a_long_path() {
    let spec = FlameSpec { flame_type: FlameType::CandleLight, width: 4.0, turbulent: 0.0, ..Default::default() };
    let path = vec![(0.0, 100.0), (1006.0, 100.0), (1006.0, 1100.0)];
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &[path]), Rect::new(1000, 90, 1020, 110), None);
    assert!(surface.rgba(1006, 99)[3] > 0.0);
}

#[test]
fn candle_work_stays_bounded_on_paths_with_many_bends() {
    let spec = FlameSpec { flame_type: FlameType::CandleLight, width: 1000.0, ..Default::default() };
    let zigzag: Vec<(f32, f32)> = (0..4096).map(|i| (i as f32 * 2.0, if i % 2 == 0 { 511.0 } else { 513.0 })).collect();
    assert!(flame(&spec, &[zigzag]).len() <= 160 + 128);
}

#[test]
fn candle_follows_the_flame_style() {
    let spec = FlameSpec { flame_type: FlameType::CandleLight, ..Default::default() };
    let normal = draw(&spec);
    assert!(normal != draw(&FlameSpec { flame_style: FlameStyle::Violent, ..spec.clone() }));
    assert!(normal != draw(&FlameSpec { flame_style: FlameStyle::Flat, ..spec }));
}

#[test]
fn each_subpath_draws_a_candle_including_a_single_point() {
    let spec = FlameSpec { flame_type: FlameType::CandleLight, ..Default::default() };
    let paths = [vec![(20.0, 80.0), (100.0, 80.0)], vec![(150.0, 80.0)]];
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(&spec, &paths), Rect::new(0, 0, 200, 120), None);
    assert!(surface.rgba(60, 80)[3] > 0.0);
    assert!(surface.rgba(150, 70)[3] > 0.0);
}
