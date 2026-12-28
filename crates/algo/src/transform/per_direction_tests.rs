//! A transform reduces each direction of its source only as much as it shrinks it (#4864, #27069).

use super::*;
use photocraft_color::{ColorMode, SampleType};

/// 64 × 64 opaque white lines on black, `width` px wide every `period` px: columns when
/// `vertical`, rows otherwise.
fn lines(sample: SampleType, vertical: bool, width: i32, period: i32) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    s.fill_rect(Rect::new(0, 0, 64, 64), &[0.0, 0.0, 0.0, 1.0]);
    for i in (0..64).filter(|i| i % period >= period - width) {
        s.fill_rect(if vertical { Rect::new(i, 0, i + 1, 64) } else { Rect::new(0, i, 64, i + 1) }, &[1.0, 1.0, 1.0, 1.0]);
    }
    s
}

/// 100 % × 25 % shrinks only y, so 1 px columns keep their full contrast along x. One factor for
/// both axes, √|det J| = 50 %, averaged them to flat grey. The shrunk axis is still prefiltered:
/// rows 3 px apart come out an even third grey instead of aliasing into bands.
#[test]
fn a_one_axis_reduction_keeps_the_other_axis_sharp() {
    let h = Homography::rect_to_quad([0.0, 0.0, 64.0, 64.0], [[0.0, 0.0], [64.0, 0.0], [64.0, 16.0], [0.0, 16.0]]).unwrap();
    for sample in SampleType::ALL {
        let s = lines(sample, true, 1, 2);
        let o = warp_surface(&s, s.content_bounds(), &h, Interp::Bicubic).unwrap();
        for x in 4..60 {
            let (a, b) = (o.pixel(x, 8)[0], o.pixel(x + 1, 8)[0]);
            assert!((a - b).abs() > 0.9, "{sample:?}: columns {x} and {}: {a} vs {b}", x + 1);
        }
        let s = lines(sample, false, 1, 3);
        let o = warp_surface(&s, s.content_bounds(), &h, Interp::Bicubic).unwrap();
        for y in 2..14 {
            let v = o.pixel(32, y)[0];
            assert!((v - 1.0 / 3.0).abs() < 0.1, "{sample:?}: row {y}: {v}");
        }
    }
}

/// both axes shrink, by different amounts (87.5 % × 25 %). Each needs its own filter:
/// one designed for 25 % blurs 4 px bars that only shrink to 87.5 % along x.
#[test]
fn unequal_reductions_filter_each_axis_for_its_own_scale() {
    let h = Homography::rect_to_quad([0.0, 0.0, 64.0, 64.0], [[0.0, 0.0], [56.0, 0.0], [56.0, 16.0], [0.0, 16.0]]).unwrap();
    for sample in SampleType::ALL {
        let s = lines(sample, true, 4, 8);
        let o = warp_surface(&s, s.content_bounds(), &h, Interp::Bicubic).unwrap();
        let steepest = (4..50).map(|x| (o.pixel(x, 8)[0] - o.pixel(x + 1, 8)[0]).abs()).fold(0.0f32, f32::max);
        assert!(steepest > 0.8, "{sample:?}: bar edges blurred along x, steepest step {steepest}");
    }
}

/// squashed to 100 % × 25 %, the layer's left and right edges stay as crisp as a direct
/// (Bilinear) sample. The one factor (50 %) also reduced x, which left the first column inside
/// the left edge at 0.93 alpha against Bilinear's 1.
#[test]
fn a_one_axis_reduction_keeps_the_side_edges_sharp() {
    let h = Homography::rect_to_quad([0.0, 0.0, 64.0, 64.0], [[10.0, 0.0], [74.0, 0.0], [74.0, 16.0], [10.0, 16.0]]).unwrap();
    for sample in SampleType::ALL {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
        s.fill_rect(Rect::new(0, 0, 64, 64), &[0.5, 0.5, 0.5, 1.0]);
        let bc = warp_surface(&s, s.content_bounds(), &h, Interp::Bicubic).unwrap();
        let bl = warp_surface(&s, s.content_bounds(), &h, Interp::Bilinear).unwrap();
        for x in [9, 10, 11, 72, 73, 74] {
            let (a, b) = (bc.pixel(x, 8)[3], bl.pixel(x, 8)[3]);
            assert!((a - b).abs() < 0.02, "{sample:?} x {x}: Bicubic alpha {a} vs Bilinear {b}");
        }
    }
}

/// a rhombus squashed to 25 % along its diagonal (rotated 45°, then squashed vertically).
/// Both columns of the map are 73 % long, so prefiltering each axis by its column left the warp
/// a 34 % reduction along the slant, and 2 px diagonal stripes came out as moiré (standard
/// deviation 0.27 around the 0.5 grey they average to, at 8 bits); the one factor, 50 %, gives
/// 0.06, and so does this.
#[test]
fn a_squash_along_a_slant_does_not_alias() {
    let k = std::f64::consts::FRAC_1_SQRT_2 * 128.0;
    let h = Homography::rect_to_quad([0.0, 0.0, 128.0, 128.0], [[0.0, 0.0], [k, k / 4.0], [0.0, k / 2.0], [-k, k / 4.0]]).unwrap();
    for sample in SampleType::ALL {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
        s.fill_rect(Rect::new(0, 0, 128, 128), &[0.0, 0.0, 0.0, 1.0]);
        for y in 0..128 {
            for x in (0..128).filter(|x| (x + y) % 4 < 2) {
                s.fill_rect(Rect::new(x, y, x + 1, y + 1), &[1.0, 1.0, 1.0, 1.0]);
            }
        }
        let o = warp_surface(&s, s.content_bounds(), &h, Interp::Bicubic).unwrap();
        let b = o.content_bounds();
        let opaque = |x: i32, y: i32| (-1..=1).all(|j| (-1..=1).all(|i| o.pixel(x + i, y + j)[3] > 0.999));
        let v: Vec<f64> =
            (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).filter(|&(x, y)| opaque(x, y)).map(|(x, y)| f64::from(o.pixel(x, y)[0])).collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
        assert!(v.len() > 1000 && (mean - 0.5).abs() < 0.02 && sd < 0.1, "{sample:?}: {} pixels, mean {mean}, sd {sd}", v.len());
    }
}

/// A uniform reduction, turned or not, keeps one factor for both axes, whatever rounding leaves
/// in the lengths of its columns. A squash along one axis has that axis's scale alone.
#[test]
fn a_uniform_scale_keeps_one_factor_at_every_angle() {
    let r = Rect::new(0, 0, 6000, 4000);
    for degrees in (0..360).step_by(7) {
        let (s, c) = f64::from(degrees).to_radians().sin_cos();
        let quad = [[0.0, 0.0], [6000.0, 0.0], [6000.0, 4000.0], [0.0, 4000.0]].map(|[x, y]| [0.5 * (c * x - s * y) + 17.3, 0.5 * (s * x + c * y) - 4.1]);
        let h = Homography::rect_to_quad([0.0, 0.0, 6000.0, 4000.0], quad).unwrap();
        let one = h.local_scale(3000.0, 2000.0);
        assert_eq!(affine_scales(&h, r, one), Some((one, one)), "{degrees} degrees");
    }
}

/// A skew that also flattens keeps the detail across its columns with every bicubic, not only on a
/// transform that keeps the axes.
#[test]
fn a_flattening_skew_keeps_its_columns() {
    let h = Homography::rect_to_quad([0.0, 0.0, 64.0, 64.0], [[0.0, 0.0], [64.0, 0.0], [70.0, 16.0], [6.0, 16.0]]).unwrap();
    let s = lines(SampleType::U8, true, 1, 3);
    for interp in [Interp::Bicubic, Interp::BicubicSmoother, Interp::BicubicSharper, Interp::BicubicAutomatic] {
        let o = warp_surface(&s, s.content_bounds(), &h, interp).unwrap();
        let row: Vec<f32> = (10..60).map(|x| o.pixel(x, 8)[0]).collect();
        let (lo, hi) = row.iter().fold((1.0f32, 0.0f32), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        assert!(hi - lo > 0.8, "{interp:?}: columns only span {lo} to {hi}");
    }
}

/// The reporter's kind of Distort (#4864): a long, nearly vertical left side, converging into
/// a thin sliver at the bottom right; 1000 × 750 → (50,50), (880,600), (900,650), (60,700).
fn wedge(w: f64, h: f64) -> [[f64; 2]; 4] {
    [[0.05 * w, h / 15.0], [0.88 * w, 0.8 * h], [0.9 * w, 0.8 * h + h / 15.0], [0.06 * w, 0.8 * h + 2.0 * h / 15.0]]
}

/// The left side magnified 2.2× across x, converging to the right: 1000 × 750 → (20,0),
/// (300,330), (300,420), (0,750).
fn q6(w: f64, h: f64) -> [[f64; 2]; 4] {
    [[0.02 * w, 0.0], [0.3 * w, 0.44 * h], [0.3 * w, 0.56 * h], [0.0, h]]
}

fn trapezoid(w: f64, h: f64) -> [[f64; 2]; 4] {
    [[0.0, 0.0], [w, 0.0], [0.75 * w, 0.375 * h], [0.25 * w, 0.375 * h]]
}

fn map(q: fn(f64, f64) -> [[f64; 2]; 4], w: i32, h: i32) -> Homography {
    Homography::rect_to_quad([0.0, 0.0, f64::from(w), f64::from(h)], q(f64::from(w), f64::from(h))).unwrap()
}

/// `w` × `h` opaque RGB of `sample` depth whose pixel (x, y) is `f(x, y)`.
fn paint(w: i32, h: i32, sample: SampleType, f: impl Fn(i32, i32) -> [f32; 4]) -> Surface {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
    let f = &f;
    let px: Vec<f32> = (0..h).flat_map(|y| (0..w).flat_map(move |x| f(x, y))).collect();
    s.write_region(Rect::new(0, 0, w, h), &px);
    s
}

/// The reporter's kind of test card, 1000 × 750: white, a 4 px black border, and 50 px red
/// and blue bars across rows 150..600.
fn test_card() -> Surface {
    paint(1000, 750, SampleType::U8, |x, y| {
        if x < 4 || y < 4 || x >= 996 || y >= 746 {
            [0.0, 0.0, 0.0, 1.0]
        } else if (150..600).contains(&y) {
            if (x / 50) % 2 == 0 { [1.0, 0.2, 0.2, 1.0] } else { [0.2, 0.2, 1.0, 1.0] }
        } else {
            [1.0, 1.0, 1.0, 1.0]
        }
    })
}

/// Where along row `y` (over `xs`) the source column `ue` lands.
fn crossing(inv: &Homography, y: i32, xs: std::ops::Range<i32>, ue: f64) -> f64 {
    let us: Vec<(i32, f64)> = xs.map(|x| (x, inv.apply(f64::from(x) + 0.5, f64::from(y) + 0.5).0)).collect();
    us.windows(2).find(|w| (w[0].1 - ue) * (w[1].1 - ue) <= 0.0).map_or(f64::NAN, |w| f64::from(w[0].0) + 0.5 + (ue - w[0].1) / (w[1].1 - w[0].1))
}

/// An edge in a row profile `(x, value)` within ±45 px of `xe`: its 10-90 % width in pixels,
/// between the profile's own extremes there (normalised so `lo` is 0 and `hi` is 1).
fn edge_width(prof: &[(i32, f64)], xe: f64, lo: f64, hi: f64) -> f64 {
    let n: Vec<(i32, f64)> = prof.iter().filter(|(x, _)| (f64::from(*x) - xe).abs() <= 45.0).map(|&(x, v)| (x, (v - lo) / (hi - lo))).collect();
    let mn = n.iter().map(|p| p.1).fold(f64::MAX, f64::min);
    let mx = n.iter().map(|p| p.1).fold(f64::MIN, f64::max);
    let cross = |level: f64| {
        let lv = mn + level * (mx - mn);
        n.windows(2)
            .find(|w| (w[0].1 - lv) * (w[1].1 - lv) <= 0.0 && w[0].1 != w[1].1)
            .map_or(f64::NAN, |w| f64::from(w[0].0) + (lv - w[0].1) / (w[1].1 - w[0].1))
    };
    (cross(0.9) - cross(0.1)).abs()
}

/// The edge across the row of `h`'s image of source row `v0` where source column `ue` lands:
/// its 10-90 % width in `bic` and in `bil`.
fn row_edge(h: &Homography, bic: &Surface, bil: &Surface, v0: f64, ue: f64, lo: f64, hi: f64) -> (f64, f64) {
    let inv = h.inverse().unwrap();
    let (xd, yd) = h.apply(0.0, v0);
    let (y, x0) = (yd.floor() as i32, xd.floor() as i32);
    let xs = (x0 - 10)..(x0 + 400);
    let row = |s: &Surface| -> Vec<(i32, f64)> { xs.clone().map(|x| (x, f64::from(s.pixel(x, y)[0]))).collect() };
    let xe = crossing(&inv, y, xs.clone(), ue);
    (edge_width(&row(bic), xe, lo, hi), edge_width(&row(bil), xe, lo, hi))
}

/// the reporter's Distort. Its long left side magnifies the source across x, so the black
/// border should stay about as crisp as a direct (Bilinear) sample. One factor for the whole
/// warp, taken at the centre where the source shrinks, blurred it into a 49-63 px ramp that
/// only darkened to 0.34 and softened the outline to a 41 px alpha ramp.
#[test]
fn perspective_wide_side_is_sharp() {
    let card = test_card();
    let r = Rect::new(0, 0, 1000, 750);
    let h = map(wedge, 1000, 750);
    let inv = h.inverse().unwrap();
    let bic = warp_surface(&card, r, &h, Interp::Bicubic).unwrap();
    let bil = warp_surface(&card, r, &h, Interp::Bilinear).unwrap();
    for v0 in [80.0, 375.0, 680.0] {
        let (wb, wl) = row_edge(&h, &bic, &bil, v0, 4.0, 0.0, 1.0);
        let (xd, yd) = h.apply(0.0, v0);
        let (y, x0) = (yd.floor() as i32, xd.floor() as i32);
        let outline = crossing(&inv, y, (x0 - 10)..(x0 + 400), 0.0);
        let alpha3 = bic.pixel((outline + 3.0).floor() as i32, y)[3];
        // The border's darkest value, over the pixels inside the outline: a transparent pixel's
        // colour reads 0 and says nothing.
        let darkest = ((x0 - 10)..(x0 + 400))
            .filter(|&x| (0.0..45.0).contains(&(f64::from(x) - outline)) && bic.pixel(x, y)[3] > 0.5)
            .map(|x| f64::from(bic.pixel(x, y)[0]))
            .fold(1.0f64, f64::min);
        let ramp = ((x0 - 10)..(x0 + 400))
            .filter(|&x| (f64::from(x) - outline).abs() < 40.0)
            .filter(|&x| {
                let a = bic.pixel(x, y)[3];
                a > 0.05 && a < 0.95
            })
            .count();
        assert!(
            wb <= 1.25 * wl && darkest <= 0.05 && alpha3 >= 0.98 && ramp <= 3,
            "row at source v = {v0}: border 10-90 width {wb:.1} px (Bilinear {wl:.1}), darkest {darkest:.3}, alpha 3 px inside {alpha3:.3}, alpha ramp {ramp} px"
        );
    }
}

/// A Distort that keeps its top edge's width and flattens keeps columns there, and still shows no
/// moiré from 1 px patterns where it shrinks the source by more than half.
#[test]
fn a_distort_keeps_columns_where_it_does_not_shrink_them_and_does_not_alias() {
    let r = Rect::new(0, 0, 600, 450);
    let h = map(trapezoid, 600, 450);
    let inv = h.inverse().unwrap();
    let bars = paint(600, 450, SampleType::U8, |x, _| [((x / 2) % 2) as f32, 0.0, 0.0, 1.0]);
    let o = warp_surface(&bars, r, &h, Interp::Bicubic).unwrap();
    let row: Vec<f32> = (60..540).map(|x| o.pixel(x, 3)[0]).collect();
    let contrast = row.windows(4).map(|w| w.iter().fold(0.0f32, |m, v| m.max(*v)) - w.iter().fold(1.0f32, |m, v| m.min(*v))).sum::<f32>() / 477.0;
    assert!(contrast > 0.8, "the columns near the top keep {contrast} of their contrast");
    let patterns: [fn(i32, i32) -> i32; 3] = [|x, y| (x + y) % 2, |x, _| x % 2, |_, y| y % 2];
    for (i, pattern) in patterns.into_iter().enumerate() {
        let src = paint(600, 450, SampleType::U8, |x, y| [pattern(x, y) as f32, 0.0, 0.0, 1.0]);
        let spread = |interp| {
            let o = warp_surface(&src, r, &h, interp).unwrap();
            let b = o.content_bounds();
            let far = |&(x, y): &(i32, i32)| {
                let (u, v) = inv.apply(f64::from(x) + 0.5, f64::from(y) + 0.5);
                v > 380.0 && v < 440.0 && u > 10.0 && u < 590.0
            };
            let off: Vec<f64> =
                (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).filter(far).map(|(x, y)| (f64::from(o.pixel(x, y)[0]) - 0.5).powi(2)).collect();
            assert!(off.len() > 1000);
            (off.iter().sum::<f64>() / off.len() as f64).sqrt()
        };
        let (bicubic, bilinear) = (spread(Interp::Bicubic), spread(Interp::Bilinear));
        assert!(bicubic < 0.1 && bicubic < bilinear, "pattern {i}: {bicubic} off grey, Bilinear {bilinear}");
    }
}

/// Every drawn pixel of `o` is finite, its alpha within 0..=1 and its colour within 2.5/255 of
/// `col` (alpha last).
fn assert_flat(o: &Surface, col: &[f32], what: &str) {
    let b = o.content_bounds();
    let m = o.format().channels();
    let mut worst = 0.0f32;
    for p in o.read_region(b).chunks_exact(m) {
        assert!(p.iter().all(|v| v.is_finite()) && (0.0..=1.0).contains(&p[m - 1]), "{what}: {p:?}");
        if p[m - 1] > 0.0 {
            worst = p.iter().zip(col).take(m - 1).fold(worst, |w, (v, c)| w.max((v - c).abs()));
        }
    }
    assert!(worst < 2.5 / 255.0, "{what}: colour drifts by {worst}");
}

/// a Distort of a layer smaller than a tile, down to 1 px, anywhere in the document (far
/// and negative offsets, ±1.5·10⁹), shrunk, magnified and mirrored, keeps flat colour flat in
/// every channel count and depth. One reduction for the whole layer drifted at the outline, where its reduced source faded.
#[test]
fn perspective_keeps_flat_colour_on_tiny_far_and_mirrored_layers() {
    let small = [(1, 1), (1, 2), (3, 1), (2, 2), (5, 7)];
    let large = [(255, 3), (3, 257), (300, 40)];
    let offsets = [(0, 0), (-37, -101), (1_000_003, 7), (1_500_000_000, 1_500_000_000), (-1_500_000_000, -64)];
    // Modes and depths take turns: the warp sees a mode as its channel count only, and a depth where it reads and stores.
    // Without alpha the source is converted first.
    for (mode, sample, alpha) in [
        (ColorMode::Rgb, SampleType::U8, true),
        (ColorMode::Grayscale, SampleType::F32, true),
        (ColorMode::Cmyk, SampleType::U16, false),
        (ColorMode::Lab, SampleType::F32, true),
    ] {
        let fmt = PixelFormat::new(mode, sample, alpha);
        let n = fmt.channels();
        let col: Vec<f32> = (0..n).map(|c| if fmt.alpha && c == n - 1 { 1.0 } else { 0.2 + 0.15 * c as f32 }).collect();
        let opaque: Vec<f32> = col.iter().copied().take(fmt.mode.color_channels()).chain([1.0]).collect();
        // Every size, offset and scale in 8-bit RGB (the large sizes at three offsets); the small
        // sizes at three offsets elsewhere. Mirroring takes turns.
        let some = [offsets[3], offsets[4], offsets[1]];
        let rgb8 = fmt.sample == SampleType::U8 && fmt.mode == ColorMode::Rgb;
        for &(w, h) in small.iter().chain(if rgb8 { &large[..] } else { &[] }) {
            for (oi, &(ox, oy)) in if rgb8 && w.max(h) < 200 { &offsets[..] } else { &some[..] }.iter().enumerate() {
                let r = Rect::new(ox, oy, ox + w, oy + h);
                let mut s = Surface::new(fmt);
                s.fill_rect(r, &col);
                let (fw, fh) = (f64::from(w), f64::from(h));
                let rect = [f64::from(ox), f64::from(oy), f64::from(ox) + fw, f64::from(oy) + fh];
                for (i, scale) in [0.3, 4.0, if rgb8 { 200.0 / fw.max(fh) } else { 40.0 }].into_iter().enumerate() {
                    let mirror = (oi + i) % 2 == 1;
                    let q = wedge(fw * scale, fh * scale).map(|[x, y]| if mirror { [50.0 - x, y + 5.0] } else { [x + 5.0, y + 5.0] });
                    let hm = Homography::rect_to_quad(rect, q).unwrap();
                    let o = warp_surface(&s, r, &hm, Interp::Bicubic).unwrap();
                    if scale >= 4.0 {
                        assert!(
                            o.read_region(o.content_bounds()).chunks_exact(opaque.len()).any(|p| p[opaque.len() - 1] > 0.0),
                            "{fmt:?} {w}x{h} at ({ox}, {oy}), ×{scale}, mirrored {mirror}: magnified flat layer drew nothing"
                        );
                    }
                    assert_flat(&o, &opaque, &format!("{fmt:?} {w}x{h} at ({ox}, {oy}), ×{scale}, mirrored {mirror}"));
                }
            }
        }
    }
}

/// #6203: perspective sampling must un-premultiply by the raw alpha just as
/// the affine sampler does, or ringing above one brightens a soft-edged sprite.
#[test]
fn perspective_keeps_the_colour_of_a_soft_edged_sprite() {
    let r = Rect::new(0, 0, 32, 32);
    let h = Homography([2.0, 0.0, 0.25, 0.0, 2.0, 0.25, 0.001, 0.0, 1.0]);
    for mode in [ColorMode::Grayscale, ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
        for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let fmt = PixelFormat::new(mode, sample, true);
            let mut col: Vec<f32> = (0..fmt.mode.color_channels()).map(|c| 0.2 + 0.15 * c as f32).chain([1.0]).collect();
            if sample == SampleType::F32 && mode == ColorMode::Rgb {
                col = vec![3.5, -0.25, 12.0, 1.0];
            }
            let mut edge = col.clone();
            *edge.last_mut().unwrap() = 0.5;
            let mut src = Surface::new(fmt);
            src.fill_rect(r, &edge);
            src.fill_rect(Rect::new(1, 1, 31, 31), &col);
            let expected = src.pixel(16, 16);
            let out = warp_surface(&src, r, &h, Interp::Bicubic).unwrap();
            assert!(!out.content_bounds().is_empty(), "{fmt:?}");
            let tolerance = match sample {
                SampleType::U8 => 1.0 / 255.0,
                SampleType::U16 => 1.0 / 65535.0,
                _ => 1e-5,
            };
            for p in out.read_region(out.content_bounds()).chunks_exact(fmt.channels()) {
                let alpha = p[fmt.channels() - 1];
                assert!(p.iter().all(|v| v.is_finite()) && (0.0..=1.0).contains(&alpha), "{fmt:?}: {p:?}");
                if alpha > 0.0 {
                    for (got, want) in p.iter().zip(&expected).take(fmt.channels() - 1) {
                        assert!((got - want).abs() <= tolerance, "{fmt:?}: {p:?} vs {expected:?}");
                    }
                }
            }
        }
    }
}

/// 32-bit colours past 0..1 and a translucent layer stay flat; one reduction for the whole layer clamped the
/// reduced source's ringing alpha but not its colour, so colours drifted at the outline.
#[test]
fn perspective_keeps_hdr_and_translucent_colour_flat() {
    let r = Rect::new(0, 0, 400, 300);
    // The narrowing trapezoid shrinks the most, so it takes both colours; the other two shapes take one each.
    for (col, quads) in [([3.5f32, -0.25, 12.0, 1.0], [wedge as fn(f64, f64) -> [[f64; 2]; 4], trapezoid]), ([0.5, 0.5, 0.5, 0.4], [q6, trapezoid])] {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
        s.fill_rect(r, &col);
        for q in quads {
            let o = warp_surface(&s, r, &map(q, 400, 300), Interp::Bicubic).unwrap();
            let mut worst = 0.0f32;
            for p in o.read_region(o.content_bounds()).as_chunks::<4>().0 {
                assert!(p[3] <= col[3] + 1e-5, "{col:?}: alpha {} past the layer's", p[3]);
                if p[3] > 0.0 {
                    worst = p.iter().zip(&col).take(3).fold(worst, |w, (v, c)| w.max((v - c).abs()));
                }
            }
            assert!(worst < 1e-4, "{col:?}: colour drifts by {worst}");
        }
    }
}

/// a tile is skipped only when no source tile lies within a filter's reach, so a source
/// whose transparent tiles are missing draws exactly what it draws with them written.
#[test]
fn perspective_sparse_source_matches_dense() {
    let r = Rect::new(0, 0, 800, 600);
    let blobs = |s: &mut Surface| {
        s.fill_rect(Rect::new(300, 220, 500, 370), &[0.9, 0.3, 0.1, 1.0]);
        s.fill_rect(Rect::new(690, 200, 750, 400), &[0.1, 0.8, 0.4, 1.0]);
        s.fill_rect(Rect::new(780, 590, 800, 600), &[0.2, 0.2, 0.9, 1.0]);
    };
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    let mut sparse = Surface::new(fmt);
    blobs(&mut sparse);
    let mut dense = Surface::new(fmt);
    dense.write_region(r, &vec![0.0f32; 800 * 600 * 4]);
    blobs(&mut dense);
    assert!(dense.tiles().count() > sparse.tiles().count());
    for q in [wedge as fn(f64, f64) -> [[f64; 2]; 4], q6, trapezoid] {
        let h = map(q, 800, 600);
        let (a, b) = (warp_surface(&sparse, r, &h, Interp::Bicubic).unwrap(), warp_surface(&dense, r, &h, Interp::Bicubic).unwrap());
        let u = a.content_bounds().union(&b.content_bounds());
        assert!(a.read_region(u) == b.read_region(u), "sparse and dense sources draw differently");
    }
}

/// #2271, #4863: Distorts at the edge of what a map can do (a corner pinched to
/// 0.02 px, one thrown a million pixels away, a bow tie, quads past the horizon, a 2000 × 3 px
/// sliver) stay finite and flat, in 8 and 16 bit near the layer only, and in 32 bit a clip keeps the pixels of a larger one.
#[test]
fn perspective_extreme_maps_stay_flat_and_clip_consistently() {
    let r = Rect::new(0, 0, 200, 150);
    let col = [0.3f32, 0.6, 0.9, 1.0];
    let quads: [[[f64; 2]; 4]; 6] = [
        [[0.0, 0.0], [200.0, 0.0], [100.01, 150.0], [99.99, 150.0]],
        [[0.0, 0.0], [200.0, 0.0], [1e6, 1e6], [0.0, 150.0]],
        [[0.0, 0.0], [200.0, 0.0], [0.0, 150.0], [200.0, 150.0]],
        [[0.0, 0.0], [600.0, 0.0], [120.0, 120.0], [0.0, 600.0]],
        [[0.0, 0.0], [600.0, 0.0], [310.0, 310.0], [0.0, 600.0]],
        [[0.0, 0.0], [2000.0, 0.0], [2000.0, 3.0], [0.0, 1.0]],
    ];
    let source = |sample| {
        let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, sample, true));
        s.fill_rect(r, &col);
        s
    };
    let (s, integers) = (source(SampleType::F32), [SampleType::U8, SampleType::U16].map(source));
    for q in quads {
        let h = Homography::rect_to_quad([0.0, 0.0, 200.0, 150.0], q).unwrap();
        let big = Rect::new(-60, -50, 2100, 620);
        let whole = warp_surface_clipped(&s, r, &h, Interp::Bicubic, big).unwrap();
        assert!(!whole.content_bounds().is_empty(), "{q:?}: nothing drawn");
        assert_flat(&whole, &col, &format!("{q:?}"));
        // Far out, where the quad with the corner a million pixels away reaches.
        let far = warp_surface_clipped(&s, r, &h, Interp::Bicubic, Rect::new(1900, 1800, 2100, 2000)).unwrap();
        assert!(q[2][0] < 1e6 || !far.content_bounds().is_empty(), "{q:?}: nothing drawn far out");
        assert_flat(&far, &col, &format!("far {q:?}"));
        for source in &integers {
            let o = warp_surface_clipped(source, r, &h, Interp::Bicubic, Rect::new(-50, -40, 230, 260)).unwrap();
            assert!(!o.content_bounds().is_empty(), "{:?} {q:?}: nothing drawn", source.format().sample);
            assert_flat(&o, &col, &format!("{:?} {q:?}", source.format().sample));
        }
        for clip in [Rect::new(-50, -40, 230, 260), Rect::new(90, 60, 130, 160), Rect::new(1500, -3, 2050, 9)] {
            let part = warp_surface_clipped(&s, r, &h, Interp::Bicubic, clip).unwrap();
            assert!(whole.read_region(clip) == part.read_region(clip), "{q:?} {clip:?}");
        }
    }
}

/// a reduced thin strip whose center falls just past `src_rect` but whose pixel footprint
/// still overlaps it must stay visible rather than being culled by a fixed 1 px margin.
#[test]
fn perspective_reduced_thin_strip_keeps_overlapping_pixels() {
    let r = Rect::new(0, 0, 3, 64);
    let col = [0.2f32, 0.6, 0.8, 1.0];
    let mut src = Surface::new(PixelFormat::RGBA8);
    src.fill_rect(r, &col);
    let h = Homography([0.125, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.00001, 1.0]);
    let out = warp_surface(&src, r, &h, Interp::Bicubic).unwrap();
    let px = out.pixel(0, 20);
    assert!(px[3] > 0.2, "column 0 strip pixel dropped: {px:?}");
    assert_flat(&out, &col, "reduced 3x64 perspective strip");
}

/// a Bicubic warp by a degenerate map, or one that shrinks a single axis far below the
/// 1/64 the prefilter stops at, returns finite pixels instead of panicking (32-bit, where a NaN
/// would show).
#[test]
fn bicubic_warp_survives_degenerate_and_extreme_maps() {
    let mut s = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, true));
    s.fill_rect(Rect::new(0, 0, 40, 30), &[0.3, 0.6, 0.9, 1.0]);
    let maps = [
        Homography([0.0; 9]),
        Homography([f64::NAN; 9]),
        Homography([1e-300, 0.0, 0.0, 0.0, 1e-300, 0.0, 0.0, 0.0, 1.0]),
        Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0]),
        Homography([1.0, 0.0, 0.0, 0.0, 1e-9, 0.0, 0.0, 0.0, 1.0]),
        Homography([1e-9, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        Homography([1.0, 0.0, 0.0, 0.0, 0.001, 0.0, 0.0, 0.0, 1.0]),
        Homography([0.001, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]),
        Homography([1.0, 3.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 1.0]),
        Homography([-0.25, 0.0, 0.0, 0.0, -0.5, 0.0, 0.0, 0.0, 1.0]),
        Homography([0.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.05, 0.0, 1.0]),
        Homography([0.5, 0.0, 0.0, 0.0, 0.5, 0.0, -0.05, -0.05, 1.0]),
        // A strong perspective, the reporter's wedge, and wedges squeezed far below the 1/64
        // the per-pixel filter stops at.
        Homography::rect_to_quad([0.0, 0.0, 40.0, 30.0], [[0.0, 0.0], [12.0, 10.5], [12.0, 19.5], [0.0, 30.0]]).unwrap(),
        Homography::rect_to_quad([0.0, 0.0, 40.0, 30.0], wedge(40.0, 30.0)).unwrap(),
        Homography::rect_to_quad([0.0, 0.0, 40.0, 30.0], [[0.0, 0.0], [0.4, 10.0], [0.4, 10.3], [0.0, 30.0]]).unwrap(),
        Homography::rect_to_quad([0.0, 0.0, 40.0, 30.0], [[0.0, 0.0], [5000.0, 2000.0], [5000.0, 2000.01], [0.0, 30.0]]).unwrap(),
    ];
    for h in maps {
        for clip in [None, Some(Rect::new(-50, -50, 50, 50))] {
            let o = match clip {
                None => warp_surface(&s, s.content_bounds(), &h, Interp::Bicubic),
                Some(c) => warp_surface_clipped(&s, s.content_bounds(), &h, Interp::Bicubic, c),
            };
            let o = o.unwrap_or_else(|e| panic!("{h:?} {clip:?}: {e}"));
            assert!(o.read_region(o.content_bounds()).iter().all(|v| v.is_finite()), "{h:?}");
        }
    }
}

/// Next to the horizon a pixel's extent, estimated at its centre, reaches the source though the
/// pixel doesn't. Whether it is drawn must not depend on the tile it is drawn in.
#[test]
fn every_pixel_near_the_horizon_is_the_same_in_a_clip_of_its_own() {
    let r = Rect::new(0, 0, 1400, 64);
    let mut s = Surface::new(PixelFormat::RGBA8);
    s.fill_rect(r, &[0.2, 0.6, 0.8, 1.0]);
    let h = Homography([0.01, 0.05, 0.0, 0.0, 1.0, 0.0, 0.001, 0.0, 1.0]);
    let full = warp_surface(&s, r, &h, Interp::Bicubic).unwrap();
    assert!(!full.content_bounds().is_empty());
    // The pixels that came out different were in rows 1 and 2.
    for y in (0..8).chain((8..64).step_by(8)) {
        for x in 0..10 {
            let one = warp_surface_clipped(&s, r, &h, Interp::Bicubic, Rect::new(x, y, x + 1, y + 1)).unwrap();
            assert_eq!(one.pixel(x, y), full.pixel(x, y), "({x}, {y})");
        }
    }
}
