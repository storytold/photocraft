use super::sampling::{AllLayers, sample_all_layers};
use super::{
    BlendMode, BrushSettings, Document, EngineError, Footprint, IndexedParallelIterator, IntoParallelRefMutIterator, LayerId, ParallelIterator,
    ParallelSliceMut, PixelFormat, PointBounds, Rect, Region, Result, Session, Smudge, Stroke, StrokePoint, Surface, ToneRange, Value, alpha_index,
    apply_dab_stroke_at_press, bad, damage_json, dodge_burn, flag, from_rgba_into, has_pixel_layer, json, local_sharpen, num, parse_blend, parse_brush_timed,
    reject_huge_stroke, run_stroke, sponge, string, targets_pixels, to_rgba,
};
// `smudge_mode_tests` builds a stroke through the entry point that takes no times.
#[cfg(test)]
use super::parse_brush;
use photocraft_algo::retouch::{
    SPONGE_SINGLE_CHANNEL_FLOW, alt_swap_tone_curve, dodge_burn_by_luma, dodge_curve, local_blur3x3, local_sharpen3x3, luma, single_channel_dodge,
    single_channel_midtones, sponge_chroma_gain, sponge_oklab_chroma, sponge_rgb, sponge_single_channel, tone_curve,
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

/// Whether a dab over `r` is big enough to tone its rows on all cores: for a small one waking the
/// threads costs more than they save.
fn worth_threads(r: Rect) -> bool {
    r.width() as usize * r.height() as usize >= 128 * 128
}

/// Apply an RGB colour transform `f(rgb, strength)` to each covered pixel of a dab (through straight
/// RGBA, so it works for Gray/CMYK/Lab too; untouched pixels are never round-tripped).
fn color_dab(fmt: &PixelFormat, work: &mut Region, fp: &Footprint, strength: impl Fn(f32) -> f32 + Sync, f: impl Fn([f32; 3], f32) -> [f32; 3] + Sync) {
    let r = fp.rect.intersect(&work.rect);
    if r.is_empty() {
        return;
    }
    let (n, a) = (fmt.channels(), alpha_index(fmt));
    let (x0, stride) = (work.rect.x0, work.width() * n);
    let top = (r.y0 - work.rect.y0) as usize * stride;
    let rows = &mut work.data[top..top + r.height() as usize * stride];
    let row = |(row, line): (usize, &mut [f32])| {
        let mut enc = [0.0f32; 8];
        for x in r.x0..r.x1 {
            let k = strength(fp.at(x, r.y0 + row as i32));
            if k <= 0.0 {
                continue;
            }
            let i = (x - x0) as usize * n;
            let px = &mut line[i..i + n];
            let rgba = to_rgba(fmt, px);
            let o = f([rgba[0], rgba[1], rgba[2]], k);
            from_rgba_into(fmt, [o[0], o[1], o[2], rgba[3]], &mut enc);
            for c in 0..n {
                if Some(c) != a {
                    px[c] = enc[c];
                }
            }
        }
    };
    // The CMYK profile is thread-local: each task enters the caller's, so a row converts the same
    // on whichever worker it lands (and not through a profile another task left active there).
    let cmyk = photocraft_color::convert::active_cmyk_space();
    let row = |item: (usize, &mut [f32])| photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || row(item));
    if worth_threads(r) {
        rows.par_chunks_mut(stride).enumerate().for_each(row);
    } else {
        rows.chunks_mut(stride).enumerate().for_each(row);
    }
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

/// Side of the cells in which a Dodge or Burn stroke remembers what it did to each touched pixel.
/// Dense cells rather than a map per pixel: a map lookup per covered pixel made long strokes with
/// large brushes over ten times slower.
const TONE_CELL: i32 = 64;

/// Write the colour `c` to the pixel `px`, leaving any alpha channel as it is.
fn put_colour(fmt: &PixelFormat, px: &mut [f32], c: [f32; 3]) {
    let a = alpha_index(fmt);
    let mut enc = [0.0f32; 8];
    from_rgba_into(fmt, [c[0], c[1], c[2], a.and_then(|a| px.get(a).copied()).unwrap_or(1.0)], &mut enc);
    for (i, (p, v)) in px.iter_mut().zip(enc).enumerate() {
        if Some(i) != a {
            *p = v;
        }
    }
}

/// How far one full dab moves a channel from `o` towards the furthest the stroke may take it, and
/// that furthest value: `toned` is the channel after one dab, `limit` the stroke's limit. Where one
/// dab already does as much as the limit or more, or goes the other way, the dab is the limit.
/// An infinite channel of a float document has no such step and stays as it is; it leaves the others
/// without a limit, so there too the dab is the limit.
fn build_up_step(o: f32, toned: f32, limit: f32) -> (f32, f32) {
    let (d, full) = (toned - o, limit - o);
    if !d.is_finite() {
        (o, 0.0)
    } else if !full.is_finite() {
        (toned, 1.0)
    } else if d == 0.0 {
        (limit, 0.0)
    } else if d * full > 0.0 && d.abs() < full.abs() {
        (limit, d / full)
    } else {
        (toned, 1.0)
    }
}

/// Dodge and Burn (#12681, #12664): Exposure is what each dab does, so the dabs that overlap within
/// one stroke build up. A pixel's first dab gives `toned`, and every dab moves it the same fraction
/// of the way that is left to `limit`, both worked out from its colour when the stroke began. So a
/// drag tones more than a click, going back and forth ends at the limit (what one dab at 100 %
/// Exposure does), and at 100 % a drag is one dab wherever the tip covers the pixel fully. A new
/// stroke starts again from the pixels as they are then.
///
/// The dabs the airbrush's clock lays while the pointer is held still ([`photocraft_paint::Dab::timed`],
/// #12665) build up in the same way. Any other dab on the centre of the one before (the second dab
/// an airbrush press starts with, the stamps of Scattering's Count with Scatter 0) only adds the
/// coverage the dabs of its own centre don't have there yet (not the coverage other centres of the
/// stroke gave the pixel), at the share the pixel's dab before it used (the first dab's, for a
/// click), so where the tip covers a pixel fully a click tones the same with
/// Airbrush on or off, and a channel the first dab leaves alone stays alone on the rest of the tip.
///
/// `later`, when given, is the curve that sets the share of the dabs after a pixel's first, where it
/// is more than `toned` gives: `toned` may leave a channel (almost) alone that the limit moves, and
/// the stroke would not get to the limit there. `least` is a lower bound of that share, for a
/// channel near 0 that only the limit's gamut compression lifts.
///
/// `past_limit` is Dodge with Airbrush on (#12682): there a dab of the airbrush's clock on a pixel the
/// stroke already touched tones the pixel as it stands, so a held pointer goes on past the limit. The
/// limit moves along, so the dabs of a drag that follow don't undo it. With `held_bound`, those held
/// dabs keep each channel between its colour when the stroke began and what `held_bound` makes of
/// that colour.
fn build_up_stroke(
    fmt: PixelFormat,
    limit: BoxedTone,
    later: Option<BoxedTone>,
    least: f32,
    past_limit: bool,
    held_bound: Option<BoxedTone>,
    toned: impl Fn([f32; 3]) -> [f32; 3] + Send + Sync + 'static,
) -> DabEffect {
    /// A touched pixel. The colour is kept here, not read back from the working pixels, so a CMYK or
    /// Lab pixel doesn't drift by a conversion per dab.
    #[derive(Clone, Copy)]
    struct Px {
        /// The stroke's coverage, or -1 when no dab has touched the pixel yet.
        cov: f32,
        now: [f32; 3],
        limit: [f32; 3],
        /// The share of the dabs after the pixel's first.
        step: [f32; 3],
        /// The share the pixel's latest dab used, which a repeat dab on the same centre carries on.
        last: [f32; 3],
        /// The coverage of the same-centre group of dabs the pixel's latest dab was in, and the id
        /// of that group.
        group: f32,
        gid: u32,
        /// Whether a later group than the pixel's first has reached it.
        again: bool,
        /// The colour the stroke began with, and what `held_bound` made of it.
        start: [f32; 3],
        bound: [f32; 3],
    }
    /// A row of cells (its y in cells, first working row, cells by x) and the working rows it covers.
    type Band<'a> = (i32, i32, Vec<(i32, Vec<Px>)>, &'a mut [f32]);
    const UNTOUCHED: Px =
        Px { cov: -1.0, now: [0.0; 3], limit: [0.0; 3], step: [0.0; 3], last: [0.0; 3], group: 0.0, gid: 0, again: false, start: [0.0; 3], bound: [0.0; 3] };
    let mut cells: std::collections::HashMap<(i32, i32), Vec<Px>> = std::collections::HashMap::new();
    // Closer to the limit than this is at the limit, so later dabs have nothing to do there: less
    // than a 16-bit level, and nothing in a float document, which stores finer steps.
    let done = if fmt.sample == SampleType::F32 { 0.0 } else { 1e-5 };
    let n = fmt.channels();
    let mut last_center: Option<photocraft_geom::Point> = None;
    let mut groups = 0u32;
    Box::new(move |work, fp| {
        let repeat = last_center.replace(fp.dab.center) == Some(fp.dab.center) && !fp.dab.timed;
        // A dab that is not a repeat starts a new group of same-centre dabs; a repeat joins the
        // group of the dab before it (also a piece of a dab laid apart, which covers other pixels).
        // Id 0 is no group, which a fresh pixel carries.
        if !repeat {
            groups = groups.checked_add(1).unwrap_or(1);
        }
        let gid = groups.max(1);
        let r = fp.rect.intersect(&work.rect);
        if r.is_empty() {
            return;
        }
        let (x0, stride) = (work.rect.x0, work.width() * n);
        let len = (TONE_CELL * TONE_CELL) as usize;
        // One row of cells and the working rows it covers per task: a pixel reads and writes only
        // its own place in both. The cells are out of the map meanwhile.
        let mut rest = &mut work.data[(r.y0 - work.rect.y0) as usize * stride..];
        let mut bands = Vec::new();
        for cy in r.y0.div_euclid(TONE_CELL)..=(r.y1 - 1).div_euclid(TONE_CELL) {
            let y0 = r.y0.max(cy * TONE_CELL);
            let (lines, tail) = rest.split_at_mut((r.y1.min(cy * TONE_CELL + TONE_CELL) - y0) as usize * stride);
            rest = tail;
            let row: Vec<_> = (r.x0.div_euclid(TONE_CELL)..=(r.x1 - 1).div_euclid(TONE_CELL))
                .map(|cx| (cx, cells.remove(&(cx, cy)).unwrap_or_else(|| vec![UNTOUCHED; len])))
                .collect();
            bands.push((cy, y0, row, lines));
        }
        let tone_band = |(cy, y0, row, lines): &mut Band| {
            for (cx, cell) in row {
                let cr = Rect::new(*cx * TONE_CELL, *cy * TONE_CELL, *cx * TONE_CELL + TONE_CELL, *cy * TONE_CELL + TONE_CELL);
                let part = r.intersect(&cr);
                for y in part.y0..part.y1 {
                    for x in part.x0..part.x1 {
                        let add = fp.at(x, y).clamp(0.0, 1.0);
                        if add <= 0.0 {
                            continue;
                        }
                        let Some(p) = cell.get_mut(((y - cr.y0) * TONE_CELL + (x - cr.x0)) as usize) else { continue };
                        let at = (y - *y0) as usize * stride + (x - x0) as usize * n;
                        let px = &mut lines[at..at + n];
                        let mut step = p.step;
                        let first = p.cov < 0.0;
                        if first {
                            let o = to_rgba(&fmt, px);
                            let o = [o[0], o[1], o[2]];
                            let (t, l) = (toned(o), limit(o));
                            let next = later.as_ref().map(|later| later(o));
                            *p = Px { cov: 0.0, now: o, start: o, bound: held_bound.as_ref().map_or(o, |bound| bound(o)), ..UNTOUCHED };
                            for c in 0..3 {
                                (p.limit[c], step[c]) = build_up_step(o[c], t[c], l[c]);
                                p.step[c] = next.map_or(step[c], |next| build_up_step(o[c], next[c], l[c]).1.max(step[c])).max(least);
                            }
                        }
                        let cov = p.cov;
                        p.cov += add * (1.0 - cov);
                        // The coverage of the same-centre group the dab belongs to, before and after it:
                        // a dab that starts a group on this pixel (a pixel the group has not touched yet,
                        // also when the stroke's earlier centres have) has none before it.
                        let before = if p.gid == gid { p.group } else { 0.0 };
                        p.again |= cov > 0.0 && p.gid != gid;
                        p.group = before + add * (1.0 - before);
                        p.gid = gid;
                        let from = p.now;
                        // A repeat dab goes on with the share the pixel's dab before it used (the first
                        // dab's, where that was its first), so the two together are one dab of their
                        // combined coverage.
                        if before == 0.0 {
                            p.last = step;
                        }
                        let used = p.last;
                        let held = (past_limit && fp.dab.timed && !first).then(|| toned(from));
                        for c in 0..3 {
                            if let Some(t) = held {
                                let (d, left) = ((t[c] - from[c]) * add, p.limit[c] - from[c]);
                                // Not a number for an infinite channel, which stays as it is.
                                if d.is_finite() && d != 0.0 {
                                    p.now[c] = from[c] + d;
                                    if held_bound.is_some() {
                                        p.now[c] = p.now[c].clamp(p.start[c].min(p.bound[c]), p.start[c].max(p.bound[c]));
                                    }
                                    if d * left <= 0.0 || d.abs() > left.abs() {
                                        p.limit[c] = p.now[c];
                                    }
                                }
                                continue;
                            }
                            // Also keeps a non-finite channel of a float document as it is, whatever the
                            // limit is (a colour scaled past f32::MAX gives an infinite limit or NaN).
                            if from[c] == p.limit[c] || !from[c].is_finite() || !p.limit[c].is_finite() {
                                continue;
                            }
                            let share = if before > 0.0 { used[c] * (p.group - before) / (1.0 - used[c] * before).max(1e-6) } else { step[c] * add };
                            p.now[c] = from[c] + (p.limit[c] - from[c]) * share;
                            // The pixel's first same-centre group (a click, also with Airbrush on) keeps
                            // the curve's result, and a dab that adds nothing changes nothing: snapping
                            // to a limit within a 16-bit level could round to another level.
                            if share >= 1.0 || (p.again && share > 0.0 && (p.limit[c] - p.now[c]).abs() < done) {
                                p.now[c] = p.limit[c];
                            }
                        }
                        if p.now != from {
                            put_colour(&fmt, px, p.now);
                        }
                    }
                }
            }
        };
        // The CMYK profile is thread-local: each band enters the caller's, so a row converts the
        // same on whichever worker it lands (and not through a profile another task left active).
        let cmyk = photocraft_color::convert::active_cmyk_space();
        let tone_band = |band: &mut Band| photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || tone_band(band));
        if worth_threads(r) {
            bands.par_iter_mut().for_each(tone_band);
        } else {
            bands.iter_mut().for_each(tone_band);
        }
        for (cy, _, row, _) in bands {
            cells.extend(row.into_iter().map(|(cx, cell)| ((cx, cy), cell)));
        }
    })
}

/// `effect` for the target of `p`: a spot channel or Multichannel ink stores ink (1 = solid), so Dodge
/// and Burn get its tone, or Burn would take ink away and lighten it (#33245). A pixel the dab leaves
/// alone keeps its stored value exactly.
fn on_target_tone(tool: &DabTool, doc: &Document, p: &Value, mut effect: DabEffect) -> DabEffect {
    if !matches!(tool, DabTool::Tone { .. } | DabTool::DodgeByLuma { .. }) || !crate::channel_cmds::is_spot_target(doc, p) {
        return effect;
    }
    Box::new(move |work, fp| {
        let mut before = work.crop(fp.rect);
        before.data.iter_mut().for_each(|v| *v = 1.0 - *v);
        let mut tone = before.clone();
        effect(&mut tone, fp);
        let r = tone.rect;
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                for ((ink, new), old) in work.px_mut(x, y).iter_mut().zip(tone.px(x, y)).zip(before.px(x, y)) {
                    if new != old {
                        *ink = 1.0 - new;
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

/// The Dodge curve for one linear value of a 32-bit RGB document at exposure `e` (0..1), each channel
/// on its own: the reference greys Protect Tones out there. Our own fits to its results at 50 % and
/// 100 % Exposure (#33513), each within 2 levels of the measured greys read as 8-bit RGB:
///
/// - Shadows: `v + 0.95·e·v^1.15·(1 − v)^3.5`;
/// - Midtones: [`linear_midtones`];
/// - Highlights: `v·(1 + e/2·(1 − exp(−13·v^3.3)))`, which stops at white.
///
/// Other exposures scale these fits linearly and were not measured. Black and white stay put, values
/// outside 0..1 (light above white) are kept as they are, and tones stay in order at every exposure.
#[inline]
fn linear_dodge(v: f32, e: f32, range: ToneRange) -> f32 {
    if !(v > 0.0 && v < 1.0) {
        return v;
    }
    let e = e.clamp(0.0, 1.0);
    match range {
        ToneRange::Shadows => v + 0.95 * e * v.powf(1.15) * (1.0 - v).powf(3.5),
        ToneRange::Midtones => linear_midtones(v, e, false),
        ToneRange::Highlights => (v * (1.0 + 0.5 * e * (1.0 - (-13.0 * v.powf(3.3)).exp()))).min(1.0),
    }
}

/// The single-channel reference was measured at Exposure 50 % only (#12675, #12689, #33247). At other
/// exposures Burn keeps the luma curve in 8-bit Grayscale and on layer masks, and Dodge takes
/// [`single_channel_dodge`] (#33510); see [`single_channel_tone`] for the other targets.
const MEASURED_SINGLE_CHANNEL_EXPOSURE: f32 = 0.5;

/// The 32-bit Burn reference was measured at Exposure 50 % only (#12674); other exposures keep the
/// gamma curve.
const MEASURED_LINEAR_EXPOSURE: f32 = 0.5;

/// What a Dodge or Burn stroke tones, as far as the reference's measured curves tell targets apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ToneTarget {
    Pixels,
    LayerMask,
    /// An alpha channel or the Quick Mask.
    AlphaOrQuickMask,
    /// One colour channel of an RGB document.
    OneColorChannel,
    /// A target that wasn't measured (a filter mask, a spot channel or an ink): it keeps the RGB curve.
    Other,
}

impl ToneTarget {
    fn of(s: &Session, p: &Value) -> Result<Self> {
        use crate::channel_cmds::{Target, is_spot_target, target_of};
        let doc = s.active().map(|st| &st.doc);
        Ok(match target_of(p) {
            Target::Pixels => {
                let one = crate::color_channels::target(s, p)?.is_some_and(|c| c.len() == 1);
                if one && doc.is_some_and(|d| d.mode == ColorMode::Rgb) { Self::OneColorChannel } else { Self::Pixels }
            }
            Target::Mask => Self::LayerMask,
            Target::Alpha(_) if doc.is_some_and(|d| is_spot_target(d, p)) => Self::Other,
            Target::Alpha(_) | Target::QuickMask => Self::AlphaOrQuickMask,
            Target::FilterMask => Self::Other,
        })
    }

    /// 8-bit Grayscale pixels and layer masks (#12675, #12689).
    fn grayscale_or_mask(self, fmt: PixelFormat) -> bool {
        matches!((self, fmt.mode, fmt.sample), (Self::Pixels | Self::LayerMask, ColorMode::Grayscale, SampleType::U8))
    }

    /// The other targets that take the single-channel curve (#33247, #33508).
    fn other_single_channel(self, fmt: PixelFormat) -> bool {
        matches!(
            (self, fmt.mode, fmt.sample),
            (Self::Pixels, ColorMode::Grayscale, SampleType::U16)
                | (Self::AlphaOrQuickMask, ColorMode::Grayscale, SampleType::U8)
                | (Self::OneColorChannel, ColorMode::Rgb, SampleType::U8)
        )
    }
}

/// [`single_channel_midtones`] at any exposure `e`: measured at 50 %, and growing linearly with
/// Exposure as the reference's RGB Dodge and Burn with Protect Tones off do (#12679, #12659). The reference has no
/// Protect Tones on these targets: they give its results with it off.
fn single_channel_tone(c: [f32; 3], e: f32, burn: bool) -> [f32; 3] {
    c.map(|v| v + (single_channel_midtones(v, burn) - v) * (e / MEASURED_SINGLE_CHANNEL_EXPOSURE))
}

/// A tone curve of [`build_up_stroke`]: the limit of a stroke, or what sets the share of its later dabs.
type BoxedTone = Box<dyn Fn([f32; 3]) -> [f32; 3] + Send + Sync>;

/// What one Dodge or Burn dab at 100 % Exposure does to a colour in `fmt`: the limit of a stroke's
/// build-up, dragged (#12681, #12664) or, for Burn, held with Airbrush on (#12665). At 100 % the
/// measured-exposure curves of [`DabTool::effect`] don't apply (but for a ⌥-swapped Shadows Dodge and
/// Dodge in 32-bit RGB, which bring their own limit, and the targets that take [`single_channel_tone`]),
/// so this is the curve that effect itself uses there (an 8-bit RGB Dodge with Protect Tones off takes
/// [`dodge_curve`], #12679).
fn full_exposure(fmt: PixelFormat, range: ToneRange, burn: bool, protect: bool, target: ToneTarget) -> BoxedTone {
    if protect && range == ToneRange::Midtones && target.other_single_channel(fmt) {
        Box::new(move |c| single_channel_tone(c, 1.0, burn))
    } else if fmt.sample == SampleType::F32 {
        Box::new(move |c| dodge_burn_float(c, 1.0, range, burn, protect))
    } else if !burn && !protect && fmt.mode == ColorMode::Rgb && fmt.sample == SampleType::U8 {
        Box::new(move |c| c.map(|v| dodge_curve(v, 1.0, range)))
    } else {
        Box::new(move |c| dodge_burn_in(fmt.mode, c, 1.0, range, burn, protect))
    }
}

/// How far a held Highlights Dodge with Protect Tones may take each channel of a colour, from its
/// original value: up to white, or down to what one dab at 100 % Exposure leaves of it where that is
/// darker, so never below its original otherwise. A colour whose largest channel
/// is white is scaled back on every pass, which would otherwise take the other two towards 0 (#12680).
fn held_highlights_dodge() -> BoxedTone {
    Box::new(|c| {
        let full = dodge_burn(c, 1.0, ToneRange::Highlights, false, true);
        std::array::from_fn(|i| if full[i] < c[i] { full[i] } else { 1.0 })
    })
}

/// Dodge or Burn of a colour of an 8- or 16-bit document in `mode`. Their Protect Tones curves were
/// measured in RGB only (#12680, #12663): the other modes, layer masks and channels keep moving luma.
#[inline]
fn dodge_burn_in(mode: ColorMode, c: [f32; 3], e: f32, range: ToneRange, burn: bool, protect: bool) -> [f32; 3] {
    if protect && mode != ColorMode::Rgb { dodge_burn_by_luma(c, e, range, burn) } else { dodge_burn(c, e, range, burn, protect) }
}

/// Burn of a 32-bit colour, or Dodge outside RGB (there it is [`linear_dodge`]), with the gamma curve,
/// moving luma for Protect Tones: the reference's Protect Tones curves (#12680, #12663) weren't
/// measured there. Light above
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
    if protect { dodge_burn_by_luma(c, e, range, burn) } else { dodge_burn(c, e, range, burn, false) }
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
    Tone { burn: bool, range: ToneRange, exposure: f32, protect: bool, target: ToneTarget, alt_swap: bool },
    // Dodge with Protect Tones on where its curves (#12680) weren't measured: anything but the
    // layer's colour in an RGB document with every colour channel targeted. It keeps moving luma.
    DodgeByLuma { range: ToneRange, exposure: f32, target: ToneTarget, alt_swap: bool },
    Sponge { saturate: bool, vibrance: bool, flow: f32, single: bool },
    Focus { sharpen: bool, strength: f32, protect: bool, canvas: Rect, mode: BlendMode, cmyk: DocCmyk },
    Smudge { strength: f32, finger: Option<[f32; 4]>, max_size: f32, mode: BlendMode, decay: Option<Rect>, hard_finger_start: bool },
}

/// The document's own CMYK profile (`None`: none, or the built-in coated CMYK), for a Sharpen
/// Mode's round trip through RGB (#12943). The active space is thread-local, so each row worker
/// enters it. Two are equal when they are the same profile.
#[derive(Clone, Debug, Default)]
pub(super) struct DocCmyk(Option<std::sync::Arc<photocraft_color::convert::CmykSpace>>);

impl PartialEq for DocCmyk {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_ref().map(|c| c.id) == other.0.as_ref().map(|c| c.id)
    }
}

/// `paint.blur`'s, `paint.sharpen`'s and `paint.smudge`'s `mode` (#12642, #12943, #12959): the
/// options bar's seven Painting Modes, Normal when absent.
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
    Smudge { radius: i32, decay: Option<Rect> },
}

impl DabNeighborhood {
    fn halo(self) -> i32 {
        match self {
            Self::Halo(radius) | Self::Smudge { radius, .. } => radius,
        }
    }

    fn read_rect(self, rect: Rect, dab: &photocraft_paint::Dab) -> Rect {
        match self {
            Self::Halo(radius) => rect.inflate(radius),
            Self::Smudge { radius, .. } => {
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

    fn for_format(self, format: PixelFormat) -> Self {
        match self {
            Self::Smudge { radius, decay } => {
                Self::Smudge { radius, decay: decay.filter(|_| format.mode == ColorMode::Rgb && format.sample == SampleType::U8) }
            }
            other => other,
        }
    }
}

/// Keep unmeasured targets and brush dynamics on the original Smudge path.
fn smudge_decay_bounds(s: &Session, p: &Value, stroke: &Stroke, strength: f32, mode: BlendMode) -> Option<Rect> {
    if !(0.0..1.0).contains(&strength)
        || mode != BlendMode::Normal
        || !targets_pixels(p)
        || sample_all_layers(p)
        || crate::color_channels::target(s, p).ok()?.is_some()
    {
        return None;
    }
    let b = &stroke.brush;
    if b.pressure_size
        || b.pressure_opacity
        || b.shape_dynamics.enabled
        || b.color_dynamics.enabled
        || b.transfer.enabled
        || b.pose.enabled
        || b.scattering.enabled
        || b.texture.enabled
        || b.dual_brush.enabled
        || b.noise
        || b.wet_edges
        || b.build_up
        || b.roundness != 1.0
        || b.angle != 0.0
        || b.square
        || b.aliased
        || b.flow != 1.0
        || b.opacity != 1.0
        || !matches!(&*b.tip, photocraft_paint::TipShape::Round)
    {
        return None;
    }
    s.active().map(|st| st.doc.bounds())
}

impl DabTool {
    /// The tool for `cmd` and its history label.
    pub(super) fn parse(s: &Session, cmd: &str, p: &Value, stroke: &Stroke) -> Result<(Self, &'static str)> {
        Ok(match cmd {
            "paint.dodge" | "paint.burn" => {
                let burn = cmd == "paint.burn";
                let range = tone_range(p, cmd)?;
                let exposure = num(p, "exposure", 50.0).clamp(1.0, 100.0) / 100.0;
                let protect = flag(p, "protectTones", true);
                let target = ToneTarget::of(s, p)?;
                // The layer's colour in an RGB document, every colour channel targeted: the
                // only target Dodge's Protect Tones curves were measured on (#12680).
                let rgb_colour = matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Pixels)
                    && s.active().is_some_and(|st| st.doc.mode == ColorMode::Rgb)
                    && crate::color_channels::target(s, p).ok().flatten().is_none_or(|c| c.len() == ColorMode::Rgb.color_channels());
                // A stroke the other tool swapped to with ⌥ held (#12676).
                let alt_swap = flag(p, "altSwap", false);
                let tool = if !burn && protect && !rgb_colour {
                    Self::DodgeByLuma { range, exposure, target, alt_swap }
                } else {
                    Self::Tone { burn, range, exposure, protect, target, alt_swap }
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
                    mode: painting_mode(p, cmd)?,
                    cmyk: DocCmyk(crate::brush_cmds::doc_cmyk_space(s)),
                };
                (tool, if sharpen { "Sharpen Tool" } else { "Blur Tool" })
            }
            "paint.smudge" => {
                let finger = flag(p, "fingerPainting", false).then_some(s.tools.foreground);
                let strength = num(p, "strength", 50.0).clamp(1.0, 100.0) / 100.0;
                let mode = painting_mode(p, cmd)?;
                let decay = smudge_decay_bounds(s, p, stroke, strength, mode);
                (Self::Smudge { strength, finger, max_size: stroke.brush.size, mode, decay, hard_finger_start: stroke.brush.hardness == 1.0 }, "Smudge Tool")
            }
            o => return Err(bad(o, "not a sequential-dab tool")),
        })
    }

    /// How far around each dab the effect reads (Blur and Sharpen read a neighbourhood).
    fn neighborhood(&self) -> DabNeighborhood {
        match self {
            // Protect Detail sharpens against its own, wider Gaussian (#12938).
            Self::Focus { sharpen: true, protect: true, .. } => DabNeighborhood::Halo((photocraft_algo::retouch::PROTECT_DETAIL_SIGMA * 3.0).ceil() as i32 + 1),
            // Blur's 3x3 step (#12640) and Sharpen's without Protect Detail (#12939) read one pixel
            // around the dab.
            Self::Focus { .. } => DabNeighborhood::Halo(1),
            Self::Smudge { max_size, decay, .. } => DabNeighborhood::Smudge { radius: Smudge::sampling_radius(*max_size), decay: *decay },
            _ => DabNeighborhood::Halo(0),
        }
    }

    /// The per-dab effect on a working copy in `fmt`, for a brush of `spacing`. A Dodge or Burn stroke
    /// builds up from dab to dab to what one dab at 100 % Exposure does (#12681, #12664). `airbrush`
    /// is the brush's Airbrush build-up, which only Dodge reads (#12682): with it on, the dabs a
    /// pointer held still keeps laying go on past that, to the tone curve's own limit, except that
    /// Highlights with Protect Tones on RGB colour stops darkening ([`held_highlights_dodge`]). A held
    /// Burn stops at the 100 % dab (#12665).
    pub(super) fn effect(&self, fmt: PixelFormat, spacing: f32, airbrush: bool) -> DabEffect {
        let sp = spacing;
        match self.clone() {
            // Dodge in 8-bit Grayscale and on a layer mask has its own curve at every range and
            // exposure (#12675, #12689, #33510).
            Self::DodgeByLuma { range, exposure, target, .. } if target.grayscale_or_mask(fmt) => {
                let limit: BoxedTone = Box::new(move |c| c.map(|v| single_channel_dodge(v, 1.0, range)));
                build_up_stroke(fmt, limit, None, 0.0, airbrush, None, move |c| c.map(|v| single_channel_dodge(v, exposure, range)))
            }
            // Dodge's Protect Tones curves weren't measured in other colour modes, on masks and
            // channels or on single colour channels (#12680): those keep moving luma. The 32-bit
            // curves below are what they used before (#12687) and the other single-channel
            // targets' (#33508), so those cases go the same way as a `Tone`.
            Self::DodgeByLuma { range, exposure, target, alt_swap } => {
                let single_channel = range == ToneRange::Midtones && target.other_single_channel(fmt);
                if single_channel || fmt.sample == SampleType::F32 {
                    Self::Tone { burn: false, range, exposure, protect: true, target, alt_swap }.effect(fmt, spacing, airbrush)
                } else {
                    let limit: BoxedTone = Box::new(move |c| dodge_burn_by_luma(c, 1.0, range, false));
                    build_up_stroke(fmt, limit, None, exposure, airbrush, None, move |c| dodge_burn_by_luma(c, exposure, range, false))
                }
            }
            // An 8-bit Grayscale document or layer mask has its own default curve in the reference
            // (#12675, #12689). Other ranges, exposures and Protect Tones off weren't measured and
            // keep the RGB curve.
            Self::Tone { burn, range: ToneRange::Midtones, exposure, protect: true, target, .. }
                if target.grayscale_or_mask(fmt) && (exposure - MEASURED_SINGLE_CHANNEL_EXPOSURE).abs() < 1e-4 =>
            {
                build_up_stroke(fmt, full_exposure(fmt, ToneRange::Midtones, burn, true, target), None, 0.0, airbrush && !burn, None, move |c| {
                    c.map(|v| single_channel_midtones(v, burn))
                })
            }
            // The other single-channel targets take that curve too (#33247, #33508). Other ranges and
            // Protect Tones off weren't measured there and keep the RGB curve.
            Self::Tone { burn, range: ToneRange::Midtones, exposure, protect: true, target, .. } if target.other_single_channel(fmt) => {
                build_up_stroke(fmt, full_exposure(fmt, ToneRange::Midtones, burn, true, target), None, 0.0, airbrush && !burn, None, move |c| {
                    single_channel_tone(c, exposure, burn)
                })
            }
            // A 32-bit RGB document holds linear values, which the reference's Dodge tones with its own
            // curves, whatever Protect Tones says (#12687, #33513). A stroke on some of the colour
            // channels or swapped to with ⌥ wasn't measured and takes them too; 32-bit Grayscale
            // wasn't either and keeps the gamma curve. A stroke's limit is the same curve at 100 %.
            Self::Tone { burn: false, range, exposure, .. } if fmt.sample == SampleType::F32 && fmt.mode == ColorMode::Rgb => {
                let limit: BoxedTone = Box::new(move |c| c.map(|v| linear_dodge(v, 1.0, range)));
                build_up_stroke(fmt, limit, None, 0.0, airbrush, None, move |c| c.map(|v| linear_dodge(v, exposure, range)))
            }
            // The reference's default Burn has a linear curve of its own there too. Grayscale, the
            // other ranges, Protect Tones off and the other exposures weren't measured and keep the
            // gamma curve, without clipping light above white.
            //
            // That curve leaves each channel at 0, at 1 and above white as it is, while the
            // stroke's limit, the 100 % Protect Tones curve, scales them by luma: the dabs after the
            // first take their share from that curve at the stroke's exposure where it is more, so a
            // drag, or a held Burn, reaches the limit there too (#12664, #12665).
            Self::Tone { burn: true, range: ToneRange::Midtones, exposure, protect: true, target, .. }
                if fmt.sample == SampleType::F32 && fmt.mode == ColorMode::Rgb && (exposure - MEASURED_LINEAR_EXPOSURE).abs() < 1e-4 =>
            {
                let later: BoxedTone = Box::new(move |c| dodge_burn_float(c, exposure, ToneRange::Midtones, true, true));
                build_up_stroke(fmt, full_exposure(fmt, ToneRange::Midtones, true, true, target), Some(later), 0.0, false, None, move |c| {
                    c.map(|v| linear_midtones(v, exposure, true))
                })
            }
            // A ⌥-swapped stroke with Protect Tones off tones much more strongly in the reference
            // (#12676). Measured in 8-bit RGB only: there Dodge takes `alt_swap_tone_curve` at every
            // exposure and Burn where it was measured; the rest keep the tool's own curve.
            Self::Tone { burn, range, exposure, protect: false, alt_swap: true, target }
                if fmt.mode == ColorMode::Rgb && fmt.sample == SampleType::U8 && alt_swap_tone_curve(0.5, exposure, range, burn).is_some() =>
            {
                // Where the curve is used at every exposure, the same curve at 100 % is the stroke's limit.
                let limit: BoxedTone = if alt_swap_tone_curve(0.5, 1.0, range, burn).is_some() {
                    Box::new(move |c| c.map(|v| alt_swap_tone_curve(v, 1.0, range, burn).unwrap_or(v)))
                } else {
                    full_exposure(fmt, range, burn, false, target)
                };
                build_up_stroke(fmt, limit, None, 0.0, airbrush && !burn, None, move |c| c.map(|v| alt_swap_tone_curve(v, exposure, range, burn).unwrap_or(v)))
            }
            // A Dodge with Protect Tones off tones each channel by the reference's measured curve
            // (#12679), measured in 8-bit RGB only; the other formats keep the tool's own curve.
            Self::Tone { burn: false, range, exposure, protect: false, target, .. } if fmt.mode == ColorMode::Rgb && fmt.sample == SampleType::U8 => {
                build_up_stroke(fmt, full_exposure(fmt, range, false, false, target), None, 0.0, airbrush, None, move |c| {
                    c.map(|v| dodge_curve(v, exposure, range))
                })
            }
            Self::Tone { burn, range, exposure, protect, target, .. } => {
                // The measured rule of Dodge with Protect Tones on: a dab goes Exposure's share of the way.
                let least = if protect && !burn { exposure } else { 0.0 };
                // A held Highlights Dodge on RGB colour stays within `held_highlights_dodge`'s bound.
                let held_dodge = airbrush && !burn && protect && range == ToneRange::Highlights && fmt.sample != SampleType::F32;
                let limit = full_exposure(fmt, range, burn, protect, target);
                let held_bound = held_dodge.then(held_highlights_dodge);
                if fmt.sample == SampleType::F32 {
                    build_up_stroke(fmt, limit, None, least, airbrush && !burn, held_bound, move |c| dodge_burn_float(c, exposure, range, burn, protect))
                } else {
                    build_up_stroke(fmt, limit, None, least, airbrush && !burn, held_bound, move |c| dodge_burn_in(fmt.mode, c, exposure, range, burn, protect))
                }
            }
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
            Self::Focus { protect: false, strength, canvas, mode, ref cmyk, .. } => sharpen_effect(&fmt, strength, canvas, mode, cmyk),
            Self::Focus { sharpen, strength, protect, mode, ref cmyk, .. } => {
                let a = alpha_index(&fmt);
                // Normal converts no colour, so it enters no profile.
                let cmyk = if mode == BlendMode::Normal { None } else { cmyk.0.clone() };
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
                        photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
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
                                let t = painted_target(&fmt, mode, px, &out[o..o + n]);
                                for (c, (p, want)) in px.iter_mut().zip(&t[..n]).enumerate() {
                                    if Some(c) != keep_alpha {
                                        *p += (want - *p) * k;
                                    }
                                }
                            }
                        });
                    });
                })
            }
            Self::Smudge { .. } => match self.smudge(fmt) {
                Some(mut sm) => Box::new(move |work, fp| sm.dab(work, fp)),
                None => Box::new(|_, _| {}),
            },
        }
    }

    pub(super) fn smudge(&self, fmt: PixelFormat) -> Option<Smudge> {
        let &Self::Smudge { strength, finger, max_size, mode, decay, hard_finger_start } = self else {
            return None;
        };
        let finger_px = finger.map(|fg| photocraft_raster::from_rgba(&fmt, fg));
        // The Mode was measured in 8-bit RGB (#12959); other colour modes and depths smudge as Normal.
        let measured = fmt.mode == photocraft_color::ColorMode::Rgb && fmt.sample == photocraft_color::SampleType::U8;
        let mode = if measured { mode } else { BlendMode::Normal };
        // Premultiplied mixing: transparent pixels carry no colour, so no dark fringes.
        Some(
            Smudge::new(strength, finger_px, max_size)
                .with_alpha(alpha_index(&fmt))
                .with_mode(mode)
                .with_stroke_decay(decay.filter(|_| measured), hard_finger_start),
        )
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
/// canvas change. A Mode other than Normal moves the pixel towards [`painted_target`] instead.
fn sharpen_effect(fmt: &PixelFormat, strength: f32, canvas: Rect, mode: BlendMode, cmyk: &DocCmyk) -> DabEffect {
    let fmt = *fmt;
    // Normal converts no colour, so it enters no profile.
    let cmyk = if mode == BlendMode::Normal { None } else { cmyk.0.clone() };
    let a = alpha_index(&fmt);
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
            photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
                for x in r.x0..r.x1 {
                    let k = fp.at(x, y) * strength;
                    if k <= 0.0 {
                        continue;
                    }
                    let o = ((y - r.y0) as usize * rw + (x - r.x0) as usize) * n;
                    let i = (x - wx0) as usize * n;
                    if let (Some(px), Some(s)) = (line.get_mut(i..i + n), out.get(o..o + n)) {
                        let t = painted_target(&fmt, mode, px, s);
                        for (c, (p, s)) in px.iter_mut().zip(&t[..n]).enumerate() {
                            if Some(c) == keep_alpha {
                                continue;
                            }
                            let v = *p + (s - *p) * k;
                            *p = if clamp { v.clamp(0.0, 1.0) } else { v };
                        }
                    }
                }
            });
        });
    })
}

/// What a Sharpen dab moves a pixel towards under the options bar's Mode (#12943): the sharpened
/// value `s` combined with the pixel `px` as a paint colour would be, so Darken keeps the darker of
/// the two per channel and Hue takes only the sharpened hue. Alpha stays the sharpened alpha, and a
/// transparent pixel takes the sharpened colour as it is. Normal is `s` itself. Every colour mode
/// and depth blends through RGB, as Blur's Mode does (#12642); a result equal to either side keeps
/// that side's channels, so no colour round trip drifts a CMYK or Lab pixel.
fn painted_target(fmt: &PixelFormat, mode: BlendMode, px: &[f32], s: &[f32]) -> [f32; 8] {
    let mut t = [0.0f32; 8];
    let n = s.len().min(t.len());
    t[..n].copy_from_slice(&s[..n]);
    if mode == BlendMode::Normal {
        return t;
    }
    let (d, src) = (to_rgba(fmt, px), to_rgba(fmt, s));
    if d[3] <= 0.0 {
        return t;
    }
    let (cb, cs) = ([d[0], d[1], d[2]], [src[0], src[1], src[2]]);
    let b = if fmt.sample == SampleType::F32 { photocraft_color::blend::blend_rgb_hdr(mode, cb, cs) } else { photocraft_color::blend::blend_rgb(mode, cb, cs) };
    let near = |x: [f32; 3], y: [f32; 3]| x.iter().zip(y).all(|(x, y)| (x - y).abs() <= 1e-6);
    let a = alpha_index(fmt);
    if near(b, cs) {
        return t;
    }
    if near(b, cb) {
        for (c, v) in t[..n].iter_mut().enumerate() {
            if Some(c) != a {
                *v = px[c];
            }
        }
        return t;
    }
    from_rgba_into(fmt, [b[0], b[1], b[2], src[3]], &mut t);
    if let Some(a) = a {
        t[a] = s[a];
    }
    t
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

/// Does a stroke of `cmd` with this brush keep laying dabs while the pointer is held still
/// (#12682, #12665)? Only the Dodge and Burn tools, and only with the brush's Airbrush build-up on:
/// the options bar's toggle writes that brush setting, so it travels with the tool's own brush like
/// its tip does, and Reset Tool turns it off with the rest of that brush. Sponge, Blur, Sharpen and
/// Smudge take none of it, and their strokes stay as they are.
fn airbrush_build_up(cmd: &str, brush: &BrushSettings) -> bool {
    matches!(cmd, "paint.dodge" | "paint.burn") && brush.build_up
}

/// Does a stroke of `cmd` with this brush consume point timestamps? Dodge or Burn Airbrush build-up
/// (#12682, #12665) and Smudge with Brush Settings › Spacing unchecked (#23527, speed-paced dabs like
/// Brush). Other retouching commands and `LiveDab` callers keep untimed distance spacing.
fn timed_points(cmd: &str, brush: &BrushSettings) -> bool {
    airbrush_build_up(cmd, brush) || (cmd == "paint.smudge" && !brush.spacing_enabled)
}

/// Dodge, Burn, Sponge, Blur, Sharpen and Smudge: each dab edits a working copy in order
/// (`apply_dab_stroke`). Blur, Sharpen and Smudge can sample all layers; Smudge mirrors across
/// active painting symmetry (#35006).
pub(super) fn dab_cmd(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    mode_refusal(s, cmd)?;
    let airbrush = airbrush_build_up(cmd, &s.tools.brush);
    let timed = timed_points(cmd, &s.tools.brush);
    let (stroke, id) = parse_brush_timed(s, p, cmd, timed)?;
    reject_huge_stroke(cmd, &stroke)?;
    let (tool, label) = DabTool::parse(s, cmd, p, &stroke)?;
    let halo = tool.neighborhood().halo();
    super::reject_huge_extent_at_press(cmd, &stroke, halo, super::MAX_STROKE_PIXELS)?;
    let symmetry = (cmd == "paint.smudge").then(|| s.active().and_then(|st| st.symmetry.clone())).flatten();
    let reflected_passes: Vec<Vec<StrokePoint>> =
        symmetry.as_ref().map(|axis| distinct_reflected_passes(&stroke.points, axis.reflected_passes(&stroke.points))).unwrap_or_default();
    for pts in &reflected_passes {
        crate::brush_cmds::check_coords(pts, cmd)?;
        let mirrored = Stroke { brush: stroke.brush.clone(), points: pts.clone() };
        reject_huge_stroke(cmd, &mirrored)?;
        super::reject_huge_extent_at_press(cmd, &mirrored, halo, super::MAX_STROKE_PIXELS)?;
    }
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
        if !reflected_passes.is_empty() {
            return Ok(apply_symmetric_smudge(
                SymmetricSmudge { pre, sel, lock, stroke: &stroke, reflected: &reflected_passes, tool: &tool, params: p, airbrush, all },
                surf,
            ));
        }
        let mut effect = on_target_tone(&tool, pre, p, tool.effect(fmt, stroke.brush.spacing, airbrush));
        let mut sampler = all.then(|| AllLayers::new(pre, fmt));
        apply_dab_stroke_at_press(surf, &stroke, sel, lock, halo, |work, fp| match &mut sampler {
            Some(all) => all.dab(work, fp, |w, f| effect(w, f)),
            None => effect(work, fp),
        })
        .map_err(|e| bad(cmd, e.to_string()))
    })?;
    let mut r = json!({ "damage": damage_json(dmg) });
    if from_live {
        r["fromLive"] = json!(true);
    }
    Ok(r)
}

/// Filters reflected passes to those distinct from both `primary` and every earlier retained
/// reflected pass so coincident arms on a symmetry axis (e.g. Dual or Mandala) are not painted
/// more than once.
fn distinct_reflected_passes(primary: &[StrokePoint], reflected: Vec<Vec<StrokePoint>>) -> Vec<Vec<StrokePoint>> {
    let mut kept: Vec<Vec<StrokePoint>> = Vec::with_capacity(reflected.len());
    for pts in reflected {
        let distinct = crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(primary, &pts)
            && kept.iter().all(|prev| crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(prev, &pts));
        if distinct {
            kept.push(pts);
        }
    }
    kept
}

struct SymmetricSmudge<'a> {
    pre: &'a Document,
    sel: Option<&'a Surface>,
    lock: bool,
    stroke: &'a Stroke,
    reflected: &'a [Vec<StrokePoint>],
    tool: &'a DabTool,
    params: &'a Value,
    airbrush: bool,
    all: bool,
}

/// Runs a symmetric Smudge stroke (primary pass plus distinct reflected passes) on sparse working
/// tiles, interleaving dabs across arms so overlapping passes match [`LiveDab`] bit-for-bit and
/// mixing back once at `stroke.brush.opacity × selection`.
fn apply_symmetric_smudge(smudge: SymmetricSmudge<'_>, surf: &mut Surface) -> Rect {
    let SymmetricSmudge { pre, sel, lock, stroke, reflected: reflected_passes, tool, params: p, airbrush, all } = smudge;
    struct Pass {
        dabs: Vec<photocraft_paint::Dab>,
        effect: DabEffect,
        previous_smudge: Option<(photocraft_geom::Point, Rect)>,
    }
    let fmt = surf.format();
    let pre_surf = surf.clone();
    let neighborhood = tool.neighborhood().for_format(fmt);
    let ctx = photocraft_paint::BrushContext::new(&stroke.brush);
    let mut passes: Vec<Pass> = std::iter::once(&stroke.points)
        .chain(reflected_passes.iter())
        .map(|pts| {
            let mut generator = photocraft_paint::dynamics::DabGenerator::new(&stroke.brush, 1.0).at_press();
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            generator.push(pts, &mut dabs, &mut dual);
            generator.finish(&mut dabs, &mut dual);
            let effect = on_target_tone(tool, pre, p, tool.effect(fmt, stroke.brush.spacing, airbrush));
            Pass { dabs, effect, previous_smudge: None }
        })
        .collect();
    let mut work = WorkTiles::new(pre_surf.channels());
    let mut visible_work = all.then(|| WorkTiles::new(pre_surf.channels()));
    let mut tile_bounds: std::collections::HashMap<(i32, i32), Rect> = std::collections::HashMap::new();
    let mut total_dmg = Rect::EMPTY;
    let max_steps = passes.iter().map(|arm| arm.dabs.len()).max().unwrap_or(0);
    for step in 0..max_steps {
        for arm in &mut passes {
            let Some(d) = arm.dabs.get(step) else { continue };
            let r = ctx.dab_rect(d, false);
            if r.is_empty() {
                continue;
            }
            let written = match neighborhood {
                DabNeighborhood::Smudge { radius, decay: Some(bounds) } => {
                    let previous = arm.previous_smudge.replace((d.center, r));
                    Smudge::transport_rect(previous, d.center, r, radius, bounds).unwrap_or(r)
                }
                _ => r,
            };
            let fp = ctx.footprint(d, step);
            if let Some(vis_work) = &mut visible_work {
                let read_r = neighborhood.read_rect(written, d);
                let mut vis =
                    vis_work.read_with(read_r, |part| super::sampling::composite_region(pre, None, super::sampling::SampleLayers::All, part, fmt).data);
                (arm.effect)(&mut vis, &fp);
                vis_work.write_with(&vis.crop(written), |tr| super::sampling::composite_region(pre, None, super::sampling::SampleLayers::All, tr, fmt).data);
                let mut layer_reg = work.read(&pre_surf, written);
                let copy_r = fp.rect.intersect(&written);
                for y in copy_r.y0..copy_r.y1 {
                    for x in copy_r.x0..copy_r.x1 {
                        if fp.at(x, y) > 0.0 {
                            layer_reg.px_mut(x, y).copy_from_slice(vis.px(x, y));
                        }
                    }
                }
                work.write(&pre_surf, &layer_reg);
            } else {
                let mut region = work.read(&pre_surf, neighborhood.read_rect(written, d));
                (arm.effect)(&mut region, &fp);
                work.write(&pre_surf, &region.crop(written));
            }
            total_dmg = total_dmg.union(&written);
            for coord in WorkTiles::coords(written) {
                let part = written.intersect(&WorkTiles::tile_rect(coord));
                tile_bounds.entry(coord).and_modify(|b| *b = b.union(&part)).or_insert(part);
            }
        }
    }
    for &rect in tile_bounds.values() {
        if rect.is_empty() {
            continue;
        }
        let orig = Region::read(&pre_surf, rect);
        let working = work.read(&pre_surf, rect);
        photocraft_paint::retouch::mix_back(surf, &orig, &working, rect, stroke.brush.opacity, sel, lock);
    }
    total_dmg
}

/// Side of the tiles a live sequential-dab stroke keeps its working pixels in ([`WorkTiles`]).
const WORK_TILE: i32 = 128;

/// The working copy of a live sequential-dab stroke: the target's native channels as `f32`, in
/// tiles copied from the pre-stroke surface the first time a dab writes to them. Unlike a
/// `Surface`, it isn't rounded to the document's depth between dabs, so each dab sees what the
/// commit's working copy (`apply_dab_stroke`) holds and the preview is the commit's pixels.
#[derive(Clone)]
struct WorkTiles {
    ch: usize,
    tiles: std::collections::HashMap<(i32, i32), std::sync::Arc<Vec<f32>>>,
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

    /// The working pixels of `r`: the pre-stroke pixels `pre` where no dab has written yet.
    fn read(&self, pre: &Surface, r: Rect) -> Region {
        let mut out = Region::new(r, self.ch);
        let n = self.ch;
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
        out
    }

    /// Store `region` as the working pixels of its rectangle.
    fn write(&mut self, pre: &Surface, region: &Region) {
        let (r, n) = (region.rect, self.ch);
        for c in Self::coords(r) {
            let tr = Self::tile_rect(c);
            let tile = std::sync::Arc::make_mut(self.tiles.entry(c).or_insert_with(|| std::sync::Arc::new(pre.read_region(tr))));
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

    /// Like [`Self::read`], loading untouched tiles through `load` (for Sample All Layers).
    fn read_with(&self, r: Rect, mut load: impl FnMut(Rect) -> Vec<f32>) -> Region {
        let mut out = Region::new(r, self.ch);
        let n = self.ch;
        for c in Self::coords(r) {
            let tr = Self::tile_rect(c);
            let part = r.intersect(&tr);
            let w = part.width() as usize * n;
            let tile = self.tiles.get(&c);
            let loaded = tile.is_none().then(|| load(part));
            for y in part.y0..part.y1 {
                let src = match (tile, loaded.as_deref()) {
                    (Some(t), _) => t.get(((y - tr.y0) * WORK_TILE + (part.x0 - tr.x0)) as usize * n..).and_then(|s| s.get(..w)),
                    (None, Some(buf)) => buf.get((y - part.y0) as usize * w..).and_then(|s| s.get(..w)),
                    (None, None) => None,
                };
                let dst = out.index(part.x0, y) * n;
                if let (Some(s), Some(d)) = (src, out.data.get_mut(dst..dst + w)) {
                    d.copy_from_slice(s);
                }
            }
        }
        out
    }

    /// Like [`Self::write`], loading untouched tiles through `load` (for Sample All Layers).
    fn write_with(&mut self, region: &Region, mut load: impl FnMut(Rect) -> Vec<f32>) {
        let (r, n) = (region.rect, self.ch);
        for c in Self::coords(r) {
            let tr = Self::tile_rect(c);
            let tile = std::sync::Arc::make_mut(self.tiles.entry(c).or_insert_with(|| std::sync::Arc::new(load(tr))));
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

/// Primary effect stored by [`LiveDab`]: symmetric Smudge keeps a cloneable [`Smudge`] directly so
/// unsealed steps can be previewed incrementally on a copy-on-write scratch surface without
/// disturbing the sealed commit state.
enum LiveEffect {
    Generic(DabEffect),
    Smudge(Smudge),
}

impl LiveEffect {
    fn apply(&mut self, region: &mut Region, fp: &Footprint) {
        match self {
            Self::Generic(f) => f(region, fp),
            Self::Smudge(sm) => sm.dab(region, fp),
        }
    }

    fn as_smudge(&self) -> Option<&Smudge> {
        match self {
            Self::Generic(_) => None,
            Self::Smudge(sm) => Some(sm),
        }
    }
}

/// One mirrored arm of a live symmetric Smudge stroke: its own dab generator and smudge pickup
/// state sharing the stroke's working tiles.
struct DabMirror {
    generator: photocraft_paint::dynamics::DabGenerator,
    pending: std::collections::VecDeque<photocraft_paint::Dab>,
    dual_pending: Vec<photocraft_paint::Dab>,
    done: usize,
    effect: Smudge,
    previous_smudge: Option<(photocraft_geom::Point, Rect)>,
    distinct: bool,
    distinct_from_primary: bool,
    distinct_from_earlier: Vec<bool>,
    point_bounds: PointBounds,
    extent: Option<(photocraft_paint::dynamics::DabGenerator, Rect)>,
}

/// Per-mirror state inside [`LivePreview`].
struct PreviewMirror {
    effect: Smudge,
    previous_smudge: Option<(photocraft_geom::Point, Rect)>,
    done: usize,
}

/// Maximum total unsealed pending dabs across all arms for which an overlapping out-of-order dab
/// will rebuild [`LivePreview`] from the sealed frontier; beyond this bound the live display falls
/// back to the sealed frontier until arms catch up or the stroke commits, keeping work bounded on
/// long uneven strokes.
const MAX_PREVIEW_REBUILD_DABS: usize = 64;

/// Incremental scratch preview for symmetric Smudge when one arm is ahead of another arm's sealed
/// frontier. Keeps the faster arm visible during live updates in O(new dabs) time while leaving
/// `LiveDab::work` at the exact global `(step, arm)` frontier for bit-for-bit commit parity.
struct LivePreview {
    work: WorkTiles,
    effect: Smudge,
    previous_smudge: Option<(photocraft_geom::Point, Rect)>,
    done: usize,
    mirrors: Vec<PreviewMirror>,
    /// Highest `(step, arm)` pair applied into `work` so far (`arm == 0` is primary,
    /// `arm == idx + 1` is `mirrors[idx]`).
    max_applied: Option<(usize, usize)>,
    /// Union of read neighborhoods applied per arm in this preview, used to detect whether an
    /// out-of-order dab from another arm can affect already-previewed pixels.
    arm_read_bounds: Vec<Rect>,
    /// Per-tile bounds written to `self.doc` from `preview.work`, so dropping or committing the
    /// preview can restore those areas from the sealed `LiveDab::work`.
    dirty: std::collections::HashMap<(i32, i32), Rect>,
}

impl LivePreview {
    fn record_dirty(dirty: &mut std::collections::HashMap<(i32, i32), Rect>, written: Rect) {
        for coord in WorkTiles::coords(written) {
            let part = written.intersect(&WorkTiles::tile_rect(coord));
            if !part.is_empty() {
                dirty.entry(coord).and_modify(|b| *b = b.union(&part)).or_insert(part);
            }
        }
    }
}

struct DabSetup<'a> {
    cmd: &'a str,
    params: &'a Value,
    stroke: Stroke,
    id: Option<LayerId>,
    neighborhood: DabNeighborhood,
    symmetry: Option<crate::symmetry_cmds::PaintingSymmetry>,
    colors: Option<crate::color_channels::ColorChannels>,
    smudge_tool: Option<&'a DabTool>,
}

struct TileDabCtx<'a> {
    ctx: &'a photocraft_paint::BrushContext,
    neighborhood: DabNeighborhood,
    footprint_mods: bool,
    pre_surf: &'a Surface,
}

impl TileDabCtx<'_> {
    /// Compute the `(written, read)` rectangles for `d`, advancing `previous_smudge` when active.
    fn dab_rects(&self, previous_smudge: &mut Option<(photocraft_geom::Point, Rect)>, d: &photocraft_paint::Dab) -> Option<(Rect, Rect)> {
        let r = self.ctx.dab_rect(d, false);
        if r.is_empty() {
            return None;
        }
        let written = match self.neighborhood {
            DabNeighborhood::Smudge { radius, decay: Some(bounds) } => {
                let previous = previous_smudge.replace((d.center, r));
                Smudge::transport_rect(previous, d.center, r, radius, bounds).unwrap_or(r)
            }
            _ => r,
        };
        Some((written, self.neighborhood.read_rect(written, d)))
    }

    /// Apply one dab to `work` and return `(written, read)` rectangles.
    fn apply(
        &self,
        work: &mut WorkTiles,
        previous_smudge: &mut Option<(photocraft_geom::Point, Rect)>,
        mut effect: impl FnMut(&mut Region, &Footprint),
        d: &photocraft_paint::Dab,
        dab_index: usize,
    ) -> (Rect, Rect) {
        let Some((written, read)) = self.dab_rects(previous_smudge, d) else {
            return (Rect::EMPTY, Rect::EMPTY);
        };
        let mut region = work.read(self.pre_surf, read);
        let fp = if self.footprint_mods { self.ctx.footprint_with_mods(d, dab_index) } else { self.ctx.footprint(d, dab_index) };
        effect(&mut region, &fp);
        work.write(self.pre_surf, &region.crop(written));
        (written, read)
    }
}

/// A Dodge, Burn, Sponge, Blur, Sharpen or Smudge stroke shown while it is drawn: each new dab
/// runs the tool's effect on a working copy of the target, in order, and the changed area is
/// mixed back over the original at the brush opacity, as `apply_dab_stroke` does on release.
/// The working copy keeps full precision ([`WorkTiles`]), so the pixels are the commit's, and the
/// commit takes them over ([`Session::offer_live_dab`]) instead of running every dab again.
/// Sample All Layers isn't previewed (its composite spans the whole stroke).
pub struct LiveDab {
    /// The active document with the stroke so far.
    pub doc: std::sync::Arc<Document>,
    cmd: String,
    ctx: photocraft_paint::BrushContext,
    generator: photocraft_paint::dynamics::DabGenerator,
    /// Fresh generator snapshot used when replaying a symmetric stroke from scratch to preserve
    /// global interleaved dab order.
    base_generator: photocraft_paint::dynamics::DabGenerator,
    /// Unexecuted dabs for the primary arm; in symmetric strokes, steps past the common frontier
    /// across distinct arms stay queued until all distinct arms reach them or the stroke finishes.
    pending: std::collections::VecDeque<photocraft_paint::Dab>,
    dual_pending: Vec<photocraft_paint::Dab>,
    done: usize,
    effect: LiveEffect,
    neighborhood: DabNeighborhood,
    /// Only admitted Smudge transport may write the preceding footprint's trailing pixels.
    previous_smudge: Option<(photocraft_geom::Point, Rect)>,
    /// Active painting symmetry for `paint.smudge`, and one mirror arm per reflected pass (#35006).
    symmetry: Option<crate::symmetry_cmds::PaintingSymmetry>,
    mirrors: Vec<DabMirror>,
    /// Fresh Smudge template used to rebuild per-arm effects when a mirror's distinctness changes
    /// mid-stroke.
    smudge_template: Option<Smudge>,
    /// Incremental scratch preview active only while symmetric arms have unsealed pending dabs.
    preview: Option<LivePreview>,
    /// Set when an overlapping out-of-order dab arrived with more than [`MAX_PREVIEW_REBUILD_DABS`]
    /// unsealed dabs queued, suppressing speculative preview until arms catch up or shrink within
    /// budget.
    preview_suppressed: bool,
    #[cfg(test)]
    replay_count: usize,
    #[cfg(test)]
    applied_dabs: usize,
    #[cfg(test)]
    preview_step_visits: usize,
    #[cfg(test)]
    preview_rebuilds: usize,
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
    /// The stroke keeps laying dabs while the pointer is held still (Dodge or Burn with Airbrush on,
    /// #12682, #12665), so its points keep the time the canvas gave them.
    airbrush: bool,
    point_bounds: PointBounds,
    /// The rendered extent so far and the generator it is measured with, for the commands that
    /// refuse a stroke by that extent ([`commit_admits_extent`]), so the preview does too.
    extent: Option<(photocraft_paint::dynamics::DabGenerator, Rect)>,
    /// Keeps point timestamps (`timed_points`): Dodge Airbrush and Smudge with Spacing off.
    timed: bool,
}

/// Whether the commit of `cmd` reads the pen's tilt from its points, so its preview must too.
fn commit_reads_tilt(cmd: &str) -> bool {
    matches!(cmd, "paint.colorReplacement" | "paint.backgroundEraser")
}

/// Whether the commit of `cmd` lays the stroke's first dab at the press, as the dab tools do.
fn commit_lays_first_dab_at_press(cmd: &str) -> bool {
    matches!(cmd, "paint.dodge" | "paint.burn" | "paint.sponge" | "paint.blur" | "paint.sharpen" | "paint.smudge")
}

/// Whether the commit of `cmd` refuses a stroke by its rendered extent (`reject_huge_extent`).
fn commit_admits_extent(cmd: &str) -> bool {
    commit_reads_tilt(cmd) || matches!(cmd, "paint.dodge" | "paint.burn" | "paint.sponge" | "paint.blur" | "paint.sharpen" | "paint.smudge")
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
        let airbrush = airbrush_build_up(cmd, &s.tools.brush);
        let timed = timed_points(cmd, &s.tools.brush);
        let (stroke, id) = parse_brush_timed(s, p, cmd, timed)?;
        let (tool, _) = DabTool::parse(s, cmd, p, &stroke)?;
        let (neighborhood, spacing, brush) = (tool.neighborhood(), stroke.brush.spacing, Box::new(stroke.brush.clone()));
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let doc = st.doc.clone();
        let symmetry = (cmd == "paint.smudge").then(|| st.symmetry.clone()).flatten();
        let smudge_tool = symmetry.is_some().then_some(&tool);
        let make_effect = |pre: &Surface| on_target_tone(&tool, &doc, p, tool.effect(pre.format(), spacing, airbrush));
        let setup = DabSetup { cmd, params: p, stroke, id, neighborhood, symmetry, colors: None, smudge_tool };
        let mut live = Self::with_neighborhood_symmetry(s, setup, make_effect)?;
        live.tool = Some((tool, brush));
        Ok(live)
    }

    /// Start a live stroke of `cmd` that runs `effect` (made from the target before the stroke)
    /// at each dab of `stroke`, reading `halo` pixels around it. `p` gives the target.
    pub(crate) fn with_effect(
        s: &Session,
        cmd: &str,
        p: &Value,
        stroke: Stroke,
        id: Option<LayerId>,
        halo: i32,
        effect: impl FnOnce(&Surface) -> DabEffect,
    ) -> Result<Self> {
        let setup = DabSetup { cmd, params: p, stroke, id, neighborhood: DabNeighborhood::Halo(halo), symmetry: None, colors: None, smudge_tool: None };
        Self::with_neighborhood_symmetry(s, setup, effect)
    }

    fn with_neighborhood_symmetry(s: &Session, setup: DabSetup<'_>, effect: impl FnOnce(&Surface) -> DabEffect) -> Result<Self> {
        let captured = crate::channel_cmds::inject_target(s, setup.cmd, setup.params.clone());
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let base = (st.doc.id, st.revision);
        let doc = (*st.doc).clone();
        let colors = crate::color_channels::target(s, &captured)?;
        let setup = DabSetup { params: &captured, colors, ..setup };
        let mut live = Self::with_neighborhood_on(doc, setup, effect)?;
        live.base = Some(base);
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
        let setup = DabSetup { cmd, params: p, stroke, id, neighborhood: DabNeighborhood::Halo(halo), symmetry: None, colors: None, smudge_tool: None };
        Self::with_neighborhood_on(doc, setup, effect)
    }

    fn with_neighborhood_on(mut doc: Document, setup: DabSetup<'_>, effect: impl FnOnce(&Surface) -> DabEffect) -> Result<Self> {
        let DabSetup { cmd, params: p, stroke, id, neighborhood, symmetry, colors, smudge_tool } = setup;
        // Background Eraser initializes without points so it can disable the transparency lock
        // before painting. `push` checks the bounds when those points arrive (#8666).
        if !stroke.points.is_empty() {
            reject_huge_stroke(cmd, &stroke)?;
        }
        let colors = match colors {
            Some(c) => Some(c),
            None => crate::color_channels::explicit(p, crate::channel_cmds::color_count(&doc))?,
        };
        let sel = doc.selection.clone();
        let (surf, lock) = crate::channel_cmds::target_surface(&mut doc, id, p)?;
        let pre_surf = surf.clone();
        let smudge_template = smudge_tool.and_then(|tool| tool.smudge(pre_surf.format()));
        let effect = match &smudge_template {
            Some(sm) => LiveEffect::Smudge(sm.clone()),
            None => LiveEffect::Generic(effect(&pre_surf)),
        };
        let neighborhood = neighborhood.for_format(pre_surf.format());
        // Generate the same dabs as `apply_dab_stroke` (zoom 1), without a StrokeRenderer:
        // its accumulated coverage isn't used here, and each effect rasterizes its own footprint.
        let ctx = photocraft_paint::BrushContext::new(&stroke.brush);
        let generator = photocraft_paint::dynamics::DabGenerator::new(&stroke.brush, 1.0);
        // The retouching tools' commit lays the first dab at the press (`apply_dab_stroke_at_press`): their live
        // stroke has no finishing preview to show a first dab held for the stroke's direction.
        let generator = if commit_lays_first_dab_at_press(cmd) { generator.at_press() } else { generator };
        // The commit's spacing rule: half a tip apart with Limits Contiguous only (#18099).
        let limits = p.get("limits").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(photocraft_paint::replace::Limits::Contiguous);
        let half_tip = cmd == "paint.backgroundEraser" && photocraft_paint::retouch::background_eraser_half_tip(limits);
        // The commit measures a Background Eraser stroke at the plain spacing.
        let mut measured = generator.clone();
        let generator = match cmd {
            "paint.backgroundEraser" if half_tip => generator.for_background_eraser(),
            // The commit leaves the stroke's very end open (#12524).
            "paint.colorReplacement" => generator.for_color_replacement(),
            _ => generator,
        };
        if cmd == "paint.colorReplacement" {
            measured = generator.clone();
        }
        let base_generator = generator.clone();
        let admits_extent = commit_admits_extent(cmd);
        let mirrors: Vec<DabMirror> = match (&symmetry, &smudge_template) {
            (Some(sym), Some(sm)) => (0..sym.mirror_count())
                .map(|idx| DabMirror {
                    generator: base_generator.clone(),
                    pending: std::collections::VecDeque::new(),
                    dual_pending: Vec::new(),
                    done: 0,
                    effect: sm.clone(),
                    previous_smudge: None,
                    distinct: false,
                    distinct_from_primary: false,
                    distinct_from_earlier: vec![false; idx],
                    point_bounds: PointBounds::EMPTY,
                    extent: admits_extent.then_some((measured.clone(), Rect::EMPTY)),
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut live = Self {
            doc: std::sync::Arc::new(doc),
            cmd: cmd.into(),
            ctx,
            generator,
            base_generator,
            pending: std::collections::VecDeque::new(),
            dual_pending: Vec::new(),
            done: 0,
            effect,
            neighborhood,
            previous_smudge: None,
            symmetry,
            mirrors,
            smudge_template,
            preview: None,
            preview_suppressed: false,
            #[cfg(test)]
            replay_count: 0,
            #[cfg(test)]
            applied_dabs: 0,
            #[cfg(test)]
            preview_step_visits: 0,
            #[cfg(test)]
            preview_rebuilds: 0,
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
            airbrush: airbrush_build_up(cmd, &stroke.brush),
            point_bounds: PointBounds::EMPTY,
            extent: admits_extent.then_some((measured, Rect::EMPTY)),
            timed: timed_points(cmd, &stroke.brush),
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

    /// Does the stroke keep changing while the pointer is held still? Only a Dodge or Burn stroke
    /// whose brush has Airbrush build-up on: the canvas then repeats the held point and keeps the
    /// stroke's clock running, as it does for the Brush (#12682, #12665). Every other retouching
    /// stroke is laid out along its path and changes nothing while the pointer stands still.
    pub fn wants_time(&self) -> bool {
        self.airbrush
    }

    #[cfg(test)]
    pub(super) fn symmetric_replay_count(&self) -> usize {
        self.replay_count
    }

    #[cfg(test)]
    pub(super) fn applied_dab_count(&self) -> usize {
        self.applied_dabs
    }

    #[cfg(test)]
    pub(super) fn preview_step_visit_count(&self) -> usize {
        self.preview_step_visits
    }

    #[cfg(test)]
    pub(super) fn preview_rebuild_count(&self) -> usize {
        self.preview_rebuilds
    }

    fn has_unsealed_pending(&self) -> bool {
        !self.pending.is_empty() || self.mirrors.iter().any(|m| m.distinct && !m.pending.is_empty())
    }

    fn unsealed_pending_count(&self) -> usize {
        self.pending.len().saturating_add(self.mirrors.iter().filter(|m| m.distinct).map(|m| m.pending.len()).sum::<usize>())
    }

    /// Create [`LivePreview`] from the current sealed state and apply all currently unsealed
    /// pending dabs to it.
    fn start_preview(&mut self) -> Vec<Rect> {
        let Some(primary_smudge) = self.effect.as_smudge() else {
            return Vec::new();
        };
        let mirrors = self.mirrors.iter().map(|m| PreviewMirror { effect: m.effect.clone(), previous_smudge: m.previous_smudge, done: m.done }).collect();
        self.preview = Some(LivePreview {
            work: self.work.clone(),
            effect: primary_smudge.clone(),
            previous_smudge: self.previous_smudge,
            done: self.done,
            mirrors,
            max_applied: None,
            arm_read_bounds: vec![Rect::EMPTY; 1 + self.mirrors.len()],
            dirty: std::collections::HashMap::new(),
        });
        self.advance_preview()
    }

    /// Whether any newly arrived unapplied dab would land before a dab already applied in
    /// `self.preview` AND its read/write neighborhood overlaps another arm's previewed bounds.
    /// Non-overlapping out-of-order dabs from different arms commute bit-for-bit, so they do not
    /// require rebuilding the preview.
    fn preview_needs_rebuild(&self) -> bool {
        let Some(preview) = self.preview.as_ref() else {
            return false;
        };
        let Some((max_step, max_arm)) = preview.max_applied else {
            return false;
        };
        let tile_ctx = TileDabCtx { ctx: &self.ctx, neighborhood: self.neighborhood, footprint_mods: self.footprint_mods, pre_surf: &self.pre_surf };

        let check_arm = |arm: usize,
                         arm_done: usize,
                         pending: &std::collections::VecDeque<photocraft_paint::Dab>,
                         preview_done: usize,
                         mut prev_smudge: Option<(photocraft_geom::Point, Rect)>| {
            let start = preview_done.max(arm_done);
            let end = arm_done.saturating_add(pending.len());
            for step in start..end {
                if (step, arm) >= (max_step, max_arm) {
                    break;
                }
                let Some(d) = step.checked_sub(arm_done).and_then(|i| pending.get(i)) else {
                    break;
                };
                let Some((_, read)) = tile_ctx.dab_rects(&mut prev_smudge, d) else {
                    continue;
                };
                if preview.arm_read_bounds.iter().enumerate().any(|(other, bounds)| other != arm && !bounds.intersect(&read).is_empty()) {
                    return true;
                }
            }
            false
        };

        if check_arm(0, self.done, &self.pending, preview.done, preview.previous_smudge) {
            return true;
        }
        for (idx, (mirror, pm)) in self.mirrors.iter().zip(&preview.mirrors).enumerate() {
            if mirror.distinct && check_arm(idx.saturating_add(1), mirror.done, &mirror.pending, pm.done, pm.previous_smudge) {
                return true;
            }
        }
        false
    }

    /// Apply only the newly arrived unapplied dabs across primary and distinct mirrors onto
    /// `self.preview`, merging each arm's unapplied queue range by next available step so stationary
    /// mirrors never cause gap scans. Called before `run_new_dabs(false)` pops sealed steps from
    /// `pending`, so `preview` sees every dab at most once in O(new dabs) time.
    fn advance_preview(&mut self) -> Vec<Rect> {
        let Some(preview) = self.preview.as_mut() else {
            return Vec::new();
        };
        let tile_ctx = TileDabCtx { ctx: &self.ctx, neighborhood: self.neighborhood, footprint_mods: self.footprint_mods, pre_surf: &self.pre_surf };
        let mut arm_dmgs = vec![Rect::EMPTY; 1 + self.mirrors.len()];
        let primary_end = self.done.saturating_add(self.pending.len());
        loop {
            let mut next_step: Option<usize> = None;
            let primary_next = preview.done.max(self.done);
            if primary_next < primary_end {
                next_step = Some(primary_next);
            }
            for (mirror, pm) in self.mirrors.iter().zip(&preview.mirrors) {
                if !mirror.distinct {
                    continue;
                }
                let m_end = mirror.done.saturating_add(mirror.pending.len());
                let m_next = pm.done.max(mirror.done);
                if m_next < m_end {
                    next_step = Some(next_step.map_or(m_next, |cur| cur.min(m_next)));
                }
            }
            let Some(step) = next_step else {
                break;
            };
            #[cfg(test)]
            {
                self.preview_step_visits = self.preview_step_visits.saturating_add(1);
            }
            if preview.done <= step
                && let Some(d) = step.checked_sub(self.done).and_then(|i| self.pending.get(i))
            {
                let (written, read) = tile_ctx.apply(&mut preview.work, &mut preview.previous_smudge, |r, fp| preview.effect.dab(r, fp), d, step);
                LivePreview::record_dirty(&mut preview.dirty, written);
                if let Some(bounds) = preview.arm_read_bounds.get_mut(0) {
                    *bounds = bounds.union(&read);
                }
                arm_dmgs[0] = arm_dmgs[0].union(&written);
                preview.done = step.saturating_add(1);
                preview.max_applied = Some(preview.max_applied.map_or((step, 0), |cur| cur.max((step, 0))));
                #[cfg(test)]
                {
                    self.applied_dabs = self.applied_dabs.saturating_add(1);
                }
            }
            for (idx, (mirror, pm)) in self.mirrors.iter().zip(&mut preview.mirrors).enumerate() {
                if !mirror.distinct {
                    continue;
                }
                if pm.done <= step
                    && let Some(d) = step.checked_sub(mirror.done).and_then(|i| mirror.pending.get(i))
                {
                    let (written, read) = tile_ctx.apply(&mut preview.work, &mut pm.previous_smudge, |r, fp| pm.effect.dab(r, fp), d, step);
                    LivePreview::record_dirty(&mut preview.dirty, written);
                    let arm = idx.saturating_add(1);
                    if let Some(bounds) = preview.arm_read_bounds.get_mut(arm) {
                        *bounds = bounds.union(&read);
                    }
                    arm_dmgs[arm] = arm_dmgs[arm].union(&written);
                    pm.done = step.saturating_add(1);
                    preview.max_applied = Some(preview.max_applied.map_or((step, arm), |cur| cur.max((step, arm))));
                    #[cfg(test)]
                    {
                        self.applied_dabs = self.applied_dabs.saturating_add(1);
                    }
                }
            }
        }
        arm_dmgs.into_iter().filter(|r| !r.is_empty()).collect()
    }

    /// Run this batch's primary (and any distinct mirrored) dabs in global interleaved step order,
    /// rasterizing each footprint exactly once. During live updates (`finish == false`), symmetric
    /// strokes advance only up to the common frontier across primary and all distinct mirrors so
    /// slower arms on curved symmetry paths never force full-stroke replays; `finish == true`
    /// flushes all remaining queued dabs in exact `(step, arm)` order matching
    /// `apply_symmetric_smudge` bit-for-bit.
    fn run_new_dabs(&mut self, finish: bool) -> Vec<Rect> {
        // As in `apply_dab_stroke`, sequential effects consume only primary footprints. Keep
        // generating dual dabs so the generator's state advances just as it did in StrokeRenderer.
        self.dual_pending.clear();
        if self.mirrors.is_empty() {
            let tile_ctx = TileDabCtx { ctx: &self.ctx, neighborhood: self.neighborhood, footprint_mods: self.footprint_mods, pre_surf: &self.pre_surf };
            let mut dmg = Rect::EMPTY;
            while let Some(d) = self.pending.pop_front() {
                let (written, _) = tile_ctx.apply(&mut self.work, &mut self.previous_smudge, |r, fp| self.effect.apply(r, fp), &d, self.done);
                dmg = dmg.union(&written);
                self.done = self.done.saturating_add(1);
                #[cfg(test)]
                {
                    self.applied_dabs = self.applied_dabs.saturating_add(1);
                }
            }
            return if dmg.is_empty() { Vec::new() } else { vec![dmg] };
        }
        if self.mirrors.iter().any(|m| m.distinct && m.done != self.done) {
            return self.replay_symmetric_interleaved(finish);
        }
        let has_distinct = self.mirrors.iter().any(|m| m.distinct);
        let steps_to_run = if finish {
            let mut max_pending = self.pending.len();
            for mirror in &self.mirrors {
                if mirror.distinct {
                    max_pending = max_pending.max(mirror.pending.len());
                }
            }
            max_pending
        } else if has_distinct {
            let mut min_pending = self.pending.len();
            for mirror in &self.mirrors {
                if mirror.distinct {
                    min_pending = min_pending.min(mirror.pending.len());
                }
            }
            min_pending
        } else {
            self.pending.len()
        };
        if steps_to_run == 0 {
            return Vec::new();
        }
        let tile_ctx = TileDabCtx { ctx: &self.ctx, neighborhood: self.neighborhood, footprint_mods: self.footprint_mods, pre_surf: &self.pre_surf };
        let mut arm_dmgs = vec![Rect::EMPTY; 1 + self.mirrors.len()];
        for _ in 0..steps_to_run {
            if let Some(d) = self.pending.pop_front() {
                let (written, _) = tile_ctx.apply(&mut self.work, &mut self.previous_smudge, |r, fp| self.effect.apply(r, fp), &d, self.done);
                arm_dmgs[0] = arm_dmgs[0].union(&written);
                self.done = self.done.saturating_add(1);
                #[cfg(test)]
                {
                    self.applied_dabs = self.applied_dabs.saturating_add(1);
                }
            }
            for (idx, mirror) in self.mirrors.iter_mut().enumerate() {
                if !mirror.distinct {
                    continue;
                }
                if let Some(d) = mirror.pending.pop_front() {
                    let (written, _) = tile_ctx.apply(&mut self.work, &mut mirror.previous_smudge, |r, fp| mirror.effect.dab(r, fp), &d, mirror.done);
                    arm_dmgs[idx + 1] = arm_dmgs[idx + 1].union(&written);
                    mirror.done = mirror.done.saturating_add(1);
                    #[cfg(test)]
                    {
                        self.applied_dabs = self.applied_dabs.saturating_add(1);
                    }
                }
            }
        }
        arm_dmgs.into_iter().filter(|r| !r.is_empty()).collect()
    }

    /// Rebuilds the working tiles from `self.points` in exact global `(step, arm)` order matching
    /// `apply_symmetric_smudge` (up to the common frontier when `finish == false`, or all steps
    /// when `finish == true`), returning per-tile damaged rects to re-show.
    fn replay_symmetric_interleaved(&mut self, finish: bool) -> Vec<Rect> {
        let (Some(symmetry), Some(template)) = (&self.symmetry, &self.smudge_template) else {
            return Vec::new();
        };
        #[cfg(test)]
        {
            self.replay_count = self.replay_count.saturating_add(1);
        }
        let old_tiles: Vec<(i32, i32)> = self.work.tiles.keys().copied().collect();
        self.work = WorkTiles::new(self.pre_surf.channels());
        self.effect = LiveEffect::Smudge(template.clone());
        self.previous_smudge = None;
        self.done = 0;
        self.generator = self.base_generator.clone();
        self.pending.clear();
        self.dual_pending.clear();

        let mut primary_batch = Vec::new();
        self.generator.push(&self.points, &mut primary_batch, &mut self.dual_pending);
        if finish {
            self.generator.finish(&mut primary_batch, &mut self.dual_pending);
        }
        self.dual_pending.clear();
        let mut primary_queue = std::collections::VecDeque::from(primary_batch);

        let reflected = symmetry.reflected_passes(&self.points);
        let mut mirror_queues: Vec<std::collections::VecDeque<photocraft_paint::Dab>> = Vec::with_capacity(self.mirrors.len());
        for (mirror, rpts) in self.mirrors.iter_mut().zip(reflected) {
            mirror.effect = template.clone();
            mirror.previous_smudge = None;
            mirror.done = 0;
            mirror.generator = self.base_generator.clone();
            mirror.pending.clear();
            mirror.dual_pending.clear();
            if mirror.distinct {
                let mut dabs = Vec::new();
                mirror.generator.push(&rpts, &mut dabs, &mut mirror.dual_pending);
                if finish {
                    mirror.generator.finish(&mut dabs, &mut mirror.dual_pending);
                }
                mirror.dual_pending.clear();
                mirror_queues.push(std::collections::VecDeque::from(dabs));
            } else {
                mirror_queues.push(std::collections::VecDeque::new());
            }
        }

        let has_distinct = self.mirrors.iter().any(|m| m.distinct);
        let steps_to_run = if finish {
            let mut max_len = primary_queue.len();
            for (mirror, q) in self.mirrors.iter().zip(&mirror_queues) {
                if mirror.distinct {
                    max_len = max_len.max(q.len());
                }
            }
            max_len
        } else if has_distinct {
            let mut min_len = primary_queue.len();
            for (mirror, q) in self.mirrors.iter().zip(&mirror_queues) {
                if mirror.distinct {
                    min_len = min_len.min(q.len());
                }
            }
            min_len
        } else {
            primary_queue.len()
        };

        let tile_ctx = TileDabCtx { ctx: &self.ctx, neighborhood: self.neighborhood, footprint_mods: self.footprint_mods, pre_surf: &self.pre_surf };
        let mut tile_bounds: std::collections::HashMap<(i32, i32), Rect> = std::collections::HashMap::new();
        for _ in 0..steps_to_run {
            if let Some(d) = primary_queue.pop_front() {
                let (written, _) = tile_ctx.apply(&mut self.work, &mut self.previous_smudge, |r, fp| self.effect.apply(r, fp), &d, self.done);
                for coord in WorkTiles::coords(written) {
                    let part = written.intersect(&WorkTiles::tile_rect(coord));
                    tile_bounds.entry(coord).and_modify(|b| *b = b.union(&part)).or_insert(part);
                }
                self.done = self.done.saturating_add(1);
                #[cfg(test)]
                {
                    self.applied_dabs = self.applied_dabs.saturating_add(1);
                }
            }
            for (mirror, queue) in self.mirrors.iter_mut().zip(&mut mirror_queues) {
                if !mirror.distinct {
                    continue;
                }
                if let Some(d) = queue.pop_front() {
                    let (written, _) = tile_ctx.apply(&mut self.work, &mut mirror.previous_smudge, |r, fp| mirror.effect.dab(r, fp), &d, mirror.done);
                    for coord in WorkTiles::coords(written) {
                        let part = written.intersect(&WorkTiles::tile_rect(coord));
                        tile_bounds.entry(coord).and_modify(|b| *b = b.union(&part)).or_insert(part);
                    }
                    mirror.done = mirror.done.saturating_add(1);
                    #[cfg(test)]
                    {
                        self.applied_dabs = self.applied_dabs.saturating_add(1);
                    }
                }
            }
        }
        self.pending = primary_queue;
        for (mirror, queue) in self.mirrors.iter_mut().zip(mirror_queues) {
            mirror.pending = queue;
        }
        for coord in old_tiles {
            let part = WorkTiles::tile_rect(coord).intersect(&self.bounds);
            if !part.is_empty() {
                tile_bounds.entry(coord).and_modify(|b| *b = b.union(&part)).or_insert(part);
            }
        }
        tile_bounds.into_values().filter(|r| !r.is_empty()).collect()
    }

    /// Advance the sealed working copy and, when symmetric arms have unequal pending counts,
    /// keep the faster arm visible via [`LivePreview`].
    fn run_live_step(&mut self, distinct_changed: bool, had_points: bool) -> Vec<Rect> {
        if self.mirrors.is_empty() {
            return self.run_new_dabs(false);
        }
        if (distinct_changed && had_points) || self.mirrors.iter().any(|m| m.distinct && m.done != self.done) {
            let old_preview_dirty: Vec<Rect> = self.preview.take().map(|p| p.dirty.into_values().collect()).unwrap_or_default();
            self.preview_suppressed = false;
            let mut shown = self.replay_symmetric_interleaved(false);
            shown.extend(old_preview_dirty);
            if self.has_unsealed_pending() {
                shown.extend(self.start_preview());
            }
            return shown;
        }
        let has_distinct = self.mirrors.iter().any(|m| m.distinct);
        if !has_distinct {
            self.preview_suppressed = false;
            let mut shown = self.run_new_dabs(false);
            if let Some(old) = self.preview.take() {
                shown.extend(old.dirty.into_values());
            }
            return shown;
        }
        let mut min_pending = self.pending.len();
        let mut max_pending = self.pending.len();
        for mirror in &self.mirrors {
            if mirror.distinct {
                min_pending = min_pending.min(mirror.pending.len());
                max_pending = max_pending.max(mirror.pending.len());
            }
        }
        if min_pending == max_pending {
            self.preview_suppressed = false;
            let mut shown = self.run_new_dabs(false);
            if let Some(old) = self.preview.take() {
                shown.extend(old.dirty.into_values());
            }
            return shown;
        }
        if self.preview.is_some() {
            if self.preview_needs_rebuild() {
                let old_preview_dirty: Vec<Rect> = self.preview.take().map(|p| p.dirty.into_values().collect()).unwrap_or_default();
                let mut shown = self.run_new_dabs(false);
                shown.extend(old_preview_dirty);
                if self.unsealed_pending_count() <= MAX_PREVIEW_REBUILD_DABS {
                    #[cfg(test)]
                    {
                        self.preview_rebuilds = self.preview_rebuilds.saturating_add(1);
                    }
                    shown.extend(self.start_preview());
                } else {
                    self.preview_suppressed = true;
                }
                shown
            } else {
                let preview_dmg = self.advance_preview();
                let _ = self.run_new_dabs(false);
                preview_dmg
            }
        } else {
            let mut shown = self.run_new_dabs(false);
            if !self.preview_suppressed || self.unsealed_pending_count() <= MAX_PREVIEW_REBUILD_DABS {
                self.preview_suppressed = false;
                shown.extend(self.start_preview());
            }
            shown
        }
    }

    /// Mix the working pixels of `r` back over the original into the shown document.
    fn show(&mut self, r: Rect, work: &Region) -> Result<()> {
        let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.id, &self.params)?;
        photocraft_paint::retouch::mix_back(surf, &Region::read(&self.pre_surf, r), work, r, self.opacity, self.sel.as_ref(), self.lock);
        Ok(())
    }

    /// Render more points; returns the rectangle that changed.
    /// Invalid coordinates reject the whole batch without changing the preview.
    /// The position and pressure of `pts` are used, and - for a Dodge or Burn stroke with Airbrush
    /// build-up on (#12682, #12665) or Smudge with Spacing off (#23527) - their times. Color
    /// Replacement and the Background Eraser also take the tilt, as their commits do; no other
    /// stroke does, and none the rotation.
    pub fn push(&mut self, pts: &[StrokePoint]) -> Result<Rect> {
        let rects = self.push_inner(pts)?;
        if let Some(colors) = self.colors {
            let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.id, &self.params)?;
            for &r in &rects {
                crate::color_channels::restrict_region(&self.pre_surf, surf, colors, r)?;
            }
        }
        Ok(rects.into_iter().fold(Rect::EMPTY, |a, b| a.union(&b)))
    }

    /// `extent` grown by `pts`, or the error the commit would give for the stroke ending there.
    pub(super) fn admit_extent(&self, pts: &[StrokePoint]) -> Result<Option<(photocraft_paint::dynamics::DabGenerator, Rect)>> {
        self.admit_extent_for(&self.extent, pts)
    }

    fn admit_extent_for(
        &self,
        current: &Option<(photocraft_paint::dynamics::DabGenerator, Rect)>,
        pts: &[StrokePoint],
    ) -> Result<Option<(photocraft_paint::dynamics::DabGenerator, Rect)>> {
        let Some((generator, extent)) = current else { return Ok(None) };
        let (mut generator, mut dabs, mut dual) = (generator.clone(), Vec::new(), Vec::new());
        let grow = |r: Rect, dabs: &[photocraft_paint::Dab]| dabs.iter().fold(r, |r, d| r.union(&self.ctx.dab_rect(d, false)));
        generator.push(pts, &mut dabs, &mut dual);
        let extent = grow(*extent, &dabs);
        dabs.clear();
        generator.clone().finish(&mut dabs, &mut dual);
        let whole = grow(extent, &dabs);
        let halo = u64::from(self.neighborhood.halo().unsigned_abs()).saturating_mul(2);
        if !whole.is_empty() {
            let area = u64::from(whole.width()).saturating_add(halo).saturating_mul(u64::from(whole.height()).saturating_add(halo));
            super::reject_huge_area(&self.cmd, area, super::MAX_STROKE_PIXELS)?;
        }
        Ok(Some((generator, extent)))
    }

    fn push_inner(&mut self, pts: &[StrokePoint]) -> Result<Vec<Rect>> {
        crate::brush_cmds::check_coords(pts, &self.cmd)?;
        let keeps_tilt = commit_reads_tilt(&self.cmd);
        // Keep each point's time only for commands that parse times (`self.timed`), so live
        // previews and commits agree for every `LiveDab` caller (#12682, #23527).
        let pts: Vec<_> = pts
            .iter()
            .map(|q| StrokePoint {
                pressure_present: q.pressure_present,
                tilt_x: if keeps_tilt { q.tilt_x } else { 0.0 },
                tilt_y: if keeps_tilt { q.tilt_y } else { 0.0 },
                time: if self.timed { q.time } else { 0.0 },
                ..StrokePoint::new(q.x, q.y, q.pressure)
            })
            .collect();
        let reflected = self.symmetry.as_ref().map(|symmetry| symmetry.reflected_passes(&pts)).unwrap_or_default();
        // A live stroke grows after it starts: admit the grown box before anything is mutated (#8666).
        let mut next_extent = None;
        let mut next_bounds = self.point_bounds;
        if !pts.is_empty() {
            next_bounds.add(&pts);
            next_bounds.reject_huge(&self.cmd, &self.ctx.brush)?;
            next_extent = Some(self.admit_extent(&pts)?);
        }
        let mut next_mirror_extents = Vec::with_capacity(reflected.len());
        for (mirror, rpts) in self.mirrors.iter().zip(&reflected) {
            crate::brush_cmds::check_coords(rpts, &self.cmd)?;
            if !rpts.is_empty() {
                let mut grown = mirror.point_bounds;
                grown.add(rpts);
                grown.reject_huge(&self.cmd, &self.ctx.brush)?;
                next_mirror_extents.push(Some(self.admit_extent_for(&mirror.extent, rpts)?));
            } else {
                next_mirror_extents.push(None);
            }
        }
        if let Some(extent) = next_extent {
            self.extent = extent;
            self.point_bounds = next_bounds;
        }
        let had_points = !self.points.is_empty();
        self.points.extend_from_slice(&pts);
        let mut primary_batch = Vec::new();
        self.generator.push(&pts, &mut primary_batch, &mut self.dual_pending);
        self.pending.extend(primary_batch);
        let mut distinct_changed = false;
        let mut kept_indices: Vec<usize> = Vec::with_capacity(self.mirrors.len());
        for (idx, ((mirror, rpts), next_m_extent)) in self.mirrors.iter_mut().zip(&reflected).zip(next_mirror_extents).enumerate() {
            if let Some(ext) = next_m_extent {
                mirror.extent = ext;
            }
            mirror.point_bounds.add(rpts);
            mirror.distinct_from_primary |= crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(&pts, rpts);
            for (prev_idx, distinct_from_prev) in mirror.distinct_from_earlier.iter_mut().enumerate() {
                if let Some(prev_pts) = reflected.get(prev_idx) {
                    *distinct_from_prev |= crate::symmetry_cmds::SymmetryAxis::has_distinct_mirror(prev_pts, rpts);
                }
            }
            let was_distinct = mirror.distinct;
            let distinct = mirror.distinct_from_primary && kept_indices.iter().all(|&prev| mirror.distinct_from_earlier.get(prev).copied().unwrap_or(true));
            mirror.distinct = distinct;
            if distinct {
                kept_indices.push(idx);
            }
            if distinct != was_distinct {
                distinct_changed = true;
            }
            if distinct && (!distinct_changed || !had_points) {
                let mut mirror_batch = Vec::new();
                mirror.generator.push(rpts, &mut mirror_batch, &mut mirror.dual_pending);
                mirror.dual_pending.clear();
                mirror.pending.extend(mirror_batch);
            } else {
                mirror.pending.clear();
            }
        }
        let dmg_rects = self.run_live_step(distinct_changed, had_points);
        let ctx = &self.ctx;
        // The finishing dabs, run on a scratch copy of the working pixels.
        let mut tail = None;
        if self.preview_tail {
            let mut generator = self.generator.clone();
            let (mut ds, mut dual) = (Vec::new(), Vec::new());
            generator.finish(&mut ds, &mut dual);
            let r = ds.iter().fold(Rect::EMPTY, |a, d| a.union(&ctx.dab_rect(d, false)));
            if !r.is_empty() {
                let mut region = self.work.read(&self.pre_surf, r.inflate(self.neighborhood.halo()));
                for (k, d) in ds.iter().enumerate() {
                    let fp = if self.footprint_mods {
                        ctx.footprint_with_mods(d, self.done.saturating_add(k))
                    } else {
                        ctx.footprint(d, self.done.saturating_add(k))
                    };
                    self.effect.apply(&mut region, &fp);
                }
                tail = Some((r, region.crop(r)));
            }
        }
        // Back to the stroke without the previous tail.
        let old = std::mem::replace(&mut self.tail, Rect::EMPTY);
        let mut shown = dmg_rects;
        if !old.is_empty() {
            shown.push(old);
        }
        let tail_rect = tail.as_ref().map_or(Rect::EMPTY, |(r, _)| *r);
        if shown.is_empty() && tail_rect.is_empty() {
            return Ok(Vec::new());
        }
        for &r in &shown {
            self.bounds = self.bounds.union(&r);
            let work = match &self.preview {
                Some(preview) => preview.work.read(&self.pre_surf, r),
                None => self.work.read(&self.pre_surf, r),
            };
            self.show(r, &work)?;
        }
        if let Some((r, work)) = tail {
            self.bounds = self.bounds.union(&r);
            self.show(r, &work)?;
            self.tail = r;
            shown.push(r);
        }
        Ok(shown)
    }

    /// The finished stroke as its commit would take it over ([`Session::offer_live_dab`]): the
    /// finishing dabs are run, and the pixels are the ones the command with the same params and
    /// points paints. Only while the brush, tool settings and layer are still the ones the stroke
    /// started with: the document revision doesn't cover those.
    pub(crate) fn into_commit(mut self, s: &Session) -> Result<crate::brush_cmds::LiveCommit> {
        let (Some((tool, brush)), Some(base)) = (self.tool.take(), self.base) else {
            return Err(bad(&self.cmd, "this stroke's commit renders itself"));
        };
        let (stroke, id) = parse_brush_timed(s, &self.params, &self.cmd, self.timed)?;
        let (now, _) = DabTool::parse(s, &self.cmd, &self.params, &stroke)?;
        let now_symmetry = (self.cmd == "paint.smudge").then(|| s.active().and_then(|st| st.symmetry.clone())).flatten();
        if now != tool || stroke.brush != *brush || id != self.id || now_symmetry != self.symmetry {
            return Err(bad(&self.cmd, "the brush, tool options, symmetry or layer changed during the stroke"));
        }
        let mut primary_batch = Vec::new();
        self.generator.finish(&mut primary_batch, &mut self.dual_pending);
        self.pending.extend(primary_batch);
        for mirror in &mut self.mirrors {
            if mirror.distinct {
                let mut mirror_batch = Vec::new();
                mirror.generator.finish(&mut mirror_batch, &mut mirror.dual_pending);
                mirror.dual_pending.clear();
                mirror.pending.extend(mirror_batch);
            }
        }
        let mut shown = self.run_new_dabs(true);
        if let Some(preview) = self.preview.take() {
            shown.extend(preview.dirty.into_values());
        }
        if !self.tail.is_empty() {
            shown.push(self.tail);
        }
        for &r in &shown {
            let work = self.work.read(&self.pre_surf, r);
            self.show(r, &work)?;
            self.bounds = self.bounds.union(&r);
        }
        let (surf, _) = crate::channel_cmds::target_surface(std::sync::Arc::make_mut(&mut self.doc), self.id, &self.params)?;
        if let Some(colors) = self.colors {
            for &r in &shown {
                crate::color_channels::restrict_region(&self.pre_surf, surf, colors, r)?;
            }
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
#[path = "burn_multichannel_tests.rs"]
mod burn_multichannel_tests;

#[cfg(test)]
#[path = "burn_32bit_linear_tests.rs"]
mod burn_32bit_linear_tests;

#[cfg(test)]
#[path = "burn_alt_dodge_tests.rs"]
mod burn_alt_dodge_tests;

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

#[cfg(test)]
#[path = "sharpen_mode_tests.rs"]
mod sharpen_mode_tests;

#[cfg(test)]
#[path = "smudge_decay_live_tests.rs"]
mod smudge_decay_live_tests;

#[cfg(test)]
#[path = "large_dab_rows_tests.rs"]
mod large_dab_rows_tests;

#[cfg(test)]
#[path = "smudge_symmetry_tests.rs"]
mod smudge_symmetry_tests;
