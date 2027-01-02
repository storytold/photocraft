//! Photoshop gradient appearance → dense linear stops.
//!
//! Photoshop interpolates gradient colours with a *Smoothness* setting (0–100 %) and, since the
//! 2023 releases, an interpolation *method* (Smooth / Perceptual / Linear / Classic). The compositors
//! interpolate stops linearly in sRGB, so on import we sample Photoshop's curve into dense stops.
//! The model was fitted to Photoshop's own composites in the test corpus (clean-room, from
//! pixels): Smoothness blends linear interpolation with a Catmull-Rom spline through the stop
//! colours (end tangents at half the chord slope); Perceptual interpolates in Oklab, Linear in
//! linear light, Classic in sRGB. Stop midpoints remap each segment piecewise-linearly.
//! Smooth (Photoshop's default since 2024) goes straight across each segment in Oklab with its own
//! easing, measured on Photoshop 27.11 (scripted gradients, sampled every 8 px on three colour
//! pairs: the same curve for each pair, and Smoothness doesn't change it). The curve fits no simple
//! formula, so it is kept as the measured table [`SMOOTH_EASE`].

use photocraft_color::{Color, ColorMode};
use photocraft_compose::gradient_fill::color_at_origin;

/// Photoshop's gradient interpolation methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Classic,
    Perceptual,
    Linear,
    Smooth,
    /// No interpolation: each stop's colour holds up to the next stop (#12004).
    Stripes,
}

impl Method {
    /// The method a command names (`classic`, `perceptual`, `linear`, `smooth`, `stripes`);
    /// `None` otherwise.
    pub fn from_name(name: &str) -> Option<Method> {
        [("classic", Method::Classic), ("perceptual", Method::Perceptual), ("linear", Method::Linear), ("smooth", Method::Smooth), ("stripes", Method::Stripes)]
            .into_iter()
            .find_map(|(known, method)| name.eq_ignore_ascii_case(known).then_some(method))
    }
    pub(crate) fn from_code(code: Option<&[u8]>) -> Method {
        match code {
            Some(b"Perc") => Method::Perceptual,
            Some(b"Lnr ") => Method::Linear,
            Some(b"Smoo") => Method::Smooth,
            _ => Method::Classic,
        }
    }
}

fn lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn enc(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    linear_to_oklab(rgb.map(lin))
}

fn linear_to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn from_oklab(p: [f32; 3]) -> [f32; 3] {
    oklab_to_linear(p).map(enc)
}

/// Linear sRGB of an Oklab colour, outside 0..=1 when sRGB can't show it.
fn oklab_to_linear(p: [f32; 3]) -> [f32; 3] {
    let l = (p[0] + 0.396_337_78 * p[1] + 0.215_803_76 * p[2]).powi(3);
    let m = (p[0] - 0.105_561_346 * p[1] - 0.063_854_17 * p[2]).powi(3);
    let s = (p[0] - 0.089_484_18 * p[1] - 1.291_485_5 * p[2]).powi(3);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

fn into_space(m: Method, rgb: [f32; 3]) -> [f32; 3] {
    match m {
        Method::Classic | Method::Stripes => rgb,
        Method::Linear => rgb.map(lin),
        Method::Perceptual | Method::Smooth => to_oklab(rgb),
    }
}

fn out_of_space(m: Method, p: [f32; 3]) -> [f32; 3] {
    match m {
        Method::Classic | Method::Stripes => p.map(|v| v.clamp(0.0, 1.0)),
        Method::Linear => p.map(enc),
        Method::Perceptual | Method::Smooth => from_oklab(p),
    }
}

/// Smooth's progress across a segment at u = 0, 1/16, …, 1 (Photoshop 27.11, measured as the
/// position along the Oklab line between the two stop colours).
const SMOOTH_EASE: [f32; 17] = [0.0, 0.0438, 0.099, 0.1644, 0.2303, 0.2988, 0.3667, 0.433, 0.4974, 0.5642, 0.6302, 0.6985, 0.7656, 0.8333, 0.8945, 0.9517, 1.0];

fn smooth_ease(u: f32) -> f32 {
    let x = u.clamp(0.0, 1.0) * 16.0;
    let i = (x.floor() as usize).min(15);
    let (a, b) = (SMOOTH_EASE.get(i).copied().unwrap_or(0.0), SMOOTH_EASE.get(i + 1).copied().unwrap_or(1.0));
    a + (b - a) * (x - i as f32)
}

/// Colour at `t` for sorted stops (positions in 0..1) in `m`'s space.
fn eval(stops: &[(f32, [f32; 3])], mids: &[f32], smooth: f32, t: f32, m: Method) -> [f32; 3] {
    let n = stops.len();
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return [0.0; 3] };
    // A lone stop (even at a NaN position, which neither test below catches) is the colour.
    if t <= first.0 || n < 2 {
        return first.1;
    }
    if t >= last.0 {
        return last.1;
    }
    // From here `stops[i + 1]` and the tangents' `n - 2` are in range: `i < n - 1` and `n >= 2`.
    let i = stops.windows(2).position(|w| t >= w[0].0 && t <= w[1].0).unwrap_or(0);
    eval_in(stops, mids, smooth, i, t, m)
}

/// [`eval`] inside segment `i` (`i + 1 < stops.len()`), for a caller that already walks the segments.
fn eval_in(stops: &[(f32, [f32; 3])], mids: &[f32], smooth: f32, i: usize, t: f32, m: Method) -> [f32; 3] {
    let n = stops.len();
    let (t0, t1) = (stops[i].0, stops[i + 1].0);
    let h = (t1 - t0).max(1e-6);
    let mut u = (t - t0) / h;
    // Midpoint: where the segment reaches 50 % (default 0.5 = identity).
    let mid = mids.get(i).copied().unwrap_or(0.5).clamp(0.05, 0.95);
    u = if u <= mid { 0.5 * u / mid } else { 0.5 + 0.5 * (u - mid) / (1.0 - mid) };
    let (p0, p1) = (stops[i].1, stops[i + 1].1);
    if m == Method::Smooth {
        let e = smooth_ease(u);
        return std::array::from_fn(|c| p0[c] + (p1[c] - p0[c]) * e);
    }
    // Catmull-Rom tangents per unit t; the ends use half the chord slope.
    let tangent = |k: usize| -> [f32; 3] {
        let (a, b) = match k {
            0 => (0, 1),
            k if k == n - 1 => (n - 2, n - 1),
            k => (k - 1, k + 1),
        };
        let d = (stops[b].0 - stops[a].0).max(1e-6);
        let half = if k == 0 || k == n - 1 { 0.5 } else { 1.0 };
        std::array::from_fn(|c| (stops[b].1[c] - stops[a].1[c]) / d * half)
    };
    let (m0, m1) = (tangent(i), tangent(i + 1));
    let (u2, u3) = (u * u, u * u * u);
    let (h00, h10, h01, h11) = (2.0 * u3 - 3.0 * u2 + 1.0, u3 - 2.0 * u2 + u, -2.0 * u3 + 3.0 * u2, u3 - u2);
    std::array::from_fn(|c| {
        let linear = p0[c] + (p1[c] - p0[c]) * u;
        let spline = h00 * p0[c] + h10 * h * m0[c] + h01 * p1[c] + h11 * h * m1[c];
        let value = linear + (spline - linear) * smooth;
        // Catmull-Rom tangents can overshoot neighboring stops, turning even a flat segment into
        // a dip. Smoothness should bend the ramp without inventing colours outside this segment.
        let (lo, hi) = (p0[c].min(p1[c]), p0[c].max(p1[c]));
        if lo.is_finite() && hi.is_finite() { value.clamp(lo, hi) } else { value }
    })
}

impl Method {
    /// Its name in a [`photocraft_doc::adjust::GradientSource`] and in commands.
    pub fn name(self) -> &'static str {
        match self {
            Method::Classic => "classic",
            Method::Perceptual => "perceptual",
            Method::Linear => "linear",
            Method::Smooth => "smooth",
            Method::Stripes => "stripes",
        }
    }

    /// Its four-character code in a PSD gradient (`None` for Classic, which older blocks imply).
    /// Stripes has no known code either, so a PSD saves its render stops, not its record ([`psd_source`]).
    pub(crate) fn code(self) -> Option<&'static [u8; 4]> {
        match self {
            Method::Classic | Method::Stripes => None,
            Method::Perceptual => Some(b"Perc"),
            Method::Linear => Some(b"Lnr "),
            Method::Smooth => Some(b"Smoo"),
        }
    }
}

/// A Gradient Map's kept Photoshop gradient (#8351) baked into the dense linear sRGB stops the
/// compositors render. Hostile values (from a file or a command) are clamped: locations and
/// Smoothness to 0..1, midpoints to 0.05..0.95, a missing midpoint is the middle.
pub fn bake_source(src: &photocraft_doc::adjust::GradientSource) -> Vec<(f32, [f32; 3])> {
    let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let mut stops: Vec<(f32, Color)> = src.stops.iter().map(|(t, c)| (unit(*t), Color::rgba(unit(c[0]), unit(c[1]), unit(c[2]), 1.0))).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mids: Vec<f32> =
        (0..stops.len().saturating_sub(1)).map(|k| src.midpoints.get(k).copied().filter(|m| m.is_finite()).map_or(0.5, |m| m.clamp(0.05, 0.95))).collect();
    let method = Method::from_name(&src.method).unwrap_or(Method::Classic);
    bake(stops, &mids, unit(src.smoothness), method).into_iter().map(|(t, c)| (t, c.to_rgb())).collect()
}

/// Clamps a hostile unit value (from a file or a command) to `0..=1`; NaN is 0.
fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// One midpoint per segment between `n` stops: the given ones clamped to `0.05..=0.95`, a
/// missing or non-finite one halfway.
fn segment_mids(mids: &[f32], n: usize) -> Vec<f32> {
    (0..n.saturating_sub(1)).map(|k| segment_mid(mids, k)).collect()
}

fn segment_mid(mids: &[f32], k: usize) -> f32 {
    mids.get(k).copied().filter(|m| m.is_finite()).map_or(0.5, |m| m.clamp(0.05, 0.95))
}

/// The [`Method`] a kept gradient names (`None` for an unknown name).
pub fn interpolation_method(src: &photocraft_doc::effects::GradientInterpolation) -> Option<Method> {
    Method::from_name(&src.method)
}

/// A kept Photoshop gradient (Gradient Overlay or Gradient Fill layer, #13557) baked into the
/// dense linear stops the compositors render. Hostile values are clamped: locations to `0..=1`,
/// Smoothness to `0..=100`, midpoints to `0.05..=0.95` (a missing one is halfway); an unknown
/// method is Classic.
pub fn bake_interpolation(src: &photocraft_doc::effects::GradientInterpolation) -> Vec<(f32, Color)> {
    let mut stops: Vec<(f32, Color)> = src.stops.iter().map(|(t, c)| (unit(*t), *c)).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mids = segment_mids(&src.midpoints, stops.len());
    let smooth = interpolation_smoothness(src);
    bake(stops, &mids, smooth, interpolation_method(src).unwrap_or(Method::Classic))
}

/// The opacity stops of a kept Photoshop gradient baked as [`bake_interpolation`] bakes its
/// colours; `None` when it records no opacity stops of its own.
pub fn bake_interpolation_opacity(src: &photocraft_doc::effects::GradientInterpolation) -> Option<Vec<(f32, f32)>> {
    let (stops, mids) = opacity_segments(src)?;
    let smooth = interpolation_smoothness(src);
    Some(bake_opacity(stops, &mids, smooth, interpolation_method(src).unwrap_or(Method::Classic)))
}

/// [`bake_interpolation_opacity`] for a fill layer (#27126): Smooth with its midpoints halfway fades along the Gradient
/// tool's curve ([`bake_smooth_opacity`]), at every Smoothness, as Smooth's colours do. Every stop keeps its opacity
/// ([`merge_stops`]). Layer effects and other midpoints were not measured and keep the shared curve.
pub fn bake_fill_opacity(src: &photocraft_doc::effects::GradientInterpolation) -> Option<Vec<(f32, f32)>> {
    let (stops, mids) = opacity_segments(src)?;
    if !fades_smoothly(interpolation_method(src), &mids) {
        return bake_interpolation_opacity(src);
    }
    let samples = bake_smooth_opacity(stops.clone(), &mids);
    if constant_opacity(&stops) {
        return Some(samples);
    }
    let mut baked = Vec::with_capacity(samples.len() + stops.len());
    merge_stops(&mut baked, samples, &stops);
    Some(baked)
}

/// The GPU canvas leaves a gradient whose stops are nearer to each other than this to the CPU.
const STOP_STEP: f32 = 1.0 / 4095.0;

/// Puts `samples` of a curve and the `stops` it goes through (both in location order) into `baked` as one list. The samples
/// alone would lose the opacity of a stop between two of them, and draw several stops at one place, a hard edge, as a short
/// ramp. A sample within [`STOP_STEP`] of a stop gives way to it. Adds at most one entry per stop, and goes over both lists
/// once: a file can hold any number of stops.
fn merge_stops(baked: &mut Vec<(f32, f32)>, samples: impl IntoIterator<Item = (f32, f32)>, stops: &[(f32, f32)]) {
    let mut places = stops.chunk_by(|a, b| a.0 == b.0).filter_map(|together| Some((*together.first()?, *together.last()?))).peekable();
    for sample in samples {
        let mut gives_way = false;
        while let Some((before, after)) = places.next_if(|(stop, _)| stop.0 - sample.0 < STOP_STEP) {
            gives_way |= sample.0 - before.0 < STOP_STEP;
            baked.push((before.0, clamp_opacity(before.1)));
            if before.1 != after.1 {
                baked.push((after.0, clamp_opacity(after.1)));
            }
        }
        if !gives_way {
            baked.push(sample);
        }
    }
}

/// Whether a fill layer with `method` and these opacity midpoints fades along [`bake_smooth_opacity`]'s curve. A save
/// rounds a midpoint to whole percent, so one that it writes as 50 % is halfway here, too.
fn fades_smoothly(method: Option<Method>, mids: &[f32]) -> bool {
    method == Some(Method::Smooth) && mids.iter().all(|m| (m * 100.0).round() == 50.0)
}

/// Opacity stops in location order and the midpoint of each segment between them.
type OpacitySegments = (Vec<(f32, f32)>, Vec<f32>);

/// `src`'s own opacity stops.
fn opacity_segments(src: &photocraft_doc::effects::GradientInterpolation) -> Option<OpacitySegments> {
    if src.opacity_stops.is_empty() {
        return None;
    }
    let mut stops: Vec<(f32, f32)> = src.opacity_stops.iter().map(|(t, o)| (unit(*t), unit(*o))).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mids = segment_mids(&src.opacity_midpoints, stops.len());
    Some((stops, mids))
}

/// Whether `stops` (and `opacity`) are still `src` baked: a writer saves Photoshop's own gradient
/// only then, and the render stops when something replaced them without updating the record.
/// Opacity stops that are all 100 % count as none; a gradient without opacity stops of its own
/// is opaque, so translucent render opacity no longer matches it (a writer would save that
/// opacity under the kept method, and the next read would bake it differently).
/// The opacity may follow a fill layer's curve ([`bake_fill_opacity`]) or the shared one, which layer effects and fill
/// layers saved before #27126 hold.
pub fn interpolation_matches(src: &photocraft_doc::effects::GradientInterpolation, stops: &[(f32, Color)], opacity: &[(f32, f32)]) -> bool {
    is_baked_from(src, stops, opacity) && colour_alpha_round_trips(src)
}

/// Whether `stops` (and `opacity`) are `src` baked, whether or not a save could keep the record
/// ([`interpolation_matches`] also asks that the stop colours' alpha survive a PSD round trip). For a caller that changes
/// the colours and bakes them again, which needs the rendered stops to follow the record, not the file format.
pub fn is_baked_from(src: &photocraft_doc::effects::GradientInterpolation, stops: &[(f32, Color)], opacity: &[(f32, f32)]) -> bool {
    src.stops.len() >= 2
        && interpolation_method(src).is_some()
        && same_stops(&bake_interpolation(src), stops)
        && (opacity_matches(bake_interpolation_opacity(src).as_deref(), opacity) || opacity_matches(bake_fill_opacity(src).as_deref(), opacity))
}

/// The kept gradient a PSD writer saves in place of the render stops: `src` while they are still it baked
/// (`matches`, [`interpolation_matches`] or a variant for effects and fills). Never Stripes: it has no PSD code, so its
/// record would reopen as a Classic ramp.
pub(crate) fn psd_source<'a>(
    src: Option<&'a photocraft_doc::effects::GradientInterpolation>,
    stops: &[(f32, Color)],
    opacity: &[(f32, f32)],
    matches: impl Fn(&photocraft_doc::effects::GradientInterpolation, &[(f32, Color)], &[(f32, f32)]) -> bool,
) -> Option<&'a photocraft_doc::effects::GradientInterpolation> {
    src.filter(|src| interpolation_method(src) != Some(Method::Stripes) && matches(src, stops, opacity))
}

/// The locations of stops in a PSD's 4096ths, one per stop in the order given. Each is the stop's position rounded to
/// the nearest 4096th. A stop that lies before the next one stays before it when it can: rounding both onto one
/// location would make the later colour win and lose the earlier one, as a Stripes gradient's hold stop (at
/// [`STRIPE_STEP`] before the next stop, or before the end) would. The earlier stop moves down by one 4096th, and only
/// where the rounded locations collide, so stops that stay apart keep their rounded location. No stop moves further
/// than that from its rounded location: where stops crowd closer than the file can hold, some share a location rather
/// than spreading along the gradient. Stops at the same position share a location. A hard step (stops at one position)
/// before the end stays before it: a Stripes gradient's last step sits at [`STRIPE_STEP`] before the end, and on the
/// end the step's first colour would win over its last.
pub(crate) fn psd_locations(ts: &[f32]) -> Vec<i32> {
    let rounded: Vec<i32> = ts.iter().map(|t| (t * 4096.0).round() as i32).collect();
    let mut at = rounded.clone();
    // The furthest up each stop may move.
    let mut top: Vec<i32> = rounded.iter().map(|r| r.saturating_add(1).min(4096)).collect();
    let mut order: Vec<usize> = (0..ts.len()).collect();
    order.sort_by(|a, b| ts[*a].total_cmp(&ts[*b]));
    for w in order.windows(2) {
        if ts[w[0]] == ts[w[1]] && ts[w[0]] < 1.0 {
            for i in [w[0], w[1]] {
                at[i] = at[i].min(4095);
                top[i] = top[i].min(4095);
            }
        }
    }
    for w in order.windows(2).rev() {
        let (a, b) = (w[0], w[1]);
        if ts[a] <= ts[b] {
            // A stop never moves past what a later one may.
            top[a] = top[a].min(top[b]);
        }
        if ts[a] == ts[b] {
            at[a] = at[b];
        } else if ts[a] < ts[b] && at[a] >= at[b] {
            at[a] = (at[b] - 1).max(rounded[a].saturating_sub(1)).max(0);
        }
    }
    // Where the stops crowd the start, the later ones move up instead.
    for w in order.windows(2) {
        let (a, b) = (w[0], w[1]);
        if ts[a] == ts[b] {
            at[b] = at[a];
        } else if ts[a] < ts[b] && at[b] <= at[a] {
            at[b] = (at[a] + 1).min(top[b]);
        }
    }
    at
}

/// [`interpolation_matches`] for a layer effect and for the fill and stroke a shape stores itself: a file's record gives
/// them the shared opacity curve, so one whose stops follow a fill layer's curve must be saved with those stops (#27126).
pub fn shared_interpolation_matches(src: &photocraft_doc::effects::GradientInterpolation, stops: &[(f32, Color)], opacity: &[(f32, f32)]) -> bool {
    interpolation_matches(src, stops, opacity) && (constant_opacity(&src.opacity_stops) || opacity_matches(bake_interpolation_opacity(src).as_deref(), opacity))
}

/// [`interpolation_matches`] for a shape whose fill is saved beside its path, where it is read as a fill layer's: its
/// record gives the fill layer's curve, so a fill with the ramp that shapes store must be saved with its stops (#27126).
pub fn fill_interpolation_matches(src: &photocraft_doc::effects::GradientInterpolation, stops: &[(f32, Color)], opacity: &[(f32, f32)]) -> bool {
    interpolation_matches(src, stops, opacity) && (constant_opacity(&src.opacity_stops) || opacity_matches(bake_fill_opacity(src).as_deref(), opacity))
}

/// Whether the alpha of `src`'s stop colours survives a save under the kept record: without opacity stops of its own,
/// a writer stores that alpha as opacity stops, which the next read bakes with the record's method and Smoothness.
/// The rendered alpha is what [`bake_interpolation`] gives (the nearest stop's for a baked gradient, linear between
/// the stops otherwise); Linear and Perceptual bend the read-back opacity (0.25 comes back near 0.14) and Smooth reads
/// it back linearly, so such a gradient is saved as its render stops instead.
fn colour_alpha_round_trips(src: &photocraft_doc::effects::GradientInterpolation) -> bool {
    if !src.opacity_stops.is_empty() || src.stops.iter().all(|(_, c)| c.alpha >= 1.0 - 1e-4) {
        return true;
    }
    let mut alphas: Vec<(f32, f32)> = src.stops.iter().map(|(t, c)| (unit(*t), unit(c.alpha))).collect();
    alphas.sort_by(|a, b| a.0.total_cmp(&b.0));
    let smooth = interpolation_smoothness(src);
    let read_back = bake_opacity(alphas, &[], smooth, interpolation_method(src).unwrap_or(Method::Classic));
    let rendered: Vec<(f32, f32)> = bake_interpolation(src).iter().map(|(t, c)| (*t, c.alpha)).collect();
    alpha_curves_match(&read_back, &rendered)
}

fn alpha_curves_match(read_back: &[(f32, f32)], rendered: &[(f32, f32)]) -> bool {
    // Both are read linearly between their points; compare them at every point of either.
    let at = |stops: &[(f32, f32)], t: f32| -> f32 {
        let i = stops.partition_point(|a| a.0 < t);
        match (i.checked_sub(1).and_then(|k| stops.get(k)), stops.get(i)) {
            (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0),
            (_, Some(b)) => b.1,
            (Some(a), None) => a.1,
            (None, None) => 1.0,
        }
    };
    read_back.iter().chain(rendered).all(|(t, _)| (at(read_back, *t) - at(rendered, *t)).abs() < 1e-3)
}

/// Failure to reserve retained-gradient preparation. No diagnostic string or partial output is allocated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrepareError {
    SizeOverflow,
    BudgetExceeded,
    NotEnoughMemory,
    /// A later source has more stops than this workspace was prepared to hold.
    CapacityExceeded,
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SizeOverflow => "gradient preparation size overflowed",
            Self::BudgetExceeded => "gradient preparation exceeds its memory budget",
            Self::NotEnoughMemory => "not enough memory to prepare the gradient",
            Self::CapacityExceeded => "gradient stop counts exceed the prepared workspace",
        })
    }
}
impl std::error::Error for PrepareError {}

/// Reusable, fallibly reserved retained-gradient baking workspace. This does not clone a Fill or
/// decide Mode conversion's color-model/order rules. The caller converts its own colors and then
/// borrows the rebaked output. `matches` always describes the original preparation inputs.
/// The byte budget covers gradient buffers. Color conversions retain the legacy color-management
/// behavior, including possible first-use initialization of fixed built-in CMYK transforms.
#[derive(Debug)]
pub struct PreparedInterpolation {
    matched: bool,
    color_limit: usize,
    opacity_limit: usize,
    color_order: Vec<(usize, (f32, Color))>,
    colors: Vec<(f32, Color)>,
    points: Vec<(f32, [f32; 3])>,
    mids: Vec<f32>,
    opacity_order: Vec<(usize, (f32, f32))>,
    opacities: Vec<(f32, f32)>,
    opacity_output: Vec<(f32, f32)>,
    output: Vec<(f32, Color)>,
    rendered_alpha: Vec<(f32, f32)>,
}

#[cfg(test)]
thread_local! {
    static PREPARE_FAIL_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn prepare_capacity<T>(count: usize) -> Result<Vec<T>, PrepareError> {
    #[cfg(test)]
    if PREPARE_FAIL_AFTER.with(|remaining| match remaining.get() {
        Some(0) => {
            remaining.set(None);
            true
        }
        Some(n) => {
            remaining.set(Some(n - 1));
            false
        }
        None => false,
    }) {
        return Err(PrepareError::NotEnoughMemory);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|_| PrepareError::NotEnoughMemory)?;
    Ok(out)
}

impl PreparedInterpolation {
    /// Requested backing-buffer bytes, excluding allocator bookkeeping and the borrowed source.
    /// All nine buffers coexist; the budget includes both output and reusable sorting/baking scratch.
    pub fn required_bytes(colors: usize, opacity: usize) -> Result<usize, PrepareError> {
        let largest = colors.max(opacity);
        let mut bytes = 0usize;
        for (count, width) in [
            (colors, std::mem::size_of::<(usize, (f32, Color))>()),
            (colors, std::mem::size_of::<(f32, Color)>()),
            (largest, std::mem::size_of::<(f32, [f32; 3])>()),
            (largest.saturating_sub(1), std::mem::size_of::<f32>()),
            (largest, std::mem::size_of::<(usize, (f32, f32))>()),
            (largest, std::mem::size_of::<(f32, f32)>()),
            (largest.max(97).saturating_add(opacity), std::mem::size_of::<(f32, f32)>()),
            (colors.max(97), std::mem::size_of::<(f32, Color)>()),
            (colors.max(97), std::mem::size_of::<(f32, f32)>()),
        ] {
            bytes = bytes.checked_add(count.checked_mul(width).ok_or(PrepareError::SizeOverflow)?).ok_or(PrepareError::SizeOverflow)?;
        }
        // Vec allocations must also fit isize, including on wasm32.
        if bytes > isize::MAX as usize {
            return Err(PrepareError::SizeOverflow);
        }
        Ok(bytes)
    }

    pub fn matches(&self) -> bool {
        self.matched
    }

    /// Rebake changed colors using already-reserved buffers. No preparation-buffer allocation,
    /// method String clone, stable-sort scratch, or capacity growth occurs here. The returned
    /// slice lasts until reuse; existing color-management initialization is described on the type.
    pub fn bake_converted(&mut self, source: &photocraft_doc::effects::GradientInterpolation) -> Result<&[(f32, Color)], PrepareError> {
        if source.stops.len() > self.color_limit || source.opacity_stops.len() > self.opacity_limit {
            return Err(PrepareError::CapacityExceeded);
        }
        self.color_order.clear();
        self.color_order.extend(source.stops.iter().enumerate().map(|(i, (t, c))| (i, (unit(*t), *c))));
        // The original index makes equal positions stable without allocating sort scratch.
        self.color_order.sort_unstable_by(|a, b| a.1.0.total_cmp(&b.1.0).then(a.0.cmp(&b.0)));
        self.colors.clear();
        self.colors.extend(self.color_order.iter().map(|(_, stop)| *stop));
        self.mids.clear();
        self.mids.extend((0..self.colors.len().saturating_sub(1)).map(|k| segment_mid(&source.midpoints, k)));
        let method = interpolation_method(source).unwrap_or(Method::Classic);
        let smooth = interpolation_smoothness(source);
        let lab = classic_lab(&self.colors, method);
        self.output.clear();
        if !bakes_colors(self.colors.len(), &self.mids, smooth, method, lab) {
            self.output.extend_from_slice(&self.colors);
        } else {
            self.points.clear();
            self.points.extend(self.colors.iter().map(|stop| color_point(*stop, lab, method)));
            self.output
                .extend((0..=96).map(|k| color_sample(color_alpha_at(&self.colors, k as f32 / 96.0, false), &self.points, &self.mids, smooth, method, lab, k)));
            self.output.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
        }
        Ok(&self.output)
    }

    fn bake_opacity_into(&mut self, values: impl ExactSizeIterator<Item = (f32, f32)>, mids: &[f32], smooth: f32, method: Method) {
        self.opacity_order.clear();
        self.opacity_order.extend(values.enumerate());
        self.opacity_order.sort_unstable_by(|a, b| a.1.0.total_cmp(&b.1.0).then(a.0.cmp(&b.0)));
        self.opacities.clear();
        self.opacities.extend(self.opacity_order.iter().map(|(_, stop)| *stop));
        self.mids.clear();
        self.mids.extend((0..self.opacities.len().saturating_sub(1)).map(|k| segment_mid(mids, k)));
        let method = if method == Method::Smooth { Method::Classic } else { method };
        self.opacity_output.clear();
        if !bakes_opacity(self.opacities.len(), &self.mids, smooth, method) {
            self.opacity_output.extend_from_slice(&self.opacities);
        } else {
            self.points.clear();
            self.points.extend(self.opacities.iter().map(|(t, o)| (*t, [opacity_into(*o, method); 3])));
            self.opacity_output.extend((0..=96).map(|k| opacity_sample(&self.points, &self.mids, smooth, method, k)));
            self.opacity_output.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
        }
    }

    /// [`bake_fill_opacity`]'s curve for the stops and midpoints the last [`Self::bake_opacity_into`] sorted.
    fn bake_smooth_opacity_again(&mut self) {
        self.opacity_output.clear();
        if constant_opacity(&self.opacities) {
            self.opacity_output.extend(self.opacities.iter().map(|(t, o)| (*t, clamp_opacity(*o))));
            return;
        }
        self.points.clear();
        self.points.extend(self.opacities.iter().map(|(t, o)| (*t, [smooth_lightness(clamp_opacity(*o)); 3])));
        let samples = (0..=SMOOTH_SAMPLES).map(|k| smooth_opacity_sample(&self.points, &self.mids, smooth_opacity, k));
        merge_stops(&mut self.opacity_output, samples, &self.opacities);
    }
}

fn interpolation_smoothness(source: &photocraft_doc::effects::GradientInterpolation) -> f32 {
    if source.smoothness.is_finite() { source.smoothness.clamp(0.0, 100.0) / 100.0 } else { 0.0 }
}

fn opacity_matches(actual: Option<&[(f32, f32)]>, opacity: &[(f32, f32)]) -> bool {
    let opaque = |o: &[(f32, f32)]| o.iter().all(|s| s.1 >= 1.0 - 1e-4);
    actual.map_or(opaque(opacity), |o| o == opacity || (opaque(o) && opaque(opacity)))
}

/// Prepare exact retained/baked matching and reusable rebaking without mutating or cloning the
/// source record. A caller-selected byte budget is checked before any reserve. Allocation errors
/// return no partial workspace; rebaking same-or-smaller stop counts does not grow these buffers.
/// The color-management initialization boundary is described on [`PreparedInterpolation`].
pub fn try_prepare_interpolation(
    source: &photocraft_doc::effects::GradientInterpolation,
    rendered: &[(f32, Color)],
    opacity: &[(f32, f32)],
    budget_bytes: usize,
) -> Result<PreparedInterpolation, PrepareError> {
    let colors = source.stops.len();
    let opacities = source.opacity_stops.len();
    let required = PreparedInterpolation::required_bytes(colors, opacities)?;
    if required > budget_bytes {
        return Err(PrepareError::BudgetExceeded);
    }
    let largest = colors.max(opacities);
    let mut prepared = PreparedInterpolation {
        matched: false,
        color_limit: colors,
        opacity_limit: opacities,
        color_order: prepare_capacity(colors)?,
        colors: prepare_capacity(colors)?,
        points: prepare_capacity(largest)?,
        mids: prepare_capacity(largest.saturating_sub(1))?,
        opacity_order: prepare_capacity(largest)?,
        opacities: prepare_capacity(largest)?,
        opacity_output: prepare_capacity(largest.max(97).saturating_add(opacities))?,
        output: prepare_capacity(colors.max(97))?,
        rendered_alpha: prepare_capacity(colors.max(97))?,
    };
    prepared.bake_converted(source)?;
    if colors < 2 || interpolation_method(source).is_none() || !same_stops(&prepared.output, rendered) {
        return Ok(prepared);
    }
    let method = interpolation_method(source).unwrap_or(Method::Classic);
    let smooth = interpolation_smoothness(source);
    let opacity_equal = if opacities == 0 {
        opacity_matches(None, opacity)
    } else {
        prepared.bake_opacity_into(source.opacity_stops.iter().map(|(t, o)| (unit(*t), unit(*o))), &source.opacity_midpoints, smooth, method);
        opacity_matches(Some(&prepared.opacity_output), opacity) || {
            // A fill layer's own curve, as in `interpolation_matches`.
            fades_smoothly(Some(method), &prepared.mids) && {
                prepared.bake_smooth_opacity_again();
                opacity_matches(Some(&prepared.opacity_output), opacity)
            }
        }
    };
    if !opacity_equal {
        return Ok(prepared);
    }
    prepared.matched = if opacities != 0 || source.stops.iter().all(|(_, c)| c.alpha >= 1.0 - 1e-4) {
        true
    } else {
        prepared.rendered_alpha.extend(prepared.output.iter().map(|(t, c)| (*t, c.alpha)));
        prepared.bake_opacity_into(source.stops.iter().map(|(t, c)| (unit(*t), unit(c.alpha))), &[], smooth, method);
        alpha_curves_match(&prepared.opacity_output, &prepared.rendered_alpha)
    };
    Ok(prepared)
}

/// Whether freshly baked (RGB) stops are `stops`, which a non-RGB document holds converted to its
/// mode (`Color::in_mode` is deterministic, so the comparison stays exact).
fn same_stops(baked: &[(f32, Color)], stops: &[(f32, Color)]) -> bool {
    baked.len() == stops.len() && baked.iter().zip(stops).all(|(b, s)| b.0 == s.0 && b.1.in_mode(s.1.mode) == s.1)
}

/// Dense linear stops reproducing Photoshop's interpolation. Returns the input unchanged when it
/// already interpolates linearly in sRGB.
pub fn bake(stops: Vec<(f32, Color)>, midpoints: &[f32], smoothness: f32, method: Method) -> Vec<(f32, Color)> {
    bake_alpha(stops, midpoints, smoothness, method, false, false)
}

/// The Gradient tool's explicit linear-opacity opt-in. Colours keep [`bake`]'s interpolation,
/// while alpha interpolates between the supplied stops instead of taking the nearest stop.
/// Importers and kept gradient records continue to use [`bake`]; this does not fit an unmeasured
/// method-specific opacity curve. The existing fixed colour samples also carry the alpha, with
/// no additional stop allocation or input clone.
pub fn bake_with_linear_alpha(stops: Vec<(f32, Color)>, midpoints: &[f32], smoothness: f32, method: Method) -> Vec<(f32, Color)> {
    let linear = can_interpolate_alpha(&stops);
    bake_alpha(stops, midpoints, smoothness, method, linear, false)
}

/// The RGB8 Gradient tool keeps achromatic Oklab ramps exactly neutral. The retained PSD and
/// adjustment routes use their existing bake so previously stored render stops still match.
pub fn bake_rgb8_tool(stops: Vec<(f32, Color)>, midpoints: &[f32], smoothness: f32, method: Method) -> Vec<(f32, Color)> {
    let linear = method != Method::Smooth && can_interpolate_alpha(&stops);
    bake_alpha(stops, midpoints, smoothness, method, linear, true)
}

fn can_interpolate_alpha(stops: &[(f32, Color)]) -> bool {
    // Legacy command colours can carry hostile alpha that the raster path handles later. Interpolate
    // only real coverage here; otherwise keep that path instead of redefining its normalization.
    stops.iter().all(|(t, c)| t.is_finite() && (0.0..=1.0).contains(&c.alpha))
}

fn linear_alpha_at(stops: &[(f32, Color)], t: f32) -> f32 {
    let Some(first) = stops.first() else { return 1.0 };
    if t <= first.0 {
        return first.1.alpha;
    }
    for pair in stops.windows(2) {
        let [(t0, a), (t1, b)] = pair else { continue };
        if t <= *t1 {
            let u = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
            return a.alpha + (b.alpha - a.alpha) * u;
        }
    }
    stops.last().map_or(1.0, |stop| stop.1.alpha)
}

fn bake_alpha(stops: Vec<(f32, Color)>, midpoints: &[f32], smoothness: f32, method: Method, linear_alpha: bool, exact_neutral: bool) -> Vec<(f32, Color)> {
    if method == Method::Stripes {
        return stripes(stops);
    }
    // Classic interpolates in the stops' own model: Lab stops (Lab documents) blend in L*a*b*, which the
    // compositors' sRGB interpolation can't reproduce (psd-tools 4x4_16bit_lab).
    let lab = classic_lab(&stops, method);
    if !bakes_colors(stops.len(), midpoints, smoothness, method, lab) {
        return stops;
    }
    let mut s = stops;
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let neutral_ends = if exact_neutral
        && matches!(method, Method::Smooth | Method::Perceptual)
        && s.iter().all(|(_, c)| {
            let [r, g, b] = c.to_rgb();
            r == g && g == b && (0.0..=1.0).contains(&r)
        }) {
        let endpoint = |(t, c): &(f32, Color)| (*t, c.to_rgb());
        s.first().zip(s.last()).map(|(first, last)| (endpoint(first), endpoint(last)))
    } else {
        None
    };
    let pts: Vec<_> = s
        .iter()
        .map(|stop| match neutral_ends {
            // Along Oklab's neutral axis, L is the cube root of linear light and a and b are zero.
            Some(_) => (stop.0, [lin(stop.1.to_rgb()[0]).cbrt(), 0.0, 0.0]),
            None => color_point(*stop, lab, method),
        })
        .collect();
    let mut out: Vec<_> = (0..=96)
        .map(|k| {
            let alpha = color_alpha_at(&s, k as f32 / 96.0, linear_alpha);
            let Some(((start, first), (end, last))) = neutral_ends else {
                return color_sample(alpha, &pts, midpoints, smoothness, method, lab, k);
            };
            let t = k as f32 / 96.0;
            let rgb = if t <= start {
                color_at_origin(&s).map_or(first, |c| c.to_rgb())
            } else if t >= end {
                last
            } else {
                let v = eval(&pts, midpoints, smoothness.clamp(0.0, 1.0), t, method);
                [if v[0] >= 1.0 { 1.0 } else { enc(v[0].powi(3)) }; 3]
            };
            (t, Color::rgba(rgb[0], rgb[1], rgb[2], alpha))
        })
        .collect();
    out.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    out
}

/// How far before the next stop a Stripes step lands: past every pixel inside the segment (a
/// 600 px drag's last pixel is at t = 0.9992), so the next colour starts after the segment's end.
const STRIPE_STEP: f32 = 1e-4;

/// Stripes (#12004): each stop's colour, alpha included, holds up to the next stop and only then
/// gives way, as hard steps. Black to white over 100..700 px: 0 at x 99 to 700, 255 from x 701.
fn stripes(stops: Vec<(f32, Color)>) -> Vec<(f32, Color)> {
    let mut s: Vec<(f32, Color)> = stops.into_iter().filter(|(t, _)| t.is_finite()).collect();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    if s.len() < 2 {
        return s;
    }
    let mut out = Vec::with_capacity(s.len() * 2);
    for w in s.windows(2) {
        out.push(w[0]);
        out.push(((w[1].0 - STRIPE_STEP).max(w[0].0), w[0].1));
    }
    if let Some(&(t, c)) = s.last() {
        out.push(((t - STRIPE_STEP).max(0.0), c));
    }
    out
}

#[cfg(test)]
#[path = "gradient_bake_alpha_bands_tests.rs"]
mod alpha_bands_tests;

/// Exponent of Photoshop's opacity response for Perceptual and Linear gradients: the opacity
/// stops enter the method's space as if they were sRGB grey levels (Linear: linear light;
/// Perceptual: Oklab L), and the interpolated linear-light value `y` comes out as opacity
/// `y^0.65`. Fitted on Photoshop (scripted Gradient Overlays and gradient fill layers, which
/// render identical pixels: 100 → 0 % and 100 → 20 → 90 % ramps with Smoothness 0 and 100 and
/// midpoints 25 and 50 %, within 0.015 of every 8-bit sample; a flat 60 % renders as 47 %).
const OPACITY_RESPONSE: f32 = 0.65;

/// Dense linear opacity stops reproducing Photoshop's interpolation of a gradient's transparency
/// (Smoothness, opacity midpoints and the method, see [`OPACITY_RESPONSE`]). Returns the input
/// unchanged when it already interpolates linearly. Smooth keeps Classic's opacity curve here: its own
/// was measured only in the Gradient tool ([`bake_smooth_opacity`]) and in fill layers ([`bake_fill_opacity`]).
pub fn bake_opacity(stops: Vec<(f32, f32)>, midpoints: &[f32], smoothness: f32, method: Method) -> Vec<(f32, f32)> {
    // Stripes' transparency is not measured: it keeps Classic's curve, as Smooth does here.
    let method = if matches!(method, Method::Smooth | Method::Stripes) { Method::Classic } else { method };
    let smoothness = if smoothness.is_finite() { smoothness.clamp(0.0, 1.0) } else { 0.0 };
    if !bakes_opacity(stops.len(), midpoints, smoothness, method) {
        return stops;
    }
    let mut s = stops;
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let pts: Vec<_> = s.iter().map(|(t, o)| (*t, [opacity_into(*o, method); 3])).collect();
    let mut baked: Vec<_> = (0..=96).map(|k| opacity_sample(&pts, midpoints, smoothness, method, k)).collect();
    baked.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    baked
}

fn classic_lab(stops: &[(f32, Color)], method: Method) -> bool {
    method == Method::Classic && stops.iter().all(|(_, c)| c.mode == ColorMode::Lab)
}

fn bakes_colors(count: usize, mids: &[f32], smooth: f32, method: Method, lab: bool) -> bool {
    count >= 2 && !(smooth <= 0.0 && method == Method::Classic && mids.iter().all(|m| (m - 0.5).abs() < 1e-3) && !lab)
}

fn bakes_opacity(count: usize, mids: &[f32], smooth: f32, method: Method) -> bool {
    count >= 2 && !(smooth <= 0.0 && method == Method::Classic && mids.iter().all(|m| (m - 0.5).abs() < 1e-3))
}

fn color_point((t, c): (f32, Color), lab: bool, method: Method) -> (f32, [f32; 3]) {
    (t, if lab { [c.c[0], c.c[1], c.c[2]] } else { into_space(method, c.to_rgb()) })
}

fn color_alpha_at(stops: &[(f32, Color)], t: f32, linear: bool) -> f32 {
    if t == 0.0
        && let Some(c) = color_at_origin(stops)
    {
        return c.alpha;
    }
    if linear {
        return linear_alpha_at(stops, t);
    }
    // Equal-distance and equal-position ties deliberately retain Iterator::min_by's order.
    stops.iter().min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())).map_or(1.0, |x| x.1.alpha)
}

fn color_sample(alpha: f32, points: &[(f32, [f32; 3])], mids: &[f32], smooth: f32, method: Method, lab: bool, k: usize) -> (f32, Color) {
    let t = k as f32 / 96.0;
    let value = if k == 0
        && let Some(color) = color_at_origin(points)
    {
        color
    } else {
        eval(points, mids, smooth.clamp(0.0, 1.0), t, method)
    };
    let color = if lab {
        Color { mode: ColorMode::Lab, c: [value[0].clamp(0.0, 1.0), value[1].clamp(0.0, 1.0), value[2].clamp(0.0, 1.0), 0.0], alpha }
    } else {
        let rgb = out_of_space(method, value);
        Color::rgba(rgb[0], rgb[1], rgb[2], alpha)
    };
    (t, color)
}

fn opacity_into(o: f32, method: Method) -> f32 {
    let o = if o.is_finite() { o.clamp(0.0, 1.0) } else { 1.0 };
    match method {
        Method::Linear => lin(o),
        Method::Perceptual => lin(o).cbrt(),
        Method::Classic | Method::Smooth | Method::Stripes => o,
    }
}

fn opacity_sample(points: &[(f32, [f32; 3])], mids: &[f32], smooth: f32, method: Method, k: usize) -> (f32, f32) {
    let t = k as f32 / 96.0;
    let v = eval(points, mids, smooth, t, Method::Classic)[0];
    let v = if v.is_finite() { v } else { 1.0 };
    let value = match method {
        Method::Linear => v.clamp(0.0, 1.0).powf(OPACITY_RESPONSE),
        Method::Perceptual => v.max(0.0).powi(3).clamp(0.0, 1.0).powf(OPACITY_RESPONSE),
        Method::Classic | Method::Smooth | Method::Stripes => v.clamp(0.0, 1.0),
    };
    (t, value)
}

/// Gamma of Smooth's opacity response: the opacity of a fully transparent gradient ramp is the
/// Oklab lightness curve's linear value `y` raised to `1 / 2.2`. Photoshop 27.11, "Foreground to
/// Transparent" dragged over 600 px: alpha 255 / 179 / 100 / 35 / 0 at 50 / 250 / 400 / 550 / 750
/// (#12010). The same ramp as an sRGB grey (`y` encoded with the sRGB curve) gives 30 at the dark
/// end, 5 levels off, where the 2.2 power gives 35.
const SMOOTH_OPACITY_GAMMA: f32 = 2.2;

/// Smooth's transparency ramp: each opacity stop is a grey whose Oklab lightness is
/// `(opacity^2.2)^(1/3)`, which the colours' measured Smooth easing ([`SMOOTH_EASE`]) crosses
/// segment by segment, and the linear value `y = L^3` comes out as opacity `y^(1/2.2)`. Measured
/// in the Gradient tool and in gradient fill layers at 100 % Smoothness with 50 % midpoints.
/// Constant opacity comes back as it is, clamped to 0..=1.
pub fn bake_smooth_opacity(stops: Vec<(f32, f32)>, midpoints: &[f32]) -> Vec<(f32, f32)> {
    bake_smooth_opacity_with(stops, midpoints, smooth_lightness, smooth_opacity)
}

fn smooth_lightness(opacity: f32) -> f32 {
    opacity.powf(SMOOTH_OPACITY_GAMMA).cbrt()
}

fn smooth_opacity(lightness: f32) -> f32 {
    lightness.powi(3).powf(1.0 / SMOOTH_OPACITY_GAMMA)
}

/// Smooth's opacity response for the Gradient tool on an 8- or 16-bit layer mask. The same
/// Smooth easing with a lightness response of `L^1.75` fits the measured mask fade (#18670).
pub fn bake_smooth_mask_opacity(stops: Vec<(f32, f32)>, midpoints: &[f32]) -> Vec<(f32, f32)> {
    const MASK_POWER: f32 = 1.75;
    bake_smooth_opacity_with(stops, midpoints, |o| o.powf(1.0 / MASK_POWER), |l| l.powf(MASK_POWER))
}

/// First half of Smooth's progress across a segment on a deep layer mask, at u = 0, 1/40, …, 1/2
/// (#19361). The second half mirrors it: measured white → black is black → white backwards, and
/// black → grey, grey → white and red → white give the same curve within 0.0003. [`SMOOTH_EASE`]
/// was read from 8-bit pixels and is up to 0.003 off this.
const DEEP_MASK_SMOOTH_EASE: [f32; 21] = [
    0.0000, 0.0165, 0.0356, 0.0565, 0.0791, 0.1027, 0.1271, 0.1527, 0.1785, 0.2051, 0.2319, 0.2589, 0.2863, 0.3136, 0.3411, 0.3682, 0.3953, 0.4223, 0.4486,
    0.4748, 0.5000,
];

fn deep_mask_smooth_ease(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let x = u.min(1.0 - u) * 40.0;
    let i = (x.floor() as usize).min(19);
    let (a, b) = (DEEP_MASK_SMOOTH_EASE.get(i).copied().unwrap_or(0.0), DEEP_MASK_SMOOTH_EASE.get(i + 1).copied().unwrap_or(0.5));
    let e = a + (b - a) * (x - i as f32);
    if u <= 0.5 { e } else { 1.0 - e }
}

/// Luminance (D50 Y of linear sRGB) of a gradient's colours for a 16- or 32-bit layer mask
/// (#19361): `stops` are linear sRGB (outside 0..=1 for a wide-gamut colour), `method` interpolates
/// them with halfway midpoints, and the caller turns Y into a grey level. `smoothness` (0..=1)
/// doesn't change Smooth. The colours stay unclipped on the way: red → white leaves the sRGB
/// gamut and clipping it there moves the level by 0.016.
pub fn bake_deep_mask_luminance(stops: &[(f32, [f32; 3])], method: Method, smoothness: f32) -> Vec<(f32, f32)> {
    const LUMINANCE: [f32; 3] = [0.2225, 0.7169, 0.0606];
    /// Samples over the whole gradient, shared out by segment length: as many as [`bake`] takes.
    /// With many stops there are more (a few per authored stop); the caller thins the ramp to a
    /// fixed number of stops, as every painted pixel searches them.
    const STEPS: f32 = 96.0;
    /// A short segment keeps its curve too: on a long drag it still covers many pixels.
    const MIN_STEPS: f32 = 8.0;
    let finite = |v: f32| if v.is_finite() { v.clamp(-4.0, 4.0) } else { 0.0 };
    let luminance = |c: [f32; 3]| (c[0] * LUMINANCE[0] + c[1] * LUMINANCE[1] + c[2] * LUMINANCE[2]).clamp(0.0, 1.0);
    let mut sorted: Vec<(f32, [f32; 3])> = stops.iter().map(|(t, c)| (unit(*t), c.map(finite))).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let oklab = matches!(method, Method::Smooth | Method::Perceptual);
    let points: Vec<(f32, [f32; 3])> = sorted.iter().map(|(t, c)| (*t, if oklab { linear_to_oklab(*c) } else { *c })).collect();
    let mut out = Vec::new();
    // With many segments the short-segment minimum shrinks, so the samples stay near `STEPS` plus
    // a couple per authored stop instead of growing by `MIN_STEPS` for each. Coincident stops are
    // no curve to sample and don't count.
    let curved = points.windows(2).filter(|w| w[1].0 > w[0].0).count();
    let min_steps = (STEPS / curved.max(1) as f32).floor().clamp(2.0, MIN_STEPS);
    for (i, (ends, colours)) in points.windows(2).zip(sorted.windows(2)).enumerate() {
        let ([(t0, p0), (t1, p1)], [(_, first), _]) = (ends, colours) else { continue };
        // The stop itself, exactly: at coincident stops this is what makes the hard step.
        out.push((*t0, luminance(*first)));
        let steps = if t1 > t0 { ((t1 - t0) * STEPS).ceil().max(min_steps) as usize } else { 0 };
        // Where the last sample of this segment fell.
        let mut at = *t0;
        for k in 1..steps {
            let u = k as f32 / steps as f32;
            let t = t0 + (t1 - t0) * u;
            // A position that rounds onto a stop (or its predecessor) is that stop's, not a sample.
            if t <= at || t >= *t1 {
                continue;
            }
            at = t;
            let p = if method == Method::Smooth {
                let e = deep_mask_smooth_ease(u);
                std::array::from_fn(|c| p0[c] + (p1[c] - p0[c]) * e)
            } else {
                // This segment, not a search of all of them for every sample.
                eval_in(&points, &[], unit(smoothness), i, t, method)
            };
            out.push((t, luminance(if oklab { oklab_to_linear(p) } else { p })));
        }
    }
    if let Some((t, c)) = sorted.last() {
        out.push((*t, luminance(*c)));
    }
    out
}

fn bake_smooth_opacity_with(
    stops: Vec<(f32, f32)>,
    midpoints: &[f32],
    to_lightness: impl Fn(f32) -> f32,
    from_lightness: impl Fn(f32) -> f32,
) -> Vec<(f32, f32)> {
    if constant_opacity(&stops) {
        return stops.into_iter().map(|(t, o)| (t, clamp_opacity(o))).collect();
    }
    let mut s = stops;
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let pts: Vec<(f32, [f32; 3])> = s.iter().map(|(t, o)| (*t, [to_lightness(clamp_opacity(*o)); 3])).collect();
    let mut baked: Vec<(f32, f32)> = (0..=SMOOTH_SAMPLES).map(|k| smooth_opacity_sample(&pts, midpoints, &from_lightness, k)).collect();
    baked.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-6);
    baked
}

const SMOOTH_SAMPLES: usize = 96;

fn clamp_opacity(o: f32) -> f32 {
    if o.is_finite() { o.clamp(0.0, 1.0) } else { 1.0 }
}

fn constant_opacity(stops: &[(f32, f32)]) -> bool {
    stops.len() < 2 || stops.windows(2).all(|w| w[0].1 == w[1].1)
}

fn smooth_opacity_sample(points: &[(f32, [f32; 3])], mids: &[f32], from_lightness: impl Fn(f32) -> f32, k: usize) -> (f32, f32) {
    let t = k as f32 / SMOOTH_SAMPLES as f32;
    let l = eval(points, mids, 0.0, t, Method::Smooth)[0];
    (t, if l.is_finite() { from_lightness(l.clamp(0.0, 1.0)) } else { 1.0 })
}

#[cfg(test)]
#[path = "gradient_bake_native_match_tests.rs"]
mod native_match_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A stop that lies before the next stays before it in the file's 4096ths where a move of one can do that, and stops
    /// that stay apart keep their rounded location.
    #[test]
    fn psd_locations_keep_stops_apart_where_they_can() {
        // A Stripes hold stop (0.4999) before the next colour (0.5), and the last step (hold and colour) before the end.
        assert_eq!(psd_locations(&[0.0, 0.4999, 0.5, 0.9999, 0.9999]), [0, 2047, 2048, 4095, 4095]);
        // Distinct at 4096ths stays as it rounds: no cap on ordinary stops near the end.
        assert_eq!(psd_locations(&[4095.0 / 4096.0, 0.9999]), [4095, 4096]);
        // Stops at one position share a location, and move together.
        assert_eq!(psd_locations(&[0.4999, 0.4999, 0.5]), [2047, 2047, 2048]);
        // Unsorted input keeps its order; crowding the start moves the later stops up.
        assert_eq!(psd_locations(&[0.5, 0.0, 0.00001]), [2048, 0, 1]);
        assert_eq!(psd_locations(&[]), Vec::<i32>::new());
        // More stops than the file can keep apart share locations: none moves over one 4096th from where it rounds.
        for from in [0.0, 0.5, 1.0 - 2e-4] {
            let ts: Vec<f32> = (0..100).map(|i| from + i as f32 * 1e-6).chain([1.0]).collect();
            let at = psd_locations(&ts);
            assert!(at.iter().zip(&ts).all(|(at, t)| (at - (t * 4096.0).round() as i32).abs() <= 1), "{from}: {at:?}");
            assert!(at.windows(2).all(|w| w[0] <= w[1]), "{from}: {at:?}");
        }
        // A hard step before the end stays off the end, also behind stops that crowd it.
        assert_eq!(psd_locations(&[0.99988, 0.99989, 0.9999, 0.9999]), [4095; 4]);
    }

    fn opacity_at(stops: &[(f32, f32)], t: f32) -> f32 {
        let i = stops.windows(2).position(|w| t >= w[0].0 && t <= w[1].0).unwrap();
        let (a, b) = (stops[i], stops[i + 1]);
        a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0)
    }

    /// Photoshop Gradient Overlay samples (black, Normal, over white; a 256 px wide linear
    /// gradient, pixel `x` at t = (x + 0.5) / 256): opacity stops, midpoints, Smoothness, method,
    /// and (x, opacity) pairs read from the composite.
    #[test]
    fn opacity_matches_photoshop_samples() {
        type Case = (&'static [(f32, f32)], &'static [f32], f32, Method, &'static [(f32, f32)]);
        let ramp: &[(f32, f32)] = &[(0.0, 1.0), (1.0, 0.0)];
        let three: &[(f32, f32)] = &[(0.0, 1.0), (0.25, 0.2), (1.0, 0.9)];
        let cases: [Case; 9] = [
            (ramp, &[0.5], 0.0, Method::Linear, &[(64.0, 0.827), (128.0, 0.631), (192.0, 0.400)]),
            (ramp, &[0.5], 0.0, Method::Perceptual, &[(64.0, 0.565), (128.0, 0.255), (192.0, 0.063)]),
            (ramp, &[0.25], 1.0, Method::Classic, &[(32.0, 0.796), (64.0, 0.502), (128.0, 0.298), (192.0, 0.122)]),
            (ramp, &[0.25], 1.0, Method::Linear, &[(32.0, 0.859), (64.0, 0.631), (128.0, 0.447), (192.0, 0.247)]),
            (ramp, &[0.25], 1.0, Method::Perceptual, &[(32.0, 0.639), (64.0, 0.255), (128.0, 0.090), (192.0, 0.016)]),
            (ramp, &[0.5], 1.0, Method::Classic, &[(64.0, 0.796), (128.0, 0.502), (192.0, 0.204)]),
            (three, &[0.5, 0.5], 1.0, Method::Classic, &[(32.0, 0.557), (64.0, 0.200), (160.0, 0.502)]),
            (three, &[0.5, 0.5], 1.0, Method::Perceptual, &[(32.0, 0.392), (64.0, 0.106), (160.0, 0.341)]),
            (three, &[0.5, 0.5], 0.0, Method::Linear, &[(32.0, 0.647), (64.0, 0.106), (160.0, 0.557)]),
        ];
        for (stops, mids, smooth, m, samples) in cases {
            let baked = bake_opacity(stops.to_vec(), mids, smooth, m);
            for (x, want) in samples {
                let got = opacity_at(&baked, (x + 0.5) / 256.0);
                assert!((got - want).abs() < 0.015, "{m:?} smooth {smooth} mids {mids:?} x {x}: {got} vs Photoshop {want}");
            }
        }
        // A flat 60 % renders as 47 % in Linear and Perceptual, 60 % in Classic.
        for (m, want) in [(Method::Linear, 0.471), (Method::Perceptual, 0.471)] {
            let baked = bake_opacity(vec![(0.0, 0.6), (1.0, 0.6)], &[0.5], 0.0, m);
            assert!(baked.iter().all(|o| (o.1 - want).abs() < 0.01), "{m:?}: {baked:?}");
        }
    }

    #[test]
    fn plain_classic_and_smooth_opacity_stay_as_stored() {
        let stops = vec![(1.0, 0.0), (0.0, 1.0)];
        assert_eq!(bake_opacity(stops.clone(), &[0.5], 0.0, Method::Classic), stops);
        assert_eq!(bake_opacity(stops.clone(), &[0.5], 0.0, Method::Smooth), stops);
        assert_eq!(bake_opacity(vec![(0.5, 0.3)], &[], 1.0, Method::Linear), vec![(0.5, 0.3)]);
    }

    #[test]
    fn opacity_bake_survives_hostile_values() {
        for m in [Method::Classic, Method::Perceptual, Method::Linear, Method::Smooth] {
            let baked = bake_opacity(vec![(f32::NAN, f32::INFINITY), (1.0, f32::NAN), (0.5, -3.0)], &[f32::NAN, 2.0], f32::NAN, m);
            assert!(baked.iter().all(|o| (0.0..=1.0).contains(&o.1)), "{m:?}: {baked:?}");
        }
    }

    fn at(stops: &[(f32, Color)], t: f32) -> [f32; 3] {
        let i = stops.windows(2).position(|w| t >= w[0].0 && t <= w[1].0).unwrap();
        let (a, b) = (&stops[i], &stops[i + 1]);
        let u = (t - a.0) / (b.0 - a.0);
        let (x, y) = (a.1.to_rgb(), b.1.to_rgb());
        std::array::from_fn(|c| x[c] + (y[c] - x[c]) * u)
    }

    #[test]
    fn classic_without_smoothness_is_untouched() {
        let s = vec![(0.0, Color::BLACK), (1.0, Color::WHITE)];
        assert_eq!(bake(s.clone(), &[0.5], 0.0, Method::Classic), s);
    }

    #[test]
    fn smoothness_eases_between_two_stops() {
        // Two stops, 100 % smoothness: t + ½(smoothstep(t) − t) (Catmull-Rom with half-slope ends).
        let s = bake(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], &[0.5], 1.0, Method::Classic);
        for t in [0.1f32, 0.25, 0.5, 0.75, 0.9] {
            let ss = t * t * (3.0 - 2.0 * t);
            let want = t + 0.5 * (ss - t);
            assert!((at(&s, t)[0] - want).abs() < 2e-3, "{t}: {} vs {want}", at(&s, t)[0]);
        }
    }

    #[test]
    fn smoothness_does_not_overshoot_a_flat_stop_segment() {
        let gray = |v: f32| Color::rgb(v, v, v);
        let dark = 28.0 / 255.0;
        let stops = vec![(0.0, gray(202.0 / 255.0)), (0.27, gray(dark)), (0.53, gray(dark)), (0.72, gray(148.0 / 255.0))];
        let baked = bake(stops, &[0.5, 0.5, 0.5], 1.0, Method::Classic);
        let sample = at(&baked, 0.4);
        assert!(sample.iter().all(|v| (*v - dark).abs() < 1e-4), "flat segment dipped below its stops: {sample:?}");
    }

    #[test]
    fn perceptual_matches_photoshop_sample() {
        // Measured from Photoshop's composite (ag-psd gradient-mode): orange→blue, Perceptual,
        // 100 % smoothness; at t≈0.491 Photoshop shows (0.592, 0.612, 0.596).
        let s = bake(vec![(0.0, Color::rgb(0.882, 0.602, 0.201)), (1.0, Color::rgb(0.164, 0.568, 0.851))], &[0.5], 1.0, Method::Perceptual);
        let p = at(&s, 0.491);
        for (got, want) in p.iter().zip([0.592f32, 0.612, 0.596]) {
            assert!((got - want).abs() < 0.01, "{p:?}");
        }
        // And near the orange end (t≈0.113 → Photoshop 0.839, 0.608, 0.290).
        let p = at(&s, 0.113);
        for (got, want) in p.iter().zip([0.839f32, 0.608, 0.290]) {
            assert!((got - want).abs() < 0.012, "{p:?}");
        }
    }

    #[test]
    fn smooth_matches_photoshop() {
        // Photoshop 27.11, Gradient tool, Method Smooth, dither off, 256 px wide, every 32 px.
        type Row = (&'static str, [f32; 3], [f32; 3], [[u8; 3]; 8]);
        let measured: [Row; 2] = [
            ("black→white", [0.0; 3], [1.0; 3], [[0; 3], [4; 3], [29; 3], [63; 3], [99; 3], [137; 3], [179; 3], [221; 3]]),
            (
                "red→blue",
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [[255, 0, 0], [232, 51, 67], [202, 71, 105], [171, 81, 136], [140, 83, 162], [109, 80, 188], [76, 69, 213], [41, 49, 236]],
            ),
        ];
        for (name, a, b, want) in measured {
            let s = bake(vec![(0.0, Color::rgb(a[0], a[1], a[2])), (1.0, Color::rgb(b[0], b[1], b[2]))], &[0.5], 1.0, Method::Smooth);
            for (k, w) in want.iter().enumerate() {
                let x = k * 32;
                let got = at(&s, (x as f32 + 0.5) / 256.0).map(|v| (v * 255.0).round() as i32);
                for c in 0..3 {
                    assert!((got[c] - i32::from(w[c])).abs() <= 2, "{name} x {x}: {got:?} vs Photoshop {w:?}");
                }
            }
        }
    }

    #[test]
    fn classic_lab_stops_interpolate_in_lab() {
        // Lab documents blend Classic gradients in L*a*b* (psd-tools 4x4_16bit_lab): the half-way
        // colour is the Lab average, even without smoothness.
        let lab = |l: f32, a: f32, b: f32| Color { mode: ColorMode::Lab, c: [l / 100.0, (a + 128.0) / 255.0, (b + 128.0) / 255.0, 0.0], alpha: 1.0 };
        let s = bake(vec![(0.0, lab(19.07, 52.29, -85.08)), (1.0, lab(54.29, 80.81, 69.91))], &[0.5], 0.0, Method::Classic);
        assert!(s.len() > 2 && s.iter().all(|(_, c)| c.mode == ColorMode::Lab));
        let mid = s.iter().find(|(t, _)| (t - 0.5).abs() < 1e-6).map(|(_, c)| *c).unwrap();
        let want = lab(36.68, 66.55, -7.585);
        for i in 0..3 {
            assert!((mid.c[i] - want.c[i]).abs() < 1e-4, "{mid:?}");
        }
    }

    #[test]
    fn midpoint_shifts_the_half_way_colour() {
        let s = bake(vec![(0.0, Color::BLACK), (1.0, Color::WHITE)], &[0.25], 0.0, Method::Classic);
        assert!((at(&s, 0.25)[0] - 0.5).abs() < 0.01);
    }

    #[test]
    fn smooth_opacity_clamps_constant_stops() {
        let flat = vec![(0.0, 0.4), (1.0, 0.4)];
        assert_eq!(bake_smooth_opacity(flat.clone(), &[0.5]), flat);
        assert_eq!(bake_smooth_opacity(vec![(0.0, 2.0), (1.0, 2.0)], &[0.5]), vec![(0.0, 1.0), (1.0, 1.0)]);
        assert_eq!(bake_smooth_opacity(vec![(0.5, f32::NAN)], &[]), vec![(0.5, 1.0)]);
    }

    /// `eval` guards its own stops instead of relying on `bake`'s two-stop check.
    #[test]
    fn eval_with_fewer_than_two_stops_does_not_index_out_of_range() {
        assert_eq!(eval(&[], &[], 1.0, 0.5, Method::Smooth), [0.0; 3]);
        let lone = [(f32::NAN, [0.25, 0.5, 0.75])];
        for m in [Method::Classic, Method::Smooth] {
            assert_eq!(eval(&lone, &[], 1.0, 0.5, m), [0.25, 0.5, 0.75]);
        }
    }

    fn prepared_source(method: &str, mode: ColorMode, alpha: f32) -> photocraft_doc::effects::GradientInterpolation {
        let color = |c: [f32; 4]| Color { mode, c, alpha };
        let mut source = photocraft_doc::effects::GradientInterpolation::new(
            method,
            100.0,
            vec![(1.0, color([0.3, 0.7, 0.4, 0.1])), (0.0, color([0.8, 0.2, 0.6, 0.05])), (0.0, color([0.1, 0.9, 0.2, 0.2]))],
        );
        source.midpoints = vec![0.3, 0.7];
        source
    }

    fn assert_prepared_colors(actual: &[(f32, Color)], expected: &[(f32, Color)]) {
        assert_eq!(actual.len(), expected.len());
        for ((at, a), (et, e)) in actual.iter().zip(expected) {
            assert_eq!(at.to_bits(), et.to_bits());
            assert_eq!(a.mode, e.mode);
            assert_eq!(a.c.map(f32::to_bits), e.c.map(f32::to_bits));
            assert_eq!(a.alpha.to_bits(), e.alpha.to_bits());
        }
    }

    #[test]
    fn gradient_overlay_coincident_origin_keeps_visible_color_and_original_curve() {
        for mode in [ColorMode::Cmyk, ColorMode::Rgb] {
            let src = prepared_source("classic", mode, 1.0);
            let visible = src.stops[2].1.to_rgb();
            let baked = bake_interpolation(&src);
            assert_eq!(baked[0].1.to_rgb(), visible);
            // The hidden stop still controls the tangent. Dropping it entirely
            // would turn this into a different two-stop curve.
            let mut trimmed = src.clone();
            trimmed.stops.remove(1);
            trimmed.midpoints.remove(0);
            assert_ne!(baked[24].1, bake_interpolation(&trimmed)[24].1);
            assert!(interpolation_matches(&src, &baked, &[]));
            let mut prepared = try_prepare_interpolation(&src, &baked, &[], usize::MAX).unwrap();
            assert!(prepared.matches());
            assert_prepared_colors(prepared.bake_converted(&src).unwrap(), &baked);
        }
    }

    #[test]
    fn prepared_interpolation_matches_legacy_and_rebakes_converted_colors_exactly() {
        for (method, smoothness) in [
            ("classic", 0.0),
            ("classic", 100.0),
            ("perceptual", 0.0),
            ("perceptual", 100.0),
            ("linear", 0.0),
            ("linear", 100.0),
            ("smooth", 0.0),
            ("smooth", 100.0),
            ("FUTURE", 0.0),
        ] {
            for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
                for alpha in [1.0, 0.35] {
                    for explicit_opacity in [false, true] {
                        let mut source = prepared_source(method, mode, alpha);
                        source.smoothness = smoothness;
                        if explicit_opacity {
                            source.opacity_stops = vec![(1.0, 0.2), (0.0, 1.0), (0.4, 0.6)];
                            source.opacity_midpoints = vec![0.25, 0.75];
                        }
                        let rendered = bake_interpolation(&source);
                        let opacity = bake_interpolation_opacity(&source).unwrap_or_default();
                        let mut prepared = try_prepare_interpolation(&source, &rendered, &opacity, usize::MAX).unwrap();
                        assert_eq!(prepared.matches(), interpolation_matches(&source, &rendered, &opacity), "{method}, {mode:?}, {alpha}, {explicit_opacity}");
                        assert_prepared_colors(prepared.bake_converted(&source).unwrap(), &rendered);
                        let matched = prepared.matches();
                        // This seam deliberately does not implement the caller's conversion ordering.
                        // Supply already-converted retained colors, as that caller will do.
                        for (_, c) in &mut source.stops {
                            c.mode = ColorMode::Grayscale;
                            c.c = [0.4 * c.c[0] + 0.6 * c.c[1], 0.0, 0.0, 0.0];
                        }
                        assert_prepared_colors(prepared.bake_converted(&source).unwrap(), &bake_interpolation(&source));
                        assert_eq!(prepared.matches(), matched, "matches belongs to the original inputs");
                    }
                }
            }
        }
    }

    #[test]
    fn prepared_interpolation_preserves_edited_opacity_and_hostile_representation_differences() {
        for method in ["classic", "linear", "perceptual", "smooth", "unknown"] {
            for count in [0, 1, 3] {
                let mut source = prepared_source(method, ColorMode::Lab, 0.35);
                source.stops.truncate(count);
                source.smoothness = f32::NAN;
                source.midpoints = vec![f32::NAN, 2.0];
                if let Some((position, _)) = source.stops.first_mut() {
                    *position = f32::NAN;
                }
                for opacity in [vec![], vec![(0.0, 1.0), (1.0, 1.0)], vec![(0.0, 0.4)], vec![(0.0, f32::NAN)]] {
                    let rendered = bake_interpolation(&source);
                    let mut prepared = try_prepare_interpolation(&source, &rendered, &opacity, usize::MAX).unwrap();
                    assert_eq!(prepared.matches(), interpolation_matches(&source, &rendered, &opacity));
                    assert_prepared_colors(prepared.bake_converted(&source).unwrap(), &rendered);
                    let edited = vec![(0.0, Color::BLACK), (1.0, Color::WHITE)];
                    let prepared = try_prepare_interpolation(&source, &edited, &opacity, usize::MAX).unwrap();
                    assert_eq!(prepared.matches(), interpolation_matches(&source, &edited, &opacity));
                }
            }
        }
        let mut source = prepared_source("classic", ColorMode::Rgb, 0.35);
        source.opacity_stops = vec![(f32::NAN, f32::INFINITY), (1.0, -3.0), (0.4, 0.7)];
        source.opacity_midpoints = vec![f32::NAN, 2.0];
        let rendered = bake_interpolation(&source);
        let opacity = bake_interpolation_opacity(&source).unwrap();
        assert_eq!(try_prepare_interpolation(&source, &rendered, &opacity, usize::MAX).unwrap().matches(), interpolation_matches(&source, &rendered, &opacity));
    }

    #[test]
    fn prepared_interpolation_preserves_duplicate_opacity_stop_order() {
        for method in ["classic", "linear", "perceptual", "smooth"] {
            let mut source = prepared_source(method, ColorMode::Rgb, 0.35);
            source.opacity_stops = vec![(0.5, 0.2), (0.5, 0.8), (1.0, 0.0), (0.0, 1.0)];
            source.opacity_midpoints = vec![0.25, 0.5, 0.75];
            let rendered = bake_interpolation(&source);
            let opacity = bake_interpolation_opacity(&source).unwrap();
            assert!(interpolation_matches(&source, &rendered, &opacity));
            let prepared = try_prepare_interpolation(&source, &rendered, &opacity, usize::MAX).unwrap();
            assert!(prepared.matches(), "{method}");
            assert_eq!(prepared.opacity_output, opacity);
        }
    }

    /// A file can hold any number of stops: each comes back between the samples around it, a hard edge with both its sides.
    #[test]
    fn every_stop_of_a_long_list_comes_back_in_its_place() {
        for last in [1, 5, 384, 100_000] {
            // Two stops at every other place, some of them at a sample and some with the same opacity, which is no edge.
            let stops: Vec<(f32, f32)> = (0..=last)
                .flat_map(|k| {
                    let (at, opacity) = (k as f32 / last as f32, (k % 7) as f32 / 10.0);
                    let sides = [(at, opacity), (at, 1.0 - opacity)];
                    sides.into_iter().take(if k % 2 == 0 { 2 } else { 1 })
                })
                .collect();
            let samples: Vec<(f32, f32)> = (0..=SMOOTH_SAMPLES).map(|k| (k as f32 / SMOOTH_SAMPLES as f32, 0.25)).collect();
            let beside_a_stop = |s: &(f32, f32)| {
                let after = stops.partition_point(|stop| stop.0 < s.0);
                stops[after.saturating_sub(1)..(after + 1).min(stops.len())].iter().any(|stop| (stop.0 - s.0).abs() < STOP_STEP)
            };
            let mut wanted: Vec<(f32, f32)> = samples.iter().copied().filter(|s| !beside_a_stop(s)).collect();
            for together in stops.chunk_by(|a, b| a.0 == b.0) {
                let edge = together.len() == 2 && together[0].1 != together[1].1;
                wanted.extend(&together[..if edge { 2 } else { 1 }]);
            }
            wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut baked = Vec::new();
            merge_stops(&mut baked, samples, &stops);
            assert_eq!(baked.len(), wanted.len(), "{last}");
            assert!(baked == wanted, "{last}");
        }
    }

    /// A stop can lie right beside a sample of the curve. Both together would take the gradient off the GPU canvas.
    #[test]
    fn a_stop_beside_a_sample_of_the_curve_takes_its_place() {
        for at in [0.2499, 0.25, 0.2501] {
            let mut src = prepared_source("smooth", ColorMode::Rgb, 1.0);
            src.opacity_stops = vec![(0.0, 1.0), (at, 0.4), (1.0, 0.0)];
            let baked = bake_fill_opacity(&src).unwrap();
            assert_eq!((baked.len(), baked[24]), (97, (at, 0.4)));
            assert!(baked.windows(2).all(|w| w[1].0 - w[0].0 >= STOP_STEP), "{at}: {baked:?}");
        }
    }

    #[test]
    fn prepared_interpolation_classic_keeps_more_than_97_stops_and_stable_duplicate_order() {
        let mut source = prepared_source("CLASSIC", ColorMode::Rgb, 1.0);
        source.smoothness = 0.0;
        source.midpoints.clear();
        source.stops = (0..200).rev().map(|i| ((i / 2) as f32 / 99.0, Color::rgba(i as f32 / 200.0, 0.2, 0.4, 0.3))).collect();
        let expected = bake_interpolation(&source);
        assert_eq!(expected.len(), 200);
        let mut prepared = try_prepare_interpolation(&source, &expected, &[], usize::MAX).unwrap();
        assert_prepared_colors(prepared.bake_converted(&source).unwrap(), &expected);
        assert!(Method::from_name(&"unknown".repeat(10000)).is_none());
    }

    #[test]
    fn prepared_interpolation_checks_budget_overflow_and_refuses_larger_reuse_without_mutation() {
        let source = prepared_source("smooth", ColorMode::Rgb, 1.0);
        let before = source.clone();
        let rendered = bake_interpolation(&source);
        let bytes = PreparedInterpolation::required_bytes(source.stops.len(), 0).unwrap();
        PREPARE_FAIL_AFTER.with(|n| n.set(Some(0)));
        let rejected = try_prepare_interpolation(&source, &rendered, &[], bytes - 1);
        let untouched = PREPARE_FAIL_AFTER.with(|n| n.replace(None));
        assert_eq!(rejected.unwrap_err(), PrepareError::BudgetExceeded);
        assert_eq!(untouched, Some(0), "the budget is checked before any reserve");
        assert_eq!(PreparedInterpolation::required_bytes(usize::MAX, 0), Err(PrepareError::SizeOverflow));
        assert_eq!(PreparedInterpolation::required_bytes(0, usize::MAX), Err(PrepareError::SizeOverflow));
        let mut prepared = try_prepare_interpolation(&source, &rendered, &[], bytes).unwrap();
        let output = prepared.output.clone();
        let mut larger = source.clone();
        larger.stops.push((0.5, Color::BLACK));
        assert_eq!(prepared.bake_converted(&larger), Err(PrepareError::CapacityExceeded));
        larger = source.clone();
        larger.opacity_stops.push((0.5, 0.5));
        assert_eq!(prepared.bake_converted(&larger), Err(PrepareError::CapacityExceeded));
        assert_eq!(prepared.output, output);
        assert_eq!(source, before);
    }

    #[test]
    fn prepared_interpolation_each_reserve_failure_is_reported_and_rebaking_reuses_storage() {
        let mut source = prepared_source("linear", ColorMode::Rgb, 0.4);
        source.opacity_stops = vec![(0.0, 1.0), (1.0, 0.0)];
        let original = source.clone();
        let rendered = bake_interpolation(&source);
        let opacity = bake_interpolation_opacity(&source).unwrap();
        for failure in 0..9 {
            PREPARE_FAIL_AFTER.with(|n| n.set(Some(failure)));
            let result = try_prepare_interpolation(&source, &rendered, &opacity, usize::MAX);
            PREPARE_FAIL_AFTER.with(|n| n.set(None));
            assert_eq!(result.unwrap_err(), PrepareError::NotEnoughMemory, "reserve {failure}");
            assert_eq!(source, original);
        }
        let mut prepared = try_prepare_interpolation(&source, &rendered, &opacity, usize::MAX).unwrap();
        let capacity =
            (prepared.output.capacity(), prepared.color_order.capacity(), prepared.colors.capacity(), prepared.points.capacity(), prepared.mids.capacity());
        let pointers = (prepared.output.as_ptr(), prepared.color_order.as_ptr(), prepared.colors.as_ptr(), prepared.points.as_ptr(), prepared.mids.as_ptr());
        PREPARE_FAIL_AFTER.with(|n| n.set(Some(0)));
        let result = prepared.bake_converted(&source).map(|_| ());
        let no_reserve = PREPARE_FAIL_AFTER.with(|n| n.replace(None));
        assert_eq!(result, Ok(()));
        assert_eq!(no_reserve, Some(0));
        assert_eq!(
            capacity,
            (prepared.output.capacity(), prepared.color_order.capacity(), prepared.colors.capacity(), prepared.points.capacity(), prepared.mids.capacity())
        );
        assert_eq!(
            pointers,
            (prepared.output.as_ptr(), prepared.color_order.as_ptr(), prepared.colors.as_ptr(), prepared.points.as_ptr(), prepared.mids.as_ptr())
        );
    }
}
