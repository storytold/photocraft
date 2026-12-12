use super::sampling::{AllLayers, sample_all_layers};
use super::{
    BlendMode, BrushSettings, Document, EngineError, Footprint, IndexedParallelIterator, LayerId, ParallelIterator, ParallelSliceMut, PixelFormat, Rect,
    Region, Result, Session, Smudge, Stroke, StrokePoint, StrokeTooLarge, Surface, ToneRange, UNCLIPPED, Value, alpha_index, apply_dab_stroke_clipped, bad,
    damage_json, dodge_burn, fits_dab_stroke_budget, flag, footprint_within, footprint_within_with_mods, from_rgba_into, has_pixel_layer, json, local_sharpen,
    num, parse_blend, parse_brush, run_stroke, sponge, string, to_rgba,
};
use photocraft_algo::retouch::{
    SPONGE_SINGLE_CHANNEL_FLOW, local_blur3x3, local_sharpen3x3, luma, single_channel_midtones, sponge_chroma_gain, sponge_oklab_chroma, sponge_rgb,
    sponge_single_channel, tone_curve,
};
use photocraft_color::{ColorMode, SampleType};

// ---------------------------------------------------------------------------------------------
// Toning (Dodge / Burn / Sponge) and focus (Blur / Sharpen), Smudge
// ---------------------------------------------------------------------------------------------

/// Per-dab strength such that one pass over a point totals roughly `e`, whatever the spacing
/// (about `1/spacing` dabs overlap each point on the stroke's centre line).
#[inline]
fn per_dab(e: f32, spacing: f32) -> f32 {
    1.0 - (1.0 - e.clamp(0.0, 1.0)).powf(spacing.clamp(0.01, 1.0))
}

/// The strength of a dab's coverage `k` for a response measured on a single click: the first dab of
/// a stroke applies `k` itself, so a click gives the measured result, and each later dab applies
/// the share of it that [`per_dab`] gives, so a drag adds up to about one pass over a point whatever
/// the dab spacing.
fn drag_strength(fp: &Footprint, spacing: f32) -> impl Fn(f32) -> f32 {
    let first = fp.index == 0;
    move |k| if first { k } else { per_dab(k, spacing) }
}

/// The dab spacing, as a share of the tip's diameter, at which the reference's Sharpen drags
/// with Protect Detail were measured: each point of a drag got 4 dabs (#12938).
const PROTECT_DETAIL_SPACING: f32 = 0.25;

/// The share of a full Protect Detail dab that a dab of `radius` at `moved` px from the previous
/// one applies: the first dab of a stroke (a click) is a full dab, and a drag adds up to the
/// reference's 4 full dabs over each point whatever the spacing, so many overlapping dabs don't
/// compound into black and white bands. It scales the strength itself rather than `1 − k` like
/// [`per_dab`], which stays 1 for a hard tip at 100 %.
#[inline]
fn protect_detail_share(moved: Option<f32>, radius: f32) -> f32 {
    moved.map_or(1.0, |m| (m / (2.0 * radius.max(0.5) * PROTECT_DETAIL_SPACING)).clamp(0.0, 1.0))
}

/// Tracks a Protect Detail stroke's dabs for [`protect_detail_share`].
#[derive(Default)]
pub(super) struct ProtectDetailShares {
    /// The previous dab's centre and share.
    prev: Option<(photocraft_geom::Point, f32)>,
    /// The most coverage the dabs on the current centre have applied at each pixel of the rect.
    covered: Option<(Rect, Vec<f32>)>,
}

impl ProtectDetailShares {
    /// The share of a full dab that `fp` applies, and the coverage over `fp.rect` to apply it with.
    ///
    /// Dabs on one centre (the stamps of Scattering's Count with Scatter 0, or airbrush build-up
    /// while the pointer is held still) apply the share of their step once at each pixel: a dab
    /// adds only where its coverage exceeds what the dabs before it on that centre applied, so a
    /// larger jittered stamp sharpens the ring only it covers, and repeats never compound.
    pub(super) fn next(&mut self, fp: &Footprint) -> (f32, Vec<f32>) {
        let c = fp.dab.center;
        let share = match self.prev {
            Some((p, s)) if p == c => s,
            Some((p, _)) => {
                self.covered = None;
                protect_detail_share(Some((c.x - p.x).hypot(c.y - p.y) as f32), fp.dab.radius)
            }
            None => protect_detail_share(None, fp.dab.radius),
        };
        self.prev = Some((c, share));
        let (rect, cov) = match self.covered.take() {
            Some((rect, cov)) if rect.contains_rect(&fp.rect) => (rect, cov),
            Some((old, old_cov)) => {
                let rect = old.union(&fp.rect);
                let mut cov = vec![0.0; rect.width() as usize * rect.height() as usize];
                for y in old.y0..old.y1 {
                    let (from, to) =
                        (((y - old.y0) as usize) * old.width() as usize, ((y - rect.y0) as usize) * rect.width() as usize + (old.x0 - rect.x0) as usize);
                    cov[to..to + old.width() as usize].copy_from_slice(&old_cov[from..from + old.width() as usize]);
                }
                (rect, cov)
            }
            None => (fp.rect, vec![0.0; fp.cov.len()]),
        };
        let mut cov = cov;
        let (fw, rw) = (fp.rect.width() as usize, rect.width() as usize);
        let mut fresh = vec![0.0; fp.cov.len()];
        for y in fp.rect.y0..fp.rect.y1 {
            let (from, to) = (((y - fp.rect.y0) as usize) * fw, ((y - rect.y0) as usize) * rw + (fp.rect.x0 - rect.x0) as usize);
            for ((f, &a), done) in fresh[from..from + fw].iter_mut().zip(&fp.cov[from..from + fw]).zip(&mut cov[to..to + fw]) {
                *f = (a - *done).max(0.0);
                *done = done.max(a);
            }
        }
        self.covered = Some((rect, cov));
        (share, fresh)
    }
}

/// Apply an RGB colour transform `f(rgb, strength)` to each covered pixel of a dab (through straight
/// RGBA, so it works for Gray/CMYK/Lab too; untouched pixels are never round-tripped).
fn color_dab(fmt: &PixelFormat, work: &mut Region, fp: &Footprint, strength: impl Fn(f32) -> f32, f: impl Fn([f32; 3], f32) -> [f32; 3]) {
    let r = fp.rect.intersect(&work.rect);
    let n = fmt.channels();
    let mut enc = [0.0f32; 8];
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            let k = strength(fp.at(x, y));
            if k <= 0.0 {
                continue;
            }
            let px = work.px_mut(x, y);
            let rgba = to_rgba(fmt, px);
            let o = f([rgba[0], rgba[1], rgba[2]], k);
            from_rgba_into(fmt, [o[0], o[1], o[2], rgba[3]], &mut enc);
            let a = alpha_index(fmt);
            for c in 0..n {
                if Some(c) != a {
                    px[c] = enc[c];
                }
            }
        }
    }
}

/// Side of the cells in which Dodge and Burn remember, per touched pixel, the coverage applied so
/// far and the original pixel (copied from the working pixels the first time a dab reaches it).
/// Dense cells rather than a map per pixel: a map lookup per covered pixel made long strokes with
/// large brushes over ten times slower.
const TONE_CELL: i32 = 64;

/// The [`TONE_CELL`] cells, on the layer's grid, that `area` overlaps.
fn tone_cells(area: Rect) -> u64 {
    if area.is_empty() {
        return 0;
    }
    let span = |a: i32, b: i32| u64::try_from(i64::from((b - 1).div_euclid(TONE_CELL)) - i64::from(a.div_euclid(TONE_CELL)) + 1).unwrap_or(0);
    span(area.x0, area.x1).saturating_mul(span(area.y0, area.y1))
}

/// Apply `f(value, strength)` to the first channel of each covered pixel of a dab on a one-channel
/// surface (Grayscale, a layer mask), leaving any alpha channel as it is.
fn grey_dab(work: &mut Region, fp: &Footprint, spacing: f32, f: impl Fn(f32, f32) -> f32) {
    let r = fp.rect.intersect(&work.rect);
    let strength = drag_strength(fp, spacing);
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            let k = strength(fp.at(x, y));
            if k > 0.0 {
                let px = work.px_mut(x, y);
                px[0] = f(px[0], k);
            }
        }
    }
}

/// Scale the stored a and b of each covered pixel of a Lab dab by [`sponge_chroma_gain`], keeping
/// L and any alpha (#13036). The channels hold `(a + 128) / 255`.
fn lab_chroma_dab(work: &mut Region, fp: &Footprint, spacing: f32) {
    let r = fp.rect.intersect(&work.rect);
    let strength = drag_strength(fp, spacing);
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            let k = strength(fp.at(x, y));
            if k > 0.0 {
                let g = sponge_chroma_gain(k);
                let px = work.px_mut(x, y);
                for v in &mut px[1..3] {
                    *v = ((*v * 255.0 - 128.0) * g + 128.0) / 255.0;
                }
            }
        }
    }
}

/// Dodge and Burn: a stroke tones each pixel once, from its original colour, mixed in by the
/// stroke's coverage there (`toned` is the full-exposure colour). Dabs build up coverage as in a
/// brush stroke, capped at full coverage, so Exposure caps a stroke the way Opacity caps a paint
/// stroke: overlapping dabs and passes within one stroke don't compound the tone curve, and a
/// new stroke builds on the last.
fn tone_stroke(fmt: PixelFormat, toned: impl Fn([f32; 3]) -> [f32; 3] + Send + 'static) -> DabEffect {
    struct Cell {
        cov: Vec<f32>,
        orig: Vec<f32>,
    }
    let mut cells: std::collections::HashMap<(i32, i32), Cell> = std::collections::HashMap::new();
    let a = alpha_index(&fmt);
    let n = fmt.channels();
    Box::new(move |work, fp| {
        let r = fp.rect.intersect(&work.rect);
        if r.is_empty() {
            return;
        }
        let mut enc = [0.0f32; 8];
        for cy in r.y0.div_euclid(TONE_CELL)..=(r.y1 - 1).div_euclid(TONE_CELL) {
            for cx in r.x0.div_euclid(TONE_CELL)..=(r.x1 - 1).div_euclid(TONE_CELL) {
                let cr = Rect::new(cx * TONE_CELL, cy * TONE_CELL, cx * TONE_CELL + TONE_CELL, cy * TONE_CELL + TONE_CELL);
                let part = r.intersect(&cr);
                if part.is_empty() {
                    continue;
                }
                let len = (TONE_CELL * TONE_CELL) as usize;
                // Coverage -1: not touched yet, so `orig` isn't filled in for that pixel.
                let cell = cells.entry((cx, cy)).or_insert_with(|| Cell { cov: vec![-1.0; len], orig: vec![0.0; len * n] });
                for y in part.y0..part.y1 {
                    for x in part.x0..part.x1 {
                        let k = fp.at(x, y).clamp(0.0, 1.0);
                        if k <= 0.0 {
                            continue;
                        }
                        let i = ((y - cr.y0) * TONE_CELL + (x - cr.x0)) as usize;
                        let (Some(prev), Some(src)) = (cell.cov.get_mut(i), cell.orig.get_mut(i * n..i * n + n)) else { continue };
                        if *prev < 0.0 {
                            // First touch: the working pixel is still the original.
                            src.copy_from_slice(work.px(x, y));
                            *prev = 0.0;
                        }
                        // Dabs build up the stroke's coverage as a brush stroke's do (flow), up
                        // to full coverage; the tone is applied once, from the original.
                        let k = *prev + k * (1.0 - *prev);
                        if k <= *prev {
                            continue;
                        }
                        *prev = k;
                        let o = to_rgba(&fmt, src);
                        let t = toned([o[0], o[1], o[2]]);
                        let m = [o[0] + (t[0] - o[0]) * k, o[1] + (t[1] - o[1]) * k, o[2] + (t[2] - o[2]) * k];
                        from_rgba_into(&fmt, [m[0], m[1], m[2], o[3]], &mut enc);
                        let px = work.px_mut(x, y);
                        for c in 0..n {
                            if Some(c) != a {
                                px[c] = enc[c];
                            }
                        }
                    }
                }
            }
        }
    })
}

/// Strength of [`linear_midtones`] per unit of Exposure.
const LINEAR_MIDTONES_STRENGTH: f32 = 1.34;

/// The Midtones Dodge (`burn = false`) or Burn curve for one linear value of a 32-bit document at
/// exposure `e` (0..1): `v ± 1.34·e·v²·(1 − v)^1.5`, each channel on its own. It is fitted to the
/// reference's 32-bit results (#12687, #12674), which tone the stored linear values: much gentler on the
/// mid tones than the 8-bit curve on gamma-encoded values, and the shadows are left alone. Black
/// and white stay put, values outside 0..1 (light above white) are kept as they are, and tones
/// stay in order at every exposure.
#[inline]
fn linear_midtones(v: f32, e: f32, burn: bool) -> f32 {
    if !(v > 0.0 && v < 1.0) {
        return v;
    }
    let d = LINEAR_MIDTONES_STRENGTH * e.clamp(0.0, 1.0) * v * v * (1.0 - v).powf(1.5);
    if burn { v - d } else { v + d }
}

/// The Grayscale and layer-mask reference was measured at Exposure 50 % only (#12675, #12689);
/// other exposures keep the RGB curve.
const MEASURED_SINGLE_CHANNEL_EXPOSURE: f32 = 0.5;

/// The 32-bit reference was measured at Exposure 50 % only (#12687, #12674); other exposures keep the
/// gamma curve.
const MEASURED_LINEAR_EXPOSURE: f32 = 0.5;

/// Dodge or Burn of a 32-bit colour with the curve the other bit depths use, except that light above
/// white isn't clipped: Protect Tones scales such a colour to its new luma without gamut
/// compression, which would pull it back to 1.0 (#12687, #12674). Such a colour whose luma isn't
/// positive (a negative channel outweighs it) can't be scaled by luma, so it takes the per-channel
/// curve, as with Protect Tones off, which keeps light above white too. Other colours get today's
/// result.
#[inline]
fn dodge_burn_float(c: [f32; 3], e: f32, range: ToneRange, burn: bool, protect: bool) -> [f32; 3] {
    if protect && c.iter().any(|&v| v > 1.0) {
        let l = luma(c);
        if l > 1e-6 {
            let nl = tone_curve(l, e, range, burn);
            return c.map(|v| v * nl / l);
        }
        return dodge_burn(c, e, range, burn, false);
    }
    dodge_burn(c, e, range, burn, protect)
}

/// [`sponge`] for a float colour: one with a channel above white keeps it above white (the gamut
/// compression would pull it back to 1) and is pulled back only where a channel goes negative.
/// Other colours get [`sponge`]'s result.
#[inline]
fn sponge_float(c: [f32; 3], amount: f32, saturate: bool, vibrance: bool) -> [f32; 3] {
    let a = amount.clamp(0.0, 1.0);
    if a <= 0.0 || c.iter().all(|&v| v <= 1.0) {
        return sponge(c, amount, saturate, vibrance);
    }
    let a = if vibrance {
        let s = photocraft_algo::retouch::saturation(c);
        a * if saturate { 1.0 - s } else { 0.25 + 0.75 * s }
    } else {
        a
    };
    let l = luma(c);
    let k = if saturate { 1.0 + a } else { 1.0 - a };
    let out = c.map(|v| l + (v - l) * k);
    let lo = out[0].min(out[1]).min(out[2]);
    if lo < 0.0 && l - lo > 1e-9 {
        let t = l / (l - lo);
        return out.map(|v| l + (v - l) * t);
    }
    out
}

fn tone_range(p: &Value, cmd: &str) -> Result<ToneRange> {
    match string(p, "range", "midtones") {
        "shadows" => Ok(ToneRange::Shadows),
        "midtones" => Ok(ToneRange::Midtones),
        "highlights" => Ok(ToneRange::Highlights),
        o => Err(bad(cmd, format!("unknown range `{o}` (shadows|midtones|highlights)"))),
    }
}

/// A sequential-dab tool's settings (Dodge, Burn, Sponge, Blur, Sharpen, Smudge), parsed once and
/// turned into its per-dab effect, for the commit and the live preview alike.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum DabTool {
    Tone { burn: bool, range: ToneRange, exposure: f32, protect: bool, single: bool },
    Sponge { saturate: bool, vibrance: bool, flow: f32, single: bool },
    Focus { sharpen: bool, strength: f32, protect: bool, canvas: Rect, mode: BlendMode },
    Smudge { strength: f32, finger: Option<[f32; 4]>, max_size: f32, mode: BlendMode },
}

/// `paint.blur`'s and `paint.smudge`'s `mode` (#12642, #12959): the options bar's seven Painting
/// Modes, Normal when absent.
fn painting_mode(p: &Value, cmd: &str) -> Result<BlendMode> {
    use BlendMode::{Color, Darken, Hue, Lighten, Luminosity, Normal, Saturation};
    let Some(v) = p.get("mode") else { return Ok(Normal) };
    let named = v.as_str().and_then(parse_blend).filter(|m| matches!(m, Normal | Darken | Lighten | Hue | Saturation | Color | Luminosity));
    named.ok_or_else(|| {
        let given = v.as_str().map_or_else(|| v.to_string(), str::to_owned);
        bad(cmd, format!("unknown mode `{given}` (normal|darken|lighten|hue|saturation|color|luminosity)"))
    })
}

/// One dab's edit of the working copy.
pub(crate) type DabEffect = Box<dyn FnMut(&mut Region, &Footprint) + Send>;

/// Pixels an effect reads beyond the dab it writes. Smudge's pickup is a fixed-size square,
/// independent of pressure, roundness and the dab's current angle.
#[derive(Clone, Copy)]
enum DabNeighborhood {
    Halo(i32),
    Smudge(i32),
}

impl DabNeighborhood {
    fn halo(self) -> i32 {
        match self {
            Self::Halo(radius) | Self::Smudge(radius) => radius,
        }
    }

    fn read_rect(self, rect: Rect, dab: &photocraft_paint::Dab) -> Rect {
        match self {
            Self::Halo(radius) => rect.inflate(radius),
            Self::Smudge(radius) => {
                let (x, y) = (dab.center.x.floor() as i32, dab.center.y.floor() as i32);
                rect.union(&Rect::new(
                    x.saturating_sub(radius),
                    y.saturating_sub(radius),
                    x.saturating_add(radius).saturating_add(1),
                    y.saturating_add(radius).saturating_add(1),
                ))
            }
        }
    }
}

impl DabTool {
    /// The tool for `cmd` and its history label.
    pub(super) fn parse(s: &Session, cmd: &str, p: &Value, stroke: &Stroke) -> Result<(Self, &'static str)> {
        Ok(match cmd {
            "paint.dodge" | "paint.burn" => {
                let burn = cmd == "paint.burn";
                let tool = Self::Tone {
                    burn,
                    range: tone_range(p, cmd)?,
                    exposure: num(p, "exposure", 50.0).clamp(1.0, 100.0) / 100.0,
                    protect: flag(p, "protectTones", true),
                    // The layer's pixels or its layer mask: there a Grayscale surface takes the
                    // reference's single-channel curve. An alpha channel, the Quick Mask and a
                    // filter mask weren't measured.
                    single: matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Pixels | crate::channel_cmds::Target::Mask),
                };
                (tool, if burn { "Burn Tool" } else { "Dodge Tool" })
            }
            "paint.sponge" => {
                let saturate = match string(p, "mode", "desaturate") {
                    "desaturate" => false,
                    "saturate" => true,
                    o => return Err(bad(cmd, format!("unknown mode `{o}` (desaturate|saturate)"))),
                };
                // The layer's pixels or its layer mask: there a Grayscale surface takes the
                // reference's single-channel response (#13034). An alpha channel, the Quick Mask
                // and a filter mask weren't measured.
                // An explicit colour-channel target (`color`/`colors`) is reported as Pixels but keeps
                // the colour path.
                let colour_target = p.get("target").and_then(|t| t.get("color").or_else(|| t.get("colors"))).is_some();
                let single =
                    !colour_target && matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Pixels | crate::channel_cmds::Target::Mask);
                (Self::Sponge { saturate, vibrance: flag(p, "vibrance", true), flow: stroke.brush.flow, single }, "Sponge Tool")
            }
            "paint.blur" | "paint.sharpen" => {
                let sharpen = cmd == "paint.sharpen";
                let tool = Self::Focus {
                    sharpen,
                    strength: num(p, "strength", 50.0).clamp(1.0, 100.0) / 100.0,
                    protect: flag(p, "protectDetail", true),
                    // Where Blur reads its neighbours; beyond it the edge pixel repeats (#12640).
                    canvas: s.active().map_or(Rect::EMPTY, |st| st.doc.bounds()),
                    // Blur's Mode (#12642); Sharpen's Mode is its own item and stays Normal.
                    mode: if sharpen { BlendMode::Normal } else { painting_mode(p, cmd)? },
                };
                (tool, if sharpen { "Sharpen Tool" } else { "Blur Tool" })
            }
            "paint.smudge" => {
                let finger = flag(p, "fingerPainting", false).then_some(s.tools.foreground);
                let strength = num(p, "strength", 50.0).clamp(1.0, 100.0) / 100.0;
                (Self::Smudge { strength, finger, max_size: stroke.brush.size, mode: painting_mode(p, cmd)? }, "Smudge Tool")
            }
            o => return Err(bad(o, "not a sequential-dab tool")),
        })
    }

    /// Bytes the tool's effect keeps for the whole stroke beside the working copies of `area` (`ch`
    /// channels): Dodge and Burn's [`TONE_CELL`] cells, a coverage value and the original pixel for
    /// each pixel of every cell the area overlaps ([`tone_stroke`]), and Smudge's carried colour
    /// over its whole pickup square. The other tools keep nothing.
    fn retained_bytes(&self, area: Rect, ch: usize) -> u64 {
        let f32s = |n: u64| n.saturating_mul(std::mem::size_of::<f32>() as u64);
        let ch = ch as u64;
        match self {
            Self::Tone { .. } => f32s(tone_cells(area).saturating_mul((TONE_CELL * TONE_CELL) as u64).saturating_mul(ch + 1)),
            Self::Smudge { max_size, .. } => {
                let side = u64::try_from(Smudge::sampling_radius(*max_size)).map_or(0, |r| 2 * r + 1);
                f32s(side.saturating_mul(side).saturating_mul(ch))
            }
            Self::Sponge { .. } | Self::Focus { .. } => 0,
        }
    }

    /// How far past a dab the tool reads (and its footprint reaches past the canvas).
    #[cfg(test)]
    pub(super) fn halo(&self) -> i32 {
        self.neighborhood().halo()
    }

    /// How far around each dab the effect reads (Blur and Sharpen read a neighbourhood).
    fn neighborhood(&self) -> DabNeighborhood {
        match self {
            // Protect Detail sharpens against its own, wider Gaussian (#12938).
            Self::Focus { sharpen: true, protect: true, .. } => DabNeighborhood::Halo((photocraft_algo::retouch::PROTECT_DETAIL_SIGMA * 3.0).ceil() as i32 + 1),
            // Blur's 3x3 step (#12640) and Sharpen's without Protect Detail (#12939) read one pixel
            // around the dab.
            Self::Focus { .. } => DabNeighborhood::Halo(1),
            Self::Smudge { max_size, .. } => DabNeighborhood::Smudge(Smudge::sampling_radius(*max_size)),
            _ => DabNeighborhood::Halo(0),
        }
    }

    /// The per-dab effect on a working copy in `fmt`, for a brush of `spacing`.
    pub(super) fn effect(&self, fmt: PixelFormat, spacing: f32) -> DabEffect {
        let sp = spacing;
        match self.clone() {
            // An 8-bit Grayscale document or layer mask has its own default curve in the reference
            // (#12675, #12689). Other depths, ranges, exposures, Protect Tones off and the other
            // single-channel targets weren't measured and keep the RGB curve.
            Self::Tone { burn, range: ToneRange::Midtones, exposure, protect: true, single: true }
                if fmt.mode == ColorMode::Grayscale && fmt.sample == SampleType::U8 && (exposure - MEASURED_SINGLE_CHANNEL_EXPOSURE).abs() < 1e-4 =>
            {
                tone_stroke(fmt, move |c| c.map(|v| single_channel_midtones(v, burn)))
            }
            // A 32-bit RGB document holds linear values, which the reference's default Dodge and Burn
            // tone with their own curve. Grayscale, the other ranges, Protect Tones off and the other
            // exposures weren't measured there and keep the gamma curve, without clipping light
            // above white.
            Self::Tone { burn, range: ToneRange::Midtones, exposure, protect: true, .. }
                if fmt.sample == SampleType::F32 && fmt.mode == ColorMode::Rgb && (exposure - MEASURED_LINEAR_EXPOSURE).abs() < 1e-4 =>
            {
                tone_stroke(fmt, move |c| c.map(|v| linear_midtones(v, exposure, burn)))
            }
            Self::Tone { burn, range, exposure, protect, .. } if fmt.sample == SampleType::F32 => {
                tone_stroke(fmt, move |c| dodge_burn_float(c, exposure, range, burn, protect))
            }
            Self::Tone { burn, range, exposure, protect, .. } => tone_stroke(fmt, move |c| dodge_burn(c, exposure, range, burn, protect)),
            // A grey has no saturation, so an 8-bit Grayscale document or layer mask has its own
            // response in the reference (#13034), measured at Flow 50 % with Vibrance on. Other
            // depths, flows, Vibrance off and the other single-channel targets weren't measured
            // and keep the colour path, which leaves a grey as it is.
            Self::Sponge { saturate, vibrance: true, flow, single: true }
                if fmt.mode == ColorMode::Grayscale && fmt.sample == SampleType::U8 && (flow - SPONGE_SINGLE_CHANNEL_FLOW).abs() < 1e-4 =>
            {
                Box::new(move |work, fp| grey_dab(work, fp, sp, |v, k| sponge_single_channel(v, k, saturate)))
            }
            // The reference's 32-bit RGB Desaturate scales the chroma of the linear values in Oklab,
            // and Lab's scales the stored a and b (#13036), measured at Flow 50 % with Vibrance on.
            // Saturate, Vibrance off, other flows and the other models weren't measured and keep
            // the legacy curve below.
            Self::Sponge { saturate: false, vibrance: true, flow, .. }
                if fmt.mode == ColorMode::Rgb && fmt.sample == SampleType::F32 && (flow - SPONGE_SINGLE_CHANNEL_FLOW).abs() < 1e-4 =>
            {
                Box::new(move |work, fp| color_dab(&fmt, work, fp, drag_strength(fp, sp), sponge_oklab_chroma))
            }
            Self::Sponge { saturate: false, vibrance: true, flow, .. } if fmt.mode == ColorMode::Lab && (flow - SPONGE_SINGLE_CHANNEL_FLOW).abs() < 1e-4 => {
                Box::new(move |work, fp| lab_chroma_dab(work, fp, sp))
            }
            // Flow is already in the dab's coverage. The reference RGB response applies to integer
            // RGB surfaces, including 16-bit. Float RGB and the other models use the legacy curve.
            Self::Sponge { saturate, vibrance, .. } if fmt.mode == ColorMode::Rgb && fmt.sample != SampleType::F32 => {
                Box::new(move |work, fp| color_dab(&fmt, work, fp, |k| k, |c, k| sponge_rgb(c, k, sp, saturate, vibrance)))
            }
            // A float document keeps light above white, which the gamut compression would pull back.
            Self::Sponge { saturate, vibrance, .. } if fmt.sample == SampleType::F32 => {
                Box::new(move |work, fp| color_dab(&fmt, work, fp, |k| per_dab(k * 0.5, sp), |c, k| sponge_float(c, k, saturate, vibrance)))
            }
            Self::Sponge { saturate, vibrance, .. } => {
                Box::new(move |work, fp| color_dab(&fmt, work, fp, |k| per_dab(k * 0.5, sp), |c, k| sponge(c, k, saturate, vibrance)))
            }
            Self::Focus { sharpen: false, strength, canvas, mode, .. } => blur_effect(&fmt, strength, canvas, mode),
            Self::Focus { protect: false, strength, canvas, .. } => sharpen_effect(&fmt, strength, canvas),
            Self::Focus { sharpen, strength, protect, .. } => {
                let a = alpha_index(&fmt);
                // Sharpen sharpens alpha too (#12940), measured at 8 bits only: 16- and 32-bit
                // layers keep their alpha as before.
                let keep_alpha = if sharpen && fmt.sample != SampleType::U8 { a } else { None };
                let mut shares = ProtectDetailShares::default();
                Box::new(move |work, fp| {
                    let r = fp.rect.intersect(&work.rect);
                    let (share, fresh) = if sharpen && protect { shares.next(fp) } else { (1.0, Vec::new()) };
                    if r.is_empty() || (sharpen && protect && (share <= 0.0 || fresh.iter().all(|&f| f <= 0.0))) {
                        return;
                    }
                    let fresh_at = |x: i32, y: i32| fresh[(y - fp.rect.y0) as usize * fp.rect.width() as usize + (x - fp.rect.x0) as usize];
                    let (w, h, n) = (work.width(), work.height(), work.ch);
                    let win = ((r.x0 - work.rect.x0) as usize, (r.y0 - work.rect.y0) as usize, (r.x1 - work.rect.x0) as usize, (r.y1 - work.rect.y0) as usize);
                    let out = local_sharpen(&work.data, w, h, n, a, win, 1.0, protect);
                    let rw = r.width() as usize;
                    // Row-parallel, like the blur itself (#5426).
                    let (wx0, wy0) = (work.rect.x0, work.rect.y0);
                    work.data.par_chunks_mut(w * n).enumerate().for_each(|(row, line)| {
                        let y = wy0 + row as i32;
                        if y < r.y0 || y >= r.y1 {
                            return;
                        }
                        for x in r.x0..r.x1 {
                            // Protect Detail: one click at 50 % does half of what 100 % does, and
                            // a drag over a point adds up to the reference's 4 dabs (#12938).
                            // Spread over `1/spacing` dabs (`per_dab`), a click did 7 % of it at
                            // the default 10 % spacing.
                            let k = if sharpen && protect { fresh_at(x, y) * strength * share } else { per_dab(fp.at(x, y) * strength, sp) };
                            if k <= 0.0 {
                                continue;
                            }
                            let o = ((y - r.y0) as usize * rw + (x - r.x0) as usize) * n;
                            let i = (x - wx0) as usize * n;
                            let px = &mut line[i..i + n];
                            for c in 0..n {
                                if Some(c) != keep_alpha {
                                    px[c] += (out[o + c] - px[c]) * k;
                                }
                            }
                        }
                    });
                })
            }
            Self::Smudge { strength, finger, max_size, mode } => {
                let finger_px = finger.map(|fg| photocraft_raster::from_rgba(&fmt, fg));
                // The Mode was measured in 8-bit RGB (#12959); other colour modes and depths smudge as Normal.
                let measured = fmt.mode == photocraft_color::ColorMode::Rgb && fmt.sample == photocraft_color::SampleType::U8;
                let mode = if measured { mode } else { BlendMode::Normal };
                // Premultiplied mixing: transparent pixels carry no colour, so no dark fringes.
                let mut sm = Smudge::new(strength, finger_px, max_size).with_alpha(alpha_index(&fmt)).with_mode(mode);
                Box::new(move |work, fp| sm.dab(work, fp))
            }
        }
    }
}

fn blur_mode_pixel(mode: BlendMode, d: [f32; 4], s: [f32; 4], k: f32, hdr: bool, eps: f32) -> [f32; 4] {
    let (da, sa) = (d[3], s[3]);
    let oa = da * (1.0 - k) + sa * k;
    let cb = [d[0], d[1], d[2]];
    let cs = [s[0], s[1], s[2]];
    let blended =
        if da > 0.0 { if hdr { photocraft_color::blend::blend_rgb_hdr(mode, cb, cs) } else { photocraft_color::blend::blend_rgb(mode, cb, cs) } } else { cs };
    let b: [f32; 3] = std::array::from_fn(|i| blended[i] * da + cs[i] * (1.0 - da));
    if b.iter().zip(cb).all(|(b, c)| (b - c).abs() <= eps) {
        return [cb[0], cb[1], cb[2], oa];
    }
    let mut out = [0.0; 4];
    if oa > 0.0 {
        for i in 0..3 {
            out[i] = (cb[i] * da * (1.0 - k) + b[i] * sa * k) / oa;
        }
    } else {
        for i in 0..3 {
            out[i] = cb[i] * (1.0 - k) + cs[i] * k;
        }
    }
    out[3] = oa;
    out
}

/// The Blur tool's dab (#12640): each pixel under the tip moves by `strength × tipAlpha` towards
/// the 3x3 binomial blur of the working copy, read inside `canvas` with the edge pixel repeated
/// beyond it. Every dab applies in full to the result of the one before, so a drag compounds the
/// step (four dabs over each point at 25 % spacing) and a click at 50 % does half of 100 %.
/// Mode (#12642) combines the blurred colour with the pixel as a paint colour would; alpha blurs
/// as in Normal. Only pixels inside the canvas change.
fn blur_effect(fmt: &PixelFormat, strength: f32, canvas: Rect, mode: BlendMode) -> DabEffect {
    let fmt = *fmt;
    let a = alpha_index(&fmt);
    Box::new(move |work, fp| {
        let r = fp.rect.intersect(&work.rect).intersect(&canvas);
        let read = work.rect.intersect(&canvas);
        if r.is_empty() || read.is_empty() {
            return;
        }
        let (w, h, n) = (work.width(), work.height(), work.ch);
        let (wx0, wy0) = (work.rect.x0, work.rect.y0);
        let local = |q: Rect| ((q.x0 - wx0) as usize, (q.y0 - wy0) as usize, (q.x1 - wx0) as usize, (q.y1 - wy0) as usize);
        let out = local_blur3x3(&work.data, w, h, n, a, local(r), local(read));
        let rw = r.width() as usize;
        if out.len() < rw * r.height() as usize * n {
            return;
        }
        // Row-parallel, like the Sharpen dab.
        work.data.par_chunks_mut(w * n).enumerate().for_each(|(row, line)| {
            let y = wy0 + row as i32;
            if y < r.y0 || y >= r.y1 {
                return;
            }
            for x in r.x0..r.x1 {
                let k = fp.at(x, y) * strength;
                if k <= 0.0 {
                    continue;
                }
                let o = ((y - r.y0) as usize * rw + (x - r.x0) as usize) * n;
                let i = (x - wx0) as usize * n;
                if let (Some(px), Some(b)) = (line.get_mut(i..i + n), out.get(o..o + n)) {
                    if mode == BlendMode::Normal {
                        match a {
                            // Mixed premultiplied, so a partial step next to transparency doesn't
                            // show the colour stored under transparent pixels.
                            Some(a) => photocraft_paint::retouch::mix_premultiplied(px, b, a, k),
                            None => {
                                for (p, b) in px.iter_mut().zip(b) {
                                    *p += (b - *p) * k;
                                }
                            }
                        }
                        continue;
                    }
                    let d = to_rgba(&fmt, px);
                    let s = to_rgba(&fmt, b);
                    let eps = if matches!(fmt.mode, ColorMode::Cmyk | ColorMode::Lab | ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone) {
                        1e-6
                    } else {
                        0.0
                    };
                    let c = blur_mode_pixel(mode, d, s, k, fmt.sample == SampleType::F32, eps);
                    if c[..3] == d[..3] {
                        if let Some(a) = a {
                            px[a] = c[3];
                        }
                    } else {
                        let mut enc = [0.0f32; 8];
                        from_rgba_into(&fmt, c, &mut enc);
                        px.copy_from_slice(&enc[..n]);
                    }
                }
            }
        });
    })
}

/// The Sharpen tool's dab with Protect Detail off (#12939): each pixel under the tip moves by
/// `strength × tipAlpha` towards its 3x3 sharpen ([`local_sharpen3x3`], `v + ½ × (v − mean8)`),
/// read inside `canvas` with the edge pixel repeated beyond it, as Blur's dab does. Every dab
/// applies in full to the result of the one before, so a click at 50 % does half of 100 % and a
/// drag builds dab on dab. Colour is clamped to 0..1 after this mix except in 32-bit documents,
/// and alpha is sharpened at 8 bits only and clamped the same way (#12940). Only pixels inside the
/// canvas change.
fn sharpen_effect(fmt: &PixelFormat, strength: f32, canvas: Rect) -> DabEffect {
    let a = alpha_index(fmt);
    // 16- and 32-bit layers keep their alpha (#12940 measured 8 bits only).
    let keep_alpha = if fmt.sample != SampleType::U8 { a } else { None };
    let clamp = fmt.sample != SampleType::F32;
    Box::new(move |work, fp| {
        let r = fp.rect.intersect(&work.rect).intersect(&canvas);
        let read = work.rect.intersect(&canvas);
        if r.is_empty() || read.is_empty() {
            return;
        }
        let (w, h, n) = (work.width(), work.height(), work.ch);
        let (wx0, wy0) = (work.rect.x0, work.rect.y0);
        let local = |q: Rect| ((q.x0 - wx0) as usize, (q.y0 - wy0) as usize, (q.x1 - wx0) as usize, (q.y1 - wy0) as usize);
        let out = local_sharpen3x3(&work.data, w, h, n, a, local(r), local(read));
        let rw = r.width() as usize;
        if out.len() < rw * r.height() as usize * n {
            return;
        }
        work.data.par_chunks_mut(w * n).enumerate().for_each(|(row, line)| {
            let y = wy0 + row as i32;
            if y < r.y0 || y >= r.y1 {
                return;
            }
            for x in r.x0..r.x1 {
                let k = fp.at(x, y) * strength;
                if k <= 0.0 {
                    continue;
                }
                let o = ((y - r.y0) as usize * rw + (x - r.x0) as usize) * n;
                let i = (x - wx0) as usize * n;
                if let (Some(px), Some(s)) = (line.get_mut(i..i + n), out.get(o..o + n)) {
                    for (c, (p, s)) in px.iter_mut().zip(s).enumerate() {
                        if Some(c) == keep_alpha {
                            continue;
                        }
                        let v = *p + (s - *p) * k;
                        *p = if clamp { v.clamp(0.0, 1.0) } else { v };
                    }
                }
            }
        });
    })
}

/// The reference application refuses a Dodge, Burn, Sponge, Blur, Sharpen or Smudge stroke in
/// Indexed Color and Bitmap documents, with its alert's words (#12686, #12673, #13033, #12656,
/// #12953, #12967); other modes (Multichannel and Duotone were not measured) paint as before. The
/// live stroke checks this too, so it previews nothing there.
fn mode_refusal(s: &Session, cmd: &str) -> Result<()> {
    let tool = match cmd {
        "paint.dodge" => "dodge tool",
        "paint.burn" => "burn tool",
        "paint.sponge" => "sponge tool",
        "paint.blur" => "blur tool",
        "paint.sharpen" => "sharpen tool",
        "paint.smudge" => "smudge tool",
        _ => return Ok(()),
    };
    let why = match s.active().map(|st| st.doc.mode) {
        Some(photocraft_color::ColorMode::Indexed) => "it does not work with Indexed Color images (convert image to RGB Color mode to edit).",
        Some(photocraft_color::ColorMode::Bitmap) => "it does not work with Bitmap images (convert image to Grayscale mode to edit).",
        _ => return Ok(()),
    };
    Err(EngineError::Other(format!("Could not use the {tool} because {why}")))
}

/// Dodge, Burn, Sponge, Blur, Sharpen and Smudge: each dab edits a working copy in order
/// (`apply_dab_stroke_clipped`, on the canvas). Blur, Sharpen and Smudge can sample all layers.
pub(super) fn dab_cmd(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    mode_refusal(s, cmd)?;
    let (stroke, id) = parse_brush(s, p, cmd)?;
    let (tool, label) = DabTool::parse(s, cmd, p, &stroke)?;
    let all = matches!(tool, DabTool::Focus { .. } | DabTool::Smudge { .. }) && sample_all_layers(p);
    // The live stroke the canvas already drew for exactly this commit (`LiveDab::into_commit`):
    // take its pixels instead of running every dab again (the hitch on release).
    let live = s.live_commit.take().filter(|l| l.matches(s, cmd, p, &stroke.points));
    let from_live = live.is_some();
    let dmg = run_stroke(s, label, id, p, |pre, surf, sel, lock| {
        if let Some(l) = live {
            *surf = l.surface;
            return Ok(l.bounds);
        }
        let fmt = surf.format();
        let mut effect = tool.effect(fmt, stroke.brush.spacing);
        let mut sampler = all.then(|| AllLayers::new(pre, fmt));
        // Only the canvas changes, and only it (plus what the effect reads around a dab) is
        // copied, so a brush far larger than the image costs what the image does (#5633). The
        // copies (original, working, mixed back; Sample All Layers adds a composite and its
        // render) and what the effect keeps for the whole stroke (Dodge and Burn's tone cells,
        // Smudge's carry) are priced before they are made, and the working area is held to the
        // sequential-dab stroke budget every dab stroke is ([`admit_dab_commit`]).
        let what = format!("the {label} stroke");
        let ch = fmt.channels();
        let admit = |area: Rect| admit_dab_commit(area, ch, if all { 5 } else { 3 }, tool.retained_bytes(area, ch), &what, cmd);
        let (halo, canvas) = (tool.neighborhood().halo(), pre.bounds());
        apply_dab_stroke_clipped(surf, &stroke, sel, lock, halo, canvas, admit, |work, fp| match &mut sampler {
            Some(all) => all.dab(work, fp, |w, f| effect(w, f)),
            None => effect(work, fp),
        })
    })?;
    let mut r = json!({ "damage": damage_json(dmg) });
    if from_live {
        r["fromLive"] = json!(true);
    }
    Ok(r)
}

/// The most pixels a sequential-dab stroke works on at once: 2³⁰, a 32,768 × 32,768 area. Clipped
/// to the canvas, one dab stays far below it (a soft 5000 px tip covers about 75 megapixels), so
/// only a stroke across a huge canvas reaches it. Tests use a far lower budget, so proving a
/// refusal never comes near allocating the real one.
#[cfg(not(test))]
const DAB_BUDGET: u64 = 1 << 30;
#[cfg(test)]
const DAB_BUDGET: u64 = 1 << 20;

/// Refuse a sequential-dab working area of `ch` channels over [`DAB_BUDGET`], or one the browser
/// can't fit, before anything is allocated: `copies` `f32` buffers of it alive at once, plus the
/// `retained` bytes the effect keeps for the whole stroke ([`DabTool::retained_bytes`]).
fn admit_dab_area(area: Rect, ch: usize, copies: u64, retained: u64, what: &str) -> Result<()> {
    admit_dab_area_with(area, ch, copies, retained, what, photocraft_engine_core::memory_gate::ensure)
}

/// Admit a sequential-dab commit's clipped working `area` (`cmd` names it in errors): the budget
/// every sequential-dab stroke is held to ([`fits_dab_stroke_budget`], three dense planes, "stroke
/// too large" past it), then [`admit_dab_area`]. Measured on the clipped area, so a brush far
/// larger than a small canvas still paints.
fn admit_dab_commit(area: Rect, ch: usize, copies: u64, retained: u64, what: &str, cmd: &str) -> Result<()> {
    if !fits_dab_stroke_budget(area, ch) {
        return Err(bad(cmd, StrokeTooLarge.to_string()));
    }
    admit_dab_area(area, ch, copies, retained, what)
}

/// [`admit_dab_area`] against the memory check `gate`. `gate` is a parameter so tests can refuse
/// at a fixed limit without the memory gate's process-wide simulation.
fn admit_dab_area_with(area: Rect, ch: usize, copies: u64, retained: u64, what: &str, gate: impl FnOnce(&str, u64) -> Result<()>) -> Result<()> {
    let (w, h) = (u64::from(area.width()), u64::from(area.height()));
    let px = w.saturating_mul(h);
    if px > DAB_BUDGET {
        return Err(crate::allocation::error(what, &format!("it would work on {w} x {h} px at once, more than the {DAB_BUDGET} px limit")));
    }
    let bytes = px.saturating_mul(ch as u64).saturating_mul(std::mem::size_of::<f32>() as u64).saturating_mul(copies);
    gate(&format!("paint {what}"), bytes.saturating_add(retained))?;
    crate::allocation::checkpoint(what)
}

/// What a live sequential-dab stroke's errors call it.
const LIVE_WHAT: &str = "a live stroke preview";

/// What a live stroke's memory checks add beyond each dab's copies: nothing. They run dab by dab,
/// so they may count only what each dab newly allocates; what the stroke keeps across dabs (its
/// working tiles, Dodge and Burn's tone cells, Smudge's carry) builds up as it goes, untracked.
const LIVE_RETAINED: u64 = 0;

/// Side of the tiles a live sequential-dab stroke keeps its working pixels in ([`WorkTiles`]).
const WORK_TILE: i32 = 128;

/// The working copy of a live sequential-dab stroke: the target's native channels as `f32`, in
/// tiles copied from the pre-stroke surface the first time a dab writes to them. Unlike a
/// `Surface`, it isn't rounded to the document's depth between dabs, so each dab sees what the
/// commit's working copy (`apply_dab_stroke_clipped`) holds and the preview is the commit's pixels.
struct WorkTiles {
    ch: usize,
    tiles: std::collections::HashMap<(i32, i32), Vec<f32>>,
}

impl WorkTiles {
    fn new(ch: usize) -> Self {
        Self { ch, tiles: std::collections::HashMap::new() }
    }

    fn tile_rect((tx, ty): (i32, i32)) -> Rect {
        Rect::new(tx * WORK_TILE, ty * WORK_TILE, tx * WORK_TILE + WORK_TILE, ty * WORK_TILE + WORK_TILE)
    }

    /// The tiles `r` overlaps.
    fn coords(r: Rect) -> impl Iterator<Item = (i32, i32)> {
        let (x0, x1) = (r.x0.div_euclid(WORK_TILE), (r.x1 - 1).div_euclid(WORK_TILE));
        let (y0, y1) = (r.y0.div_euclid(WORK_TILE), (r.y1 - 1).div_euclid(WORK_TILE));
        let empty = r.is_empty();
        (y0..=y1).filter(move |_| !empty).flat_map(move |ty| (x0..=x1).map(move |tx| (tx, ty)))
    }

    /// The working pixels of `r`: the pre-stroke pixels `pre` where no dab has written yet. An
    /// error rather than an abort when the allocator can't supply the copy.
    fn read(&self, pre: &Surface, r: Rect) -> Result<Region> {
        let n = self.ch;
        let len = (r.width() as usize)
            .checked_mul(r.height() as usize)
            .and_then(|px| px.checked_mul(n))
            .ok_or_else(|| crate::allocation::error(LIVE_WHAT, "requested size overflowed"))?;
        let mut out = Region { rect: r, ch: n, data: crate::allocation::filled(len, 0.0, LIVE_WHAT)? };
        let mut buf = Vec::new();
        for c in Self::coords(r) {
            let tr = Self::tile_rect(c);
            let part = r.intersect(&tr);
            let w = part.width() as usize * n;
            let tile = self.tiles.get(&c);
            if tile.is_none() {
                pre.read_region_into(part, &mut buf);
            }
            for y in part.y0..part.y1 {
                let src = match tile {
                    Some(t) => t.get(((y - tr.y0) * WORK_TILE + (part.x0 - tr.x0)) as usize * n..).and_then(|s| s.get(..w)),
                    None => buf.get((y - part.y0) as usize * w..).and_then(|s| s.get(..w)),
                };
                let dst = out.index(part.x0, y) * n;
                if let (Some(s), Some(d)) = (src, out.data.get_mut(dst..dst + w)) {
                    d.copy_from_slice(s);
                }
            }
        }
        Ok(out)
    }

    /// Store `region` as the working pixels of its rectangle.
    fn write(&mut self, pre: &Surface, region: &Region) {
        let (r, n) = (region.rect, self.ch);
        for c in Self::coords(r) {
            let tr = Self::tile_rect(c);
            let tile = self.tiles.entry(c).or_insert_with(|| pre.read_region(tr));
            let part = r.intersect(&tr);
            let w = part.width() as usize * n;
            for y in part.y0..part.y1 {
                let dst = ((y - tr.y0) * WORK_TILE + (part.x0 - tr.x0)) as usize * n;
                let src = region.index(part.x0, y) * n;
                if let (Some(s), Some(d)) = (region.data.get(src..src + w), tile.get_mut(dst..dst + w)) {
                    d.copy_from_slice(s);
                }
            }
        }
    }
}

/// A Dodge, Burn, Sponge, Blur, Sharpen or Smudge stroke shown while it is drawn: each new dab
/// runs the tool's effect on a working copy of the target, in order, and the changed area is
/// mixed back over the original at the brush opacity, as `apply_dab_stroke_clipped` does on
/// release. The working copy keeps full precision ([`WorkTiles`]), so the pixels are the
/// commit's, and the commit takes them over ([`Session::offer_live_dab`]) instead of running
/// every dab again. Sample All Layers isn't previewed (its composite spans the whole stroke).
pub struct LiveDab {
    /// The active document with the stroke so far.
    pub doc: std::sync::Arc<Document>,
    cmd: String,
    ctx: photocraft_paint::BrushContext,
    generator: photocraft_paint::dynamics::DabGenerator,
    /// Only the current batch is retained; sequential effects don't use accumulated coverage.
    pending: Vec<photocraft_paint::Dab>,
    dual_pending: Vec<photocraft_paint::Dab>,
    done: usize,
    effect: DabEffect,
    neighborhood: DabNeighborhood,
    /// Where the stroke changes pixels: the canvas for the tools whose commit is clipped to it
    /// ([`Self::begin`]), [`UNCLIPPED`] for the ones whose commit isn't (Color Replacement,
    /// Background Eraser, Impressionist), so each preview is its commit.
    clip: Rect,
    pre_surf: Surface,
    colors: Option<crate::color_channels::ColorChannels>,
    work: WorkTiles,
    id: Option<LayerId>,
    params: Value,
    opacity: f32,
    sel: Option<Surface>,
    lock: bool,
    bounds: Rect,
    /// Show the dabs finishing the stroke would add, so the preview at the last point is the
    /// commit. Only for effects that a repeated dab doesn't change (Color Replacement): the
    /// tail runs on a scratch copy at every push, so an effect that carries paint from dab to
    /// dab (Smudge) would drift.
    preview_tail: bool,
    /// Where the shown tail is.
    tail: Rect,
    /// The tool and brush the stroke started with, which its commit must still have: the
    /// document revision doesn't cover the session's brush or foreground colour. `None` for
    /// strokes whose commit renders itself (Color Replacement).
    tool: Option<(DabTool, Box<BrushSettings>)>,
    /// The document and revision the stroke started on, for strokes started from the session's
    /// active document ([`Self::with_effect`]); `None` for strokes on a prepared copy.
    base: Option<(photocraft_doc::DocId, u64)>,
    /// Whether each footprint is built with the dab's modulation map
    /// ([`photocraft_paint::retouch::Footprint::mods`], #13160) — only Color Replacement with
    /// Anti-alias off reads it; the second rasterising pass is not paid by the other tools.
    footprint_mods: bool,
    /// Every point rendered so far, in order.
    points: Vec<StrokePoint>,
}

impl LiveDab {
    /// Start a live stroke of `cmd` from its params; their `points` are rendered.
    pub fn begin(s: &Session, cmd: &str, p: &Value) -> Result<Self> {
        mode_refusal(s, cmd)?;
        has_pixel_layer(s).map_err(EngineError::Other)?;
        if sample_all_layers(p) {
            return Err(bad(cmd, "Sample All Layers strokes aren't previewed live"));
        }
        // The stroke's target when the params name none: the tool is chosen by it, as in the command.
        let captured = crate::channel_cmds::inject_target(s, cmd, p.clone());
        let p = &captured;
        let (stroke, id) = parse_brush(s, p, cmd)?;
        let (tool, _) = DabTool::parse(s, cmd, p, &stroke)?;
        let (neighborhood, spacing, brush) = (tool.neighborhood(), stroke.brush.spacing, Box::new(stroke.brush.clone()));
        let effect = tool.clone();
        // Clipped to the canvas, as `dab_cmd` commits it (#5633).
        let canvas = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
        let mut live = Self::with_neighborhood(s, cmd, p, stroke, id, neighborhood, canvas, |pre| effect.effect(pre.format(), spacing))?;
        live.tool = Some((tool, brush));
        Ok(live)
    }

    /// [`Self::begin`] running `effect` at each dab in place of the tool's own, so a test can see
    /// what the clipped stroke hands an effect.
    #[cfg(test)]
    pub(super) fn begin_with_effect(s: &Session, cmd: &str, p: &Value, effect: DabEffect) -> Result<Self> {
        // The stroke's target when the params name none: the tool is chosen by it, as in the command.
        let captured = crate::channel_cmds::inject_target(s, cmd, p.clone());
        let p = &captured;
        let (stroke, id) = parse_brush(s, p, cmd)?;
        let (tool, _) = DabTool::parse(s, cmd, p, &stroke)?;
        let canvas = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
        Self::with_neighborhood(s, cmd, p, stroke, id, tool.neighborhood(), canvas, |_| effect)
    }

    /// How many of the stroke's dabs the preview has run.
    #[cfg(test)]
    pub(super) fn dabs_done(&self) -> usize {
        self.done
    }

    /// Start a live stroke of `cmd` that runs `effect` (made from the target before the stroke)
    /// at each dab of `stroke`, reading `halo` pixels around it. `p` gives the target. Not clipped,
    /// like the commits of the tools that use it (`apply_dab_stroke`).
    pub(crate) fn with_effect(
        s: &Session,
        cmd: &str,
        p: &Value,
        stroke: Stroke,
        id: Option<LayerId>,
        halo: i32,
        effect: impl FnOnce(&Surface) -> DabEffect,
    ) -> Result<Self> {
        Self::with_neighborhood(s, cmd, p, stroke, id, DabNeighborhood::Halo(halo), UNCLIPPED, effect)
    }

    #[allow(clippy::too_many_arguments)]
    fn with_neighborhood(
        s: &Session,
        cmd: &str,
        p: &Value,
        stroke: Stroke,
        id: Option<LayerId>,
        neighborhood: DabNeighborhood,
        clip: Rect,
        effect: impl FnOnce(&Surface) -> DabEffect,
    ) -> Result<Self> {
        let captured = crate::channel_cmds::inject_target(s, cmd, p.clone());
        let p = &captured;
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let base = (st.doc.id, st.revision);
        let doc = (*st.doc).clone();
        let mut live = Self::with_neighborhood_on(doc, cmd, p, stroke, id, neighborhood, clip, effect)?;
        live.base = Some(base);
        live.colors = crate::color_channels::target(s, p)?;
        if let Some(colors) = live.colors {
            let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut live.doc), live.id, &live.params)?;
            crate::color_channels::restrict_region(&live.pre_surf, surf, colors, live.bounds)?;
        }
        Ok(live)
    }

    /// [`Self::with_effect`] on `doc`, a copy of the active document with what the commit's own
    /// edit does first (the Background Eraser's Background turned into a normal layer, say).
    pub(crate) fn with_effect_on(
        doc: Document,
        cmd: &str,
        p: &Value,
        stroke: Stroke,
        id: Option<LayerId>,
        halo: i32,
        effect: impl FnOnce(&Surface) -> DabEffect,
    ) -> Result<Self> {
        Self::with_neighborhood_on(doc, cmd, p, stroke, id, DabNeighborhood::Halo(halo), UNCLIPPED, effect)
    }

    #[allow(clippy::too_many_arguments)]
    fn with_neighborhood_on(
        mut doc: Document,
        cmd: &str,
        p: &Value,
        stroke: Stroke,
        id: Option<LayerId>,
        neighborhood: DabNeighborhood,
        clip: Rect,
        effect: impl FnOnce(&Surface) -> DabEffect,
    ) -> Result<Self> {
        let colors = crate::color_channels::explicit(p, crate::channel_cmds::color_count(&doc))?;
        let sel = doc.selection.clone();
        let (surf, lock) = crate::channel_cmds::target_surface(&mut doc, id, p)?;
        let pre_surf = surf.clone();
        let effect = effect(&pre_surf);
        // Generate the same dabs as `apply_dab_stroke_clipped` (zoom 1), without a StrokeRenderer:
        // its accumulated coverage isn't used here, and each effect rasterizes its own footprint.
        let ctx = photocraft_paint::BrushContext::new(&stroke.brush);
        let generator = photocraft_paint::dynamics::DabGenerator::new(&stroke.brush, 1.0);
        let mut live = Self {
            doc: std::sync::Arc::new(doc),
            cmd: cmd.into(),
            ctx,
            generator,
            pending: Vec::new(),
            dual_pending: Vec::new(),
            done: 0,
            effect,
            neighborhood,
            clip,
            work: WorkTiles::new(pre_surf.channels()),
            pre_surf,
            colors,
            id,
            params: p.clone(),
            opacity: stroke.brush.opacity,
            sel,
            lock,
            bounds: Rect::EMPTY,
            preview_tail: false,
            tail: Rect::EMPTY,
            tool: None,
            base: None,
            footprint_mods: false,
            points: Vec::new(),
        };
        live.push(&stroke.points)?;
        Ok(live)
    }

    /// Also show the stroke's finishing dabs (see `preview_tail`).
    pub(crate) fn with_tail_preview(mut self) -> Result<Self> {
        self.preview_tail = true;
        self.push(&[])?;
        Ok(self)
    }

    /// Mix the dabs back without the layer's transparency lock, for a tool that erases a locked
    /// layer anyway (the Background Eraser). Call it before pushing any points: build the dab with
    /// the stroke's points taken out, then [`Self::push`] them (as `live_background_eraser` does),
    /// because points pushed before it were already mixed back with the lock.
    pub(crate) fn unlocked(mut self) -> Self {
        self.lock = false;
        self
    }

    /// Build each footprint of this stroke with the dab's modulation map (see
    /// [`photocraft_paint::retouch::Footprint::mods`], #13160). Call it before pushing any points:
    /// the flag decides how the footprints are rasterised, per dab.
    pub(crate) fn with_footprint_mods(mut self) -> Self {
        self.footprint_mods = true;
        self
    }

    /// Everything the stroke has touched so far.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Run this batch's primary dabs in order, rasterizing each footprint exactly once.
    fn run_new_dabs(&mut self) -> Result<Rect> {
        let ctx = &self.ctx;
        let mut new = std::mem::take(&mut self.pending);
        // As in `apply_dab_stroke`, sequential effects consume only primary footprints. Keep
        // generating dual dabs so the generator's state advances just as it did in StrokeRenderer.
        self.dual_pending.clear();
        let (clip, ch) = (self.clip, self.work.ch);
        let ring = clip.inflate(self.neighborhood.halo());
        let mut dmg = Rect::EMPTY;
        for (k, d) in new.iter().enumerate() {
            // As in `apply_dab_stroke_clipped`: a dab off the canvas does nothing (the effect sees
            // it with nothing to read or change, so Protect Detail counts it), and each dab
            // copies only its part of the canvas plus what its effect reads around it (#5633).
            // Its footprint also covers its part of the halo ring past the canvas, which is kept
            // here for later dabs to read, as the commit's working copy keeps it, but never shown.
            // Smudge's region (its pickup square) can be narrower than that ring, and Smudge never
            // picks up from the ring, so its footprint stops at the region.
            let r = ctx.dab_rect(d, false).intersect(&clip);
            if r.is_empty() {
                (self.effect)(&mut Region::new(Rect::EMPTY, ch), &footprint_within(ctx, d, self.done.saturating_add(k), Rect::EMPTY, clip));
                continue;
            }
            let read = self.neighborhood.read_rect(r, d);
            admit_dab_area(read, ch, 2, LIVE_RETAINED, LIVE_WHAT)?;
            let mut region = self.work.read(&self.pre_surf, read)?;
            let (i, area) = (self.done.saturating_add(k), ring.intersect(&read));
            let fp = if self.footprint_mods { footprint_within_with_mods(ctx, d, i, area, clip) } else { footprint_within(ctx, d, i, area, clip) };
            (self.effect)(&mut region, &fp);
            self.work.write(&self.pre_surf, &region.crop(fp.rect));
            dmg = dmg.union(&r);
        }
        self.done = self.done.saturating_add(new.len());
        new.clear();
        self.pending = new;
        Ok(dmg)
    }

    /// Mix the working pixels of `r` back over the original into the shown document.
    fn show(&mut self, r: Rect, work: &Region) -> Result<()> {
        let orig = Region { rect: r, ch: self.work.ch, data: crate::allocation::read_region(&self.pre_surf, r, LIVE_WHAT)? };
        let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.id, &self.params)?;
        photocraft_paint::retouch::mix_back(surf, &orig, work, r, self.opacity, self.sel.as_ref(), self.lock);
        Ok(())
    }

    /// The working pixels of `r`, for [`Self::show`]: priced first, with the original and the
    /// mixed result alongside.
    fn work_for_show(&self, r: Rect) -> Result<Region> {
        admit_dab_area(r, self.work.ch, 3, LIVE_RETAINED, LIVE_WHAT)?;
        self.work.read(&self.pre_surf, r)
    }

    /// Render more points; returns the rectangle that changed.
    /// Invalid coordinates reject the whole batch without changing the preview.
    /// Only the position and pressure (with whether it was supplied) of `pts` are used: the commands take no tilt or times.
    pub fn push(&mut self, pts: &[StrokePoint]) -> Result<Rect> {
        let damage = self.push_inner(pts)?;
        if let Some(colors) = self.colors {
            let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.id, &self.params)?;
            crate::color_channels::restrict_region(&self.pre_surf, surf, colors, damage)?;
        }
        Ok(damage)
    }

    fn push_inner(&mut self, pts: &[StrokePoint]) -> Result<Rect> {
        crate::brush_cmds::check_coords(pts, &self.cmd)?;
        let pts: Vec<_> = pts.iter().map(|q| StrokePoint { pressure_present: q.pressure_present, ..StrokePoint::new(q.x, q.y, q.pressure) }).collect();
        self.points.extend_from_slice(&pts);
        self.generator.push(&pts, &mut self.pending, &mut self.dual_pending);
        let shown = self.render_batch();
        if shown.is_err() {
            // The batch stopped part-way (a copy over the budget, or one the allocator couldn't
            // supply): these pixels are no longer the command's, so its commit renders itself.
            self.tool = None;
        }
        shown
    }

    /// Run the generated dabs and show them (with the finishing dabs, if previewed).
    fn render_batch(&mut self) -> Result<Rect> {
        let dmg = self.run_new_dabs()?;
        let ctx = &self.ctx;
        let (clip, halo) = (self.clip, self.neighborhood.halo());
        // The finishing dabs, run on a scratch copy of the working pixels.
        let mut tail = None;
        if self.preview_tail {
            let mut generator = self.generator.clone();
            let (mut ds, mut dual) = (Vec::new(), Vec::new());
            generator.finish(&mut ds, &mut dual);
            let r = ds.iter().fold(Rect::EMPTY, |a, d| a.union(&ctx.dab_rect(d, false).intersect(&clip)));
            if !r.is_empty() {
                let read = r.inflate(halo);
                admit_dab_area(read, self.work.ch, 2, LIVE_RETAINED, LIVE_WHAT)?;
                let mut region = self.work.read(&self.pre_surf, read)?;
                for (k, d) in ds.iter().enumerate() {
                    if ctx.dab_rect(d, false).intersect(&clip).is_empty() {
                        let off = footprint_within(ctx, d, self.done.saturating_add(k), Rect::EMPTY, clip);
                        (self.effect)(&mut Region::new(Rect::EMPTY, region.ch), &off);
                        continue;
                    }
                    let (i, area) = (self.done.saturating_add(k), clip.inflate(halo));
                    let fp = if self.footprint_mods { footprint_within_with_mods(ctx, d, i, area, clip) } else { footprint_within(ctx, d, i, area, clip) };
                    (self.effect)(&mut region, &fp);
                }
                tail = Some((r, region.crop(r)));
            }
        }
        // Back to the stroke without the previous tail.
        let old = std::mem::replace(&mut self.tail, Rect::EMPTY);
        let shown = dmg.union(&old);
        let tail_rect = tail.as_ref().map_or(Rect::EMPTY, |(r, _)| *r);
        if shown.is_empty() && tail_rect.is_empty() {
            return Ok(Rect::EMPTY);
        }
        self.bounds = self.bounds.union(&dmg).union(&tail_rect);
        if !shown.is_empty() {
            let work = self.work_for_show(shown)?;
            self.show(shown, &work)?;
        }
        if let Some((r, work)) = tail {
            self.show(r, &work)?;
            self.tail = r;
        }
        Ok(shown.union(&tail_rect))
    }

    /// The finished stroke as its commit would take it over ([`Session::offer_live_dab`]): the
    /// finishing dabs are run, and the pixels are the ones the command with the same params and
    /// points paints. Only while the brush, tool settings and layer are still the ones the stroke
    /// started with: the document revision doesn't cover those.
    pub(crate) fn into_commit(mut self, s: &Session) -> Result<crate::brush_cmds::LiveCommit> {
        let (Some((tool, brush)), Some(base)) = (self.tool.take(), self.base) else {
            return Err(bad(&self.cmd, "this stroke's commit renders itself"));
        };
        let (stroke, id) = parse_brush(s, &self.params, &self.cmd)?;
        let (now, _) = DabTool::parse(s, &self.cmd, &self.params, &stroke)?;
        if now != tool || stroke.brush != *brush || id != self.id {
            return Err(bad(&self.cmd, "the brush, tool options or layer changed during the stroke"));
        }
        self.generator.finish(&mut self.pending, &mut self.dual_pending);
        let dmg = self.run_new_dabs()?;
        let shown = dmg.union(&self.tail);
        if !shown.is_empty() {
            let work = self.work_for_show(shown)?;
            self.show(shown, &work)?;
        }
        self.bounds = self.bounds.union(&dmg);
        let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.id, &self.params)?;
        if let Some(colors) = self.colors {
            crate::color_channels::restrict_region(&self.pre_surf, surf, colors, shown)?;
        }
        let surface = surf.clone();
        Ok(crate::brush_cmds::LiveCommit {
            mixer: None,
            cmd: self.cmd,
            base,
            params: self.params,
            seed: None,
            points: self.points,
            surface,
            bounds: self.bounds,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A memory check that admits up to `limit` bytes.
    fn up_to(limit: u64) -> impl FnOnce(&str, u64) -> Result<()> {
        move |what, need| if need <= limit { Ok(()) } else { Err(EngineError::Other(format!("{what}: {need} bytes, {limit} available"))) }
    }

    #[test]
    fn dab_admission_counts_what_the_effect_keeps_for_the_stroke() {
        // A 290 × 190 px RGBA working area, at the commit's 3 copies. Dodge and Burn also keep the
        // 5 × 4 tone cells it overlaps (64 px squares on the layer's grid, a coverage value and the
        // original pixel per pixel); a 200 px Smudge keeps its 205 px pickup square's carry. With
        // memory for exactly the copies, the estimate before counted neither, and both fit; now
        // they are refused, and admitted once the memory covers them too.
        let (area, ch) = (Rect::new(10, 10, 300, 200), 4);
        let copies: u64 = 290 * 190 * 4 * 4 * 3;
        let dodge = DabTool::Tone { burn: false, range: ToneRange::Midtones, exposure: 0.5, protect: true, single: false };
        let smudge = DabTool::Smudge { strength: 0.5, finger: None, max_size: 200.0, mode: BlendMode::Normal };
        assert_eq!(dodge.retained_bytes(area, ch), 5 * 4 * (64 * 64) * (4 + 1) * 4);
        assert_eq!(smudge.retained_bytes(area, ch), 205 * 205 * 4 * 4);
        for tool in [&dodge, &smudge] {
            let retained = tool.retained_bytes(area, ch);
            assert!(admit_dab_area_with(area, ch, 3, 0, "t", up_to(copies)).is_ok(), "{tool:?}: the copies alone fit");
            assert!(admit_dab_area_with(area, ch, 3, retained, "t", up_to(copies)).is_err(), "{tool:?}: refused");
            assert!(admit_dab_area_with(area, ch, 3, retained, "t", up_to(copies + retained)).is_ok(), "{tool:?}: fits");
        }
        // Sponge, Blur and Sharpen keep nothing beyond the copies.
        for tool in [
            DabTool::Sponge { saturate: true, vibrance: false, flow: 1.0, single: false },
            DabTool::Focus { sharpen: false, strength: 0.5, protect: false, sigma: 2.0, canvas: Rect::EMPTY },
            DabTool::Focus { sharpen: true, strength: 0.5, protect: true, sigma: 2.0, canvas: Rect::EMPTY },
        ] {
            assert_eq!(tool.retained_bytes(area, ch), 0, "{tool:?}");
        }
        // Cells are whole and on the layer's grid: 2 px across a cell edge keep two of them, a pixel
        // left of and above the origin keeps the cell there, and no area keeps none.
        let cell = (64 * 64) * (4 + 1) * 4;
        assert_eq!(dodge.retained_bytes(Rect::new(63, 0, 65, 1), ch), 2 * cell);
        assert_eq!(dodge.retained_bytes(Rect::new(-1, -1, 0, 0), ch), cell);
        assert_eq!(dodge.retained_bytes(Rect::EMPTY, ch), 0);
    }

    #[test]
    fn dab_commit_holds_the_clipped_area_to_the_dab_stroke_budget() {
        // An area over the sequential-dab stroke budget is refused as every dab stroke is, before
        // the commit's own admission (whose test budget is far lower) is asked.
        let huge = Rect::new(0, 0, 40_000, 40_000);
        assert!(!fits_dab_stroke_budget(huge, 4));
        let err = admit_dab_commit(huge, 4, 3, 0, "the Blur Tool stroke", "paint.blur").unwrap_err().to_string();
        assert!(err.contains("paint.blur") && err.contains(&StrokeTooLarge.to_string()), "{err}");
        // A brush far larger than a small canvas works on the canvas plus its halo: far inside it.
        let small = Rect::new(0, 0, 32, 24).inflate(13);
        assert!(fits_dab_stroke_budget(small, 4));
        assert!(admit_dab_commit(small, 4, 3, 0, "the Blur Tool stroke", "paint.blur").is_ok());
    }
}

#[cfg(test)]
#[path = "dodge_refuses_indexed_tests.rs"]
mod dodge_refuses_indexed_tests;

#[cfg(test)]
#[path = "sharpen_refuses_indexed_tests.rs"]
mod sharpen_refuses_indexed_tests;

#[cfg(test)]
#[path = "burn_refuses_indexed_tests.rs"]
mod burn_refuses_indexed_tests;

#[cfg(test)]
#[path = "sponge_refuses_indexed_tests.rs"]
mod sponge_refuses_indexed_tests;

#[cfg(test)]
#[path = "blur_refuses_indexed_tests.rs"]
mod blur_refuses_indexed_tests;

#[cfg(test)]
#[path = "smudge_refuses_indexed_tests.rs"]
mod smudge_refuses_indexed_tests;

#[cfg(test)]
#[path = "smudge_mode_tests.rs"]
mod smudge_mode_tests;

#[cfg(test)]
#[path = "sharpen_alpha_tests.rs"]
mod sharpen_alpha_tests;

#[cfg(test)]
#[path = "burn_grayscale_tests.rs"]
mod burn_grayscale_tests;

#[cfg(test)]
#[path = "sponge_grayscale_tests.rs"]
mod sponge_grayscale_tests;

#[cfg(test)]
#[path = "sponge_32bit_lab_tests.rs"]
mod sponge_32bit_lab_tests;

#[cfg(test)]
#[path = "dodge_grayscale_tests.rs"]
mod dodge_grayscale_tests;

#[cfg(test)]
#[path = "dodge_32bit_linear_tests.rs"]
mod dodge_32bit_linear_tests;

#[cfg(test)]
#[path = "burn_32bit_linear_tests.rs"]
mod burn_32bit_linear_tests;

#[cfg(test)]
#[path = "blur_dab_kernel_tests.rs"]
mod blur_dab_kernel_tests;

#[cfg(test)]
#[path = "blur_mode_tests.rs"]
mod blur_mode_tests;

#[cfg(test)]
#[path = "sharpen_dab_kernel_tests.rs"]
mod sharpen_dab_kernel_tests;

#[cfg(test)]
#[path = "blur_32bit_linear_tests.rs"]
mod blur_32bit_linear_tests;
