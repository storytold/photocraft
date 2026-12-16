//! Clarity and Dehaze (#22746): the one adjustment whose result at a pixel reads its neighbours.
//!
//! Dehaze runs first. Positive Dehaze estimates how much haze covers each pixel from the darkest
//! channel around it (a haze-free scene has some dark channel nearby; haze lifts it towards the
//! white veil), smooths that estimate and divides the veil back out. Negative Dehaze lays a
//! uniform white veil over the image. Clarity then adds the difference between each pixel's luma
//! and its blurred surroundings back in (positive) or takes it out (negative), weighted towards
//! the midtones so that black and white stay put.
//!
//! The neighbourhoods are bounded ([`reach`]), and every blur sums whole numbers, so a pixel's
//! result is the same whichever buffer it is computed in, as long as the buffer holds every pixel
//! within [`reach`] of it (or ends where the canvas ends). The compositor renders that margin
//! around each tile (`render::render_tile`), which keeps tiles and bands seamless.

use photocraft_color::SampleType;

use crate::Buffer;

/// Clarity's blur: two box passes of this radius (a tent of twice the radius).
const CLARITY_RADIUS: i32 = 24;
/// Dehaze's dark channel: the minimum over a square of this radius.
const DARK_RADIUS: i32 = 7;
/// Dehaze's haze estimate is smoothed by two box passes of this radius.
const HAZE_RADIUS: i32 = 16;
/// The share of the estimated haze Dehaze +100 removes.
const HAZE_STRENGTH: f32 = 0.6;
/// The least transmission Dehaze divides by, so bright hazy areas don't blow up.
const MIN_TRANSMISSION: f32 = 0.2;
/// How much white veil Dehaze -100 lays over the image.
const VEIL_STRENGTH: f32 = 0.5;
/// Blur sums are whole numbers of 2^-24 steps: exact, so the order of the sum doesn't matter.
const FIXED: f64 = 16_777_216.0;
/// Values are clamped to this before the fixed-point sums: two passes of 49² window sums of
/// 1e4 · 2^24 stay below 1e18, inside `i64`.
const FIXED_LIMIT: f64 = 1.0e4;

/// A slider value (−100..=100) as a fraction; anything not finite is 0.
fn amount(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 } else { 0.0 }
}

/// How far (in pixels) the result at a pixel reaches for its input with these settings: 0 when
/// the settings change each pixel on its own (or not at all).
pub fn reach(clarity: f32, dehaze: f32) -> i32 {
    let haze = if amount(dehaze) > 0.0 { DARK_RADIUS + 2 * HAZE_RADIUS } else { 0 };
    let detail = if amount(clarity) != 0.0 { 2 * CLARITY_RADIUS } else { 0 };
    haze + detail
}

/// Applies Clarity and Dehaze to `buf` (straight-alpha colour; alpha is kept). In a 32-bit
/// document (`depth` F32) nothing is clipped at 1.
pub fn apply(buf: &mut Buffer, clarity: f32, dehaze: f32, depth: Option<SampleType>) {
    let (clarity, dehaze) = (amount(clarity), amount(dehaze));
    if clarity == 0.0 && dehaze == 0.0 {
        return;
    }
    let (w, h) = (buf.rect.width() as usize, buf.rect.height() as usize);
    if w == 0 || h == 0 || buf.px.len() != w * h {
        return;
    }
    let hdr = depth == Some(SampleType::F32);
    if dehaze > 0.0 {
        remove_haze(&mut buf.px, w, h, dehaze, hdr);
    } else if dehaze < 0.0 {
        add_veil(&mut buf.px, -dehaze, hdr);
    }
    if clarity != 0.0 {
        local_contrast(&mut buf.px, w, h, clarity, hdr);
    }
}

/// 32-bit values may run past 1 (highlights) but not below 0: a dark pixel next to a bright
/// highlight would otherwise get a negative colour.
fn clip(v: f32, hdr: bool) -> f32 {
    if hdr { v.max(0.0) } else { v.clamp(0.0, 1.0) }
}

fn coverage(p: &[f32; 4]) -> f32 {
    if p[3].is_finite() { p[3].clamp(0.0, 1.0) } else { 0.0 }
}

fn luma(p: &[f32; 4]) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}

fn fixed(v: f32) -> i64 {
    // `as` maps NaN to 0.
    (f64::from(v).clamp(-FIXED_LIMIT, FIXED_LIMIT) * FIXED).round() as i64
}

/// Sum over the `(2r + 1)`-wide window of each row, the row's ends repeated past its edges.
fn box_rows(src: &[i64], w: usize, r: i32) -> Vec<i64> {
    let mut out = vec![0i64; src.len()];
    let r = r as isize;
    let last = w as isize - 1;
    for (row, dst) in src.chunks_exact(w).zip(out.chunks_exact_mut(w)) {
        let at = move |i: isize| row[i.clamp(0, last) as usize];
        let mut sum: i64 = (-r..=r).map(at).sum();
        for (x, slot) in dst.iter_mut().enumerate() {
            *slot = sum;
            let x = x as isize;
            sum += at(x + r + 1) - at(x - r);
        }
    }
    out
}

/// Row `y` of the `w`-wide image `src` of `h` rows, the top and bottom rows repeated past the edges.
fn clamped_row(src: &[i64], w: usize, h: usize, y: isize) -> &[i64] {
    let start = y.clamp(0, h as isize - 1) as usize * w;
    &src[start..start + w]
}

/// Sum over the `(2r + 1)`-tall window of each column, the top and bottom rows repeated.
fn box_cols(src: &[i64], w: usize, h: usize, r: i32) -> Vec<i64> {
    let mut out = vec![0i64; src.len()];
    let r = r as isize;
    let mut sum = vec![0i64; w];
    for y in -r..=r {
        for (s, v) in sum.iter_mut().zip(clamped_row(src, w, h, y)) {
            *s += v;
        }
    }
    for (y, dst) in out.chunks_exact_mut(w).enumerate() {
        dst.copy_from_slice(&sum);
        let y = y as isize;
        for ((s, add), sub) in sum.iter_mut().zip(clamped_row(src, w, h, y + r + 1)).zip(clamped_row(src, w, h, y - r)) {
            *s += add - sub;
        }
    }
    out
}

/// Two passes of a `(2r + 1)`² box sum (a tent of radius `2r`), exact in whole numbers.
fn tent(src: &[i64], w: usize, h: usize, r: i32) -> Vec<i64> {
    let once = box_cols(&box_rows(src, w, r), w, h, r);
    box_cols(&box_rows(&once, w, r), w, h, r)
}

/// The coverage-weighted tent mean of `values` (each pixel weighted by its alpha); `fallback`
/// where nothing nearby is covered.
fn weighted_mean(px: &[[f32; 4]], values: &[f32], w: usize, h: usize, r: i32) -> Vec<f32> {
    let weights: Vec<i64> = px.iter().map(|p| fixed(coverage(p))).collect();
    let weighted: Vec<i64> = px.iter().zip(values).map(|(p, v)| fixed(coverage(p) * v)).collect();
    let (sum, total) = (tent(&weighted, w, h, r), tent(&weights, w, h, r));
    sum.iter().zip(&total).zip(values).map(|((s, t), v)| if *t > 0 { (*s as f64 / *t as f64) as f32 } else { *v }).collect()
}

/// The minimum over the `(2r + 1)`² square around each pixel, edges repeated.
fn min_square(src: &[f32], w: usize, h: usize, r: i32) -> Vec<f32> {
    let r = r as isize;
    let (last_x, last_y) = (w as isize - 1, h as isize - 1);
    let mut rows = vec![0.0f32; src.len()];
    for (row, dst) in src.chunks_exact(w).zip(rows.chunks_exact_mut(w)) {
        for (x, slot) in dst.iter_mut().enumerate() {
            let x = x as isize;
            *slot = (x - r..=x + r).map(|i| row[i.clamp(0, last_x) as usize]).fold(f32::INFINITY, f32::min);
        }
    }
    let mut out = vec![0.0f32; src.len()];
    for (y, dst) in out.chunks_exact_mut(w).enumerate() {
        let y = y as isize;
        for (x, slot) in dst.iter_mut().enumerate() {
            *slot = (y - r..=y + r).map(|j| rows[j.clamp(0, last_y) as usize * w + x]).fold(f32::INFINITY, f32::min);
        }
    }
    out
}

/// Positive Dehaze, `amount` in 0..=1.
fn remove_haze(px: &mut [[f32; 4]], w: usize, h: usize, amount: f32, hdr: bool) {
    // The darkest channel of each covered pixel; uncovered pixels don't take part.
    let darkest: Vec<f32> = px.iter().map(|p| if coverage(p) > 0.0 { p[0].min(p[1]).min(p[2]) } else { f32::INFINITY }).collect();
    let dark: Vec<f32> = min_square(&darkest, w, h, DARK_RADIUS).into_iter().map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }).collect();
    let haze = weighted_mean(px, &dark, w, h, HAZE_RADIUS);
    for (p, haze) in px.iter_mut().zip(haze) {
        if coverage(p) <= 0.0 {
            continue;
        }
        let t = (1.0 - HAZE_STRENGTH * amount * haze.clamp(0.0, 1.0)).max(MIN_TRANSMISSION);
        // The veil is white: what is left once it is divided out, 1 - (1 - c) / t.
        for c in &mut p[..3] {
            *c = clip(1.0 - (1.0 - *c) / t, hdr);
        }
    }
}

/// Negative Dehaze, `amount` in 0..=1: a uniform white veil.
fn add_veil(px: &mut [[f32; 4]], amount: f32, hdr: bool) {
    let k = VEIL_STRENGTH * amount;
    for p in px.iter_mut().filter(|p| coverage(p) > 0.0) {
        for c in &mut p[..3] {
            *c = clip(*c + k * (1.0 - *c), hdr);
        }
    }
}

/// Clarity, `amount` in −1..=1.
fn local_contrast(px: &mut [[f32; 4]], w: usize, h: usize, amount: f32, hdr: bool) {
    let lumas: Vec<f32> = px.iter().map(luma).collect();
    let around = weighted_mean(px, &lumas, w, h, CLARITY_RADIUS);
    for ((p, l), m) in px.iter_mut().zip(lumas).zip(around) {
        if coverage(p) <= 0.0 {
            continue;
        }
        // Full in the midtones, nothing at black and white.
        let lc = l.clamp(0.0, 1.0);
        let midtones = (4.0 * lc * (1.0 - lc)).clamp(0.0, 1.0);
        let delta = amount * (l - m) * midtones;
        // A pixel Clarity leaves alone is still held to the range of the result (a 32-bit value
        // below 0 is lifted to 0), as every pixel it changes is.
        let delta = if delta.is_finite() { delta } else { 0.0 };
        for c in &mut p[..3] {
            *c = clip(*c + delta, hdr);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_geom::Rect;

    /// A dark square on a light ground, `n` pixels a side.
    fn edge(n: i32) -> Buffer {
        let mut b = Buffer::filled(Rect::new(0, 0, n, n), [0.7, 0.7, 0.7, 1.0]);
        for y in n / 4..3 * n / 4 {
            for x in n / 4..3 * n / 4 {
                b.px[(y * n + x) as usize] = [0.3, 0.3, 0.3, 1.0];
            }
        }
        b
    }

    #[test]
    fn a_32_bit_highlight_keeps_its_dark_neighbours_at_or_above_0() {
        let n = 128;
        let mut b = Buffer::filled(Rect::new(0, 0, n, n), [0.02, 0.02, 0.02, 1.0]);
        for y in n / 2 - 4..n / 2 + 4 {
            for x in n / 2 - 4..n / 2 + 4 {
                b.px[(y * n + x) as usize] = [50.0, 50.0, 50.0, 1.0];
            }
        }
        apply(&mut b, 100.0, 100.0, Some(SampleType::F32));
        let least = b.px.iter().flat_map(|p| p[..3].iter().copied()).fold(f32::INFINITY, f32::min);
        assert!(least >= 0.0, "least value {least}");
        assert!(b.px.iter().any(|p| p[0] > 1.0), "highlights stay above 1");
    }

    #[test]
    fn a_32_bit_value_below_0_is_lifted_where_clarity_adds_nothing() {
        // A negative pixel (from an Exposure layer below, say) has no midtones for Clarity to work on.
        let mut b = Buffer::filled(Rect::new(0, 0, 16, 16), [-0.25, -0.25, -0.25, 1.0]);
        apply(&mut b, 60.0, 0.0, Some(SampleType::F32));
        let least = b.px.iter().flat_map(|p| p[..3].iter().copied()).fold(f32::INFINITY, f32::min);
        assert!(least >= 0.0, "least value {least}");
    }

    #[test]
    fn zero_is_identity() {
        let mut b = edge(64);
        let before = b.clone();
        apply(&mut b, 0.0, 0.0, None);
        assert_eq!(b, before);
        assert_eq!(reach(0.0, 0.0), 0);
        assert_eq!(reach(0.0, -50.0), 0, "the veil is per pixel");
        assert!(reach(30.0, 0.0) > 0 && reach(0.0, 30.0) > 0);
    }

    #[test]
    fn clarity_steepens_an_edge_and_negative_flattens_it() {
        let n = 256;
        let inside = ((n / 4 + 2) * n + n / 4 + 2) as usize;
        let outside = ((n / 4 - 3) * n + n / 4 - 3) as usize;
        let before = edge(n);
        let gap = |b: &Buffer| b.px[outside][0] - b.px[inside][0];
        let mut more = edge(n);
        apply(&mut more, 80.0, 0.0, None);
        let mut less = edge(n);
        apply(&mut less, -80.0, 0.0, None);
        assert!(gap(&more) > gap(&before), "{} vs {}", gap(&more), gap(&before));
        assert!(gap(&less) < gap(&before), "{} vs {}", gap(&less), gap(&before));
        // Farther from the edge than the blur reaches, nothing changes.
        assert!((more.px[0][0] - before.px[0][0]).abs() < 1e-5);
    }

    #[test]
    fn dehaze_deepens_a_hazy_image_and_negative_lightens_it() {
        let hazy = |v: f32| Buffer::filled(Rect::new(0, 0, 40, 40), [v, v + 0.1, v + 0.2, 1.0]);
        let before = hazy(0.5);
        let mut clearer = hazy(0.5);
        apply(&mut clearer, 0.0, 70.0, None);
        let mut hazier = hazy(0.5);
        apply(&mut hazier, 0.0, -70.0, None);
        assert!(clearer.px[820][0] < before.px[820][0]);
        assert!(hazier.px[820][0] > before.px[820][0]);
        // Saturation (the spread of the channels) grows with Dehaze and shrinks with haze.
        let spread = |b: &Buffer| b.px[820][2] - b.px[820][0];
        assert!(spread(&clearer) > spread(&before) && spread(&hazier) < spread(&before));
    }

    #[test]
    fn a_pixel_only_sees_its_reach() {
        // The result inside a crop with a margin of `reach` equals the whole image's.
        let (c, d) = (60.0, 40.0);
        let r = reach(c, d);
        let n = 3 * r;
        let mut whole = edge(n);
        apply(&mut whole, c, d, None);
        let crop = Rect::new(r / 2, r / 2, n, n);
        let mut part = Buffer::filled(crop, [0.0; 4]);
        let full = edge(n);
        for y in crop.y0..crop.y1 {
            for x in crop.x0..crop.x1 {
                part.px[((y - crop.y0) * crop.width() as i32 + x - crop.x0) as usize] = full.get(x, y);
            }
        }
        apply(&mut part, c, d, None);
        for y in crop.y0 + r..crop.y1 {
            for x in crop.x0 + r..crop.x1 {
                assert_eq!(part.get(x, y), whole.get(x, y), "({x}, {y})");
            }
        }
    }
}
