use std::cell::Cell;

use super::*;

/// A procedural image as a fetch that counts the pixels it reads.
fn image<'a>(f: impl Fn(i32, i32) -> [u8; 4] + 'a, read: &'a Cell<usize>) -> impl FnMut(Rect) -> Vec<[u8; 4]> + 'a {
    move |r: Rect| {
        read.set(read.get() + r.width() as usize * r.height() as usize);
        (r.y0..r.y1).flat_map(|y| (r.x0..r.x1).map(move |x| (x, y))).map(|(x, y)| f(x, y)).collect()
    }
}

fn grey(v: u8) -> [u8; 4] {
    [v, v, v, 255]
}

/// Distance from `p` to the polyline `g`.
fn off_polyline(p: [f64; 2], g: &[[f64; 2]]) -> f64 {
    g.windows(2).map(|w| dist2_segment(p, w[0], w[1]).sqrt()).fold(f64::INFINITY, f64::min)
}

#[test]
fn snaps_to_the_edge_centre_within_the_width() {
    let read = Cell::new(0);
    // Black left of x = 20, white from it.
    let mut f = image(|x, _| grey(if x < 20 { 0 } else { 255 }), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 64, 32));
    let p = t.snap(&mut f, [14.3, 10.5], Settings::new(10.0, 0.1)).unwrap();
    assert!((p[0] - 20.0).abs() < 0.01 && (p[1] - 10.5).abs() < 0.01, "on the step, not half a pixel off: {p:?}");
    // From the other side too.
    let p = t.snap(&mut f, [27.0, 3.2], Settings::new(10.0, 0.1)).unwrap();
    assert!((p[0] - 20.0).abs() < 0.01, "{p:?}");
    // Out of reach: the point stays where it is.
    assert_eq!(t.snap(&mut f, [14.3, 10.5], Settings::new(3.0, 0.1)), Some([14.3, 10.5]));
}

#[test]
fn contrast_drops_the_weak_steps_beside_a_strong_one() {
    let read = Cell::new(0);
    // A weak step at x = 20; from row 100 on a strong one beside it at x = 27.
    let mut f = image(|x, y| grey(if x < 20 { [0, 0] } else { [60, if x < 27 { 60 } else { 255 }] }[usize::from(y >= 100)]), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 60, 200));
    // The pointer runs 2 px beside the weak one.
    let mut path = |contrast| t.trace(&mut f, [20.0, 5.0], [20.0, 195.0], &[[18.0, 10.0], [18.0, 190.0]], Settings::new(10.0, contrast));
    let on_weak = |p: &[f64; 2]| (p[0] - 20.0).abs() < 0.01;
    let both = path(0.1);
    assert!(both.iter().all(on_weak), "both count at 10%: {both:?}");
    let strong = path(0.9);
    assert!(strong.iter().any(|p| (p[0] - 27.0).abs() < 0.01), "only the strong one at 90%: {strong:?}");
    assert!(strong.iter().filter(|p| p[1] < 80.0).all(on_weak), "away from it the weak one still counts: {strong:?}");
}

/// #33367: with nothing stronger beside it, a step far below the contrast is still an edge.
#[test]
fn a_faint_edge_is_followed_below_the_contrast() {
    let read = Cell::new(0);
    for (level, contrast) in [(250, 0.1), (235, 0.1), (235, 0.5)] {
        // A disc of radius 30 at (50, 50) on white; the pointer runs 4 px outside it.
        let off = |p: [f64; 2]| (p[0] - 50.0).hypot(p[1] - 50.0) - 30.0;
        let mut f = image(|x, y| grey(if off([f64::from(x) + 0.5, f64::from(y) + 0.5]) < 0.0 { level } else { 255 }), &read);
        let mut t = Tracer::new(Rect::new(0, 0, 100, 100));
        let s = Settings::new(10.0, contrast);
        let guide: Vec<[f64; 2]> = (0..=9).map(|i| (f64::from(i) * 10.0).to_radians()).map(|a| [50.0 + 34.0 * a.sin(), 50.0 - 34.0 * a.cos()]).collect();
        let (a, b) = (t.snap(&mut f, guide[0], s).unwrap(), t.snap(&mut f, guide[9], s).unwrap());
        let path = t.trace(&mut f, a, b, &guide, s);
        for p in &path {
            assert!(off(*p).abs() < 1.0, "{level} at {contrast}: {p:?} in {path:?}");
        }
    }
    // Thin lines.
    for width in 1..=3 {
        let mut f = image(|x, _| grey(if (20..20 + width).contains(&x) { 235 } else { 255 }), &read);
        let p = Tracer::new(Rect::new(0, 0, 40, 40)).snap(&mut f, [16.0, 20.0], Settings::default()).unwrap();
        assert!((19.0..=f64::from(21 + width)).contains(&p[0]), "{width} wide: {p:?}");
    }
    // A two-pixel line between areas of two colours, where different channels step at its sides.
    let mut f = image(|x, _| [[255, 235, 235, 255], grey(255), [235, 235, 255, 255]][usize::from(x >= 20) + usize::from(x >= 22)], &read);
    let mut t = Tracer::new(Rect::new(0, 0, 40, 40));
    for (from, side) in [(16.0, 20.0), (26.0, 22.0)] {
        let p = t.snap(&mut f, [from, 20.0], Settings::new(5.0, 0.1)).unwrap();
        assert!((p[0] - side).abs() <= 1.0, "{side}: {p:?}");
    }
    // A weaker step of another channel two pixels beside a sharp one.
    let mut f = image(|x, _| [[255, 255, 255, 255], [235, 255, 255, 255], [235, 240, 255, 255]][usize::from(x >= 20) + usize::from(x >= 22)], &read);
    let p = Tracer::new(Rect::new(0, 0, 40, 40)).snap(&mut f, [16.0, 20.0], Settings::default()).unwrap();
    assert!((p[0] - 20.0).abs() <= 1.0, "{p:?}");
    // Steps and lines a pixel or two from the image's border.
    for (from, to) in [(0, 1), (0, 2), (1, 3)] {
        let mut f = image(|x, _| grey(if (from..to).contains(&x) { 255 } else { 235 }), &read);
        let p = Tracer::new(Rect::new(0, 0, 64, 32)).snap(&mut f, [6.3, 10.5], Settings::default()).unwrap();
        assert!(p[0] <= 4.0, "{from}..{to}: {p:?}");
    }
}

#[test]
fn noise_floor_and_soft_gradients_are_not_faint_edges() {
    let read = Cell::new(0);
    let p = [32.3, 10.5];
    // Two levels of 255, and a ramp of 1.7 levels per pixel.
    for ramp in [false, true] {
        let mut f = image(|x, _| grey(if ramp { (f64::from(x) * 1.7) as u8 } else { 253 + 2 * u8::from(x < 30) }), &read);
        let mut t = Tracer::new(Rect::new(0, 0, 64, 256));
        assert_eq!(t.snap(&mut f, p, Settings::default()), Some(p), "ramp: {ramp}");
        // At the image's border too.
        assert_eq!(t.snap(&mut f, [62.3, 1.5], Settings::default()), Some([62.3, 1.5]), "ramp: {ramp}");
        // Along the step for long enough that running on it would pay off, if it pulled.
        let path = t.trace(&mut f, p, [32.3, 230.0], &[], Settings::default());
        assert!(path.iter().all(|q| (q[0] - p[0]).abs() < 1.0), "ramp: {ramp}: {path:?}");
    }
}

/// Noise with no edge around it is its own strongest step, so the contrast has to hold it back.
#[test]
fn contrast_holds_back_noise_in_flat_areas() {
    let read = Cell::new(0);
    for (levels, contrast) in [(3, 0.1), (10, 0.8)] {
        // Single darker pixels and pairs of them, scattered over a flat area.
        let noise = |x: i32, y: i32| (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)).wrapping_mul(1_103_515_245).rotate_right(16).rem_euclid(4) == 0;
        let mut f = image(|x, y| grey(if noise(x, y) { 200 - levels } else { 200 }), &read);
        let mut t = Tracer::new(Rect::new(0, 0, 64, 256));
        let s = Settings::new(10.0, contrast);
        for p in [[32.3, 10.5], [20.7, 90.2], [40.1, 200.6]] {
            assert_eq!(t.snap(&mut f, p, s), Some(p), "{levels} levels at {contrast}");
        }
        let path = t.trace(&mut f, [32.5, 10.5], [32.5, 230.5], &[], s);
        assert!(path.iter().all(|p| (p[0] - 32.5).abs() < 1.0), "{levels} levels at {contrast}: {path:?}");
    }
}

#[test]
fn the_ends_of_a_soft_ramp_are_not_edges() {
    let read = Cell::new(0);
    // Ramps from x = 20 to x = 40 on flat areas, of 3 levels per pixel and of 1.3 and 1.7, which
    // rounding to levels makes uneven; grey, and from red to blue.
    for slope in [3.0, 1.3, 1.7] {
        for colour in [false, true] {
            let mut f = image(
                |x, _| {
                    let v = (f64::from((x - 20).clamp(0, 20)) * slope).round() as u8;
                    if colour { [255 - v, 0, v, 255] } else { grey(v) }
                },
                &read,
            );
            let mut t = Tracer::new(Rect::new(0, 0, 64, 32));
            for contrast in [0.1, 1.0] {
                for p in [[17.0, 10.5], [20.3, 10.5], [30.3, 10.5], [39.7, 10.5], [43.0, 10.5]] {
                    assert_eq!(t.snap(&mut f, p, Settings::new(10.0, contrast)), Some(p), "slope {slope}, colour {colour}, contrast {contrast}");
                }
            }
        }
    }
    // A ramp that runs into the image's borders.
    let mut f = image(|x, _| grey((f64::from(x) * 1.7).round() as u8), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 64, 32));
    for p in [[1.3, 10.5], [62.3, 10.5]] {
        assert_eq!(t.snap(&mut f, p, Settings::new(10.0, 1.0)), Some(p));
    }
}

#[test]
fn snap_and_trace_agree_about_an_edge_with_a_strong_one_beyond_the_snap_area() {
    let read = Cell::new(0);
    // A faint step at x = 20 (0.08 of full range) and a black/white one at x = 29, 8 and 17 px
    // from the pointer: beyond the pixels snap looks at, within the width of the faint one.
    let mut f = image(|x, _| grey([0, 20, 255][usize::from(x >= 20) + usize::from(x >= 29)]), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 64, 200));
    let s = Settings::default();
    let p = [12.3, 20.5];
    assert_eq!(t.snap(&mut f, p, s), Some(p));
    let path = t.trace(&mut f, p, [12.3, 180.5], &[], s);
    assert!(path.iter().all(|q| (q[0] - p[0]).abs() < 1.0), "{path:?}");
    // Without the strong one the faint step counts, for both.
    let mut f = image(|x, _| grey(if x < 20 { 0 } else { 20 }), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 64, 200));
    let q = t.snap(&mut f, p, s).unwrap();
    assert!((q[0] - 20.0).abs() < 0.01, "{q:?}");
}

#[test]
fn snaps_to_the_most_prominent_edge() {
    let read = Cell::new(0);
    // A faint step at x = 12 and a strong one at x = 18.
    let mut f = image(|x, _| grey([0, 40, 255][usize::from(x >= 12) + usize::from(x >= 18)]), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 40, 20));
    let p = t.snap(&mut f, [13.0, 10.0], Settings::new(10.0, 0.1)).unwrap();
    assert!((p[0] - 18.0).abs() < 0.01, "{p:?}");
}

#[test]
fn gradient_polarity_does_not_make_a_straight_edge_look_like_a_turn() {
    // A gradient can reverse across adjacent pixels when another colour channel becomes the
    // strongest one. The edge tangent is an axis, so its sign must not change the path cost.
    let forward = direction_cost([1.0, 0.0], [1.0, 0.0], 1, 0, 1.0);
    let reversed = direction_cost([1.0, 0.0], [-1.0, 0.0], 1, 0, 1.0);
    assert!(forward < 1e-6, "aligned edge: {forward}");
    assert!(reversed < 1e-6, "same edge with reversed gradient polarity: {reversed}");
}

#[test]
fn traces_a_straight_edge_through_a_gradient_polarity_change() {
    let read = Cell::new(0);
    // The contrast stays high, but the edge changes from dark-to-light to light-to-dark halfway
    // down. The horizontal seam intersects it; the guide stays on the vertical contour.
    let mut f = image(
        |x, y| {
            let left = x < 32;
            let top = y < 32;
            let white = left != top;
            grey(if white { 255 } else { 0 })
        },
        &read,
    );
    let mut t = Tracer::new(Rect::new(0, 0, 64, 64));
    let path = t.trace(&mut f, [32.0, 5.0], [32.0, 59.0], &[[32.0, 32.0]], Settings::default());
    assert_eq!(path.first(), Some(&[32.0, 5.0]));
    assert_eq!(path.last(), Some(&[32.0, 59.0]));
    for p in &path {
        assert!((p[0] - 32.0).abs() < 1.0, "left the high-contrast edge: {p:?}; {path:?}");
    }
}

#[test]
fn trace_follows_a_curved_edge() {
    let read = Cell::new(0);
    // A white disc of radius 30 at (50, 50) on black.
    let mut f = image(|x, y| grey(if (f64::from(x) + 0.5 - 50.0).hypot(f64::from(y) + 0.5 - 50.0) < 30.0 { 255 } else { 0 }), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 100, 100));
    let s = Settings::default();
    let a = t.snap(&mut f, [50.0, 21.0], s).unwrap();
    let b = t.snap(&mut f, [79.0, 50.0], s).unwrap();
    // The pointer went straight from one to the other; the border bows out along the disc, ~9 px
    // from the chord at its middle.
    let path = t.trace(&mut f, a, b, &[], s);
    assert!(path.len() > 4, "{path:?}");
    assert_eq!((path[0], path[path.len() - 1]), (a, b));
    for p in &path {
        let r = (p[0] - 50.0).hypot(p[1] - 50.0);
        assert!((r - 30.0).abs() < 1.0, "{p:?} is {r:.2} from the centre: {path:?}");
    }
}

#[test]
fn without_edges_the_border_follows_the_pointer() {
    let read = Cell::new(0);
    let mut f = image(|_, _| grey(128), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 120, 80));
    let s = Settings::default();
    // A gentle curve: the border runs along it.
    let (a, b) = ([10.0, 40.0], [110.0, 40.0]);
    let guide: Vec<[f64; 2]> = (1..10).map(|i| [10.0 + f64::from(i) * 10.0, 40.0 - 15.0 * (f64::from(i) * std::f64::consts::PI / 10.0).sin()]).collect();
    let g: Vec<[f64; 2]> = std::iter::once(a).chain(guide.iter().copied()).chain([b]).collect();
    let path = t.trace(&mut f, a, b, &guide, s);
    for p in &path {
        assert!(off_polyline(*p, &g) < 2.0, "{p:?} strays from the pointer: {path:?}");
    }
    assert!(off_polyline([60.0, 25.0], &path) < 2.0, "the border went where the pointer went: {path:?}");
    // A sharp turn: the border may round it off, but never leaves the detection width.
    let guide = [[30.0, 70.0]];
    let path = t.trace(&mut f, [10.0, 10.0], [100.0, 75.0], &guide, s);
    for p in &path {
        assert!(off_polyline(*p, &[[10.0, 10.0], [30.0, 70.0], [100.0, 75.0]]) <= s.width, "{p:?}: {path:?}");
    }
    // A straight pointer path over nothing is one straight segment.
    assert_eq!(t.trace(&mut f, [10.0, 10.0], [110.0, 73.0], &[], s), vec![[10.0, 10.0], [110.0, 73.0]]);
}

#[test]
fn the_corridor_keeps_the_border_off_edges_the_pointer_never_went_near() {
    let read = Cell::new(0);
    // A modest step at y = 20, under the pointer, and a much stronger one at y = 40.
    let mut f = image(|_, y| grey([60, 100, 255][usize::from(y >= 20) + usize::from(y >= 40)]), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 120, 60));
    let path = t.trace(&mut f, [10.0, 22.0], [110.0, 18.0], &[[60.0, 23.0]], Settings::new(10.0, 0.1));
    for p in &path {
        assert!((p[1] - 20.0).abs() <= 2.0 + 1e-9, "{p:?} left the edge under the pointer: {path:?}");
    }
    // Away from the ends it runs on the step itself.
    assert!(path.iter().filter(|p| p[0] > 25.0 && p[0] < 95.0).all(|p| (p[1] - 20.0).abs() < 0.01), "{path:?}");
}

#[test]
fn long_guides_are_traced_in_pieces_along_the_edge() {
    let read = Cell::new(0);
    // A step at y = 30 across a wide image; the pointer wavers 4 px either side of it.
    let mut f = image(|_, y| grey(if y < 30 { 20 } else { 200 }), &read);
    let mut t = Tracer::new(Rect::new(0, 0, 1000, 60));
    let guide: Vec<[f64; 2]> = (1..20).map(|i| [f64::from(i) * 50.0, if i % 2 == 0 { 26.0 } else { 34.0 }]).collect();
    let path = t.trace(&mut f, [5.0, 30.0], [995.0, 30.0], &guide, Settings::default());
    for p in &path {
        assert!((p[1] - 30.0).abs() < 0.01, "{p:?}");
    }
    let len = length(&path);
    assert!((len - 990.0).abs() < 1.0, "a straight border, not a zigzag: {len}");
    // Collinear points are dropped.
    assert!(path.len() < 20, "{}", path.len());
}

#[test]
fn reads_only_the_pixels_around_the_border() {
    let read = Cell::new(0);
    let mut f = image(|x, _| grey(if x < 3000 { 0 } else { 255 }), &read);
    // A 24 MP image.
    let mut t = Tracer::new(Rect::new(0, 0, 6000, 4000));
    let s = Settings::default();
    let a = t.snap(&mut f, [2996.0, 2000.0], s).unwrap();
    let b = t.snap(&mut f, [3004.0, 2100.0], s).unwrap();
    let path = t.trace(&mut f, a, b, &[], s);
    assert!(path.iter().all(|p| (p[0] - 3000.0).abs() < 0.01), "{path:?}");
    let first = read.get();
    assert!(first <= 6 * 128 * 128, "read {first} px");
    assert_eq!(t.cached_pixels(), first);
    // The same area again comes from the cache.
    t.trace(&mut f, a, b, &[], s);
    assert_eq!(read.get(), first);
}

#[test]
fn hostile_input_never_panics() {
    let read = Cell::new(0);
    let mut f = image(|x, y| grey(((x ^ y) & 255) as u8), &read);
    let s = Settings::default();
    // No image at all.
    let mut empty = Tracer::new(Rect::EMPTY);
    assert_eq!(empty.snap(&mut f, [1.0, 1.0], s), None);
    assert!(empty.trace(&mut f, [1.0, 1.0], [5.0, 5.0], &[], s).is_empty());
    let mut t = Tracer::new(Rect::new(0, 0, 50, 40));
    // Not points.
    assert_eq!(t.snap(&mut f, [f64::NAN, 1.0], s), None);
    assert!(t.trace(&mut f, [f64::INFINITY, 1.0], [5.0, 5.0], &[], s).is_empty());
    // Far outside the image: kept inside it.
    let path = t.trace(&mut f, [-1e300, -1e9], [1e9, 1e300], &[[f64::NAN, 3.0], [1e12, -5.0]], s);
    assert!(path.iter().all(|p| (0.0..=50.0).contains(&p[0]) && (0.0..=40.0).contains(&p[1])), "{path:?}");
    // Nonsense settings are clamped, whichever way they arrive.
    for s in [Settings { width: f64::NAN, contrast: f32::NAN }, Settings { width: 1e300, contrast: -4.0 }, Settings { width: -3.0, contrast: 1e30 }] {
        t.snap(&mut f, [20.0, 20.0], s).unwrap();
        assert!(!t.trace(&mut f, [2.0, 2.0], [45.0, 30.0], &[[10.0, 35.0]], s).is_empty());
    }
    // A fetch that returns the wrong amount of pixels reads as transparent.
    let mut bad = |_: Rect| vec![[255u8; 4]; 3];
    let mut t = Tracer::new(Rect::new(0, 0, 300, 300));
    assert_eq!(t.snap(&mut bad, [150.0, 150.0], s), Some([150.0, 150.0]));
    let path = t.trace(&mut bad, [10.0, 10.0], [290.0, 280.0], &[], s);
    assert_eq!((path.first(), path.last()), (Some(&[10.0, 10.0]), Some(&[290.0, 280.0])));
    // The same point twice.
    assert_eq!(t.trace(&mut bad, [7.0, 7.0], [7.0, 7.0], &[], s), vec![[7.0, 7.0], [7.0, 7.0]]);
}

#[test]
fn split_and_simplify() {
    let g = [[0.0, 0.0], [600.0, 0.0], [600.0, 100.0]];
    let pieces = split(&g, 256.0);
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[0], vec![[0.0, 0.0], [256.0, 0.0]]);
    assert_eq!(pieces[2].last(), Some(&[600.0, 100.0]));
    let total: f64 = pieces.iter().map(|p| length(p)).sum();
    assert!((total - 700.0).abs() < 1e-9);
    assert_eq!(simplify(&[[0.0, 0.0], [1.0, 0.1], [2.0, 0.0], [3.0, 5.0]], 0.3), vec![[0.0, 0.0], [2.0, 0.0], [3.0, 5.0]]);
    assert!(split(&[], 256.0).is_empty());
}
