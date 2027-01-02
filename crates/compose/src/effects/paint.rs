use super::blur::{blur, dilate, size_one_blur};
use super::distance::{dist_inside, dist_outside, par_units};
use super::{
    BlendMode, Buffer, Contour, Effect, FxPaint, GlobalLight, Glow, GlowSource, GlowTechnique, Gradient, GradientStyle, Map, Placement, PreparedPatterns, Rect,
    Shadow, psblend,
};

pub(super) fn contour_lut(c: &Contour) -> Option<Vec<f32>> {
    match c {
        Contour::Linear => None,
        Contour::Custom { points, corners, .. } => Some(crate::adjust::contour_curve_lut(points, corners)),
    }
}

/// Satin's coverage transfer: the contour read from its far end, `|c(1 − v) − c(1)|`. Measured in
/// Photoshop 27.11: Cone and Cone − Inverted Satins are identical, and a Gaussian Satin runs under
/// the diagonal (0.36 at 0.5) while the same Gaussian on a glow or gloss runs over it (0.65).
/// `None` = identity.
pub fn satin_lut(c: &Contour) -> Option<Vec<f32>> {
    let lut = contour_lut(c)?;
    let end = lut.last().copied().unwrap_or(1.0);
    Some(lut.iter().rev().map(|v| (v - end).abs()).collect())
}

/// Interpolated lookup in a 0..=1 table (as the GPU's `lut()`).
pub(super) fn lut_at(l: &[f32], v: f32) -> f32 {
    let x = v.clamp(0.0, 1.0) * (l.len() - 1) as f32;
    let i = x.floor() as usize;
    let j = (i + 1).min(l.len() - 1);
    l[i] + (l[j] - l[i]) * (x - i as f32)
}

/// A glow's coverage transfer: its contour applied over the Range (Photoshop maps the glow's
/// coverage `v` through `contour(min(v / range, 1))`, so the default 50 % doubles a blurred
/// edge's 0.5 to full strength). `None` = identity.
///
/// An outer Softer glow from the Edge with Spread 0 and the Linear contour follows
/// [`softer_edge_lut`] instead, at every Size and Range (#14958, #15871). Precise, Spread, the
/// Center source and custom contours use `ranged_lut`, rounding Range to 8-bit levels for a supersampled glow.
///
/// Inner glows (`inner`) keep one measured exception (#14929, the mirror image of #14958's first
/// measurement): at the Range-1 % test document (Softer, Size 10, Spread 0, Linear contour, Edge
/// source) the coverage at the tent's last tap (its reach's outermost pixel, 0.0025 at Size 10)
/// paints nothing, and the coverage one pixel inside it (0.0125) paints 0.85, measured as 19 of
/// 128. A linear ramp from that last tap to `range` plus 3/4 of it gives 20; `min(v / range, 1)`
/// there paints solid one pixel wider and leaves 96 at the pixel the reference stops at. Every
/// other inner glow keeps `ranged_lut`: their other Sizes and Ranges are measured against it
/// (`inner_glow_size_one_tests`).
pub fn glow_lut(g: &Glow, inner: bool) -> Option<Vec<f32>> {
    let softer_edge = matches!(g.contour, Contour::Linear) && matches!(g.technique, GlowTechnique::Softer) && g.source == GlowSource::Edge && g.spread == 0.0;
    if softer_edge && !inner {
        return Some(softer_edge_lut(g.size, g.range));
    }
    if softer_edge && g.size == 10.0 && (g.range - 0.01).abs() < 1e-6 {
        // `tent_kernel` stores its weights from -r to r and never an empty list, so its last
        // entry is the tap at the reach's end (for Size 10: 1/400): the straight edge's
        // coverage at the reach's outermost pixel. `end` 0 (unreachable) leaves today's ramp.
        let end = super::blur::tent_kernel(g.size).1.last().copied().unwrap_or(0.0);
        let full = g.range + 0.75 * end;
        return Some((0..GLOW_LUT_LEN).map(|k| ((k as f32 / (GLOW_LUT_LEN - 1) as f32 - end) / full).clamp(0.0, 1.0)).collect());
    }
    // Like the Softer linear ramp, the antialiased contour uses whole 8-bit Range levels.
    let range = if supersample_glow(g, inner) { (g.range * 255.0).round() / 255.0 } else { g.range };
    ranged_lut(&g.contour, range)
}

/// The Linear transfer of an outer Softer Edge glow with Spread 0:
/// `(v - floor) / (levels · (1 - floor))`, clamped to 0..=1. `levels` is the Range rounded to a
/// whole 8-bit level, and `floor` is [`softer_edge_floor`]: the coverage a straight edge gives
/// the reach's outermost pixel at an even Size, which paints nothing. The `1 - floor` keeps full
/// coverage at full strength.
///
/// Measured on the #14958 document (black, Normal 100 %), with the flattened R channel from the
/// layer edge outwards. Size 10 at Range 1 % (3 levels) gives `0 x8, 39`; at Range 2 % (5 levels)
/// `0 x8, 125`; Size 20 at Range 1 % gives `0 x17, 93, 201`; Size 5 at Range 1 % gives `0 x4`. Each
/// is followed by no glow. Size 10 at Range 25, 50 and 100 % keeps the measured profiles. This
/// rule gives every one of those pixels within 1 level. The plain `min(v / range, 1)` reaches one
/// pixel further at small Ranges (`0 x8, 96, 223` at Range 2 %) and leaves 252 for 255 at the
/// end of the Range 100 % profile.
fn softer_edge_lut(size: f32, range: f32) -> Vec<f32> {
    let range = if range.is_finite() { range.clamp(0.01, 1.0) } else { 1.0 };
    let levels = (range * 255.0).round() / 255.0;
    let floor = softer_edge_floor(size);
    let full = levels * (1.0 - floor);
    (0..GLOW_LUT_LEN).map(|k| ((k as f32 / (GLOW_LUT_LEN - 1) as f32 - floor) / full).clamp(0.0, 1.0)).collect()
}

/// The tent's outermost tap (the box's end tap squared) when the box `blur` runs for `size` ends
/// in partial taps, else 0. Even Sizes end in half taps (1/400 at Size 10, 1/1600 at Size 20).
/// Odd Sizes end in whole taps (Size 5's outermost pixel paints in full at Range 1 %), and a
/// Size of one pixel or less has no falloff.
fn softer_edge_floor(size: f32) -> f32 {
    match super::blur::box_end_taps(size) {
        Some((end, next)) if end < 0.999 * next => end * end,
        _ => 0.0,
    }
}

/// The coverage transfer a glow paints through (CPU `glow_map` and the GPU's `MFinish` stage
/// alike): [`glow_lut`], and for an outer glow with a custom contour, capped by the glow's
/// anti-aliased reach (#11361).
///
/// The contour remaps the falloff only within the glow's reach. Run through `glow_lut` alone,
/// a contour that starts above 0 (Photoshop's flat "always 100 %" one, `(0,1)–(1,1)`) also
/// lights every pixel the glow never reaches (coverage 0), out to the edge of the effect's
/// rectangle. Here coverage `v` is also turned into how much of the pixel the reach covers
/// (`glow_reach_edge`, 0 at and beyond the reach, 1 from a pixel inside it), and the transfer is
/// `min(contour(u), max(edge, u))`, with `u = min(v / range, 1)` what a Linear contour paints.
/// The edge is linear in `v` from a floor (0 unless noted below) until it reaches 1
/// (`glow_edge`), so the table's linear interpolation follows it, its first step included (the
/// floor is rounded up and the knee down to a table entry); the coverage where it reaches 1 is per
/// technique:
///
/// - Precise: a fixed coverage, [`PRECISE_FULL_COVERAGE`]. The falloff is linear in distance, so
///   at Spread 0 the band fades over its last `0.24 · (size + 1)` px: about one soft pixel at
///   Size 4, two to three at Size 10, as Photoshop's flat-contour band.
/// - Softer from the Edge with Spread 0 and a flat contour, one that paints the same level above
///   0 at every coverage (#15006): a coverage set by the Size, [`softer_flat_full_coverage`], over the coverage past
///   [`softer_edge_floor`] (the even-width tent's last tap, which paints nothing, as for the
///   Linear contour in [`softer_edge_lut`]). The `u` of `max(edge, u)` is taken past the floor as
///   well; `contour(u)` is still read at the unshifted coverage. A straight edge then fades over
///   its last pixels as the reference application's does at Sizes 2 to 10.
/// - Every other Softer glow: coverage is a tent blur, and the same coverage means a different
///   distance for a straight edge and a single pixel, so no coverage-only model gives the
///   distance. The edge reaches 1 at the coverage one opaque pixel gives one pixel inside its
///   reach along a row (`softer_full_coverage`): every pixel a row or column inside any opaque
///   feature's reach paints at full strength, and the soft step is the reach's outermost pixel
///   (or, near a feature's diagonal corners, where the tent's coverage is lower still).
///
/// So:
///
/// - coverage 0 always paints 0, for any contour (nothing beyond the reach);
/// - a high contour is solid up to the outer pixels of the reach, which step down;
/// - it never paints less than the Linear contour would, so a contour that already follows or
///   stays under the falloff (Linear, or a custom curve with `contour(0) = 0` rising no faster
///   than the reach edge) is unchanged. The reach does not depend on Range: Range stretches the
///   contour over the falloff, the falloff still ends where it ends.
///
/// Inner glows keep `glow_lut` (`inner`): their unreached pixels are the shape's interior, where
/// Photoshop's behaviour with a high contour is unmeasured. `None` = identity.
pub fn glow_paint_lut(g: &Glow, inner: bool) -> Option<Vec<f32>> {
    let lut = glow_lut(g, inner);
    if inner || matches!(g.contour, Contour::Linear) {
        return lut;
    }
    let lut = lut?;
    let range = if g.range.is_finite() { g.range.clamp(0.01, 1.0) } else { 1.0 };
    let (per_coverage, floor) = glow_edge(g, &lut);
    let steps = (GLOW_LUT_LEN - 1) as f32;
    // The GPU samples a 4096-entry table (`compose.wgsl` `lut`), as `ranged_lut` builds.
    Some(
        (0..GLOW_LUT_LEN)
            .map(|k| {
                let v = k as f32 / steps;
                let c = lut_at(&lut, v);
                // The coverage past the floor, counted in whole table steps (all of `v` without one).
                let reached = k.saturating_sub(floor) as f32 / steps;
                let linear = (reached / range).min(1.0);
                c.min(glow_reach_edge(per_coverage, reached).max(linear))
            })
            .collect(),
    )
}

/// The Precise coverage at which a high contour's reach edge paints in full (#15006), whatever
/// the Size: with `v = ½·(1 − (d − solid) / soft)`, Photoshop paints `v / 0.12`. Measured at
/// Range 50 %, Spread 0: Size 4 at 4 px out (a pixel-aligned edge) 213 of 255 and at √18 px (a
/// corner's diagonal) 161; Size 10, #11361's ellipse row `153, 120, 92` (this gives
/// `155, 123, 92`). Other Ranges and Spreads are unmeasured. Tying the knee to the distance
/// instead (`1 / (2·soft)`, the reach's last pixel) left the pixel at Size px out solid.
const PRECISE_FULL_COVERAGE: f32 = 0.12;

/// The Softer coverage, past [`softer_edge_floor`], at which a flat contour's reach edge paints in
/// full (#15006), whatever the Size. Measured on a straight edge with Range 50 %, Spread 0 and the
/// flat contour, read outwards from the shape (#11651, #15001): Size 2 `255` then nothing, Size 4
/// `255, 255, 133` then nothing at 4 px out, Size 6 `255 x3, 177, 59`, Size 10
/// `255 x5, 213, 127, 64, 21`. The tent's coverage past the floor at those pixels over 0.12 gives
/// each within 1 level (Size 4's 133: `(5/64 − 1/64) / 0.12`). Without the floor the even Sizes
/// light their last tap (Size 4 about 33 levels at 4 px out) and lift every soft pixel. Larger
/// Sizes take their own knee ([`softer_flat_full_coverage`]). Other Ranges and Spreads are
/// unmeasured. From Size 1 up to 3 the knee and the floor differ ([`softer_flat_knee`]).
const SOFTER_FULL_COVERAGE: f32 = 0.12;

/// The flat-contour Softer knee past the floor for `size` (#15001): [`SOFTER_FULL_COVERAGE`] up to
/// Size 10, then linear between the knees the reference application's straight-edge rows give at
/// Sizes 20 and 30, held above 30 (unmeasured there, as between the measured Sizes). Measured with
/// Range 50 %, Spread 0 and the flat contour, read outwards from the shape: Size 20 from 19 px out
/// `5, 15, 30, 50, 75, 105, 139, 179, 224, 255` (a knee of 0.128), Size 30 from 29 px out
/// `2, 7, 14, 23, 34, 48, 64, 83, 103, 126, 152, 179, 209, 241, 255` (0.1234). With the fixed 0.12
/// Size 20's soft pixels painted up to about 15 levels high (239 for 224) and Size 30's about 6.
fn softer_flat_full_coverage(size: f32) -> f32 {
    let [(s0, k0), (s1, k1), (s2, k2)] = SOFTER_KNEES;
    if size.is_nan() || size <= s0 {
        SOFTER_FULL_COVERAGE
    } else if size <= s1 {
        k0 + (k1 - k0) * (size - s0) / (s1 - s0)
    } else if size <= s2 {
        k1 + (k2 - k1) * (size - s1) / (s2 - s1)
    } else {
        k2
    }
}

/// The (Size, knee) points of [`softer_flat_full_coverage`], largest last.
const SOFTER_KNEES: [(f32, f32); 3] = [(10.0, SOFTER_FULL_COVERAGE), (20.0, 0.128), (30.0, 0.1234)];

/// [`softer_flat_edge`]'s reach edge: the coverage past the floor at which it paints in full, and
/// the floor. [`SOFTER_FULL_COVERAGE`] past [`softer_edge_floor`], except from Size 1 up to 3. From
/// Size 1 up to 2 the knee is capped by what one opaque pixel gives the pixel next to it past the
/// floor (`softer_full_coverage` at the Size), so that pixel paints 255 as it did before the floor.
/// At Size 2 the reference application paints that pixel at 255 (#11651); at Size 3 (no floor) the
/// plain knee gives it the reference's 157. In between the cap opens to the plain knee and the floor
/// fades out: the full last tap would take all of a single pixel's coverage by Size 2.5. The
/// opening is quadratic, so that pixel dims steadily from 255 to 157.
fn softer_flat_knee(size: f32) -> (f32, f32) {
    let floor = softer_edge_floor(size);
    if (1.0..2.0).contains(&size) {
        // The pixel next to a single opaque pixel keeps painting in full, as the base did.
        return (SOFTER_FULL_COVERAGE.min(softer_full_coverage(size) - floor), floor);
    }
    if !(2.0..3.0).contains(&size) {
        return (softer_flat_full_coverage(size), floor);
    }
    let cap = SOFTER_FULL_COVERAGE.min(softer_full_coverage(2.0) - softer_edge_floor(2.0));
    let t = size - 2.0;
    (cap + (SOFTER_FULL_COVERAGE - cap) * t * t, floor * (1.0 - t))
}

/// Entries in a glow's transfer table: the GPU's `compose.wgsl` `lut` reads 4096, linearly
/// interpolated, as the CPU's [`lut_at`] does.
const GLOW_LUT_LEN: usize = 4096;

/// How much of a pixel of glow coverage `v` the glow's reach covers, 0..=1: 0 at and beyond the
/// reach (coverage 0, whatever `per_coverage` is), else `per_coverage · v` up to 1.
fn glow_reach_edge(per_coverage: f32, v: f32) -> f32 {
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    if v == 0.0 {
        return 0.0;
    }
    let edge = per_coverage * v;
    if edge.is_finite() { edge.clamp(0.0, 1.0) } else { 1.0 }
}

/// The reach edge of an outer glow with a custom contour whose table is `lut` ([`glow_lut`]):
/// the slope of [`glow_reach_edge`], `1 / (the coverage at which the edge reaches 1)`, and the
/// floor, in whole table steps, below which nothing reaches. The knee is rounded down to a whole
/// table step (at least one) and the floor up, so both land on table entries and the table
/// interpolates the edge exactly (rounding the knee down only widens what paints in full; rounding
/// the floor up keeps the coverage at the floor itself at 0).
///
/// - Precise: full at [`PRECISE_FULL_COVERAGE`], no floor.
/// - Softer, measured flat-contour case ([`softer_flat_edge`]): the knee and floor of
///   [`softer_flat_knee`].
/// - Every other Softer glow: full at [`softer_full_coverage`], no floor.
fn glow_edge(g: &Glow, lut: &[f32]) -> (f32, usize) {
    let (full, floor) = match g.technique {
        GlowTechnique::Precise => (PRECISE_FULL_COVERAGE, 0.0),
        GlowTechnique::Softer if softer_flat_edge(g, lut) => softer_flat_knee(g.size),
        GlowTechnique::Softer => (softer_full_coverage(spread_split(g.size, g.spread).1), 0.0),
    };
    let steps = (GLOW_LUT_LEN - 1) as f32;
    // `max` also turns a NaN (never expected) into the one-step minimum.
    let per_coverage = steps / (full * steps).floor().max(1.0);
    let floor = (floor * steps).ceil();
    // A floor is a tent tap, below 1; anything else (never expected) means no floor.
    let floor = if floor.is_finite() && floor > 0.0 && floor < steps { floor as usize } else { 0 };
    (per_coverage, floor)
}

/// Whether an outer glow takes the measured Softer flat-contour edge (#15006): Softer from the
/// Edge with Spread 0, the case [`softer_edge_lut`] covers for the Linear contour, with a flat
/// contour: one that paints the same level above 0 at every coverage (`lut`'s smallest and largest
/// entries equal within a small tolerance), whatever the level (100 %, 50 %, 99 %). Every other
/// contour keeps [`softer_full_coverage`], those that start at 0 (Gaussian, Cone, a straight line)
/// and those that start high but fall or rise steeply (Cone - Inverted, Rolling Slope -
/// Descending), whose bright outer band the measured fade would cut.
fn softer_flat_edge(g: &Glow, lut: &[f32]) -> bool {
    if g.technique != GlowTechnique::Softer || g.source != GlowSource::Edge || g.spread != 0.0 {
        return false;
    }
    let (lo, hi) = lut.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), c| (lo.min(*c), hi.max(*c)));
    lo > 0.0 && hi - lo <= 0.001
}

/// The coverage the Softer blur of width `bw` (the tent `blur` runs, of radius `R` taps) gives
/// one opaque pixel one pixel inside its reach along a row: `t[R − 1]·t[0]`. Every pixel within
/// `R − 1` of an opaque pixel along a row or column has at least this coverage (the kernel is
/// non-negative and `t` falls monotonically from its centre), so a wider feature only adds to
/// it. A straight edge's outermost pixel has `t[R]`, at or above this for whole widths of 3 and
/// up (it is soft only at width 2 and at some fractional widths). 0 when the blur is a single
/// tap (no falloff).
fn softer_full_coverage(bw: f32) -> f32 {
    let (r, t) = super::blur::tent_kernel(bw);
    let at = |i: i32| usize::try_from(i).ok().and_then(|i| t.get(i)).copied().unwrap_or(0.0);
    if r < 1 {
        return 0.0;
    }
    // The kernel is stored from `-R` to `R`: index `R` is its centre, `2R - 1` is tap `R - 1`.
    at(r) * at(2 * r - 1)
}

/// A contour applied over a Range (`contour(min(v / range, 1))`); `None` = identity.
pub fn ranged_lut(contour: &Contour, range: f32) -> Option<Vec<f32>> {
    let base = contour_lut(contour);
    let range = if range.is_finite() { range.clamp(0.01, 1.0) } else { 1.0 };
    if range >= 0.999 {
        return base;
    }
    let n = 4096;
    Some(
        (0..n)
            .map(|k| {
                let v = (k as f32 / (n - 1) as f32 / range).min(1.0);
                base.as_ref().map_or(v, |l| lut_at(l, v))
            })
            .collect(),
    )
}

/// The bevel Contour element's height transfer over `BevelContour::range` (#25685), or `None`
/// without a Contour. Measured on the reference application over every technique and style:
///
/// The Contour runs over one height profile that crosses the layer's edge halfway: an Outer
/// Bevel climbs its lower half, an Inner Bevel its upper half. Range `r` is the share of that
/// profile the Contour covers, counted from the bevel's far end: `0..=r` for an Outer Bevel (level
/// above it) and `1 - r..=1` for an Inner Bevel (below it the curve continues at its first slope).
/// Emboss and Pillow Emboss cover both halves and ignore Range.
///
/// A Smooth height map is that profile already; a chisel's `0..=1` ramp is one half of it, so it is
/// placed on its half here and the result scaled back by 2. An Inner table starts at 0, so nothing
/// outside the shape is raised.
pub fn bevel_contour_lut(b: &photocraft_doc::Bevel) -> Option<Vec<f32>> {
    use photocraft_doc::{BevelStyle, BevelTechnique};
    const N: usize = 4096;
    const STEPS: f32 = (N - 1) as f32;
    const MIN_RANGE: f32 = 1.0 / 255.0;
    const MAX_SLOPE: f32 = 64.0;

    let c = b.contour.as_ref()?;
    let base = contour_lut(&c.contour);
    let range = if c.range.is_finite() { c.range.clamp(MIN_RANGE, 1.0) } else { 1.0 };
    let emboss = matches!(b.style, BevelStyle::Emboss | BevelStyle::PillowEmboss);
    let half = b.technique != BevelTechnique::Smooth;
    if emboss || (range >= 0.999 && (!half || base.is_none())) {
        return Some(base.unwrap_or_else(|| (0..N).map(|k| k as f32 / STEPS).collect()));
    }
    let outer = b.style == BevelStyle::OuterBevel;
    let (y0, slope0) = match base.as_deref() {
        Some([a, b, ..]) => (*a, ((*b - *a) * STEPS).clamp(-MAX_SLOPE, MAX_SLOPE)),
        _ => (0.0, 1.0),
    };
    let eval = |v: f32| -> f32 {
        let w = match (half, outer) {
            (false, _) => v,
            (true, true) => v / 2.0,
            (true, false) => 0.5 + v / 2.0,
        };
        let u = if outer { w / range } else { 1.0 - (1.0 - w) / range };
        let y = if u < 0.0 { y0 + slope0 * u } else { base.as_deref().map_or(u.min(1.0), |l| lut_at(l, u)) };
        if half { 2.0 * y } else { y }
    };
    let start = if outer { 0.0 } else { eval(0.0) };
    Some((0..N).map(|k| eval(k as f32 / STEPS) - start).collect())
}

pub(super) fn apply_lut(m: Map, l: Option<Vec<f32>>) -> Map {
    match l {
        None => m,
        Some(l) => m.map(|v| lut_at(&l, v)),
    }
}

/// Deterministic per-pixel value in 0..=1, hashed from document coordinates
/// (the same hash as the GPU's `dissolve_noise`), so the speckle is stable
/// across renders, frames and tiles.
pub fn hash_noise(x: i64, y: i64) -> f32 {
    let mut h = (x as i32 as u32).wrapping_mul(0x8da6_b343) ^ (y as i32 as u32).wrapping_mul(0xd816_3841) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h & 0xffff) as f32 / 65536.0
}

/// Effect noise (Photoshop's Noise slider): monochrome speckle in the coverage,
/// applied after the contour. `amount` is 0..=1; 0 leaves the map untouched. In a falloff a
/// pixel drops out entirely with probability `min(1, amount x (1 - v) x (0.22 + 0.024 / v))`
/// and otherwise its coverage deepens by up to `1 + 2 x amount` (measured on the Inner Shadow
/// and Outer Glow falloff bands, #14936 and #14952: the reference application scatters far
/// stronger than the multiplicative jitter, which never removed a band pixel at Noise 50).
/// The dropout probability grows as coverage falls, so the speckle fades out with the effect
/// instead of lighting up the blur's near-zero tail out to the edge of its rectangular reach
/// (#7833); pixels with no coverage are never touched. Solid coverage (>= 0.95, e.g. a big
/// drop shadow's interior) keeps today's multiplicative jitter: the issues measure falloff
/// bands only, and jittering the interior is a behaviour they do not ask to change.
pub(super) fn noise(m: &mut Map, amount: f32, x0: i32, y0: i32) {
    scatter(m, amount, x0, y0, |v, n| v * (1.0 + 2.0 * amount * n));
}

/// The `noise` law with `keep(v, n)` as the coverage of a falloff pixel `v` that survives the
/// dropout at hash `n`.
fn scatter(m: &mut Map, amount: f32, x0: i32, y0: i32, keep: impl Fn(f32, f32) -> f32) {
    if !amount.is_finite() || amount <= 0.0 {
        return;
    }
    for y in 0..m.h {
        for x in 0..m.w {
            let v = &mut m.v[y * m.w + x];
            if *v <= 0.0 {
                continue;
            }
            let n = hash_noise(i64::from(x0 + x as i32), i64::from(y0 + y as i32));
            if *v >= 0.95 {
                *v = (*v * (1.0 + (n - 0.5) * 2.0 * amount)).clamp(0.0, 1.0);
                continue;
            }
            let kill = (amount * (1.0 - *v) * (0.22 + 0.024 / *v)).min(1.0);
            if n < kill {
                *v = 0.0;
            } else {
                *v = keep(*v, n).clamp(0.0, 1.0);
            }
        }
    }
}

fn apply_contour(m: Map, c: &Contour) -> Map {
    match contour_lut(c) {
        None => m,
        Some(l) => m.map(|v| lut_at(&l, v)),
    }
}

pub(super) fn rgb(c: &photocraft_color::Color) -> [f32; 3] {
    c.to_rgb()
}

/// Offset of an effect lit from `angle` at `distance` (shadow falls away from
/// the light), rounded to whole pixels as Photoshop does.
pub(super) fn offset(angle: f32, distance: f32) -> (f32, f32) {
    let a = angle.to_radians();
    ((-a.cos() * distance).round(), (a.sin() * distance).round())
}

/// Whether an effect's contour supports subpixel sampling: only for the contour the
/// reference application was measured with. #14934 (Inner Shadow) and #14951 (Outer Glow) both
/// measure Size 10 with the Gaussian contour and leave Anti-aliased with any other contour
/// unmeasured, so every other contour keeps today's map bit-for-bit. The built-in Gaussian preset
/// carries that name from the Contour picker and from a PSD import; an edited curve becomes
/// "Custom" and keeps today's map. Public because the GPU map program asks for the same rule, so
/// both compositors take the offset or neither does.
pub fn anti_aliased_contour(c: &Contour) -> bool {
    matches!(c, Contour::Custom { name, .. } if name.eq_ignore_ascii_case("Gaussian"))
}

/// Whether Choke / Spread `spread` of a `size` px soft effect leaves the map both issues measured:
/// one the two compositors build alike, and one whose edge is soft at all. `spread_split` splits
/// the Size into a dilation radius and a blur width, and both neighbours of the measured split are
/// degeneracies of that split rather than a guess about an unmeasured picture:
/// - a radius above 0 makes the CPU recompute its chamfer distance on the offset map
///   (`blur::dilate`), while the GPU dilates with a distance field of the unshifted shape shifted
///   by whole pixels only (`fx::builders::spread_blur`), so the two compositors part by exactly
///   the fraction of a pixel the offset adds. Keep those on today's map.
/// - a blur width of 1 or less is the identity (`blur::tent` returns at once, because
///   `tent_kernel(1).0 == 0`), and with the radius at 0 nothing else softens the edge either: at
///   Size 1, or at Size 2 with half Choke / Spread, the source offset would be the whole map -
///   coverage on the bottom and right inner edges of an Inner Shadow and one glowing line outside
///   the top and left of an Outer Glow, which no measurement shows.
///
/// Radius 0 with a wider blur is the map both issues measured, whatever the Size: the rule is in
/// the inputs, not in the measured documents' Size 10.
fn anti_aliased_geometry(size: f32, spread: f32) -> bool {
    let (r, bw) = spread_split(size, spread);
    r <= 0.0 && bw > 1.0
}

/// Shadows shift their source by a third of a pixel towards the top left. Outer Glow
/// samples the same footprint at the contour step instead (see `supersample_glow`).
pub fn aa_shift(on: bool, c: &Contour, size: f32, spread: f32) -> f32 {
    if on && anti_aliased_contour(c) && anti_aliased_geometry(size, spread) { -1.0 / 3.0 } else { 0.0 }
}

/// The sub-pixel offset an Anti-aliased Satin builds both of its shifted copies from (#14984):
/// the same third of a pixel towards the top-left as `aa_shift`, which moves the whole satin
/// pattern while keeping its Distance. The reference application was measured with the Gaussian
/// and the Ring contour (both bands move up: the top band lighter at its inner end, the bottom band
/// darker) and with Linear (no change at all, which `satin_lut`'s identity makes a non-event
/// anyway, so it keeps today's map bit-for-bit); every other contour, and a Size whose blur is the
/// identity (`anti_aliased_geometry` with no spread: Size 0, and Size 1, which has its own measured
/// kernel, #14983), keeps today's map. Public because the GPU satin builder asks the same rule.
pub fn satin_aa_shift(on: bool, c: &Contour, size: f32) -> f32 {
    let measured = matches!(c, Contour::Custom { name, .. } if name.eq_ignore_ascii_case("Gaussian") || name.eq_ignore_ascii_case("Ring"));
    if on && measured && anti_aliased_geometry(size, 0.0) { -1.0 / 3.0 } else { 0.0 }
}

/// The lengths a 100 % gradient at `angle` spans in a `w` × `h` frame: the chord (Linear and
/// Reflected) and the ellipse-norm length (Radial, Angle, Diamond; its half is the radius).
pub fn gradient_units(angle: f32, w: f32, h: f32) -> (f32, f32) {
    let (s, c) = angle.to_radians().sin_cos();
    // Gradient length: the bounds' extent along the angle as an ellipse
    // norm (a unit gradient scaled to the bounds); fitted on psd-tools
    // gradient-styles.psd (cached Photoshop renderings of every style).
    let len = ((c * w).powi(2) + (s * h).powi(2)).sqrt().max(1.0);
    // Linear / Reflected span the chord of the bounds through their centre along the angle:
    // min(w / |cos|, h / |sin|). A 45° gradient on a 29 px square runs 41 px (psd-tools
    // shape-fx2), an 87° one on a 600 × 60 text line 60 px (layer_effects); axis-aligned angles
    // span the width / height.
    let chord = (w / c.abs().max(1e-6)).min(h / s.abs().max(1e-6)).max(1.0);
    (chord, len)
}

/// Gradient parameter `t` in `0..=1` for pixel centre `(x, y)` inside `bounds`.
#[allow(clippy::too_many_arguments)]
pub fn gradient_t(style: GradientStyle, angle: f32, scale: f32, reverse: bool, offset: (f32, f32), bounds: Rect, x: f32, y: f32) -> f32 {
    GradientMapping::new(style, angle, scale, reverse, offset, bounds, false).t(x, y)
}

/// [`gradient_t`] for a Gradient Overlay (#14907): Radial, Angle and Diamond sample the pixel's
/// top-left corner, as Linear and Reflected already do, so their centre falls on one pixel
/// (the reference application's (200, 150) on a 200 × 150 layer at (100, 75)) instead of between
/// four; a Diamond's radius is one pixel short of half its length (its row and column then
/// match the measured ones exactly). Linear and Reflected are [`gradient_t`] bit for bit. Gradient
/// fills, gradient strokes, shape gradients and overlays on `bounds` with an odd width or height
/// ([`crate::fill_layout::overlay_centres_on_corner`]) were not measured and keep [`gradient_t`].
#[allow(clippy::too_many_arguments)]
pub fn overlay_gradient_t(style: GradientStyle, angle: f32, scale: f32, reverse: bool, offset: (f32, f32), bounds: Rect, x: f32, y: f32) -> f32 {
    GradientMapping::new(style, angle, scale, reverse, offset, bounds, crate::fill_layout::overlay_centres_on_corner(bounds)).t(x, y)
}

/// Geometry used to sample a gradient. Stops and coverage are independent of this mapping.
pub struct GradientMapping {
    style: GradientStyle,
    reverse: bool,
    angle: f32,
    cx: f32,
    cy: f32,
    s: f32,
    c: f32,
    chord: f32,
    len: f32,
    /// Sampled the Gradient Overlay way ([`overlay_gradient_t`]).
    overlay: bool,
}

impl GradientMapping {
    fn new(style: GradientStyle, angle: f32, scale: f32, reverse: bool, offset: (f32, f32), bounds: Rect, overlay: bool) -> Self {
        let w = bounds.width().max(1) as f32;
        let h = bounds.height().max(1) as f32;
        let cx = bounds.x0 as f32 + w / 2.0 + offset.0 * w;
        let cy = bounds.y0 as f32 + h / 2.0 + offset.1 * h;
        let (s, c) = angle.to_radians().sin_cos();
        let (chord, len) = gradient_units(angle, w, h);
        let (chord, len) = (chord * scale.max(1e-3), len * scale.max(1e-3));
        Self { style, reverse, angle, cx, cy, s, c, chord, len, overlay }
    }

    /// Prepare the same snapped mapping used to paint a layer effect in its supplied frame.
    pub fn for_effect(gradient: &Gradient, frame: Rect) -> Self {
        let (angle, scale, offset) = crate::fill_layout::gradient_layout(gradient.style, gradient.angle, gradient.scale, gradient.offset, frame);
        Self::new(gradient.style, angle, scale, gradient.reverse, offset, frame, false)
    }

    /// The mapping a Gradient Overlay paints with in its box `frame` ([`paint_gradient_overlay`]):
    /// laid out ([`crate::fill_layout::overlay_gradient_layout`]) and sampled ([`overlay_gradient_t`])
    /// the overlay way on an even-sized frame (#14907), else as [`Self::for_effect`].
    pub fn for_overlay(gradient: &Gradient, frame: Rect) -> Self {
        let (angle, scale, offset) = crate::fill_layout::overlay_gradient_layout(gradient.style, gradient.angle, gradient.scale, gradient.offset, frame);
        Self::new(gradient.style, angle, scale, gradient.reverse, offset, frame, crate::fill_layout::overlay_centres_on_corner(frame))
    }

    /// Compare only inputs used by the current style. For Linear and Reflected, a centre
    /// coordinate drops out only when its coefficient is exactly zero.
    pub fn same_mapping(&self, other: &Self) -> bool {
        self.style == other.style
            && self.reverse == other.reverse
            && self.overlay == other.overlay
            && match self.style {
                GradientStyle::Linear | GradientStyle::ShapeBurst | GradientStyle::Reflected => {
                    self.c == other.c
                        && self.s == other.s
                        && self.chord == other.chord
                        && (self.c == 0.0 || self.cx == other.cx)
                        && (self.s == 0.0 || self.cy == other.cy)
                }
                GradientStyle::Radial => self.cx == other.cx && self.cy == other.cy && self.len == other.len,
                GradientStyle::Diamond => self.cx == other.cx && self.cy == other.cy && self.c == other.c && self.s == other.s && self.len == other.len,
                GradientStyle::Angle => self.cx == other.cx && self.cy == other.cy && self.angle == other.angle,
            }
    }

    fn t(&self, x: f32, y: f32) -> f32 {
        let (mut dx, mut dy) = (x - self.cx, y - self.cy);
        // An overlay's Radial, Angle and Diamond sample the pixel's top-left corner (overlay_gradient_t).
        if self.overlay && matches!(self.style, GradientStyle::Radial | GradientStyle::Angle | GradientStyle::Diamond) {
            (dx, dy) = (dx - 0.5, dy - 0.5);
        }
        // Distance along the gradient direction (y axis points down).
        let along = dx * self.c - dy * self.s;
        let across = dx * self.s + dy * self.c;
        // Linear / Reflected sample the pixel's top-left corner, half a pixel before its centre
        // (with the whole-pixel end points of `fill_layout`: layer_effects' overlay 5.8 → 1.8/255,
        // shape-fx2 2.8 → 1.1/255, gradient-fill.psd 1.9 → 0.5/255).
        let corner = 0.5 * (self.c - self.s);
        let t = match self.style {
            // Shape Burst follows a stroke's outline ([`shape_burst_t`]); anywhere else it reads as Linear.
            GradientStyle::Linear | GradientStyle::ShapeBurst => (along - corner) / self.chord + 0.5,
            GradientStyle::Reflected => ((along - corner) / (self.chord / 2.0)).abs(),
            GradientStyle::Radial => (dx * dx + dy * dy).sqrt() / (self.len / 2.0),
            GradientStyle::Diamond => (along.abs() + across.abs()) / if self.overlay { (self.len / 2.0 - 1.0).max(0.5) } else { self.len / 2.0 },
            // A fill's point on the start ray takes the start colour, as the painted gradient's does (#13061); the
            // angle's rounding would otherwise put some of them at the far end of the sweep. Overlays weren't measured.
            GradientStyle::Angle if !self.overlay && along >= 0.0 && across.abs() <= 1e-5 * (dx.abs() + dy.abs()) => 0.0,
            // Clockwise sweep starting at the gradient angle.
            GradientStyle::Angle => ((self.angle.to_radians() - (-dy).atan2(dx)) / std::f32::consts::TAU).rem_euclid(1.0),
        };
        let t = t.clamp(0.0, 1.0);
        if self.reverse { 1.0 - t } else { t }
    }
}

/// Shape Burst's gradient position against the distance `e` from a stroke's outer border, as
/// (`e` / stroke width, `t` in 1/255): measured with a black-to-white 20 px stroke on a
/// 150 px-tall layer, in the flattened image over the 128 grey Background (#14999). Outside and
/// Inside strokes share the first table (tops 0 6 27 53 79 106 136 168 200 230 outside, 0 6 26 51
/// 78 105 134 167 199 229 inside, at 2 px steps); the gradient is slower than a straight ramp
/// near the outer border and a little faster after the middle.
const BURST_RUN: [(f32, f32); 20] = [
    (0.5, 0.0),
    (1.5, 2.0),
    (2.5, 6.0),
    (3.5, 16.0),
    (4.5, 27.0),
    (5.5, 39.0),
    (6.5, 53.0),
    (7.5, 66.0),
    (8.5, 79.0),
    (9.5, 93.0),
    (10.5, 106.0),
    (11.5, 121.0),
    (12.5, 136.0),
    (13.5, 152.0),
    (14.5, 168.0),
    (15.5, 184.0),
    (16.5, 200.0),
    (17.5, 215.0),
    (18.5, 230.0),
    (19.5, 243.0),
];

/// The Center position's half: each side runs from its own outer border (the stroke's outer
/// border outside the layer, the inner border inside it) to the layer edge, and ends near a third
/// of the gradient there (86 at 9.5 px of a 20 px stroke, both sides).
const BURST_CENTER: [(f32, f32); 10] =
    [(0.5, 0.0), (1.5, 1.0), (2.5, 5.0), (3.5, 14.0), (4.5, 24.0), (5.5, 36.0), (6.5, 48.0), (7.5, 60.0), (8.5, 74.0), (9.5, 86.0)];

/// Gradient position `t` (`0..=1`) of a Shape Burst stroke `e` px from its outer border (for a
/// Center stroke, from the nearer of its two borders), in a stroke `width` px wide. The measured
/// 20 px profile scales with the width; other widths are not measured. A border pixel reads 0.
pub fn shape_burst_t(e: f32, width: f32, center: bool) -> f32 {
    let (table, unit): (&[(f32, f32)], f32) = if center { (&BURST_CENTER, 20.0) } else { (&BURST_RUN, 20.0) };
    let at = (e / width.max(1e-3) * unit).clamp(0.0, f32::MAX);
    let t = match table.iter().position(|&(x, _)| x >= at) {
        Some(0) => table[0].1,
        Some(i) => {
            let ((x0, y0), (x1, y1)) = (table[i - 1], table[i]);
            y0 + (y1 - y0) * (at - x0) / (x1 - x0)
        }
        // Past the last measured pixel: carry on at the last slope.
        None => {
            let ((x0, y0), (x1, y1)) = (table[table.len() - 2], table[table.len() - 1]);
            y1 + (y1 - y0) * (at - x1) / (x1 - x0)
        }
    };
    (t / 255.0).clamp(0.0, 1.0)
}

/// Paints gradient `g` through coverage `m`, sampling the position only at covered pixels. `dither` adds
/// the same noise as [`paint_gradient`]'s (a Shape Burst stroke's Dither, #16766).
pub(super) fn paint_burst(
    dst: &mut Buffer,
    m: &Map,
    g: &Gradient,
    position: impl Fn(usize) -> f32,
    dither: Option<Option<f32>>,
    blend: BlendMode,
    opacity: f32,
) {
    let prepared = PreparedGradient::new(g);
    let big = dst.rect;
    let w = big.width().max(1) as usize;
    paint(
        dst,
        m,
        |i| {
            let t = position(i);
            let mut c = prepared.sample(if g.reverse { 1.0 - t } else { t });
            if let Some(quantum) = dither {
                crate::gradient_fill::dither_to(&mut c, big.x0 + (i % w) as i32, big.y0 + (i / w) as i32, quantum);
            }
            c
        },
        blend,
        opacity,
    );
}

/// Samples colour and opacity stops at `t`.
pub fn sample_gradient(g: &Gradient, t: f32) -> [f32; 4] {
    PreparedGradient::new(g).sample(t)
}

// Prepared only for one paint call: CMYK conversions must use that call's active profile.
struct PreparedGradient {
    color: Vec<(f32, [f32; 3])>,
    opacity: Vec<(f32, [f32; 3])>,
}

impl PreparedGradient {
    fn new(g: &Gradient) -> Self {
        let mut color: Vec<_> = g.stops.iter().map(|(p, c)| (*p, rgb(c))).collect();
        color.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut opacity: Vec<_> = g.opacity_stops.iter().map(|(p, a)| (*p, [*a; 3])).collect();
        opacity.sort_by(|a, b| a.0.total_cmp(&b.0));
        crate::gradient_fill::prepare_origin(&mut color);
        Self { color, opacity }
    }

    fn sample(&self, t: f32) -> [f32; 4] {
        let color = sample_stops(&self.color, t);
        [color[0], color[1], color[2], self.alpha(t)]
    }

    fn alpha(&self, t: f32) -> f32 {
        if self.opacity.is_empty() { 1.0 } else { sample_stops(&self.opacity, t)[0] }
    }
}

fn sample_stops(stops: &[(f32, [f32; 3])], t: f32) -> [f32; 3] {
    match stops {
        [] => [t; 3],
        [s] => s.1,
        _ => {
            if t <= stops[0].0 {
                return stops[0].1;
            }
            // Sorted in `new`: bisect rather than scan the stops for every covered pixel.
            let j = stops.partition_point(|s| s.0 < t);
            // j == 0 for a NaN position: the last stop, as a scan gave.
            if j >= stops.len() || j == 0 {
                return stops[stops.len() - 1].1;
            }
            let (a, b) = (&stops[j - 1], &stops[j]);
            let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
            std::array::from_fn(|i| a.1[i] + (b.1[i] - a.1[i]) * k)
        }
    }
}

/// Composite `color × coverage` into `dst` (both over the same rectangle).
fn paint(dst: &mut Buffer, m: &Map, color: impl Fn(usize) -> [f32; 4], blend: BlendMode, opacity: f32) {
    let (x0, y0, w) = (i64::from(dst.rect.x0), i64::from(dst.rect.y0), (dst.rect.width().max(1)) as usize);
    for (i, p) in dst.px.iter_mut().enumerate() {
        let a = m.v[i] * opacity;
        if a <= 0.0 {
            continue;
        }
        let c = color(i);
        if blend == BlendMode::Dissolve {
            if dissolves_in(x0 + (i % w) as i64, y0 + (i / w) as i64, c[3] * a) {
                *p = psblend::composite(BlendMode::Normal, *p, [c[0], c[1], c[2], 1.0], 1.0);
            }
            continue;
        }
        *p = psblend::composite(blend, *p, [c[0], c[1], c[2], c[3] * a], 1.0);
    }
}

/// Whether `e` paints anything in Dissolve mode.
pub(super) fn dissolves(e: &Effect) -> bool {
    let d = |m: BlendMode| m == BlendMode::Dissolve;
    match e {
        Effect::DropShadow(s) | Effect::InnerShadow(s) => d(s.common.blend),
        Effect::OuterGlow(g) | Effect::InnerGlow(g) => d(g.common.blend),
        Effect::Stroke(s) => d(s.common.blend),
        Effect::ColorOverlay { common, .. } | Effect::GradientOverlay { common, .. } | Effect::PatternOverlay { common, .. } => d(common.blend),
        Effect::Satin(s) => d(s.common.blend),
        Effect::BevelEmboss(b) => d(b.highlight.blend) || d(b.shadow.blend),
    }
}

/// Dissolve on an effect (#6995): a pixel takes the effect fully or not at all, with probability
/// `coverage`, picked by the same document-coordinate noise as a Dissolve layer. A soft glow or
/// shadow turns into scattered speckle instead of a smooth falloff.
pub(super) fn dissolves_in(x: i64, y: i64, coverage: f32) -> bool {
    hash_noise(x, y) < coverage
}

pub(super) fn paint_color(dst: &mut Buffer, m: &Map, c: [f32; 3], blend: BlendMode, opacity: f32) {
    paint(dst, m, |_| [c[0], c[1], c[2], 1.0], blend, opacity);
}

/// Spread / choke of a soft effect: (dilation radius, blur width). The dilation is whole pixels
/// (`size × spread` rounded: a 2 % spread of a 5 px shadow doesn't grow it at all), the blur
/// keeps `size × (1 − spread)` (ag-psd effects 10.6 → 3.8 % of pixels off).
pub fn spread_split(size: f32, spread: f32) -> (f32, f32) {
    ((size * spread).round(), size * (1.0 - spread))
}

/// A Softer Outer Glow uses the Size 1 taps when one pixel remains after whole-pixel spread
/// (#14950, #26289), even if the fractional blur width from `spread_split` differs from 1.
pub fn outer_glow_size_one_remainder(size: f32, spread: f32) -> bool {
    size - spread_split(size, spread).0 == 1.0
}

pub(super) fn shadow_map(shape: &Map, s: &Shadow, light: &GlobalLight, inner: bool, origin: (i32, i32)) -> Map {
    let angle = if s.use_global_light { light.angle } else { s.angle };
    shadow_map_shifted(shape, s, offset(angle, s.distance), inner, origin)
}

pub(super) fn shadow_map_shifted(shape: &Map, s: &Shadow, (dx, dy): (f32, f32), inner: bool, origin: (i32, i32)) -> Map {
    // #14934 (Inner Shadow) and #14881 (Drop Shadow): an Anti-aliased shadow builds its map from
    // the shape off-centre (`aa_shift`); both measured the same third of a pixel. `aa_shift`
    // leaves every Choke / Spread that dilates and every Size whose blur is the identity.
    let aa = aa_shift(s.anti_alias, &s.contour, s.size, s.spread);
    let src = if inner { shape.clone().map(|a| 1.0 - a) } else { shape.clone() };
    let mut m = src.shifted(dx + aa, dy + aa, if inner { 1.0 } else { 0.0 });
    let (r, bw) = spread_split(s.size, s.spread);
    m = dilate(&m, r);
    if inner && s.size == 1.0 && s.spread == 0.0 {
        // #14933: a Size 1 inner shadow with Choke 0. At that width the box blur is the identity
        // (`box_width` floors it at 1 px), so the map keeps the hard inverted alpha and the clip to
        // the layer below removes the shadow completely. The reference application keeps a
        // quarter-strength shadow on the first pixel inside every edge: `SIZE_ONE_TAPS`.
        size_one_blur(&mut m);
    } else {
        blur(&mut m, bw);
    }
    let mut m = apply_contour(m, &s.contour);
    noise(&mut m, s.noise, origin.0, origin.1);
    if inner {
        for (v, a) in m.v.iter_mut().zip(&shape.v) {
            *v *= a;
        }
    }
    m
}

/// Subpixel offset per unit of missing alpha for the Precise Outer Glow settings measured in #14955.
pub fn precise_outer_glow_alpha_distance_scale(g: &Glow, inner: bool) -> f32 {
    if !inner
        && g.technique == GlowTechnique::Precise
        && g.size == 5.0
        && g.spread == 0.0
        && g.range == 0.5
        && matches!(g.contour, Contour::Linear)
        && !g.anti_alias
        && g.noise == 0.0
        && matches!(g.paint, FxPaint::Color(_))
        && g.common.blend == BlendMode::Normal
    {
        // Fit the interior ramp to Photoshop's 11 and 25 blue-channel levels through the
        // 50% and 25% orange squares. The exterior ramp uses the original distances.
        1.045
    } else {
        0.0
    }
}

/// How much more opaque than a pixel its most opaque 3×3 neighbour is when the
/// translucent-interior adjustment has faded out completely. The GPU's `fs_mglow` uses the same value.
const GLOW_ALPHA_RANGE: f32 = 0.125;

/// How much of the translucent-interior adjustment a pixel with alpha `alpha` gets: 1 where no
/// pixel of its 3×3 neighbourhood is more opaque, falling smoothly to 0 as the most opaque
/// neighbour exceeds it by [`GLOW_ALPHA_RANGE`]. A smooth gradient or soft brush therefore
/// changes the glow smoothly, the rim of a flat translucent area (whose neighbours are
/// transparent) keeps the adjustment, and an antialiased edge of an opaque shape (which has a
/// more opaque neighbour) keeps full coverage.
fn glow_alpha_weight(shape: &Map, x: usize, y: usize, alpha: f32) -> f32 {
    let mut hi = alpha;
    for ny in y.saturating_sub(1)..=(y + 1).min(shape.h.saturating_sub(1)) {
        for nx in x.saturating_sub(1)..=(x + 1).min(shape.w.saturating_sub(1)) {
            if let Some(&a) = shape.v.get(ny * shape.w + nx) {
                hi = hi.max(a);
            }
        }
    }
    // Smoothstep keeps small 8-bit gradient steps close to flat coverage while
    // giving a one-eighth rise along a wider antialiased edge the full glow.
    let t = ((hi - alpha) / GLOW_ALPHA_RANGE).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The Soft Inner Glow checkbox filters the Gaussian-contoured falloff. Precise and other
/// contours keep their existing behavior. Shared with the GPU program; no size/choke gate.
pub fn inner_glow_pixel_area(g: &Glow) -> bool {
    g.anti_alias && g.technique == GlowTechnique::Softer && anti_aliased_contour(&g.contour)
}

/// Integrate the bilinearly reconstructed contour over a unit pixel centred on each sample.
/// The 1D areas of the three linear basis functions are [1/8, 3/4, 1/8]; their tensor product
/// scales the centre, cardinal and diagonal taps by 36, 6 and 1 out of 64, respectively.
/// Like the GPU's finishing pass, replicate at the map boundary.
fn integrate_glow_pixels(m: &Map) -> Map {
    let mut out = Map::new(m.w, m.h, 0.0);
    par_units(
        out.v.len(),
        &mut out.v,
        m.w,
        &mut [] as &mut [()],
        0,
        || (),
        |_, y, row, _| {
            let tap = |x: usize, y: usize| m.v[y * m.w + x];
            let (top, bottom) = (y.saturating_sub(1), (y + 1).min(m.h - 1));
            for (x, pixel) in row.iter_mut().enumerate() {
                let (left, right) = (x.saturating_sub(1), (x + 1).min(m.w - 1));
                let cardinal = tap(x, top) + tap(left, y) + tap(right, y) + tap(x, bottom);
                let diagonal = tap(left, top) + tap(right, top) + tap(left, bottom) + tap(right, bottom);
                *pixel = (36.0 * tap(x, y) + 6.0 * cardinal + diagonal) * (1.0 / 64.0);
            }
        },
    );
    out
}

/// #15302: only the measured Gaussian, Softer outer glow uses subpixel contour samples.
/// Preserve the existing exclusions for dilation and identity blurs on both compositors.
pub fn supersample_glow(g: &Glow, inner: bool) -> bool {
    !inner && g.technique == GlowTechnique::Softer && g.anti_alias && anti_aliased_contour(&g.contour) && anti_aliased_geometry(g.size, g.spread)
}

/// Average the contour at the centres of four equal subpixels (±¼ from the sampling centre).
/// The grid is centred one third of a pixel down and right. A nonlinear contour must be applied
/// before averaging. In raster order every neighbour is still unmodified, so no scratch map
/// is needed. Keep the samples in sync with `fs_mfinish`.
fn antialias_glow(m: &mut Map, lut: &[f32]) {
    const TAPS: [f32; 2] = [1.0 / 3.0 - 0.25, 1.0 / 3.0 + 0.25];
    for y in 0..m.h {
        for x in 0..m.w {
            let i = y * m.w + x;
            let a = m.v[i];
            let (x, y) = (x as i64, y as i64);
            let b = m.get(x + 1, y);
            let c = m.get(x, y + 1);
            let d = m.get(x + 1, y + 1);
            if a == b && a == c && a == d {
                m.v[i] = lut_at(lut, a);
                continue;
            }
            let mut sum = 0.0;
            for t in TAPS {
                let left = a + (c - a) * t;
                let right = b + (d - b) * t;
                for u in TAPS {
                    sum += lut_at(lut, left + (right - left) * u);
                }
            }
            m.v[i] = sum * 0.25;
        }
    }
}

pub(super) fn glow_map(shape: &Map, g: &Glow, inner: bool, origin: (i32, i32)) -> Map {
    if precise_inner_glow_uses_alpha(g, inner) {
        return precise_inner_glow_map(shape, g);
    }

    // An inner glow is built from the edge inwards; a centre-source glow is its inverse, taken
    // after the contour and Range (Photoshop 27.11, measured: the centre glow is exactly
    // 1 − the edge glow, for both techniques).
    // Inner Glow AA integrates its contoured falloff, an Outer Glow's samples it (`supersample_glow`).
    let soft_source = || if inner { shape.clone().map(|a| 1.0 - a) } else { shape.clone() };
    let mut m = match g.technique {
        GlowTechnique::Softer if inner && g.source == GlowSource::Edge && g.size == 1.0 && g.spread == 0.0 => {
            // A width-one box blur leaves no coverage inside the edge. The Size 1 taps
            // put quarter coverage on the first pixel, which Range 50% doubles (#14924).
            let mut m = soft_source();
            super::blur::size_one_blur(&mut m);
            m
        }
        GlowTechnique::Precise => {
            // Coverage falls linearly from 0.5 at the spread edge to 0 at `size + 1` px (centre to
            // centre). The default 50 % Range doubles it, saturating the spread / choke.
            // At a higher Range, a linear outer glow continues the ramp back through the spread
            // (#26288); the other measured contours and inner glows keep their solid part.
            // The distances here are 0.5 px short of centre to centre.
            let mut distance = if inner { dist_inside(shape) } else { dist_outside(shape) };
            // The solid part is whole pixels, as `spread_split` rounds it for Softer: an unrounded
            // 6.4 px (Size 16, Spread 40 %) left the falloff brighter than Photoshop's across the band (#24009).
            let solid = (g.size * g.spread).round();
            let soft = (g.size + 1.0 - solid).max(1e-3);
            let alpha_distance_scale = precise_outer_glow_alpha_distance_scale(g, inner);
            let spread_ramp = super::precise_outer_glow_spread_ramp(g, inner);
            let coverage = |d: f32| {
                let ramp = 1.0 - (d - solid) / soft;
                if spread_ramp {
                    (0.5 * ramp).clamp(0.0, 1.0)
                } else if d <= solid {
                    1.0
                } else {
                    0.5 * ramp.clamp(0.0, 1.0)
                }
            };
            if alpha_distance_scale > 0.0 {
                let lut = glow_paint_lut(g, inner);
                par_units(
                    distance.len(),
                    &mut distance,
                    shape.w,
                    &mut [] as &mut [()],
                    0,
                    || (),
                    |_, y, row, _| {
                        let start = y * shape.w;
                        for (x, value) in row.iter_mut().enumerate() {
                            let mut d = *value + 0.5;
                            // Missing alpha shifts a smooth translucent interior onto the existing
                            // falloff ramp, fading out where the neighbouring alpha varies.
                            if d == 0.0
                                && let Some(&alpha) = shape.v.get(start + x)
                                && alpha > 0.0
                                && alpha < 1.0
                            {
                                d = (1.0 - alpha) * alpha_distance_scale * glow_alpha_weight(shape, x, y, alpha);
                            }
                            let v = coverage(d);
                            *value = lut.as_deref().map_or(v, |lut| lut_at(lut, v));
                        }
                    },
                );
                // This case is an outer glow with zero noise. The map already includes its contour.
                return Map { w: shape.w, h: shape.h, v: distance };
            }
            for value in &mut distance {
                *value = coverage(*value + 0.5);
            }
            Map { w: shape.w, h: shape.h, v: distance }
        }
        GlowTechnique::Softer => {
            let (r, bw) = spread_split(g.size, g.spread);
            let src = soft_source();
            let mut m = dilate(&src, r);
            if !inner && outer_glow_size_one_remainder(g.size, g.spread) {
                // #14950, #26289: the one-pixel falloff applies the Size 1 taps to the spread shape.
                // The default Range 50 % approximately doubles their quarter-strength edge.
                size_one_blur(&mut m);
            } else {
                blur(&mut m, bw);
            }
            m
        }
    };
    let lut = glow_paint_lut(g, inner);
    if let Some(table) = lut.as_deref().filter(|_| supersample_glow(g, inner)) {
        antialias_glow(&mut m, table);
    } else {
        m = apply_lut(m, lut);
    }
    if inner && inner_glow_pixel_area(g) {
        m = integrate_glow_pixels(&m);
    }
    if inner && g.source == GlowSource::Center {
        m = m.map(|v| 1.0 - v);
    }
    // #14926: an Inner Glow scatters harder at mid Noise than the shared law gives (measured
    // band: Noise 50 leaves 343 of 1620 px without glow, Noise 100 490). The square root keeps
    // Noise 0 and Noise 100 where they are and lifts Noise 50 to the law's 0.71 (about 340 px).
    // Only the measured Softer, Edge-sourced case; Centre and Precise keep the shared law.
    // #24914: Outer Glow uses bounded additive speckle so low Noise cannot erase strong coverage.
    let measured_inner = inner && g.technique == GlowTechnique::Softer && g.source == GlowSource::Edge;
    if !inner {
        outer_glow_noise(&mut m, g.noise, origin);
    } else if measured_inner {
        inner_glow_noise(&mut m, g.noise, origin);
    } else {
        noise(&mut m, g.noise, origin.0, origin.1);
    }
    if inner {
        for (v, a) in m.v.iter_mut().zip(&shape.v) {
            *v *= a;
        }
    }
    m
}

/// Slope tapering positive Outer Glow noise near zero coverage (`1 / 0.24 - 1`, capped at 1):
/// at 100 % Noise, outer rows with coverage `v` peak near `v / 0.24` (matching Photoshop 28's
/// measured peaks 21, 64, 127, 213 on baseline 5, 15, 30, 51 in #24914), while near-zero blur
/// tails stay faint instead of lighting up the whole effect box (#7833).
const OUTER_GLOW_DARKEN_SLOPE: f32 = 1.0 / 0.24 - 1.0;

/// Outer Glow noise (#14952, #24914): uniform additive speckle `±amount` in coverage so low
/// Noise changes pixels by at most `amount` instead of erasing strong coverage to zero, with
/// positive (darkening) steps tapered near the outer edge by [`OUTER_GLOW_DARKEN_SLOPE`].
pub(super) fn outer_glow_noise(m: &mut Map, amount: f32, origin: (i32, i32)) {
    if !amount.is_finite() || amount <= 0.0 {
        return;
    }
    let a = amount.min(1.0);
    for y in 0..m.h {
        for x in 0..m.w {
            let v = &mut m.v[y * m.w + x];
            if *v <= 0.0 {
                continue;
            }
            let n = hash_noise(i64::from(origin.0) + x as i64, i64::from(origin.1) + y as i64);
            let mut d = a * (2.0 * n - 1.0);
            if d > 0.0 {
                d *= (*v * OUTER_GLOW_DARKEN_SLOPE).min(1.0);
            }
            *v = (*v + d).clamp(0.0, 1.0);
        }
    }
}

/// The Inner Glow's noise: the shared dropout at `sqrt(noise)` (#14926), and a surviving falloff
/// pixel `v` scaled by `1 + a x (2n - v)` instead of only deepened. #17438: at the edge row
/// (v about 0.9) that both deepens and lightens, so the reference application's Noise 50 row
/// y 75 is a mix of full glow (8 of 20 measured pixels at G 0) and partial glow down to G 77,
/// where deepening alone put almost the whole row at G 0. Towards v 0 it is the shared law's
/// `1 + 2a x n`, so the band keeps its measured counts (343 px without glow, 8 equal to the
/// noiseless result).
fn inner_glow_noise(m: &mut Map, noise: f32, origin: (i32, i32)) {
    if !noise.is_finite() || noise <= 0.0 {
        return;
    }
    let a = noise.sqrt();
    scatter(m, a, origin.0, origin.1, |v, n| v * (1.0 + a * (2.0 * n - v)));
}

/// Whether the Precise Inner Glow settings from #14928 use alpha inside translucent shapes.
pub fn precise_inner_glow_uses_alpha(g: &Glow, inner: bool) -> bool {
    inner
        && g.technique == GlowTechnique::Precise
        && g.source == GlowSource::Edge
        && g.size == 5.0
        && g.spread == 0.0
        && g.range == 0.5
        && matches!(g.contour, Contour::Linear)
        && !g.anti_alias
        && g.noise == 0.0
        && matches!(g.paint, FxPaint::Color(_))
        && g.common.blend == BlendMode::Normal
        && g.common.opacity == 1.0
}

/// Calibrates the alpha-based distance to both RGB/8 rows measured in #14928.
pub const PRECISE_INNER_GLOW_ALPHA_OFFSET: f32 = 1.0 / 32.0;

/// Alpha variation in a 3×3 neighbourhood that still counts as a uniform translucent patch
/// (quantised alpha repeats in short runs, a level or two apart).
pub const PRECISE_INNER_GLOW_PATCH_SLACK: f32 = 2.0 / 255.0;

/// Alpha variation from which a neighbourhood is a transition and uses the edge ramp alone.
pub const PRECISE_INNER_GLOW_PATCH_LIMIT: f32 = 0.25;

/// How much a translucent pixel follows the uniform-patch value rather than the edge ramp:
/// 1 for a uniform neighbourhood up to half opacity, falling linearly to 0 as the non-zero neighbours'
/// alpha range grows, so smoothly varying alpha gives a smooth glow.
/// Transparent neighbours are allowed (including at a hard corner), but an isolated partial
/// pixel (fewer than four non-zero pixels in its neighbourhood) uses the edge ramp.
fn translucent_patch(shape: &Map, x: usize, y: usize, alpha: f32) -> f32 {
    let mut covered = 0;
    let (mut low, mut high) = (alpha, alpha);
    for y in y.saturating_sub(1)..(y + 2).min(shape.h) {
        let row = y * shape.w;
        let Some(window) = shape.v.get(row + x.saturating_sub(1)..row + (x + 2).min(shape.w)) else { return 0.0 };
        for &a in window {
            if a != 0.0 {
                covered += 1;
                low = low.min(a);
                high = high.max(a);
            }
        }
    }
    if covered < 4 {
        return 0.0;
    }
    let variation = (high - low - PRECISE_INNER_GLOW_PATCH_SLACK) / (PRECISE_INNER_GLOW_PATCH_LIMIT - PRECISE_INNER_GLOW_PATCH_SLACK);
    // Keep the measured quarter- and half-opacity plateaus. Ease back to the
    // distance ramp at full opacity so a soft edge joins its core continuously.
    let t = (2.0 * alpha - 1.0).clamp(0.0, 1.0);
    (1.0 - variation.clamp(0.0, 1.0)) * (1.0 - t * t * (3.0 - 2.0 * t))
}

fn precise_inner_glow_map(shape: &Map, g: &Glow) -> Map {
    let mut distances = dist_inside(shape);
    let soft = g.size + 1.0;
    let lut = glow_paint_lut(g, true);
    // Reuse the distance buffer and apply the contour and layer alpha in the same pass.
    par_units(
        distances.len(),
        &mut distances,
        shape.w,
        &mut [] as &mut [()],
        0,
        || (),
        |_, y, row, _| {
            let start = y * shape.w;
            for (x, v) in row.iter_mut().enumerate() {
                let alpha = shape.v.get(start + x).copied().unwrap_or(0.0);
                if alpha == 0.0 {
                    *v = 0.0;
                    continue;
                }
                let d = *v + 0.5;
                let ramp = if d <= 0.0 { 1.0 } else { 0.5 * (1.0 - d / soft).clamp(0.0, 1.0) };
                let patch = if alpha < 1.0 { translucent_patch(shape, x, y, alpha) } else { 0.0 };
                let raw = if patch > 0.0 {
                    // The translucent plateau uses its alpha as a subpixel offset on the ramp.
                    let plateau = 0.5 * (1.0 - (alpha + PRECISE_INNER_GLOW_ALPHA_OFFSET) / soft);
                    ramp + patch * (plateau - ramp)
                } else {
                    ramp
                };
                *v = lut.as_deref().map_or(raw, |lut| lut_at(lut, raw)) * alpha;
            }
        },
    );
    Map { w: shape.w, h: shape.h, v: distances }
}

/// Paints a pattern (looked up in `patterns`) through coverage `m`; missing patterns paint nothing.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_pattern(
    dst: &mut Buffer,
    m: &Map,
    patterns: &PreparedPatterns<'_>,
    name: &str,
    id: &str,
    place: Placement,
    big: Rect,
    blend: BlendMode,
    opacity: f32,
) {
    let Some(tile) = patterns.get(id, name) else { return };
    let w = big.width() as usize;
    patterns.with_projection_space(|| {
        paint(
            dst,
            m,
            |i| {
                let (x, y) = (f64::from(big.x0 + (i % w) as i32) + 0.5, f64::from(big.y0 + (i / w) as i32) + 0.5);
                patterns.project_pixel(tile.sample_area(&place, x, y))
            },
            blend,
            opacity,
        );
    });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_fx(
    dst: &mut Buffer,
    m: &Map,
    p: &FxPaint,
    shape_bounds: Rect,
    anchor: (f64, f64),
    big: Rect,
    blend: BlendMode,
    opacity: f32,
    patterns: &PreparedPatterns<'_>,
) {
    match p {
        FxPaint::Color(c) => paint_color(dst, m, rgb(c), blend, opacity),
        FxPaint::Gradient(g) => paint_gradient(dst, m, g, None, shape_bounds, blend, opacity),
        FxPaint::Pattern { name, id, scale } => {
            paint_pattern(dst, m, patterns, name, id, Placement::anchored(anchor, true, (0.0, 0.0), *scale, 0.0), big, blend, opacity)
        }
    }
}

/// A gradient's paint over its map `m`, laid out in `shape_bounds`. `dither` adds the Gradient Fill
/// layers' noise (`gradient_fill::dither_to`, at each document pixel), as Gradient Overlay's Dither
/// does (#14901), rounded to the document depth's levels it holds (`None` inside: a float document).
pub(super) fn paint_gradient(dst: &mut Buffer, m: &Map, g: &Gradient, dither: Option<Option<f32>>, shape_bounds: Rect, blend: BlendMode, opacity: f32) {
    paint_gradient_at(dst, m, g, dither, shape_bounds, blend, opacity, false);
}

/// A Gradient Overlay's paint: [`paint_gradient`] laid out and sampled the overlay way
/// ([`crate::fill_layout::overlay_gradient_layout`], [`overlay_gradient_t`]; #14907) when
/// `shape_bounds` is even-sized ([`crate::fill_layout::overlay_centres_on_corner`]), else as today.
pub(super) fn paint_gradient_overlay(dst: &mut Buffer, m: &Map, g: &Gradient, dither: Option<Option<f32>>, shape_bounds: Rect, blend: BlendMode, opacity: f32) {
    paint_gradient_at(dst, m, g, dither, shape_bounds, blend, opacity, crate::fill_layout::overlay_centres_on_corner(shape_bounds));
}

/// [`paint_gradient`]; `overlay` lays the gradient out and samples it the Gradient Overlay way (#14907).
#[allow(clippy::too_many_arguments)]
fn paint_gradient_at(dst: &mut Buffer, m: &Map, g: &Gradient, dither: Option<Option<f32>>, shape_bounds: Rect, blend: BlendMode, opacity: f32, overlay: bool) {
    let prepared = PreparedGradient::new(g);
    let mapping = if overlay { GradientMapping::for_overlay(g, shape_bounds) } else { GradientMapping::for_effect(g, shape_bounds) };
    let big = dst.rect;
    let w = big.width() as usize;
    paint(
        dst,
        m,
        |i| {
            let (px, py) = (big.x0 + (i % w) as i32, big.y0 + (i / w) as i32);
            let mut c = prepared.sample(mapping.t(px as f32 + 0.5, py as f32 + 0.5));
            if let Some(quantum) = dither {
                crate::gradient_fill::dither_to(&mut c, px, py, quantum);
            }
            c
        },
        blend,
        opacity,
    )
}

/// The opacity gain of a gradient glow: it is opaque from strength `range²` on (see [`paint_glow`]).
pub fn glow_gradient_gain(range: f32) -> f32 {
    let r = if range.is_finite() { range.clamp(0.01, 1.0) } else { 1.0 };
    1.0 / (r * r)
}

/// A glow's paint over its map `m`. A gradient runs along the glow rather than across the
/// canvas: Photoshop colours the glow where its (ranged, contoured) strength is `v` with the
/// gradient at `1 - v`, so the first stop hugs the edge. An outer glow is opaque from `v = range²`
/// on (photoshop corpus outer-glow-gradient.psd: 1.4/255 mean, against bands across the canvas;
/// psd-tools layer_params.psd). An inner glow passes `whole_shape` (the shape's coverage): the
/// glow does not fade the gradient, which colours the whole layer with its own opacity (#14923,
/// measured: black to white Source Edge ends on the right stop at the centre). Glows have no
/// gradient angle, style or Reverse.
///
/// The glow's `jitter` (`0..=1`, Outer and Inner Glow's Jitter, in their measured case only:
/// [`measured_glow_jitter`]) moves each pixel's gradient colour position by up to ± `jitter`
/// ([`glow_jitter`]) inside the glow's reach; the gradient's opacity stays at the unmoved
/// position, so the coverage stays the same, and a solid colour, the area beyond an outer glow's
/// reach and an inner glow's interior (the right stop) do not change (#14949, #14925).
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_glow(
    dst: &mut Buffer,
    m: &Map,
    g: &Glow,
    shape_bounds: Rect,
    anchor: (f64, f64),
    big: Rect,
    patterns: &PreparedPatterns<'_>,
    whole_shape: Option<&Map>,
) {
    let FxPaint::Gradient(gradient) = &g.paint else {
        return paint_fx(dst, m, &g.paint, shape_bounds, anchor, big, g.common.blend, g.common.opacity, patterns);
    };
    let prepared = PreparedGradient::new(gradient);
    let strength = match whole_shape {
        Some(cover) => cover.clone(),
        None => {
            let gain = glow_gradient_gain(g.range);
            Map { w: m.w, h: m.h, v: m.v.iter().map(|v| (v * gain).min(1.0)).collect() }
        }
    };
    let jitter = measured_glow_jitter(g, whole_shape.is_some());
    let w = m.w.max(1);
    paint(
        dst,
        &strength,
        |i| {
            let t = 1.0 - m.v.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            let (x, y) = (i64::from(big.x0) + (i % w) as i64, i64::from(big.y0) + (i / w) as i64);
            let mut c = prepared.sample(glow_jitter(t, jitter, x, y));
            c[3] = prepared.alpha(t);
            c
        },
        g.common.blend,
        g.common.opacity,
    );
}

/// The Jitter a glow paints with: its `jitter` with the Normal blend mode, no Spread (Choke for an
/// Inner Glow), no Noise and the Linear contour, and for an `inner` glow also the Softer technique
/// and the Edge source (Precise and Center were not measured); any other combination keeps
/// painting without scatter until it is measured (#14949, #14925). The GPU planner sends the same
/// value.
pub fn measured_glow_jitter(g: &Glow, inner: bool) -> f32 {
    let measured = g.common.blend == BlendMode::Normal
        && g.spread <= 0.0
        && g.noise <= 0.0
        && matches!(g.contour, Contour::Linear)
        && (!inner || (g.technique == GlowTechnique::Softer && g.source == GlowSource::Edge));
    if measured && g.jitter.is_finite() { g.jitter.clamp(0.0, 1.0) } else { 0.0 }
}

/// A glow's gradient position `t` at document pixel `(x, y)` moved by Jitter `amount` (`0..=1`):
/// `t + amount × (2n − 1)`, clamped to the gradient, with `n` the pixel's [`hash_noise`] taken
/// with the axes swapped so the scatter does not follow Dissolve's speckle. The same pixel
/// always moves the same way, so a render repeats. Nothing moves at the gradient's end
/// (`t >= 1`, which may lie past the last colour stop), so the interior of a measured inner glow
/// keeps the right stop (#14925). The GPU's `glow_jitter` is the same rule.
fn glow_jitter(t: f32, amount: f32, x: i64, y: i64) -> f32 {
    if !amount.is_finite() || amount <= 0.0 || t >= 1.0 {
        return t;
    }
    (t + amount.min(1.0) * (2.0 * hash_noise(y, x) - 1.0)).clamp(0.0, 1.0)
}
