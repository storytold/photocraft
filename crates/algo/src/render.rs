//! Render: Clouds, Difference Clouds, Fibers, Lighting Effects (Lens Flare: `lens_flare.rs`).

use photocraft_geom::Rect;

use crate::fxutil::{MAXC, luma, native, ncol, rgba, set_rgba, smoothstep, subtractive, xy};
use crate::image::Image;
use crate::noise::hash01;
use crate::{Ctx, Light, LightKind, TextureChannel};

/// Smooth value noise in [0, 1).
fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    // A fine octave can cross i32::MAX. Keep the fractional part separate
    // and wrap lattice coordinates just like the hash itself.
    let (u, v) = (x.floor(), y.floor());
    let (ix, iy) = (u as i64 as i32, v as i64 as i32);
    let (tx, ty) = (x - u, y - v);
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let h = |a: i32, b: i32| hash01(a, b, 0, seed);
    let (nx, ny) = (ix.wrapping_add(1), iy.wrapping_add(1));
    let top = h(ix, iy) + (h(nx, iy) - h(ix, iy)) * sx;
    let bot = h(ix, ny) + (h(nx, ny) - h(ix, ny)) * sx;
    top + (bot - top) * sy
}

fn cloud_hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 0x00ff_ffff as f32
}

/// The lattice cell of Clouds' finest octave, in pixels: the same on every document (#30229).
const FINEST_CELL: u32 = 2;

/// The largest lattice cell any document gets, in pixels: larger documents only add more of
/// the same shapes, so their contrast stops growing (#30229).
const COARSEST_CELL: u32 = 256;

/// Four times Clouds' coarsest lattice cell (the cell of its first octave) for bounds of `w` ×
/// `h`: the largest power of two up to half the longer side, [`FINEST_CELL`]..[`COARSEST_CELL`]
/// px. Every finer octave halves it down to [`FINEST_CELL`], so on every document the octaves
/// have the same cells in pixels and a larger document only adds coarser ones (#30229). In
/// quarter pixels, as [`wrap_cells`] and [`fitted_cells`] count them.
pub(crate) fn cloud_scale(w: u32, h: u32) -> u32 {
    let half = (w.max(h) / 2).clamp(FINEST_CELL, COARSEST_CELL);
    // `half` is at least 2, so its highest set bit is a power of two in FINEST_CELL..=COARSEST_CELL.
    (1u32 << (31 - half.leading_zeros())) * 4
}

/// The number of octaves for `scale` (from [`cloud_scale`]): from its coarsest cell down to
/// [`FINEST_CELL`], at most [`Lattice`]'s eight.
fn cloud_octaves(scale: u32) -> u32 {
    let cells = (scale / 4 / FINEST_CELL).max(1);
    (32 - cells.leading_zeros()).min(8)
}

/// The lattice cells octave `octave` spans over `period` pixels, when that is a whole number: its
/// cells are `scale / 4 / 2^octave` px (`scale` from [`cloud_scale`]), so `period` holds exactly
/// `4 · period · 2^octave / scale` of them. The lattice then wraps there and the octave tiles.
/// `None` otherwise, however close (640 px hold 2.5 cells of 256 px).
fn wrap_cells(period: Option<u32>, scale: u32, octave: u32) -> Option<i32> {
    let span = (u64::from(period?) * 4) << octave;
    let scale = u64::from(scale);
    (scale > 0 && span.is_multiple_of(scale)).then(|| i32::try_from(span / scale).ok()).flatten().filter(|n| *n >= 1)
}

/// The lattice cells octave 0 spans along an axis that tiles every `period` px when Clouds' own
/// cells don't fit it (see [`wrap_cells`]) but the period is a multiple of 128 px, as the
/// reference application's Clouds tile there (#30230), or when the period holds just one of
/// them: the whole number of cells nearest to the `4 · period / scale` that fall in it, at least
/// 2, with the period (one cell would map both of its lattice lines to the same hash and leave the
/// largest octave flat along that axis). Along that axis the cells are then `period / n` px
/// instead of `scale / 4` (a 640 × 1024 render's 256 px cells become 213⅓ px across the 640 px
/// side, a 256 × 512 render's become 128 px across), so every octave wraps; finer octaves halve
/// them down to [`FINEST_CELL`] and no further (see [`Lattice::new`]). `None` where the lattice
/// fits as it is with two or more cells, or doesn't fit a period that isn't a multiple of 128 px;
/// those axes keep [`wrap_cells`].
fn fitted_cells(period: Option<u32>, scale: u32) -> Option<(i32, u32)> {
    let p = period?;
    let fits = wrap_cells(Some(p), scale, 0);
    if scale == 0 || fits.is_some_and(|n| n >= 2) || (fits.is_none() && !p.is_multiple_of(128)) {
        return None;
    }
    let (p64, s64) = (u64::from(p), u64::from(scale));
    let n = (p64 * 8 + s64) / (s64 * 2);
    Some((i32::try_from(n.max(2)).ok()?, p))
}

/// [`clouds_at`] with its [`Lattice`] worked out for one point.
#[cfg(test)]
fn clouds_value(x: f32, y: f32, scale: u32, seed: u32, period: (Option<u32>, Option<u32>)) -> f32 {
    clouds_at(x, y, &Lattice::new(scale, period), seed)
}

/// Clouds' lattice along both axes, worked out once per render: octave 0's cells per pixel and
/// where each octave wraps (see [`clouds_at`]).
struct Lattice {
    /// Each octave's cells per pixel along x and y.
    freqs: [(f32, f32); 8],
    wraps: [(Option<i32>, Option<i32>); 8],
    /// How many of `wraps`' octaves the clouds sum, coarsest first (see [`cloud_octaves`]).
    octaves: u32,
    /// The coarsest octave's weight: [`CLOUD_GROWTH`] once for every finer octave below it.
    amp0: f32,
    /// The weights of all eight octaves a document of 2 · [`COARSEST_CELL`] px or more has.
    full: f32,
}

impl Lattice {
    fn new(scale: u32, period: (Option<u32>, Option<u32>)) -> Self {
        let fit = (fitted_cells(period.0, scale), fitted_cells(period.1, scale));
        let base = 4.0 / scale as f32;
        // Octave `o` along one axis: where it wraps and its cells per pixel. A fitted axis holds
        // `n · 2^o` cells per period, but never more than make FINEST_CELL px cells: a 128 px
        // period fitted with 2 cells of 64 px would otherwise reach 1 px and ½ px ones (#30229).
        // Halving is exact in floating point, so an axis that isn't capped keeps the
        // frequencies it had. A 2 px period still holds two cells of 1 px: a single cell would map
        // both of its lattice lines to the same hash and leave the side flat.
        let axis = |f: Option<(i32, u32)>, p: Option<u32>, o: u32| match f {
            Some((n, period)) => {
                let cells = n.unsigned_abs().saturating_mul(1 << o).min((period / FINEST_CELL).max(2));
                (i32::try_from(cells).ok(), cells as f32 / period as f32)
            }
            // An unfitted side that holds just one cell of a finer octave (32 or 64 px under
            // coarser cells that don't fit) can't tile anyway: that octave doesn't wrap rather
            // than wrapping to one cell, which would leave it flat along the side.
            None => (wrap_cells(p, scale, o).filter(|n| *n >= 2), base * (1u32 << o) as f32),
        };
        let both = |o: usize| (axis(fit.0, period.0, o as u32), axis(fit.1, period.1, o as u32));
        let wraps = std::array::from_fn(|o| {
            let ((wx, _), (wy, _)) = both(o);
            (wx, wy)
        });
        let freqs = std::array::from_fn(|o| {
            let ((_, fx), (_, fy)) = both(o);
            (fx, fy)
        });
        let octaves = cloud_octaves(scale);
        // Plain products (no `powi`), so every platform weighs the octaves alike.
        let amp0 = (1..octaves).fold(1.0f32, |a, _| a * CLOUD_GROWTH);
        let full = (0..8).fold((0.0f32, 1.0f32), |(sum, a), _| (sum + a, a * CLOUD_GROWTH)).0;
        Lattice { freqs, wraps, octaves, amp0, full }
    }
}

/// Smooth value noise, summed over octaves (fBm), in 0..1, on the lattice [`Lattice::new`] builds
/// for `scale` and `period`: cells of `scale / 4` px (see [`cloud_scale`]) halving down to
/// [`FINEST_CELL`], and `period` (x, y) makes it repeat every that many pixels along an axis,
/// octave by octave where the lattice fits, and at every octave on an axis whose period is a
/// multiple of 128 px, with its cells fitted to it (see [`tile_period`], [`fitted_cells`]).
///
/// Each octave's weight depends only on its cell size, and the sum is scaled by the weights of
/// all octaves up to [`COARSEST_CELL`], not by the ones this document has: the fine detail is the
/// same on every document, and a small one just lacks the coarse shapes and their contrast, as
/// in the reference application (#30229).
fn clouds_at(x: f32, y: f32, lattice: &Lattice, seed: u32) -> f32 {
    let octaves = lattice.octaves.min(8);
    let mut sum = 0.0;
    // The coarsest octave's weight; each finer one is CLOUD_GROWTH times lighter.
    let mut amp = lattice.amp0;
    for (o, (&(wx, wy), &(freq_x, freq_y))) in (0u32..).zip(lattice.wraps.iter().zip(lattice.freqs.iter()).take(octaves as usize)) {
        let (fx, fy) = (x * freq_x, y * freq_y);
        let (ix, iy) = (fx.floor() as i32, fy.floor() as i32);
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
        // Octaves are told apart by their cell size (counted from the finest), so a seed's fine
        // detail doesn't depend on how many coarse octaves the document has.
        let s = seed.wrapping_add(octaves.saturating_sub(1 + o).wrapping_mul(7919));
        // The cell's two lattice lines on an axis, wrapped once per octave where it tiles.
        let lines = |i: i32, n: Option<i32>| match n {
            Some(n) => {
                let a = i.rem_euclid(n);
                (a, if a + 1 == n { 0 } else { a + 1 })
            }
            None => (i, i + 1),
        };
        let ((x0, x1), (y0, y1)) = (lines(ix, wx), lines(iy, wy));
        let (h00, h10) = (cloud_hash(x0, y0, s), cloud_hash(x1, y0, s));
        let (h01, h11) = (cloud_hash(x0, y1, s), cloud_hash(x1, y1, s));
        let top = h00 + (h10 - h00) * sx;
        let bot = h01 + (h11 - h01) * sx;
        sum += (top + (bot - top) * sy - 0.5) * amp;
        amp /= CLOUD_GROWTH;
    }
    let full = lattice.full;
    // An S-curve, x/√(1+x²), around mid-grey. The sum stays within ±full/2, so the curve never
    // gets further than 0.5 · c/√(1+c²) (c = CLOUD_CONTRAST / 2) from mid-grey and never reaches
    // the foreground or background (#9959).
    let d = CLOUD_CONTRAST * sum / full;
    (0.5 + 0.5 * d / (1.0 + d * d).sqrt()).clamp(0.0, 1.0)
}

/// How much more each octave weighs than the next finer one, whose cells are half as large.
/// Fitted with [`CLOUD_CONTRAST`] to the reference application's neighbour differences and
/// spread (#30229).
const CLOUD_GROWTH: f32 = 1.7;

/// The clouds' contrast at mid-grey: twice the slope of the stretch there, for the octave sum
/// relative to the weights of all octaves.
const CLOUD_CONTRAST: f32 = 3.3;

/// The period Clouds may repeat with along an axis of `size` pixels: the size itself when it is a
/// multiple of 128 px, as the reference application's Clouds tile at 256 × 256, 384 × 256 and
/// 640 px wide but not at 300 × 200 or 320 px wide, each side by itself (#8999, #30230); also when
/// it is a smaller power of two, as before. An octave wraps where the axis holds a whole number of
/// its lattice cells (the coarsest cells are up to half the longer side, 2..256 px); on a side that
/// is a multiple of 128 px whose lattice doesn't fit, the cells along that axis are fitted to it
/// (see [`fitted_cells`]). A power of two under 128 px tiles only where its lattice fits (128 × 64
/// along both axes, 32 × 256 only top to bottom).
fn tile_period(size: u32) -> Option<u32> {
    (size >= 2 && (size.is_power_of_two() || size.is_multiple_of(128))).then_some(size)
}

/// Clouds between the foreground and background colours; Difference Clouds subtracts them from
/// the pixels (alpha kept). The cloud cells are 2..256 px whatever the size of the bounds (see
/// [`cloud_scale`]), and the pattern is anchored at the bounds' corner (so it moves with a smart object).
pub(crate) fn clouds(src: &Image, out: Rect, ctx: &Ctx, seed: u32, difference: bool, colours: ([f32; 4], [f32; 4])) -> Vec<f32> {
    let n = src.ch;
    let (fg, bg) = colours;
    let scale = cloud_scale(ctx.bounds.width(), ctx.bounds.height());
    let lattice = Lattice::new(scale, (tile_period(ctx.bounds.width()), tile_period(ctx.bounds.height())));
    // Plain Clouds in a CMYK document mix the two colours' inks by one fraction (#30231), so every ink lies between
    // the foreground's and the background's; mixing in sRGB and converting each pixel moves the inks unevenly.
    let inks = (!difference && subtractive(ctx)).then(|| (native(ctx, fg), native(ctx, bg)));
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (x, y) = (x - ctx.bounds.x0, y - ctx.bounds.y0);
        let t = clouds_at(x as f32, y as f32, &lattice, seed);
        if let Some((nf, nb)) = &inks {
            for (v, (f, b)) in px.iter_mut().zip(nf.iter().zip(nb)).take(ncol(ctx, n)) {
                *v = f + (b - f) * t;
            }
            if ctx.alpha
                && let Some(a) = px.last_mut()
            {
                *a = 1.0;
            }
            continue;
        }
        let c: [f32; 3] = std::array::from_fn(|k| fg[k] + (bg[k] - fg[k]) * t);
        if difference {
            let p = rgba(ctx, px);
            set_rgba(ctx, px, [(p[0] - c[0]).abs(), (p[1] - c[1]).abs(), (p[2] - c[2]).abs(), p[3]]);
        } else {
            set_rgba(ctx, px, [c[0], c[1], c[2], 1.0]);
        }
    }
    res
}

/// Fibers: a seeded blend of foreground and background. Variance adds
/// contrast and detail in both directions. Strength mostly narrows the fibres.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fibers(src: &Image, out: Rect, ctx: &Ctx, variance: f32, strength: f32, seed: u32, colours: ([f32; 4], [f32; 4])) -> Vec<f32> {
    let n = src.ch;
    let var = variance.clamp(1.0, 64.0);
    let st = strength.clamp(1.0, 64.0);
    let (fg, bg) = colours;
    // Continuous curves fitted to the patch statistics in #29837. Below the
    // default, the texture gets lighter and softer. Above it, the frequency
    // continues to rise while contrast grows more slowly.
    let v = var / 16.0;
    let scale = if v < 1.0 { v.powf(0.42) } else { v };
    let base = if v < 1.0 { 1.56 * v.sqrt() + 0.56 * v * v } else { 2.12 + 0.15 * (v - 1.0).powf(1.5) };
    let contrast = base * (1.0 + 0.0025 * (st - 4.0));
    // Keep the coarsest octave below one lattice step per pixel. Where the
    // cap would clip, share the headroom out over the whole Strength range
    // (the same sqrt shape), so Strength keeps raising the frequency at every
    // Variance. Reduce vertical frequency slightly to offset the contrast gain
    // at high strength.
    let fx_low = scale * (0.055 + 0.067);
    let fx_high = (scale * (0.055 + 0.067 * 8.0)).min(0.875);
    let fx = fx_low + (fx_high - fx_low) * ((st.sqrt() - 1.0) / 7.0);
    let fy = 0.077 * scale * (st / 4.0).powf(-0.04) / (1.0 + 0.002 * (st - 4.0));
    let center = 0.5 + 0.15 * (1.0 - v).max(0.0);
    // Where an octave steps a whole number of lattice cells per pixel (for
    // instance Variance 16, Strength 44), samples at the bounds' edge would
    // sit on lattice points, where smoothstep gives them no blend. A
    // quarter-cell phase keeps them off those points, but it does not remove
    // the effect: an octave that steps about one cell per pixel is still
    // nearly uncorrelated from pixel to pixel, so a small roughness bump
    // remains at such Strengths on small layers.
    const PHASE: f32 = 0.25;
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        // Anchored at the bounds' corner, so the fibres move with a smart object.
        let (x, y) = xy(out, i);
        let (xf, yf) = ((i64::from(x) - i64::from(ctx.bounds.x0)) as f32, (i64::from(y) - i64::from(ctx.bounds.y0)) as f32);
        let mut sum = 0.0;
        let mut amp = 1.0;
        let mut norm = 0.0;
        let (mut ax, mut ay) = (fx, fy);
        for o in 0..4u32 {
            sum += value_noise(xf * ax + PHASE, yf * ay + PHASE, seed.wrapping_add(o * 977)) * amp;
            norm += amp;
            amp *= 0.55;
            ax *= 2.0;
            ay *= 2.0;
        }
        let t = ((sum / norm - 0.5) * contrast + center).clamp(0.0, 1.0);
        let c = [fg[0] + (bg[0] - fg[0]) * t, fg[1] + (bg[1] - fg[1]) * t, fg[2] + (bg[2] - fg[2]) * t, 1.0];
        set_rgba(ctx, px, c);
    }
    res
}

pub(crate) struct LightingSpec<'a> {
    pub lights: &'a [Light],
    pub gloss: f32,
    pub metallic: f32,
    pub exposure: f32,
    pub ambience: f32,
    pub texture: TextureChannel,
    pub height: f32,
    pub white_is_high: bool,
}

fn norm3(v: [f32; 3]) -> [f32; 3] {
    let m = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    [v[0] / m, v[1] / m, v[2] / m]
}
fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Lighting Effects: Blinn–Phong shading of the image as a surface (bumped by
/// a texture channel) under spot, point and infinite lights.
pub(crate) fn lighting(src: &Image, out: Rect, ctx: &Ctx, spec: &LightingSpec) -> Vec<f32> {
    let n = src.ch;
    let b = ctx.bounds;
    let (bw, bh) = (b.width() as f32, b.height() as f32);
    let short = bw.min(bh).max(1.0);
    let hscale = spec.height.clamp(0.0, 100.0) / 100.0 * 0.06 * short;
    let shininess = 2f32.powf(1.0 + (spec.gloss.clamp(-100.0, 100.0) + 100.0) / 200.0 * 7.0);
    let spec_k = (spec.gloss.clamp(-100.0, 100.0) + 100.0) / 200.0 * 0.7;
    let metal = (spec.metallic.clamp(-100.0, 100.0) + 100.0) / 200.0;
    let expo = 2f32.powf(spec.exposure.clamp(-100.0, 100.0) / 50.0);
    let ambient = spec.ambience.clamp(-100.0, 100.0) / 100.0 * 0.5;
    let mut tmp = [0.0f32; MAXC];
    let tex = |x: i32, y: i32, tmp: &mut [f32; MAXC]| -> f32 {
        let xx = x.clamp(b.x0, b.x1 - 1);
        let yy = y.clamp(b.y0, b.y1 - 1);
        for (c, t) in tmp.iter_mut().enumerate().take(n) {
            *t = src.get(xx, yy, c);
        }
        let v = match spec.texture {
            TextureChannel::None => 0.0,
            TextureChannel::Alpha => {
                if ctx.alpha {
                    tmp[n - 1]
                } else {
                    1.0
                }
            }
            TextureChannel::Luminance => luma(ctx, &tmp[..n]),
            TextureChannel::Red | TextureChannel::Green | TextureChannel::Blue => {
                let k = match spec.texture {
                    TextureChannel::Red => 0,
                    TextureChannel::Green => 1,
                    _ => 2,
                };
                if ctx.mode == photocraft_color::ColorMode::Rgb { tmp[k] } else { rgba(ctx, &tmp[..n])[k] }
            }
        };
        if spec.white_is_high { v } else { 1.0 - v }
    };
    let lights: Vec<Light> = spec.lights.to_vec();
    let mut res = src.crop(out);
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        let (x, y) = xy(out, i);
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let nrm = if spec.texture == TextureChannel::None || hscale <= 0.0 {
            [0.0, 0.0, 1.0]
        } else {
            let hx = (tex(x + 1, y, &mut tmp) - tex(x - 1, y, &mut tmp)) * 0.5 * hscale;
            let hy = (tex(x, y + 1, &mut tmp) - tex(x, y - 1, &mut tmp)) * 0.5 * hscale;
            norm3([-hx, -hy, 1.0])
        };
        let mut c = rgba(ctx, px);
        let base = [c[0], c[1], c[2]];
        let mut lit = [ambient; 3];
        let mut spc = [0.0f32; 3];
        for l in &lights {
            let lpos = [b.x0 as f32 + l.x * bw, b.y0 as f32 + l.y * bh, l.z * short];
            let (ldir, atten) = match l.kind {
                LightKind::Infinite => {
                    let (s, co) = l.angle.to_radians().sin_cos();
                    let e = l.elevation.clamp(0.0, 90.0).to_radians();
                    (norm3([co * e.cos(), -s * e.cos(), e.sin()]), 1.0)
                }
                LightKind::Point => {
                    let v = [lpos[0] - fx, lpos[1] - fy, lpos[2]];
                    let dist = (v[0] * v[0] + v[1] * v[1]).sqrt();
                    let reach = (l.radius * short).max(1.0);
                    (norm3(v), (1.0 - dist / reach).clamp(0.0, 1.0).powi(2))
                }
                LightKind::Spot => {
                    let v = [lpos[0] - fx, lpos[1] - fy, lpos[2]];
                    let ld = norm3(v);
                    let tgt = [b.x0 as f32 + l.target_x * bw, b.y0 as f32 + l.target_y * bh, 0.0];
                    let axis = norm3([tgt[0] - lpos[0], tgt[1] - lpos[1], tgt[2] - lpos[2]]);
                    let cosang = -dot3(ld, axis);
                    let outer = l.cone.clamp(1.0, 89.0).to_radians().cos();
                    let inner = (l.cone.clamp(1.0, 89.0) * (l.hotspot.clamp(0.0, 100.0) / 100.0)).to_radians().cos();
                    (ld, smoothstep(outer, inner.max(outer + 1e-4), cosang))
                }
            };
            if atten <= 0.0 {
                continue;
            }
            let inten = l.intensity.clamp(-100.0, 100.0) / 50.0 * atten;
            let ndl = dot3(nrm, ldir).max(0.0);
            let hv = norm3([ldir[0], ldir[1], ldir[2] + 1.0]);
            let s = dot3(nrm, hv).max(0.0).powf(shininess) * spec_k;
            for k in 0..3 {
                lit[k] += ndl * inten * l.color[k];
                // Metallic highlights take the surface colour; plastic ones the light's.
                let sc = l.color[k] * (1.0 - metal) + base[k] * metal;
                spc[k] += s * inten.max(0.0) * sc;
            }
        }
        for k in 0..3 {
            c[k] = ((base[k] * lit[k] + spc[k]) * expo).max(0.0);
        }
        set_rgba(ctx, px, c);
    }
    res
}

#[cfg(test)]
mod tests {
    use crate::{FilterParams, apply, output_area};
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;

    const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    const WHITE: [f32; 4] = [1.0; 4];

    /// Clouds (or Difference Clouds over `under`) on a `w`×`h` canvas, as the stored pixels.
    fn render(fmt: PixelFormat, w: i32, h: i32, seed: u32, colours: ([f32; 4], [f32; 4]), under: Option<&[f32]>) -> Vec<f32> {
        let r = Rect::new(0, 0, w, h);
        let mut s = Surface::new(fmt);
        if let Some(px) = under {
            s.fill_rect(r, px);
        }
        let p = FilterParams::Clouds { seed, difference: under.is_some(), foreground: colours.0, background: colours.1 };
        apply(&s, &p, output_area(&p, s.content_bounds(), r, None), r, None).read_region(r)
    }

    fn top_level(depth: SampleType) -> f32 {
        if depth == SampleType::U8 { 255.0 } else { 65535.0 }
    }

    /// Clouds' histogram is a bell around mid-grey that spans over half of the levels without piling
    /// up at either end: a straight stretch clamped at 0 and 1 put 1–4 % of a 512×512 render on
    /// each end (#9959).
    #[test]
    fn clouds_span_the_levels_without_clipping() {
        // The clouds' value is worked out before the mode and the depth, so one format shows the histogram.
        let (mode, depth) = (ColorMode::Rgb, SampleType::U8);
        let top = top_level(depth);
        let fmt = PixelFormat::new(mode, depth, true);
        for (w, h) in [(512, 512), (900, 240), (2400, 1200)] {
            for seed in [0, 3, 7, 18916] {
                // One seed exercises the large canvas; all seeds still run at both smaller sizes.
                if w == 2400 && seed != 0 {
                    continue;
                }
                let px = render(fmt, w, h, seed, (BLACK, WHITE), None);
                let pixels = px.chunks_exact(fmt.channels());
                let n = pixels.len() as f32;
                let (mut black, mut white, mut outer) = (0, 0, 0);
                let (mut lo, mut hi, mut sum) = (1.0f32, 0.0f32, 0.0f32);
                for pixel in pixels {
                    let value = pixel[0];
                    let level = (value * top).round();
                    black += usize::from(level == 0.0);
                    white += usize::from(level == top);
                    outer += usize::from(!(0.125..0.875).contains(&value));
                    lo = lo.min(value);
                    hi = hi.max(value);
                    sum += value;
                }

                let case = format!("{mode:?} {depth:?} {w}×{h} seed {seed}");
                let (black, white) = (black as f32 / n, white as f32 / n);
                assert!(black < 1e-4 && white < 1e-4, "{case}: clipped {black} black, {white} white");
                // The reference's single runs reach about 0.1..0.9 from 512 px up (#30229).
                assert!(hi - lo > 0.5, "{case}: spans only {lo}..{hi}");
                // Only a few big cells, so a single render's mean wanders (#30229: the
                // reference's single runs do too).
                let mean = sum / n;
                assert!((0.3..0.7).contains(&mean), "{case}: mean {mean}");
                // A flat histogram would put a quarter of the pixels in the outer eighths.
                let outer = outer as f32 / n;
                assert!(outer < 0.12, "{case}: {outer} in the outer eighths");
            }
        }
    }

    /// Clouds blend between any two colours without reaching either: no channel sits on the
    /// foreground's or background's level, and every channel stays between them.
    #[test]
    fn clouds_stay_strictly_between_any_two_colours() {
        let (fg, bg) = ([0.85, 0.2, 0.1, 1.0], [0.1, 0.55, 0.9, 1.0]);
        for (depth, seed) in [(SampleType::U8, 3), (SampleType::U16, 18916)] {
            let top = top_level(depth);
            let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
            let data = render(fmt, 512, 512, seed, (fg, bg), None);
            let px = data.as_chunks::<4>().0;
            let n = px.len() as f32;
            for k in 0..3 {
                let ends = [(fg[k] * top).round(), (bg[k] * top).round()];
                let on_end = px.iter().filter(|p| ends.contains(&(p[k] * top).round())).count() as f32 / n;
                assert!(on_end < 1e-4, "{depth:?} seed {seed} channel {k}: {on_end} on a colour's level");
                let (lo, hi) = (fg[k].min(bg[k]) - 0.5 / top, fg[k].max(bg[k]) + 0.5 / top);
                assert!(px.iter().all(|p| (lo..=hi).contains(&p[k])), "{depth:?} seed {seed} channel {k} left the colours");
            }
        }
    }

    /// Difference Clouds shares the clouds: over white with black and white they are the clouds
    /// inverted, so they don't clip either.
    #[test]
    fn difference_clouds_over_white_are_the_clouds_inverted() {
        for depth in [SampleType::U8, SampleType::U16] {
            let top = top_level(depth);
            let fmt = PixelFormat::new(ColorMode::Rgb, depth, true);
            let clouds = render(fmt, 300, 200, 5, (BLACK, WHITE), None);
            let diff = render(fmt, 300, 200, 5, (BLACK, WHITE), Some(&WHITE));
            let (clouds, diff) = (clouds.as_chunks::<4>().0, diff.as_chunks::<4>().0);
            for (c, d) in clouds.iter().zip(diff) {
                // Both round to the nearest level, so they can sum to one level more or less (the
                // margin is for f32 rounding at exactly one level).
                assert!((c[0] + d[0] - 1.0).abs() <= 1.0 / top + 1e-6, "{depth:?}: {} + {} ≠ 1", c[0], d[0]);
                assert_eq!(d[3], 1.0);
            }
            assert!(diff.iter().all(|p| (p[0] * top).round() != 0.0 && (p[0] * top).round() != top), "{depth:?}: clipped");
        }
    }
}

#[cfg(test)]
mod clouds_tests {
    use super::{FINEST_CELL, Lattice, cloud_scale, clouds_at, clouds_value, fitted_cells, tile_period, wrap_cells};
    use crate::image::Image;
    use crate::{Ctx, FilterParams};
    use photocraft_geom::Rect;

    /// The mean jump between neighbouring values across the wrap seam and inside the pattern.
    fn jumps(w: u32, h: u32) -> (f32, f32) {
        let scale = cloud_scale(w, h);
        let period = (tile_period(w), tile_period(h));
        let v = |x: u32, y: u32| clouds_value(x as f32, y as f32, scale, 7, period);
        let seam = (0..h).map(|y| (v(w - 1, y) - v(0, y)).abs()).sum::<f32>() / h as f32;
        let inside = (0..h).map(|y| (v(w / 2, y) - v(w / 2 + 1, y)).abs()).sum::<f32>() / h as f32;
        (seam, inside)
    }

    /// [`jumps`] down the columns: across the seam from the last row to the first, and inside.
    fn row_jumps(w: u32, h: u32) -> (f32, f32) {
        let scale = cloud_scale(w, h);
        let period = (tile_period(w), tile_period(h));
        let v = |x: u32, y: u32| clouds_value(x as f32, y as f32, scale, 7, period);
        let seam = (0..w).map(|x| (v(x, h - 1) - v(x, 0)).abs()).sum::<f32>() / w as f32;
        let inside = (0..w).map(|x| (v(x, h / 2) - v(x, h / 2 + 1)).abs()).sum::<f32>() / w as f32;
        (seam, inside)
    }

    /// #8999: like Photoshop's, Clouds on a 256 × 256 image tile: the last column runs on into
    /// the first as smoothly as neighbouring columns do (Filter › Other › Offset shows no seam).
    /// At 300 × 200 Photoshop's don't, and neither do these.
    #[test]
    fn clouds_tile_at_power_of_two_sizes() {
        let (seam, inside) = jumps(256, 256);
        assert!(seam < inside * 3.0 + 0.01, "seam {seam} vs {inside}");
        let (seam, inside) = row_jumps(256, 256);
        assert!(seam < inside * 3.0 + 0.01, "bottom row into the top: seam {seam} vs {inside}");
        let (seam, inside) = jumps(300, 200);
        assert!(seam > inside * 3.0, "300 × 200 doesn't tile: seam {seam} vs {inside}");
        assert_eq!(tile_period(256), Some(256));
        assert_eq!(tile_period(300), None);
        assert_eq!(tile_period(1), None);
    }

    /// Tiling only changes power-of-two sizes and multiples of 128 px: at 300 × 200 no octave
    /// wraps along either axis and no cells are fitted. (Before #30229 this pinned upstream's
    /// values from before #8999; the noise scale changed every value.)
    #[test]
    fn clouds_at_other_sizes_do_not_wrap() {
        let (w, h) = (300u32, 200u32);
        let scale = cloud_scale(w, h);
        let period = (tile_period(w), tile_period(h));
        assert_eq!(period, (None, None));
        assert_eq!((fitted_cells(period.0, scale), fitted_cells(period.1, scale)), (None, None));
        assert!((0..8).all(|o| wrap_cells(period.0, scale, o).is_none() && wrap_cells(period.1, scale, o).is_none()));
        let (seam, inside) = jumps(w, h);
        assert!(seam > inside * 3.0, "300 × 200 keeps its seam: {seam} vs {inside}");
    }

    /// 640 × 2047: a 640 px width that doesn't hold a whole number of the 256 px coarsest cells
    /// (2.5), so its cells along x are fitted to three per 640 px and it tiles left to right (#30230).
    /// Down the 2047 px side nothing wraps. (Before #30229 this was 512 × 2047, whose 511.75 px
    /// cells nearly fit; the cells are powers of two now, so that case is gone, and the pinned
    /// values of the first column went with the noise scale.)
    #[test]
    fn clouds_whose_lattice_does_not_fit_tile() {
        let (w, h) = (640u32, 2047u32);
        let scale = cloud_scale(w, h);
        assert_eq!(scale, 1024, "coarsest cells of 256 px");
        let period = (tile_period(w), tile_period(h));
        assert_eq!(period, (Some(640), None));
        assert_eq!(wrap_cells(period.0, scale, 0), None, "the coarsest octave doesn't fit as it is");
        assert_eq!(fitted_cells(period.0, scale), Some((3, 640)));
        assert_eq!(fitted_cells(Some(128), cloud_scale(128, 1024)), Some((2, 128)), "never a single cell");
        assert_eq!(fitted_cells(Some(128), cloud_scale(128, 2048)), Some((2, 128)), "never a single cell");
        assert_eq!(wrap_cells(Some(256), cloud_scale(256, 1024), 0), Some(1), "one 256 px cell across");
        assert_eq!(fitted_cells(Some(256), cloud_scale(256, 1024)), Some((2, 256)), "so two fitted ones");
        assert_eq!(fitted_cells(Some(512), cloud_scale(512, 1024)), None, "two fit as they are");
        let (seam, inside) = jumps(w, h);
        assert!(seam < inside * 3.0 + 0.01, "seam {seam} vs {inside}");
        let (seam, inside) = row_jumps(w, h);
        assert!(seam > inside * 3.0, "2047 px down keeps its seam: {seam} vs {inside}");
    }

    /// Sizes where a side holds a single coarsest cell, fitted sides, and plain ones: no octave wraps a
    /// single lattice cell along an axis (both of its lines would get the same hash and leave that
    /// octave flat along it), and no octave's cell along a fitted axis drops below [`FINEST_CELL`].
    #[test]
    fn no_octave_is_flat_or_finer_than_the_finest_cell() {
        for (w, h) in [
            (256, 512),
            (256, 1024),
            (128, 256),
            (128, 511),
            (128, 512),
            (128, 2048),
            (64, 128),
            (128, 64),
            (64, 256),
            (256, 64),
            (32, 256),
            (640, 2047),
            (256, 256),
            (384, 256),
        ] {
            let scale = cloud_scale(w, h);
            let lattice = Lattice::new(scale, (tile_period(w), tile_period(h)));
            for o in 0..lattice.octaves as usize {
                let (wx, wy) = lattice.wraps[o];
                assert!(wx != Some(1) && wy != Some(1), "{w} × {h}, octave {o}: one cell along an axis ({wx:?}, {wy:?})");
                let (fx, fy) = lattice.freqs[o];
                assert!(fx <= 1.0 / FINEST_CELL as f32 && fy <= 1.0 / FINEST_CELL as f32, "{w} × {h}, octave {o}: cells of {} × {} px", 1.0 / fx, 1.0 / fy);
            }
        }
    }

    /// A 2 px side holds a single cell of [`FINEST_CELL`] px: it wraps two cells of 1 px, so the
    /// clouds still vary along it (its two columns or rows differ) and still tile there.
    #[test]
    fn a_two_pixel_side_is_not_flat() {
        for (w, h) in [(2u32, 2u32), (2, 4), (4, 2), (2, 5)] {
            let scale = cloud_scale(w, h);
            let lattice = Lattice::new(scale, (tile_period(w), tile_period(h)));
            for (o, (wx, wy)) in lattice.wraps.iter().take(lattice.octaves as usize).enumerate() {
                assert!(*wx != Some(1) && *wy != Some(1), "{w} × {h}, octave {o}: one cell along an axis ({wx:?}, {wy:?})");
            }
            let v = |x: u32, y: u32| clouds_at(x as f32, y as f32, &lattice, 7);
            if w == 2 {
                assert_eq!(lattice.wraps[0].0, Some(2), "{w} × {h}: two cells across");
                assert!((0..h).any(|y| v(0, y) != v(1, y)), "{w} × {h}: flat across");
            }
            if h == 2 {
                assert_eq!(lattice.wraps[0].1, Some(2), "{w} × {h}: two cells down");
                assert!((0..w).any(|x| v(x, 0) != v(x, 1)), "{w} × {h}: flat down");
            }
        }
    }

    /// 256 × 512: the coarsest cells are 256 px, so the 256 px width held one of them and the
    /// largest octave (about 42 % of the weight) only varied down the image. With two fitted cells
    /// it varies across too: 128 px apart, values differ about as much along x as along y.
    #[test]
    fn a_side_that_holds_one_coarse_cell_still_varies_along_it() {
        let (w, h) = (256u32, 512u32);
        let scale = cloud_scale(w, h);
        let lattice = Lattice::new(scale, (tile_period(w), tile_period(h)));
        let (mut along_x, mut along_y) = (0.0f32, 0.0f32);
        for y in (0..384).step_by(8) {
            for x in (0..128).step_by(4) {
                let v = clouds_at(x as f32, y as f32, &lattice, 7);
                along_x += (clouds_at((x + 128) as f32, y as f32, &lattice, 7) - v).abs();
                along_y += (clouds_at(x as f32, (y + 128) as f32, &lattice, 7) - v).abs();
            }
        }
        eprintln!("256 x 512: along x {along_x}, along y {along_y}");
        assert_eq!(fitted_cells(tile_period(w), scale), Some((2, 256)));
        assert!(along_x > along_y * 0.75, "along x {along_x} vs along y {along_y}");
    }

    /// #8999 through the renderer: Filter › Render › Clouds on 256 × 256 bounds (away from the
    /// canvas origin) tiles left to right and top to bottom, so the period comes from the bounds
    /// and reaches the noise, not only when a test hands `clouds_value` one.
    #[test]
    fn rendered_clouds_tile_left_to_right_and_top_to_bottom() {
        let bounds = Rect::new(40, -20, 296, 236);
        let ctx = Ctx { bounds, mode: photocraft_color::ColorMode::Rgb, alpha: true };
        let params = FilterParams::Clouds { seed: 7, difference: false, foreground: [0.0, 0.0, 0.0, 1.0], background: [1.0; 4] };
        let out = crate::kernel(&params, &Image::new(bounds, 4), bounds, &ctx);
        assert_eq!(out.len(), 256 * 256 * 4);
        let v = |x: usize, y: usize| out[(y * 256 + x) * 4];
        let mean = |d: &dyn Fn(usize) -> f32| (0..256).map(d).sum::<f32>() / 256.0;
        let seam = mean(&|y| (v(255, y) - v(0, y)).abs());
        let inside = mean(&|y| (v(128, y) - v(129, y)).abs());
        assert!(inside > 0.0 && seam < inside * 3.0 + 0.01, "right edge into the left: seam {seam} vs {inside}");
        let seam = mean(&|x| (v(x, 255) - v(x, 0)).abs());
        let inside = mean(&|x| (v(x, 128) - v(x, 129)).abs());
        assert!(inside > 0.0 && seam < inside * 3.0 + 0.01, "bottom row into the top: seam {seam} vs {inside}");
    }
}
