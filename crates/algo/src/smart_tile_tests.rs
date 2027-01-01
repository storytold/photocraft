use std::f64::consts::TAU;

use super::*;

const TILED: Repeat = [TileRepeat::Repeat; 2];

/// A picture that continues over its own edges: one wave across and one down.
fn wave(w: i32, h: i32, fmt: PixelFormat) -> Surface {
    let mut s = Surface::new(fmt);
    let mut px = Vec::new();
    for y in 0..h {
        for x in 0..w {
            px.extend(shade((f64::from(x) + 0.5) / f64::from(w), (f64::from(y) + 0.5) / f64::from(h)).map(|v| v as f32));
        }
    }
    s.write_region(Rect::new(0, 0, w, h), &px);
    s
}

/// The wave at a position counted in whole copies.
fn shade(u: f64, v: f64) -> [f64; 4] {
    let (a, b) = ((u * TAU).cos(), (v * TAU).sin());
    [0.5 + 0.3 * a, 0.5 + 0.3 * b, 0.5 + 0.2 * a * b, 1.0]
}

/// A picture whose every pixel differs from its neighbours and whose edges don't match.
fn numbered(w: i32, h: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::RGBA8);
    let bytes: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x * 37 % 251) as u8, (y * 59 % 241) as u8, ((x + 3 * y) % 256) as u8, 255])).collect();
    s.write_interleaved(Rect::new(0, 0, w, h), &bytes);
    s
}

fn turned(degrees: f64, sx: f64, sy: f64, x: f64, y: f64) -> Affine {
    let (s, c) = degrees.to_radians().sin_cos();
    Affine { m: [c * sx, s * sx, -s * sy, c * sy, x, y] }
}

#[test]
fn a_seamless_picture_stays_seamless_under_any_affine_placement() {
    let fmt = PixelFormat::RGBA16;
    let (w, h) = (90, 70);
    let (src, rect, area) = (wave(w, h, fmt), Rect::new(0, 0, w, h), Rect::new(-20, 10, 300, 290));
    let skewed = Affine { m: [0.9, 0.2, 0.5, 1.1, 40.0, 33.0] };
    for (t, interp) in [
        (turned(0.0, 0.31, 0.47, 12.0, 7.0), Interp::BicubicAutomatic),
        (turned(0.0, 1.7, -1.2, 12.0, 7.0), Interp::Bicubic),
        (turned(33.0, 0.4, 0.4, 50.0, 60.0), Interp::BicubicAutomatic),
        (turned(-71.0, 1.6, 1.3, 50.0, 60.0), Interp::Bilinear),
        (skewed, Interp::Bicubic),
    ] {
        let out = tile(&src, rect, &t, TILED, interp, area).unwrap();
        // A box on whole pixels moves its copies by up to half a pixel a side, which adds up away from the object.
        let exact = whole_box(rect, &t).map_or(t, |(b, flip)| {
            let (sx, sy) = (f64::from(b.width()) / f64::from(w), f64::from(b.height()) / f64::from(h));
            let far = |flip: bool, lo: i32, hi: i32| f64::from(if flip { hi } else { lo });
            let sign = |flip: bool| if flip { -1.0 } else { 1.0 };
            Affine { m: [sx * sign(flip[0]), 0.0, 0.0, sy * sign(flip[1]), far(flip[0], b.x0, b.x1), far(flip[1], b.y0, b.y1)] }
        });
        let inv = exact.inverse().unwrap().m;
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let (u, v) = (inv[0] * px + inv[2] * py + inv[4], inv[1] * px + inv[3] * py + inv[5]);
                let (got, want) = (out.pixel(x, y), shade(u / f64::from(w), v / f64::from(h)));
                let off = got.iter().zip(want).map(|(g, w)| (f64::from(*g) - w).abs()).fold(0.0, f64::max);
                assert!(off < 0.03, "{interp:?} {:?} at ({x}, {y}): {got:?} for {want:?}", t.m);
            }
        }
    }
}

#[test]
fn the_object_looks_as_it_does_untiled() {
    let (src, rect) = (numbered(120, 90), Rect::new(0, 0, 120, 90));
    let t = turned(0.0, 0.62, 1.4, 30.0, 41.0);
    let alone = crate::warp::place_source_sampled(&src, rect, &t, None, Interp::BicubicAutomatic).unwrap();
    let out = tile(&src, rect, &t, TILED, Interp::BicubicAutomatic, Rect::new(0, 0, 200, 200)).unwrap();
    // Away from the edges, where the neighbours start to count.
    let inner = alone.content_bounds();
    let inner = Rect::new(inner.x0 + 6, inner.y0 + 6, inner.x1 - 6, inner.y1 - 6);
    assert!(!inner.is_empty());
    // The kernels differ by how much the padded source rounds to whole pixels: a few levels on a picture of pure noise.
    let (a, b) = (out.to_interleaved(inner), alone.to_interleaved(inner));
    let worst = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(worst.is_some_and(|w| w <= 4), "{worst:?} levels apart");
}

#[test]
fn copies_repeat_mirror_or_stop_along_each_axis_on_its_own() {
    let (w, h) = (13, 9);
    let (src, rect, area) = (numbered(w, h), Rect::new(0, 0, w, h), Rect::new(-300, -40, 310, 60));
    // Flipped along x, as a mirrored copy of a flipped object is the picture the right way round.
    for flipped in [false, true] {
        let t = if flipped { Affine { m: [-1.0, 0.0, 0.0, 1.0, f64::from(5 + w), 4.0] } } else { Affine::translate(5.0, 4.0) };
        for across in TileRepeat::ALL {
            for down in TileRepeat::ALL {
                let out = tile(&src, rect, &t, [across, down], Interp::Bicubic, area).unwrap();
                for y in area.y0..area.y1 {
                    for x in area.x0..area.x1 {
                        let column = across.wrap(i64::from(x - 5), i64::from(w)).map(|c| if flipped { i64::from(w) - 1 - c } else { c });
                        let want = column.zip(down.wrap(i64::from(y - 4), i64::from(h))).map_or(vec![0.0; 4], |(c, r)| src.pixel(c as i32, r as i32));
                        assert_eq!(out.pixel(x, y), want, "{across:?} {down:?} flipped: {flipped} at ({x}, {y})");
                    }
                }
            }
        }
    }
}

#[test]
fn a_whole_pixel_move_needs_no_resampling() {
    let (src, rect) = (numbered(50, 40), Rect::new(0, 0, 50, 40));
    let (area, by) = (Rect::new(0, 0, 160, 140), (23, -17));
    for t in [turned(0.0, 0.7, 0.7, 10.3, 20.6), turned(25.0, 0.7, 0.7, 40.0, 50.0)] {
        let moved = Affine::translate(f64::from(by.0), f64::from(by.1)).mul(&t);
        let plans = [&t, &moved].map(|t| plan(rect, t, TILED, Interp::Bicubic, 160 * 140).unwrap());
        assert_eq!(plans[0], plans[1]);
        let ready = prepare(&src, rect, plans[0], TILED, Interp::Bicubic).unwrap();
        let (before, after) = (fill(&ready, rect, &t, area).unwrap(), fill(&ready, rect, &moved, area).unwrap());
        let both = area.intersect(&area.translate(by.0, by.1));
        let (from, to) = (before.to_interleaved(both.translate(-by.0, -by.1)), after.to_interleaved(both));
        // The inverse of the moved placement can round the other way in its last bit.
        assert!(from.iter().zip(&to).all(|(a, b)| a.abs_diff(*b) <= 1));
    }
}

#[test]
fn a_turned_axis_that_does_not_repeat_ends_at_the_object() {
    let (src, rect, area) = (numbered(60, 30), Rect::new(0, 0, 60, 30), Rect::new(0, 0, 220, 220));
    let t = turned(30.0, 1.0, 1.0, 100.0, 90.0);
    let out = tile(&src, rect, &t, [TileRepeat::Repeat, TileRepeat::Off], Interp::Bicubic, area).unwrap();
    let inv = t.inverse().unwrap().m;
    for y in 0..220 {
        for x in 0..220 {
            let v = inv[1] * (f64::from(x) + 0.5) + inv[3] * (f64::from(y) + 0.5) + inv[5];
            let alpha = out.pixel(x, y)[3];
            if (1.0..29.0).contains(&v) {
                assert_eq!(alpha, 1.0, "hole in the strip at ({x}, {y})");
            } else if !(-1.0..31.0).contains(&v) {
                assert_eq!(alpha, 0.0, "strip too wide at ({x}, {y})");
            }
        }
    }
}

#[test]
fn a_large_source_read_around_each_tile_gives_the_same_pixels() {
    let (src, rect) = (numbered(300, 280), Rect::new(0, 0, 300, 280));
    let t = turned(20.0, 1.1, 1.1, 130.0, 60.0);
    for across in TileRepeat::ALL {
        for interp in [Interp::Bicubic, Interp::Nearest] {
            let repeat = [across, TileRepeat::Mirror];
            let shared = prepare(&src, rect, Plan::Sampled { size: [300, 280], upright: false }, repeat, interp).unwrap();
            let mut large = shared.clone();
            large.pixels = Pixels::Sampled { image: Image::Large(src.clone()), size: [300, 280], interp, snap: true };
            let area = Rect::new(0, 0, 700, 600);
            let [a, b] = [&shared, &large].map(|p| fill(p, rect, &t, area).unwrap().to_interleaved(area));
            assert!(a == b, "{across:?} {interp:?}");
        }
    }
}

#[test]
fn a_preview_shows_the_same_picture_in_the_same_place() {
    let (w, h) = (640, 480);
    let opaque = PixelFormat { alpha: false, ..PixelFormat::RGBA8 };
    for fmt in [PixelFormat::RGBA8, opaque] {
        let src = wave(w, h, PixelFormat::RGBA8).convert(fmt);
        let (rect, area) = (Rect::new(0, 0, w, h), Rect::new(0, 0, 260, 240));
        let t = turned(20.0, 0.2, 0.2, 90.0, 70.0);
        let exact = tile(&src, rect, &t, TILED, Interp::Bicubic, area).unwrap();
        for level in 0..4 {
            let shown = fill(&prepare_preview(&src, rect, level, TILED, false).unwrap(), rect, &t, area).unwrap();
            let (a, b) = (exact.to_interleaved(area), shown.to_interleaved(area));
            let worst = a.iter().zip(&b).map(|(a, b)| a.abs_diff(*b)).max();
            assert!(worst.is_some_and(|w| w <= 8), "level {level}: {worst:?} levels apart");
        }
    }
}

/// Far from the object a preview's copies are where the committed ones are, though those sit on whole pixels.
#[test]
fn a_snapped_preview_keeps_the_period_of_the_copies() {
    let (src, rect) = (wave(400, 300, PixelFormat::RGBA8), Rect::new(0, 0, 400, 300));
    let area = Rect::new(3000, 0, 3100, 80);
    let t = turned(0.0, 0.0762, 0.0762, 3.4, 2.7);
    let exact = tile(&src, rect, &t, TILED, Interp::Bicubic, area).unwrap().to_interleaved(area);
    let ready = prepare_preview(&src, rect, 3, TILED, false).unwrap();
    let off = |t: &Affine| {
        let shown = fill(&ready, rect, t, area).unwrap().to_interleaved(area);
        exact.iter().zip(&shown).map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    };
    assert!(off(&snapped(rect, &t)) <= 12 && off(&t) > 40);
}

/// An object too large for a whole copy is drawn on whole pixels like a smaller one.
#[test]
fn a_large_upright_object_is_not_shifted_by_a_part_of_a_pixel() {
    let (src, rect, area) = (numbered(3000, 2000), Rect::new(0, 0, 3000, 2000), Rect::new(0, 0, 90, 70));
    let t = Affine::translate(-20.5, -30.5);
    assert!(matches!(plan(rect, &t, TILED, Interp::Bicubic, 90 * 70), Some(Plan::Sampled { .. })));
    let out = tile(&src, rect, &t, TILED, Interp::Bicubic, area).unwrap();
    let at = whole_box(rect, &t).unwrap().0;
    assert!(out.to_interleaved(area) == src.to_interleaved(area.translate(-at.x0, -at.y0)), "each pixel is one of the source's");
}

/// Squeezed flat along one axis, one output pixel spans millions of image pixels; nothing may be reserved for each.
#[test]
fn a_flattened_object_needs_no_memory_for_what_it_spans() {
    let (src, rect, area) = (numbered(100, 100), Rect::new(0, 0, 100, 100), Rect::new(0, 0, 300, 300));
    for m in [[1.0, 0.1, 0.0, 1e-9, 0.0, 0.0], [1e-9, 0.0, 0.1, 1.0, 5e8, 3.0], [1.0, 1e-6, 1e-6, 1e-7, 0.0, 0.0]] {
        for repeat in [TILED, [TileRepeat::Mirror, TileRepeat::Off]] {
            tile(&src, rect, &Affine { m }, repeat, Interp::Bicubic, area).unwrap();
        }
    }
}

#[test]
fn hostile_placements_never_panic() {
    let (src, rect) = (numbered(7, 5), Rect::new(-3, 2, 4, 7));
    let values = [0.0, 1e-9, -1e-3, 0.5, 1.0, -7.0, 1e6, 1e12, f64::MAX, f64::NAN, f64::INFINITY];
    for a in values {
        for c in values {
            for e in values {
                let t = Affine { m: [a, c, -c, a, e, -e] };
                for interp in [Interp::Nearest, Interp::BicubicAutomatic] {
                    if let Some(plan) = plan(rect, &t, [TileRepeat::Repeat, TileRepeat::Mirror], interp, 40 * 40) {
                        let ready = prepare(&src, rect, plan, [TileRepeat::Repeat, TileRepeat::Mirror], interp).unwrap();
                        fill(&ready, rect, &t, Rect::new(-10, -10, 30, 30)).unwrap();
                    }
                }
            }
        }
    }
}
