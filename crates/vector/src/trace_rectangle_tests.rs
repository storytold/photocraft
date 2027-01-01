use super::*;

fn check(area: Rect, boxes: &[Rect], tolerance: f64) {
    let mut values = Vec::new();
    for y in area.y0..area.y1 {
        for x in area.x0..area.x1 {
            values.push(if boxes.iter().any(|b| x >= b.x0 && x < b.x1 && y >= b.y0 && y < b.y1) { 1.0 } else { 0.0 });
        }
    }
    for trace in [trace_outline, trace_mask] {
        let path = trace(&values, area, 0.0, tolerance);
        assert_eq!(path.subpaths.len(), boxes.len());
        for b in boxes {
            let shape = path.subpaths.iter().find(|s| s.knots.iter().any(|k| k.anchor == Point::new(b.x0.into(), b.y0.into()))).expect("exact top left");
            assert!(shape.closed);
            assert_eq!(shape.knots.len(), 4);
            for (x, y) in [(b.x0, b.y0), (b.x0, b.y1), (b.x1, b.y0), (b.x1, b.y1)] {
                let p = Point::new(x.into(), y.into());
                assert!(shape.knots.iter().any(|k| k.anchor == p));
            }
            for [a, h1, h2, b] in shape.segments() {
                assert!(a.x == b.x || a.y == b.y);
                if boxes.len() == 1 {
                    assert_eq!((a, b), (h1, h2));
                } else {
                    for (from, handle, to) in [(a, h1, b), (b, h2, a)] {
                        assert!((3.0 * (handle.x - from.x) - (to.x - from.x)).abs() < 1e-8);
                        assert!((3.0 * (handle.y - from.y) - (to.y - from.y)).abs() < 1e-8);
                    }
                }
            }
        }
    }
}

#[test]
fn hard_rectangles_keep_exact_corners_even_below_the_tolerance() {
    let area = Rect::new(0, 0, 400, 300);
    for t in [0.5, 2.0, 10.0] {
        check(area, &[Rect::new(100, 100, 300, 200)], t);
        check(area, &[area], t);
        for side in [1, 2, 4] {
            check(Rect::new(-6, -4, 8, 8), &[Rect::new(-2, -1, -2 + side, -1 + side)], t);
        }
    }
    check(area, &[Rect::new(50, 50, 150, 150), Rect::new(250, 100, 350, 200)], 2.0);
}
