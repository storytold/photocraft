use super::render2::*;
use photocraft_color::PixelFormat;
use photocraft_geom::Rect;
use photocraft_raster::Surface;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 400, y1: 300 };

fn render(spec: &FlameSpec, path: &[(f32, f32)]) -> Surface {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    composite(&mut surface, &flame(spec, &[path.to_vec()]), CANVAS, None);
    surface
}

fn alpha_sum(s: &Surface, rect: Rect) -> f32 {
    s.read_region(rect).as_chunks::<4>().0.iter().map(|p| p[3]).sum::<f32>()
}

/// Alpha-weighted horizontal offset from `base_x` in the upper part of a strip, and the
/// farthest lit pixel's distance from `(base_x, base_y)`.
fn strip_lean_and_reach(s: &Surface, strip: Rect, base_x: f32, base_y: f32) -> (f32, f32) {
    let px = s.read_region(strip);
    let w = strip.width() as usize;
    let (mut wx, mut wa, mut max_dist) = (0.0f32, 0.0f32, 0.0f32);
    for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
        let a = p[3];
        if a <= 0.05 {
            continue;
        }
        let x = strip.x0 as f32 + (i % w) as f32 + 0.5;
        let y = strip.y0 as f32 + (i / w) as f32 + 0.5;
        let d = (x - base_x).hypot(y - base_y);
        if d > max_dist {
            max_dist = d;
        }
        if y < base_y - 40.0 {
            wx += (x - base_x) * a;
            wa += a;
        }
    }
    let lean_x = if wa > 0.0 { wx / wa } else { 0.0 };
    (lean_x, max_dist)
}

#[test]
fn various_angle_leans_neighbouring_flames_differently_with_uniform_length() {
    // Three flames 120 px apart along a horizontal path so each sits in its own strip.
    let path = [(80.0, 250.0), (320.0, 250.0)];
    let base_spec = FlameSpec {
        flame_type: FlameType::MultipleFlamesVariousAngle,
        length: 100.0,
        width: 10.0,
        interval: 120.0,
        turbulent: 0.0,
        jag: 0.0,
        flame_lines: 12.0,
        randomize_length: false,
        ..Default::default()
    };
    let various = render(&base_spec, &path);
    let directed = render(&FlameSpec { flame_type: FlameType::MultipleFlamesPathDirections, ..base_spec }, &path);

    let bases = [80.0f32, 200.0, 320.0];
    let mut various_leans = Vec::new();
    let mut various_reaches = Vec::new();
    let mut directed_leans = Vec::new();
    for bx in bases {
        let strip = Rect::new((bx - 60.0) as i32, 100, (bx + 60.0) as i32, 260);
        let (vl, vr) = strip_lean_and_reach(&various, strip, bx, 250.0);
        let (dl, _) = strip_lean_and_reach(&directed, strip, bx, 250.0);
        various_leans.push(vl);
        various_reaches.push(vr);
        directed_leans.push(dl);
    }

    let spread = |vals: &[f32]| vals.iter().copied().fold(f32::NEG_INFINITY, f32::max) - vals.iter().copied().fold(f32::INFINITY, f32::min);
    assert!(
        spread(&various_leans) > spread(&directed_leans) + 10.0,
        "expected neighbouring flames to lean by different angles: various={various_leans:?}, directed={directed_leans:?}"
    );
    // With randomize_length off, every flame uses `length` (each strand reaches 0.7..1.0 of it,
    // never shrunk to 0.3x or stretched to 1.35x).
    for (bx, reach) in bases.iter().zip(&various_reaches) {
        assert!(
            *reach > base_spec.length * 0.65 && *reach < base_spec.length * 1.1,
            "expected uniform length near {} at x={bx}, got reach={reach} (all={various_reaches:?})",
            base_spec.length
        );
    }

    // Turning randomize_length on still produces different heights.
    let varied_len = render(&FlameSpec { randomize_length: true, ..base_spec }, &path);
    assert_ne!(various.read_region(CANVAS), varied_len.read_region(CANVAS));
}

#[test]
fn angle_turns_path_directed_and_various_angle_flames() {
    let path = [(50.0, 250.0), (350.0, 250.0)];
    let above = Rect::new(0, 80, 400, 230);
    let below = Rect::new(0, 265, 400, 300);

    for kind in [FlameType::MultipleFlamesPathDirections, FlameType::MultipleFlamesVariousAngle] {
        let base = FlameSpec { flame_type: kind, length: 100.0, width: 16.0, interval: 100.0, angle: 0.0, ..Default::default() };
        let up = render(&base, &path);
        let right = render(&FlameSpec { angle: 90.0, ..base }, &path);
        let down = render(&FlameSpec { angle: 180.0, ..base }, &path);

        assert!(alpha_sum(&up, above) > alpha_sum(&up, below), "{kind:?} angle=0 rises above the path");
        assert!(alpha_sum(&down, below) > alpha_sum(&down, above), "{kind:?} angle=180 points below the path");
        assert!(
            right.content_bounds().x1 > up.content_bounds().x1,
            "{kind:?} angle=90 turns clockwise to the right: up={:?} right={:?}",
            up.content_bounds(),
            right.content_bounds()
        );
    }
}

#[test]
fn serde_accepts_legacy_various_length_name() {
    let parsed: FlameType = serde_json::from_str("\"multipleFlamesVariousLength\"").expect("legacy alias");
    assert_eq!(parsed, FlameType::MultipleFlamesVariousAngle);
    assert_eq!(serde_json::to_string(&FlameType::MultipleFlamesVariousAngle).expect("serialize"), "\"multipleFlamesVariousAngle\"");
}

/// A path shorter than 1 px draws Along Path as straight flames; Angle does not turn them, as it does not
/// turn Along Path on a longer path.
#[test]
fn angle_leaves_a_short_along_path_flame_alone() {
    let path = [(100.0, 200.0), (100.5, 200.0)];
    let spec = FlameSpec { flame_type: FlameType::MultipleFlamesAlongPath, length: 80.0, width: 10.0, turbulent: 0.0, jag: 0.0, ..Default::default() };
    let plain = render(&spec, &path);
    let turned = render(&FlameSpec { angle: 90.0, ..spec }, &path);
    assert_eq!(plain.read_region(CANVAS), turned.read_region(CANVAS));
}
