//! Mixer Brush: a reservoir of loaded paint plus a pickup well that mixes in canvas colour.
//!
//! Model (behavioural, our own): each dab samples the canvas colour under the middle of its
//! footprint. The pickup colour `P` moves towards it by a share that grows with Mix and falls with
//! Wet ([`pickup_step`]), so a wetter brush carries paint further. The dab lays down paint of strength
//! `amount × (1 − mix·wet) + mix·wet` (at `flow`), coloured by the reservoir `R` and the canvas paint:
//! the load's share depends on Mix alone once the brush is wet ([`load_share`]), and below
//! [`FULL_DRAG_WET`] a well-mixing brush leaves part of the canvas paint where it is instead of
//! dragging it ([`drag_share`]). All three are fitted to the reference application's strokes across
//! colour stripes in the nine wet blend combinations and the default (#11942, #33481). Below 100 % Load the reservoir lasts for a
//! length of stroke (390 px at Load 1 %, 570 px at 5 %, measured; a power law between and above),
//! not a number of dabs: it paints at full strength that far, then the amount steps down to
//! [`DRY_STEP`] and fades with the distance travelled ([`DRY_FADE_PX`]), so low Load strokes dry
//! out. Load 100 % never runs out.
//! A dry brush (`wet = 0`) paints only reservoir colour; an empty, wet brush smears canvas colour.

use photocraft_raster::{Surface, from_rgba, from_rgba_into, to_rgba};
use serde::{Deserialize, Serialize};

use crate::Stroke;
use crate::retouch::{StrokeTooLarge, alpha_index, apply_dab_stroke, over_native};
use photocraft_geom::Rect;

/// The pickup step (see [`pickup_step`]) is `exp(PICKUP_BASE + PICKUP_MIX × Mix − PICKUP_WET × Wet)`. Fitted to the
/// reference application's red-into-green smears in all nine wet blend combinations and the default (#11942, #33481).
pub const PICKUP_BASE: f32 = -1.3;
/// How much Mix speeds the pickup up (see [`PICKUP_BASE`]).
pub const PICKUP_MIX: f32 = 0.85;
/// How much Wet slows the pickup down (see [`PICKUP_BASE`]).
pub const PICKUP_WET: f32 = 1.26;
/// The load's share of a wet dab's colour at Mix 0 % (see [`load_share`]).
pub const LOAD_SHARE: f32 = 0.39;
/// The power of `1 − Mix` in the load's share (see [`load_share`]).
pub const LOAD_SHARE_EXPONENT: f32 = 1.17;
/// From this Wet on the load's share depends on Mix alone (the lowest wet blend measured); below it the share runs
/// up to the whole colour at Wet 0, so a pen-controlled Wetness has no jump.
pub const FULL_MIX_WET: f32 = 0.1;
/// From this Wet on all the canvas paint a dab lays down is dragged along (see [`drag_share`]).
pub const FULL_DRAG_WET: f32 = 0.65;
/// How strongly a Wet below [`FULL_DRAG_WET`] holds the canvas paint back at Mix 100 % (see [`drag_share`]).
pub const DRAG_EXPONENT: f32 = 1.6;
/// The power of a pixel's coverage in its weight in the colour a dab picks up: the brush picks up from under the
/// middle of its tip, so the canvas just ahead of a soft tip does not tint the paint before the tip reaches it.
pub const PICKUP_SAMPLE_POWER: i32 = 6;

/// Stroke length a load lasts at Load 1 %; the reference application paints solid for about 390 px
/// (35 px tip at 25 % spacing). Lower Load values last as long as 1 %.
pub const SUPPLY_AT_1_PERCENT_PX: f32 = 390.0;
/// Exponent of the supply's power law in Load, from the measured 570 px at Load 5 %.
pub const SUPPLY_EXPONENT: f32 = 0.2357;
/// The reservoir amount once the supply runs out: a 35 px soft tip at 25 % spacing then lays down
/// about 68 % alpha, as measured.
pub const DRY_STEP: f32 = 0.45;
/// Stroke length over which a run-out load fades by a factor of e (the measured alpha falls by
/// about × 0.85–0.88 per 30 px).
pub const DRY_FADE_PX: f32 = 170.0;

/// Stroke length a load at `load` (0..1) lasts at full strength; infinite at 100 %.
pub fn supply_length(load: f32) -> f32 {
    if load >= 1.0 {
        return f32::INFINITY;
    }
    SUPPLY_AT_1_PERCENT_PX * (load * 100.0).max(1.0).powf(SUPPLY_EXPONENT)
}

/// The share of a full load left after `travelled` px of stroke at `load`.
pub fn supply_left(load: f32, travelled: f32) -> f32 {
    let length = supply_length(load);
    if travelled < length { 1.0 } else { DRY_STEP * (-(travelled - length) / DRY_FADE_PX).exp() }
}

/// Mixer Brush options (all 0..1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, craft_ui_macros::PlainData)]
#[serde(default, rename_all = "camelCase")]
pub struct MixerSettings {
    pub wet: f32,
    pub load: f32,
    pub mix: f32,
    pub flow: f32,
    /// Pick up colour from all visible layers instead of the target layer only.
    pub sample_all_layers: bool,
    /// Load the brush with the stroke color after each stroke (the automatic Load option).
    #[serde(alias = "reloadAfterStroke")]
    pub load_after_stroke: bool,
    /// Empty the brush after each stroke (the automatic Clean option).
    pub clean_after_stroke: bool,
    /// Load Solid Colors Only (the load menu's checkable entry, `solidColorsOnly` in
    /// `tools.setBrush`): ⌥-click loads the one colour under the hotspot instead of the sampled tip
    /// image (#11952). Off by default. Load Brush and the load after each stroke ignore it.
    pub solid_colors_only: bool,
}

impl Default for MixerSettings {
    fn default() -> Self {
        Self { wet: 0.5, load: 0.5, mix: 0.5, flow: 1.0, sample_all_layers: false, clean_after_stroke: true, load_after_stroke: true, solid_colors_only: false }
    }
}

impl MixerSettings {
    /// Effective per-dab wetness, including Transfer's Wetness control.
    pub fn effective_wet(&self, dab: &crate::Dab) -> f32 {
        self.wet.clamp(0.0, 1.0) * dab.wet.clamp(0.0, 1.0)
    }

    /// Whether this dab can update the pickup well from the canvas.
    pub fn samples_canvas(&self, dab: &crate::Dab) -> bool {
        self.effective_wet(dab) > 0.0
    }
}

/// Paint carried between strokes (session tool state).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MixerState {
    /// Loaded paint (straight RGBA), None = clean/unloaded.
    pub reservoir: Option<[f32; 4]>,
    /// Remaining reservoir amount 0..1.
    pub amount: f32,
    /// Colour picked up from the canvas (straight RGBA), None = clean.
    pub pickup: Option<[f32; 4]>,
    /// The foreground colour in effect when the reservoir was loaded from the canvas
    /// (`load_sampled`), None when it holds the foreground itself.
    pub sampled_over: Option<[f32; 4]>,
    /// A bounded 64 x 64 spatial load in tip-local coordinates. Empty cells carry no paint.
    pub spatial: Option<Vec<[f32; 4]>>,
    /// The color recorded by the last stroke (its color) or the last Load Brush or Clean Brush
    /// (the foreground). None = no stroke, load or clean yet.
    pub color: Option<[f32; 4]>,
    /// Clean Brush emptied the brush and nothing has loaded it since. The automatic Load leaves
    /// such a brush empty (#15327); a new color, Load Brush or a canvas sample loads it again.
    pub cleaned: bool,
    /// Stroke length travelled so far in the current stroke, in px (the load's supply is measured
    /// in stroke length).
    #[serde(skip)]
    pub travelled: f32,
    /// The index of the last dab of the current stroke.
    #[serde(skip)]
    pub last_dab: Option<usize>,
}

impl MixerState {
    /// Load Brush: fill the reservoir with a color (full).
    pub fn load(&mut self, color: [f32; 4]) {
        self.cleaned = false;
        self.spatial = None;
        self.reservoir = Some(color);
        self.amount = 1.0;
        self.sampled_over = None;
    }

    /// Load the reservoir with a colour sampled from the canvas (⌥-click) while `foreground` is
    /// the foreground colour; `holds_sample` stays true until the foreground changes.
    pub fn load_sampled(&mut self, color: [f32; 4], foreground: [f32; 4]) {
        self.load(color);
        self.sampled_over = Some(foreground);
        self.color = Some(foreground);
    }
    /// Clean Brush: empty the reservoir and the pickup well.
    pub fn clean(&mut self) {
        self.spatial = None;
        self.reservoir = None;
        self.amount = 0.0;
        self.pickup = None;
        self.sampled_over = None;
    }

    /// Whether the reservoir holds a canvas sample taken while `foreground` was the foreground.
    pub fn holds_sample(&self, foreground: [f32; 4]) -> bool {
        self.reservoir.is_some() && self.sampled_over == Some(foreground)
    }
    /// Before a stroke in `color`: choosing a color other than [`MixerState::color`] loads the
    /// reservoir with it. The new stroke also starts its own length and dab count: nothing of the
    /// previous stroke's last dab or travelled length carries over, as dab indices restart at 0.
    pub fn begin_stroke(&mut self, color: [f32; 4]) {
        // The supply is measured from the start of this stroke, not from where the last one ended.
        self.travelled = 0.0;
        self.last_dab = None;
        if self.color != Some(color) {
            self.load(color);
            self.color = Some(color);
        }
    }
    /// Clean Brush: [`MixerState::clean`], and the brush stays empty through the automatic Load
    /// of the strokes that follow, until something loads it.
    pub fn clean_brush(&mut self) {
        self.clean();
        self.cleaned = true;
    }
    /// After a stroke in `color`: the automatic Clean empties the brush, then the automatic Load
    /// fills the reservoir again, unless Clean Brush emptied it and nothing has loaded it since.
    pub fn end_stroke(&mut self, color: [f32; 4], clean: bool, load: bool) {
        let load = load && !self.cleaned;
        // Automatic Load replenishes a sampled tip as well as a solid-color load.
        // Move its bounded buffer through Clean instead of allocating a copy.
        let sampled = self.holds_sample(color).then_some(color);
        let spatial = if load { self.spatial.take() } else { None };
        let paint = if spatial.is_some() || sampled.is_some() { self.reservoir.unwrap_or(color) } else { color };
        if clean {
            self.clean();
        }
        if load {
            self.load(paint);
            self.spatial = spatial;
            self.sampled_over = sampled;
        }
        self.color = Some(color);
    }
    /// The reservoir color the next stroke in `color` starts with (the Current Brush Load
    /// swatch); None = a clean brush.
    pub fn next_load(&self, color: [f32; 4]) -> Option<[f32; 4]> {
        if self.color != Some(color) { Some(color) } else { self.reservoir }
    }
}

/// Sample a spatial load at a dab pixel using the dab's rotation, aspect and flips.
/// Keeping the reservoir in tip coordinates lets it follow subsequent brush poses.
pub fn load_at(load: &[[f32; 4]], dab: &crate::Dab, x: f32, y: f32) -> [f32; 4] {
    let mut dx = x - dab.center.x as f32;
    let mut dy = y - dab.center.y as f32;
    if !(0.999..=1.0).contains(&dab.proj_scale) {
        let (sin, cos) = dab.proj_angle.sin_cos();
        let along = (dx * cos - dy * sin) * (1.0 / dab.proj_scale.max(0.05) - 1.0);
        dx += along * cos;
        dy -= along * sin;
    }
    dy /= dab.height_factor();
    let (sin, cos) = dab.angle.sin_cos();
    let mut u = (dx * cos - dy * sin) / dab.radius.max(0.01);
    let mut v = (dx * sin + dy * cos) / dab.half_height();
    if dab.flip_x {
        u = -u;
    }
    if dab.flip_y {
        v = -v;
    }
    if !(-1.0..1.0).contains(&u) || !(-1.0..1.0).contains(&v) {
        return [0.0; 4];
    }
    let col = ((u + 1.0) * 32.0) as usize;
    let row = ((v + 1.0) * 32.0) as usize;
    load.get(row * 64 + col).copied().unwrap_or([0.0; 4])
}

/// How much a pixel under the dab counts in the colour the dab picks up, from its coverage `w`.
#[inline]
pub(crate) fn pickup_weight(w: f32) -> f32 {
    w.powi(PICKUP_SAMPLE_POWER)
}

/// The share of the way the pickup moves towards the canvas colour under a dab at `wet` and `mix`: quick at a low Wet
/// and a high Mix, slow at a high Wet, whose stroke therefore carries the paint further. Below [`FULL_MIX_WET`] it
/// fades to nothing with Wet, as a dry brush picks nothing up.
#[inline]
pub(crate) fn pickup_step(wet: f32, mix: f32) -> f32 {
    (wet / FULL_MIX_WET).clamp(0.0, 1.0) * (PICKUP_BASE + PICKUP_MIX * mix - PICKUP_WET * wet).exp().min(1.0)
}

/// The full load's share of the colour of a dab over canvas paint; the canvas paint has the rest. It depends on Mix
/// alone from Wet 10 % on (39 % at Mix 0, 17 % at Mix 50, none at Mix 100), as the reference application's strokes do
/// (#33481). These are per-dab shares: overlapping dabs pick the stroke's own paint up again, so the load builds up along
/// a stroke (at Mix 0 over plain red from about 40 % to about half of the colour). A dry brush (`wet = 0`) paints the
/// load alone.
#[inline]
pub(crate) fn load_share(wet: f32, mix: f32) -> f32 {
    let mixed = (wet / FULL_MIX_WET).clamp(0.0, 1.0);
    1.0 - mixed * (1.0 - LOAD_SHARE * (1.0 - mix).max(0.0).powf(LOAD_SHARE_EXPONENT))
}

/// How much of the canvas paint in a dab is the paint the brush carries; the rest is the paint already under each
/// pixel. That held-back rest grows with Mix and is nothing at Mix 0: a barely wet, fully mixing brush leaves the canvas almost as it is (Wet 10 / Mix 100), a wet one drags
/// everything along (#33481).
#[inline]
pub(crate) fn drag_share(wet: f32, mix: f32) -> f32 {
    (wet / FULL_DRAG_WET).clamp(0.0, 1.0).powf(DRAG_EXPONENT * mix * mix)
}

/// Paint a Mixer Brush stroke. `sample` is the surface colour is picked up from (the layer itself
/// when None; a flattened composite for Sample All Layers). Returns the damaged rectangle.
pub fn apply_mixer_stroke(
    target: &mut Surface,
    sample: Option<&Surface>,
    stroke: &Stroke,
    m: &MixerSettings,
    state: &mut MixerState,
    selection: Option<&Surface>,
    lock_transparency: bool,
) -> Result<Rect, StrokeTooLarge> {
    let fmt = target.format();
    let mut st = stroke.clone();
    st.brush.opacity = 1.0;
    apply_dab_stroke(target, &st, selection, lock_transparency, 0, |work, fp| {
        apply_mixer_dab(work, fp, fmt, sample, m, state, lock_transparency);
    })
}

/// One incremental wet-paint dab, shared by recorded strokes and the live document transaction.
pub fn apply_mixer_dab(
    work: &mut crate::retouch::Region,
    fp: &crate::retouch::Footprint,
    fmt: photocraft_color::PixelFormat,
    sample: Option<&Surface>,
    m: &MixerSettings,
    state: &mut MixerState,
    lock_transparency: bool,
) {
    // Only the dab's own rectangle is ever read from the sample, not the whole stroke rectangle.
    let sample = sample.filter(|_| m.samples_canvas(&fp.dab)).map(|surface| {
        let rect = fp.rect.intersect(&work.rect);
        let source = crate::retouch::Region::read(surface, rect);
        if surface.format().mode == fmt.mode && surface.format().alpha == fmt.alpha {
            source
        } else {
            let mut native = crate::retouch::Region::new(rect, fmt.channels());
            for (src, dst) in source.data.chunks_exact(source.ch).zip(native.data.chunks_exact_mut(native.ch)) {
                from_rgba_into(&fmt, to_rgba(&surface.format(), src), dst);
            }
            native
        }
    });
    apply_mixer_dab_region(work, fp, fmt, sample.as_ref(), m, state, lock_transparency);
}

/// Contiguous native-channel sample variant. `sample` must have the channel layout of `work` and
/// cover at least `fp.rect` clipped to `work.rect` (the only pixels read). The live compositor
/// supplies it directly, avoiding a tiled temporary surface and a heap allocation for every
/// sampled/deposited pixel.
pub fn apply_mixer_dab_region(
    work: &mut crate::retouch::Region,
    fp: &crate::retouch::Footprint,
    fmt: photocraft_color::PixelFormat,
    sample: Option<&crate::retouch::Region>,
    m: &MixerSettings,
    state: &mut MixerState,
    lock_transparency: bool,
) {
    let n = fmt.channels();
    let a = alpha_index(&fmt);
    let nc = fmt.mode.color_channels();
    let native = |c: [f32; 4]| {
        let mut v = from_rgba(&fmt, c);
        if let Some(ai) = a {
            v[ai] = 1.0;
        }
        v
    };
    let res = state.reservoir.map(native);
    let (mix, flow, load) = (m.mix.clamp(0.0, 1.0), m.flow.clamp(0.0, 1.0), m.load.clamp(0.0, 1.0));
    let mut amount = if res.is_some() { state.amount.clamp(0.0, 1.0) } else { 0.0 };
    // The supply is a length of stroke (#11943), the path the pointer walked (#13158), not the
    // straight distance between dab centres: the dab deposits what is left at its own distance
    // from the stroke start. The first delivered dab starts from none, but its own path counts:
    // dabs before it may have gone undelivered.
    let fresh = state.last_dab.is_none_or(|index| fp.index > index);
    let before = if fresh && state.last_dab.is_some() { state.travelled } else { 0.0 };
    let after = if fresh && fp.dab.path.is_finite() { fp.dab.path.max(before) } else { before };
    // Far enough past the supply both shares underflow to zero; the load is then simply used up.
    let left = supply_left(load, before);
    amount = if left > 0.0 { amount * supply_left(load, after) / left } else { 0.0 };
    // What the dab lays down is what the brush picked up before it; what it picks up now colours the
    // next dab, so paint is dragged along the stroke and does not bleed back over an edge (#33481).
    // The first dab of a stroke has none before it and takes its share of the canvas at once.
    let mut pickup: Option<Vec<f32>> = state.pickup.map(native);
    let mut next = None;
    let mut paint = vec![0.0f32; n];
    // Transfer › Wetness / Mix Jitter scale the settings per dab.
    let (wet, mix) = (m.effective_wet(&fp.dab), mix * fp.dab.mix.clamp(0.0, 1.0));
    // Sample the canvas under the dab.
    let r = fp.rect.intersect(&work.rect);
    if wet > 0.0 {
        let mut acc = vec![0.0f32; n];
        let (mut wsum, mut asum) = (0.0f32, 0.0f32);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let w = fp.at(x, y);
                if w <= 0.0 {
                    continue;
                }
                let w = pickup_weight(w);
                let px = sample.unwrap_or(work).px(x, y);
                let al = a.map_or(1.0, |ai| px[ai]);
                for c in 0..nc {
                    acc[c] += px[c] * w * al;
                }
                wsum += w;
                asum += w * al;
            }
        }
        if asum > 1e-6 {
            let ca = asum / wsum.max(1e-6);
            let canvas: Vec<f32> = (0..n).map(|c| if c < nc { acc[c] / asum } else { 1.0 }).collect();
            let step = pickup_step(wet, mix) * ca;
            let carried = pickup.get_or_insert_with(|| canvas.clone());
            let moved: Vec<f32> = carried.iter().zip(&canvas).map(|(p, c)| p + (c - p) * step).collect();
            if state.last_dab.is_none_or(|index| fp.index <= index) {
                pickup = Some(moved);
            } else {
                next = Some(moved);
            }
        }
    }
    // Nothing picked up (a transparent canvas under a clean pickup) leaves the load at full
    // strength, as a dry dab: an empty layer does not thin the paint (#11944). The strength (how much
    // paint the dab lays down) and the weight in the colour are apart: with a full load a wet dab
    // lays down as much paint as a dry one, mostly of the canvas colour (#11942).
    let (load_strength, wr) = match (&res, &pickup) {
        (None, _) => (0.0, 0.0),
        (Some(_), None) => (amount, amount),
        (Some(_), Some(_)) => (amount * (1.0 - mix * wet), amount * load_share(wet, mix)),
    };
    let (canvas_strength, wp) = if pickup.is_some() { (mix * wet, 1.0 - load_share(wet, mix)) } else { (0.0, 0.0) };
    let (strength, total) = (load_strength + canvas_strength, wr + wp);
    if total > 1e-6 && strength > 1e-6 {
        for c in 0..n {
            let rv = res.as_ref().map_or(0.0, |v| v[c]);
            let pv = pickup.as_ref().map_or(0.0, |v| v[c]);
            paint[c] = (rv * wr + pv * wp) / total;
        }
        let dep = strength.min(1.0) * flow;
        // The share of the canvas paint that stays under its own pixel instead of being dragged.
        let stays = 1.0 - drag_share(wet, mix);
        let mut local = vec![0.0; n];
        let mut mixed = paint.clone();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let cover = fp.at(x, y);
                let mut k = cover * dep;
                if k <= 0.0 {
                    continue;
                }
                let mut pixel_total = total;
                // The share of the load in a cell of a sampled tip: its strength and its weight in the colour both
                // scale with the cell's alpha.
                if let Some(load) = &state.spatial {
                    let loaded = load_at(load, &fp.dab, x as f32 + 0.5, y as f32 + 0.5);
                    from_rgba_into(&fmt, loaded, &mut local);
                    let local_wr = wr * loaded[3];
                    let local_strength = load_strength * loaded[3] + canvas_strength;
                    pixel_total = local_wr + wp;
                    if pixel_total <= 1e-6 || local_strength <= 1e-6 {
                        continue;
                    }
                    for (c, value) in mixed.iter_mut().enumerate() {
                        *value = (local.get(c).copied().unwrap_or(0.0) * local_wr + pickup.as_ref().and_then(|p| p.get(c)).copied().unwrap_or(0.0) * wp)
                            / pixel_total;
                    }
                    if let Some(ai) = a
                        && let Some(alpha) = mixed.get_mut(ai)
                    {
                        *alpha = 1.0;
                    }
                    k = cover * local_strength.min(1.0) * flow;
                } else if stays > 0.0 {
                    mixed.copy_from_slice(&paint);
                }
                if stays > 0.0
                    && let Some(carried) = &pickup
                {
                    let px = sample.unwrap_or(work).px(x, y);
                    let kept = stays * a.map_or(1.0, |ai| px[ai]) * wp / pixel_total;
                    for c in 0..nc {
                        mixed[c] += (px[c] - carried[c]) * kept;
                    }
                }
                over_native(&fmt, work.px_mut(x, y), &mixed, k, lock_transparency);
            }
        }
    }
    state.travelled = after;
    state.last_dab = Some(fp.index);
    state.amount = amount;
    state.pickup = next.or(pickup).map(|p| to_rgba(&fmt, &p));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushSettings, StrokePoint};
    use photocraft_color::PixelFormat;

    fn stroke(y: f64) -> Stroke {
        Stroke {
            brush: BrushSettings { size: 8.0, hardness: 1.0, spacing: 0.25, pressure_size: false, ..Default::default() },
            points: vec![StrokePoint::new(4.0, y, 1.0), StrokePoint::new(196.0, y, 1.0)],
        }
    }

    #[test]
    fn low_load_runs_dry_and_full_load_does_not() {
        // The load lasts for a length of stroke (390 px at the lowest Load), so the stroke is longer
        // than that.
        let mut long = stroke(10.0);
        long.points[1].x = 796.0;
        for (load, expect_dry) in [(0.0, true), (1.0, false)] {
            let mut s = Surface::new(PixelFormat::RGBA8);
            let mut st = MixerState::default();
            st.load([1.0, 0.0, 0.0, 1.0]);
            apply_mixer_stroke(&mut s, None, &long, &MixerSettings { wet: 0.0, load, mix: 0.0, flow: 1.0, ..Default::default() }, &mut st, None, false)
                .unwrap();
            let (start, end) = (s.rgba(10, 10)[3], s.rgba(790, 10)[3]);
            assert!(start > 0.95, "{start}");
            if expect_dry {
                assert!(end < start * 0.6, "load {load}: {start} → {end}");
                assert!(st.amount < 0.2);
            } else {
                assert!(end > 0.95, "{end}");
                assert!((st.amount - 1.0).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn wet_brush_picks_up_and_smears_canvas_colour() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        // Blue canvas on the left half, white on the right.
        s.fill_rect(Rect::new(0, 0, 100, 20), &[0.0, 0.0, 1.0, 1.0]);
        s.fill_rect(Rect::new(100, 0, 200, 20), &[1.0, 1.0, 1.0, 1.0]);
        let mut st = MixerState::default();
        st.load([1.0, 0.0, 0.0, 1.0]);
        apply_mixer_stroke(
            &mut s,
            None,
            &stroke(10.0),
            &MixerSettings { wet: 1.0, load: 0.3, mix: 0.9, flow: 1.0, ..Default::default() },
            &mut st,
            None,
            false,
        )
        .unwrap();
        // Blue is dragged into the white half.
        let c = s.rgba(115, 10);
        assert!(c[2] > c[1] + 0.05 && c[1] < 0.95, "{c:?}");
        // The pickup well now holds a canvas-contaminated colour.
        let p = st.pickup.unwrap();
        assert!(p[2] > 0.2, "{p:?}");
        st.clean();
        assert!(st.pickup.is_none());
    }

    #[test]
    fn a_clean_brush_paints_only_the_canvas_color_it_picks_up() {
        let mut st = MixerState::default();
        st.load([0.0, 0.0, 1.0, 1.0]);
        st.pickup = Some([0.0, 1.0, 0.0, 1.0]);
        st.clean();
        assert_eq!((st.reservoir, st.amount, st.pickup), (None, 0.0, None));
        // On red, the clean wet brush smears red and lays down none of the blue it was loaded with.
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, 200, 20), &[1.0, 0.0, 0.0, 1.0]);
        apply_mixer_stroke(&mut s, None, &stroke(10.0), &MixerSettings::default(), &mut st, None, false).unwrap();
        let c = s.rgba(100, 10);
        assert!(c[0] > 0.99 && c[1] < 0.01 && c[2] < 0.01, "{c:?}");
    }

    #[test]
    fn a_new_color_loads_the_brush_and_the_automatic_options_run_after_the_stroke() {
        let (blue, green) = ([0.0, 0.0, 1.0, 1.0], [0.0, 1.0, 0.0, 1.0]);
        let mut st = MixerState::default();
        // A brush never loaded takes the stroke's color.
        assert_eq!(st.next_load(blue), Some(blue));
        st.begin_stroke(blue);
        assert_eq!((st.reservoir, st.amount), (Some(blue), 1.0));
        // Clean on, Load off: the next stroke in the same color starts empty.
        st.end_stroke(blue, true, false);
        assert_eq!(st.next_load(blue), None);
        st.begin_stroke(blue);
        assert_eq!((st.reservoir, st.pickup), (None, None));
        // Choosing another color loads it.
        assert_eq!(st.next_load(green), Some(green));
        st.begin_stroke(green);
        assert_eq!((st.reservoir, st.amount), (Some(green), 1.0));
        // Load on, Clean off: the reservoir is full again and the pickup stays.
        st.amount = 0.1;
        st.pickup = Some(blue);
        st.end_stroke(green, false, true);
        assert_eq!((st.reservoir, st.amount, st.pickup), (Some(green), 1.0, Some(blue)));
        // Both on: a fresh load with no pickup.
        st.end_stroke(green, true, true);
        assert_eq!((st.reservoir, st.amount, st.pickup), (Some(green), 1.0, None));
    }

    /// Dab indices restart at 0 in every stroke, so nothing of the last stroke's last dab may carry over.
    #[test]
    fn a_new_stroke_forgets_the_last_dab_of_the_previous_one() {
        let blue = [0.0, 0.0, 1.0, 1.0];
        let mut st = MixerState::default();
        st.begin_stroke(blue);
        st.last_dab = Some(40);
        st.travelled = 123.0;
        st.end_stroke(blue, false, true);
        st.begin_stroke(blue);
        assert_eq!((st.last_dab, st.travelled), (None, 0.0));
    }

    /// Clean Brush is not undone by the automatic Load after the next strokes (#15327).
    #[test]
    fn clean_brush_stays_empty_through_the_automatic_load() {
        let (pink, green) = ([1.0, 0.4, 0.7, 1.0], [0.0, 1.0, 0.0, 1.0]);
        let mut st = MixerState::default();
        st.begin_stroke(pink);
        st.end_stroke(pink, true, true);
        assert_eq!(st.next_load(pink), Some(pink));
        st.clean_brush();
        for _ in 0..2 {
            st.begin_stroke(pink);
            st.pickup = Some(green);
            st.end_stroke(pink, true, true);
            assert_eq!((st.next_load(pink), st.reservoir, st.pickup), (None, None, None));
        }
        // Load Brush fills it, and the automatic Load keeps it filled again.
        st.load(pink);
        st.end_stroke(pink, true, true);
        assert_eq!((st.reservoir, st.amount), (Some(pink), 1.0));
        // So does a new color after a Clean Brush.
        st.clean_brush();
        st.begin_stroke(green);
        st.end_stroke(green, true, true);
        assert_eq!(st.next_load(green), Some(green));
    }

    /// Spatial paint reservoirs honor independent automatic clean and reload choices.
    #[test]
    fn spatial_load_obeys_automatic_clean_and_load() {
        let foreground = [0.0, 0.0, 1.0, 1.0];
        let sampled = [1.0, 0.0, 0.0, 1.0];
        let tip = vec![sampled; 4096];
        let mut state = MixerState::default();
        state.load(sampled);
        state.spatial = Some(tip.clone());
        state.color = Some(foreground);
        state.amount = 0.1;
        state.end_stroke(foreground, true, true);
        assert_eq!(state.spatial.as_ref(), Some(&tip));
        assert_eq!((state.reservoir, state.amount, state.pickup), (Some(sampled), 1.0, None));
        state.begin_stroke(foreground);
        assert_eq!(state.spatial.as_ref(), Some(&tip));
        state.end_stroke(foreground, true, false);
        assert!(state.spatial.is_none() && state.reservoir.is_none());
        state.begin_stroke(foreground);
        assert!(state.reservoir.is_none(), "Clean stays empty until a new color or Load");
    }

    /// Older serialized reload settings remain compatible with the automatic load field.
    #[test]
    fn earlier_reload_setting_deserializes_as_automatic_load() {
        let settings: MixerSettings = serde_json::from_value(serde_json::json!({"reloadAfterStroke":false})).unwrap();
        assert!(!settings.load_after_stroke);
        let saved = serde_json::to_value(settings).unwrap();
        assert_eq!(saved["loadAfterStroke"], false);
        assert!(saved.get("reloadAfterStroke").is_none());
    }

    #[test]
    fn dry_empty_brush_paints_nothing() {
        let mut s = Surface::new(PixelFormat::RGBA8);
        let mut st = MixerState::default();
        let dmg = apply_mixer_stroke(&mut s, None, &stroke(10.0), &MixerSettings { wet: 0.0, ..Default::default() }, &mut st, None, false).unwrap();
        assert!(!dmg.is_empty());
        assert_eq!(s.rgba(50, 10)[3], 0.0);
    }

    #[test]
    fn transfer_wetness_control_scales_pickup_per_dab() {
        // Wetness on Pen Pressure: no pressure means a dry brush (no pickup), full pressure picks up.
        let run = |pressure: f32| {
            let mut s = Surface::new(PixelFormat::RGBA8);
            s.fill_rect(Rect::new(0, 0, 200, 20), &[0.0, 0.0, 1.0, 1.0]);
            let mut st = MixerState::default();
            st.load([1.0, 0.0, 0.0, 1.0]);
            let mut k = stroke(10.0);
            k.brush.transfer = crate::Transfer { enabled: true, wetness: crate::Dynamic::controlled(crate::Control::PenPressure), ..Default::default() };
            for p in &mut k.points {
                p.pressure = pressure;
            }
            apply_mixer_stroke(&mut s, None, &k, &MixerSettings { wet: 1.0, load: 1.0, mix: 1.0, flow: 1.0, ..Default::default() }, &mut st, None, false)
                .unwrap();
            st.pickup
        };
        assert!(run(0.0).is_none());
        assert!(run(1.0).is_some_and(|p| p[2] > 0.2));
    }
}

#[cfg(test)]
mod reference_tests;
