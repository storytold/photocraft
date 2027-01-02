//! Retouching tools as commands: Clone Stamp, Pattern Stamp, Healing Brush, Spot Healing Brush,
//! Patch, Content-Aware Move, Remove, Dodge, Burn, Sponge, Blur, Sharpen, Smudge, History Brush and
//! Art History Brush.
//!
//! Every command takes a Photoshop-style brush (`points`, `size`, `hardness`, `opacity`, `flow`,
//! `spacing`, `layer`), respects the active selection as a mask and the layer's transparency lock, and
//! works at any depth (8/16/32f) and colour model. Like the Brush, each paints the targeted surface:
//! the layer's pixels, its mask (`"target":"mask"`), an alpha channel or the Quick Mask (`"target"`,
//! filled in from the Channels panel when absent). The pixel algorithms live in `photocraft-algo`
//! (`poisson`, `inpaint`, `retouch`) and the dab machinery in `photocraft-paint::retouch`; this module
//! only parses parameters and wires them together.

use crate::preset_store::PresetStoreExt;
use photocraft_algo::inpaint::{self, CompleteParams};
use photocraft_algo::poisson;
use photocraft_algo::retouch::{ToneRange, dodge_burn, local_sharpen, sponge};
use photocraft_color::{BlendMode, PixelFormat, SampleType};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_paint::retouch::{Footprint, Region, Smudge, alpha_index, apply_coverage, apply_dab_stroke_at_press, restore_coverage};
use photocraft_paint::{BrushSettings, Stroke, StrokePoint};
use photocraft_raster::{Surface, from_rgba_into, to_rgba};
use rayon::prelude::*;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, parse_blend};
use crate::{EngineError, Result, Session};

mod art_history;
mod clone_sampling;
mod content_aware_move;
mod patch;
mod pattern_stamp;
pub use pattern_stamp::{
    INDEXED_REFUSAL as PATTERN_STAMP_INDEXED_REFUSAL, live_impressionist as live_pattern_impressionist, press_refusal as pattern_stamp_press_refusal,
};
mod periodic;
mod remove;
pub use content_aware_move::{ContentAwarePreview, preview as content_aware_move_preview};
pub(crate) use patch::admit_refusal as patch_admit_refusal;
pub use patch::check as patch_check;
pub use patch::preview as patch_preview;
pub use patch::{EMPTY_AREA as PATCH_EMPTY_AREA, INDEXED as PATCH_INDEXED, LOCKED as PATCH_LOCKED};
pub(crate) use remove::refuse_indexed as remove_indexed_refusal;

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// A single stroke's accumulated coverage must stay at or under this many pixels (8192², so a
/// stroke corner to corner across a 24–36 MP canvas fits). Larger footprints return an error
/// instead of allocating.
pub(crate) const MAX_STROKE_PIXELS: u64 = 67_108_864;

/// The box the input points of a stroke span, grown as a live stroke is pushed to.
#[derive(Clone, Copy)]
pub(crate) struct PointBounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl PointBounds {
    pub(crate) const EMPTY: Self = Self { min_x: f64::INFINITY, min_y: f64::INFINITY, max_x: f64::NEG_INFINITY, max_y: f64::NEG_INFINITY };

    pub(crate) fn add(&mut self, points: &[StrokePoint]) {
        for q in points {
            self.min_x = self.min_x.min(q.x);
            self.min_y = self.min_y.min(q.y);
            self.max_x = self.max_x.max(q.x);
            self.max_y = self.max_y.max(q.y);
        }
    }

    /// Refuse a footprint that would not fit the coverage budget, from these bounds and the
    /// brush size alone, before the renderer allocates anything for it.
    pub(crate) fn reject_huge(&self, cmd: &str, b: &BrushSettings) -> Result<()> {
        // Dynamics place dabs beyond the input points, so half the tip is not the whole reach:
        // Scattering offsets a centre by up to its amount times the tip size, and a Dual Brush dab
        // reaches its own radius further. Pad by what those can add so this estimate does not fall
        // short of what the renderer will cover. It is only the cheap early-out; the rendered extent
        // is admitted for real in `coverage` below.
        let size = f64::from(b.size.max(1.0));
        let scatter = if b.scattering.enabled { size * f64::from(b.scattering.scatter.jitter.max(0.0)) } else { 0.0 };
        let dual = if b.dual_brush.enabled { f64::from(b.dual_brush.size.max(0.0)) * 0.5 } else { 0.0 };
        let pad = size.mul_add(0.5, 4.0) + scatter + dual;
        if !self.min_x.is_finite() || !self.min_y.is_finite() || !self.max_x.is_finite() || !self.max_y.is_finite() {
            return Err(bad(cmd, "point coordinates must be finite"));
        }
        let w = (self.max_x - self.min_x + pad * 2.0).ceil().max(1.0);
        let h = (self.max_y - self.min_y + pad * 2.0).ceil().max(1.0);
        if !w.is_finite() || !h.is_finite() || w > 1.0e9 || h > 1.0e9 {
            return Err(bad(cmd, format!("stroke too large (at most {MAX_STROKE_PIXELS} px)")));
        }
        let area = (w as u64).saturating_mul(h as u64);
        if area > MAX_STROKE_PIXELS {
            return Err(bad(cmd, format!("stroke too large ({w:.0}×{h:.0} px, at most {MAX_STROKE_PIXELS})")));
        }
        Ok(())
    }
}

/// Refuse a stroke whose footprint would not fit the coverage budget (see [`PointBounds::reject_huge`]).
pub(crate) fn reject_huge_stroke(cmd: &str, stroke: &Stroke) -> Result<()> {
    let mut bounds = PointBounds::EMPTY;
    bounds.add(&stroke.points);
    bounds.reject_huge(cmd, &stroke.brush)
}

/// Refuse a dab stroke whose rendered extent plus `halo` exceeds `max` pixels, before the dense
/// working copy is read. [`reject_huge_stroke`] only sees the input points.
pub(crate) fn reject_huge_extent(cmd: &str, stroke: &Stroke, halo: i32, max: u64) -> Result<()> {
    reject_huge_area(cmd, photocraft_paint::retouch::dab_stroke_area(stroke, halo), max)
}

/// [`reject_huge_extent`] for the dabs `apply_dab_stroke_at_press` lays.
pub(crate) fn reject_huge_extent_at_press(cmd: &str, stroke: &Stroke, halo: i32, max: u64) -> Result<()> {
    reject_huge_area(cmd, photocraft_paint::retouch::dab_stroke_area_at_press(stroke, halo), max)
}

/// Refuse a rendered extent of `area` pixels above `max`.
pub(crate) fn reject_huge_area(cmd: &str, area: u64, max: u64) -> Result<()> {
    if area > max {
        return Err(bad(cmd, format!("stroke too large (at most {max} px)")));
    }
    Ok(())
}

/// The stroke's coverage, with the **rendered** extent admitted before the dense buffer exists.
///
/// `reject_huge_stroke` estimates from the input points; this is the real bound. Rendering is
/// tiled, so it holds only the tiles the dabs touch; the extent is read from those tiles once
/// every dab is placed (tips, dynamics and scattering included) and checked against `max`, and
/// only a stroke that fits is made dense. `max` is a parameter so tests can inject a small budget.
fn coverage_within(cmd: &str, stroke: &Stroke, max: u64) -> Result<(Rect, Vec<f32>)> {
    photocraft_paint::retouch::stroke_coverage_within(stroke, max).ok_or_else(|| bad(cmd, format!("stroke too large (at most {max} px)")))
}

/// [`coverage_within`] at the shared allowance.
fn coverage(cmd: &str, stroke: &Stroke) -> Result<(Rect, Vec<f32>)> {
    coverage_within(cmd, stroke, MAX_STROKE_PIXELS)
}

/// A pixel layer, a layer with a mask, or a targeted alpha channel / Quick Mask (as the Brush).
fn has_pixel_layer(s: &Session) -> std::result::Result<(), String> {
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    if let Some(why) = crate::ink_background_refusal(s) {
        return Err(why.into());
    }
    let d = s.active().ok_or("no document open")?;
    let l = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    if matches!(l.content, LayerContent::Raster(_)) || l.mask.is_some() {
        Ok(())
    } else {
        Err(format!("active layer is {} {} layer, not a pixel layer", l.content.article(), l.content.kind_name()))
    }
}

/// The stroke paints layer pixels (not a mask or channel), so other layers can be sampled.
fn targets_pixels(p: &Value) -> bool {
    crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
}

fn num(p: &Value, k: &str, d: f32) -> f32 {
    p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32)
}
fn flag(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}
fn string<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or(d)
}
fn point(p: &Value, k: &str) -> Option<(f64, f64)> {
    let a = p.get(k)?.as_array()?;
    Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
}

/// The jitter seed of a retouching stroke: `p`'s `seed` when given, otherwise derived from its
/// **first valid** point — the same point [`parse_brush_timed`] keeps, skipping rows that lack
/// numeric coordinates — so the live preview (which starts with the press point only) and the
/// commit that receives every point scatter identically (#23964; as `retouch_ui::stroke_seed`
/// does for the Pattern Stamp and Background Eraser).
pub(crate) fn stroke_seed(p: &Value) -> u64 {
    match p.get("seed").and_then(Value::as_u64) {
        Some(v) => v,
        None => {
            let first = p
                .get("points")
                .and_then(Value::as_array)
                .and_then(|a| {
                    a.iter().find_map(|row| {
                        let row = row.as_array()?;
                        let x = row.first()?.as_f64()?;
                        let y = row.get(1)?.as_f64()?;
                        Some(json!([x, y]).to_string())
                    })
                })
                .unwrap_or_default();
            photocraft_paint::rng::seed_from_bytes(first.as_bytes())
        }
    }
}

/// The brush a retouching stroke paints with: the tool's brush (`base`, its tip, hardness and
/// shape dynamics) with the shared params of `p` applied. UI previews of a stroke (the Spot Healing
/// Brush's trail) render their coverage with it, so they match what the command changes.
///
/// The seed is [`stroke_seed`] (`p`'s `seed` or derived from its first point): the base brush's
/// stored seed would make every stroke scatter and jitter identically, so a second pass over the
/// same area selected the very same pixels and added nothing (#23964). Deriving from the first
/// point keeps previews and commits on the same seed for the same stroke.
pub fn stroke_brush(base: &BrushSettings, p: &Value) -> BrushSettings {
    let pct = |k: &str, d: f32, lo: f32, hi: f32| num(p, k, d).clamp(lo, hi) / 100.0;
    BrushSettings {
        seed: stroke_seed(p),
        size: num(p, "size", base.size).max(1.0),
        hardness: pct("hardness", base.hardness * 100.0, 0.0, 100.0),
        opacity: pct("opacity", 100.0, 1.0, 100.0),
        flow: pct("flow", 100.0, 1.0, 100.0),
        // Brush Settings › Brush Tip Shape › Spacing, as the Brush uses it (#2140).
        spacing: pct("spacing", base.spacing * 100.0, 1.0, 1000.0),
        // The options bar's Smoothing; the UI sends `false` for a ⇧-click line, which isn't smoothed
        // (#11887) and whose joints aren't rounded either (#2138).
        smoothing: match p.get("smoothing") {
            Some(Value::Bool(false)) => photocraft_paint::Smoothing { enabled: false, ..base.smoothing.clone() },
            Some(_) => photocraft_paint::Smoothing { enabled: true, amount: pct("smoothing", 0.0, 0.0, 100.0), ..base.smoothing.clone() },
            None => base.smoothing.clone(),
        },
        erase: false,
        ..base.clone()
    }
}

fn queued_remove_pressure_size(base: bool, entry: &Value) -> bool {
    flag(entry, "pressureSize", base)
}

/// Brush for the tint of a queued Remove stroke, including the pressure-sizing choice
/// of that stroke. Older entries without the choice still use the session brush.
pub fn queued_remove_brush(base: &BrushSettings, entry: &Value) -> BrushSettings {
    let mut brush = stroke_brush(base, entry);
    brush.pressure_size = queued_remove_pressure_size(brush.pressure_size, entry);
    brush
}

/// [`queued_remove_brush`] for every waiting Remove stroke, in the order they were drawn: an erodible tip wears along
/// them, so each brush has the tip as the strokes before it left it, as `paint.remove` paints them.
pub fn queued_remove_brushes(base: &BrushSettings, entries: &[Value]) -> Vec<BrushSettings> {
    let mut brushes: Vec<BrushSettings> = entries.iter().map(|entry| queued_remove_brush(base, entry)).collect();
    let Some(mut tip) = base.tip.erodible().copied() else { return brushes };
    for (brush, entry) in brushes.iter_mut().zip(entries) {
        brush.tip = photocraft_paint::TipShape::Erodible(tip).into();
        let rows = entry.get("points").unwrap_or(entry).as_array().map(Vec::as_slice).unwrap_or_default();
        let points = rows
            .iter()
            .filter_map(Value::as_array)
            .filter_map(|a| Some(StrokePoint::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2).and_then(Value::as_f64).unwrap_or(1.0) as f32)))
            .collect();
        match photocraft_paint::worn_tip(&Stroke { brush: brush.clone(), points }, 1.0) {
            Some(next) => tip = next,
            None => break,
        }
    }
    brushes
}

/// The stroke a retouching `cmd` painted with `p`, parsed as the command parses it. `paint.remove` is not
/// among them: it runs as a job and keeps the strokes it planned.
pub(crate) fn painted_strokes(s: &Session, p: &Value, cmd: &str) -> Result<Vec<Stroke>> {
    Ok(vec![parse_brush_timed(s, p, cmd, dab::timed_points(cmd, &s.tools.brush))?.0])
}

/// Parse the shared brush params into a stroke on a layer (`None` when an alpha channel or the
/// Quick Mask is targeted).
fn parse_brush(s: &Session, p: &Value, cmd: &str) -> Result<(Stroke, Option<LayerId>)> {
    parse_brush_timed(s, p, cmd, false)
}

/// [`parse_brush`], and with `timed` each point's time as well: the `timeMs` element of the
/// `[x, y, pressure, tiltX, tiltY, rotation, timeMs]` shape `paint.stroke` documents. Only a Dodge
/// or Burn stroke with Airbrush build-up on takes it (#12682, #12665), and the Eraser's Erase to
/// History with Airbrush build-up on RGB/8 layer pixels (#18659, see
/// [`history_eraser_takes_time`]) - every other retouching stroke is laid by distance along its
/// path, without a timestamp, as it has always been.
fn parse_brush_timed(s: &Session, p: &Value, cmd: &str, timed: bool) -> Result<(Stroke, Option<LayerId>)> {
    let points = p.get("points").and_then(Value::as_array).ok_or_else(|| bad(cmd, "missing `points`"))?;
    // A History Brush stroke carries the brush it was pressed with (`"brush"`, deep-merged onto the
    // session brush as `paint.stroke`'s is): a tool key mid-stroke changes the session brush, and
    // the commit, its fallback and a replayed action must all paint what the press began.
    let base = match p.get("brush").filter(|v| v.is_object()) {
        Some(patch) if cmd == "paint.historyBrush" => {
            let mut b = crate::brush_cmds::merge_brush(&s.tools.brush, patch, cmd)?;
            s.load_brush_tips(&mut b).map_err(|e| bad(cmd, e))?;
            b
        }
        _ => (*s.tools.brush).clone(),
    };
    let mut brush = stroke_brush(&base, p);
    if !crate::brush_cmds::has_smoothing(cmd) {
        brush.smoothing.enabled = false;
    }
    // Before the Block's square replaces the tip: it can be smaller than any brush (#28498).
    crate::brush_defs::validate_brush(&brush, cmd)?;
    // The Eraser's Erase to History in Pencil or Block mode paints back through that hard tip.
    if flag(p, "eraseToHistory", false) && (flag(p, "pencil", false) || flag(p, "block", false)) {
        brush = crate::brush_cmds::pencil_shape(brush, p)?;
        // The block isn't smoothed, as in `paint.pencil`: it follows the pointer to the release (#28496).
        if flag(p, "block", false) {
            brush.smoothing.enabled = false;
        }
    }
    let timed = timed || (brush.build_up && history_eraser_takes_time(s, p, cmd));
    let pts: Vec<StrokePoint> = points
        .iter()
        .filter_map(|v| {
            let a = v.as_array()?;
            let mut sp = StrokePoint::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2).and_then(Value::as_f64).unwrap_or(1.0) as f32);
            if timed {
                sp.time = a.get(6).and_then(Value::as_f64).unwrap_or(0.0);
            }
            // The pressure-presence marker `dab_points` writes, as `paint.stroke` reads it: a mouse
            // hold's repeats keep the Brush Pose pressure here as in the live stroke.
            if let Some(present) = a.get(8).and_then(Value::as_f64) {
                sp.pressure_present = present == 1.0;
            }
            Some(sp)
        })
        .collect();
    if pts.is_empty() {
        return Err(bad(cmd, "`points` is empty"));
    }
    crate::brush_cmds::check_coords(&pts, cmd)?;
    if crate::channel_cmds::is_channel_target(p) {
        return Ok((Stroke { brush, points: pts }, None));
    }
    let id = crate::commands::layer_param(s, p)?;
    Ok((Stroke { brush, points: pts }, Some(id)))
}

/// #18659 was measured for Erase to History in Brush mode on RGB/8 layer pixels.
pub fn history_eraser_takes_time(s: &Session, p: &Value, cmd: &str) -> bool {
    cmd == "paint.historyBrush"
        && flag(p, "eraseToHistory", false)
        && !flag(p, "pencil", false)
        && !flag(p, "block", false)
        && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
        && s.active().is_some_and(|st| st.doc.mode == photocraft_color::ColorMode::Rgb && st.doc.depth == SampleType::U8)
}

/// Run `f` on the targeted surface (layer pixels, layer mask, alpha channel or Quick Mask: the
/// Brush's paint target) inside one undoable step. `f` gets the pre-stroke document (a cheap
/// copy-on-write snapshot), the surface, the selection and the transparency lock.
fn run_stroke(
    s: &mut Session,
    label: &str,
    id: Option<LayerId>,
    p: &Value,
    f: impl FnOnce(&Document, &mut Surface, Option<&Surface>, bool) -> Result<Rect>,
) -> Result<Rect> {
    run_stroke_then(s, label, id, p, f, |_, _, _| {})
}

/// [`run_stroke`], then `after` on the document the stroke left, with the damaged area, in the same
/// undoable step.
fn run_stroke_then(
    s: &mut Session,
    label: &str,
    id: Option<LayerId>,
    p: &Value,
    f: impl FnOnce(&Document, &mut Surface, Option<&Surface>, bool) -> Result<Rect>,
    after: impl FnOnce(&Document, &mut Document, Rect),
) -> Result<Rect> {
    let dmg = s.edit(label, |doc, _| {
        let pre = doc.clone();
        let dmg = stroke_on(doc, &pre, id, p, f)?;
        after(&pre, doc, dmg);
        Ok(dmg)
    })?;
    s.hint_damage(dmg);
    Ok(dmg)
}

/// `f` on the targeted surface of `doc`; `pre` is the document before the stroke.
fn stroke_on(
    doc: &mut Document,
    pre: &Document,
    id: Option<LayerId>,
    p: &Value,
    f: impl FnOnce(&Document, &mut Surface, Option<&Surface>, bool) -> Result<Rect>,
) -> Result<Rect> {
    let (surf, lock) = crate::channel_cmds::target_surface(doc, id, p)?;
    // No prune: retouching only rewrites pixels inside the stroke, and scanning every tile of a
    // large layer would dominate the cost of a dab.
    f(pre, surf, pre.selection.as_ref(), lock)
}

/// [`run_stroke`] as a background job ([`crate::jobs`]), for the strokes that take long to compute.
/// `finish` makes the command's result of the damaged area once the stroke is in the document.
fn run_stroke_job(
    s: &mut Session,
    label: &str,
    id: Option<LayerId>,
    p: &Value,
    f: impl FnOnce(&Document, &mut Surface, Option<&Surface>, bool) -> Result<Rect> + Send + 'static,
    finish: impl FnOnce(&mut Session, Rect) -> Value + Send + 'static,
) -> Result<Value> {
    // A target that can't be painted is refused at once, not when the job ends.
    let st = s.active().ok_or(EngineError::NoDocument)?;
    crate::channel_cmds::target_surface(&mut (*st.doc).clone(), id, p)?;
    let p = p.clone();
    crate::jobs::edit_job_then(
        s,
        label,
        move |doc, _, _| {
            let pre = doc.clone();
            stroke_on(doc, &pre, id, &p, f)
        },
        move |s, dmg| {
            s.hint_damage(dmg);
            Ok(finish(s, dmg))
        },
    )
}

fn damage_json(r: Rect) -> Value {
    json!([r.x0, r.y0, r.width(), r.height()])
}

// ---------------------------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------------------------

/// The brush every retouching command shares, plus the tool's own params.
macro_rules! brush_params {
    ($extra:literal) => {
        concat!("{", r#""points":[[x,y,pressure?,tiltX?,tiltY?,rotation?,timeMs?,wheel?,pressurePresent?],…],"size":1..5000 px=tool size,"hardness":0..100=tool hardness,"opacity":1..100=100,"flow":1..100=100,"spacing":1..1000 (% of size)=Brush Settings spacing,"smoothing":0..100|false=options bar Smoothing (false: off),"layer":id?=active,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target"#, $extra, "}")
    };
}

mod clone;
mod dab;
mod heal;
mod sampling;

pub(crate) use crate::content_sampling::{SampleLayers, composite_region};
pub use clone::{
    LiveRetouch, clone_destination_preview, clone_preview, clone_preview_periodic, healing_preview, healing_preview_periodic, healing_preview_with_options,
};
use clone::{blend_param, clamp_samples, clone_stamp};
pub(crate) use dab::DabEffect;
#[cfg(test)]
use dab::DabTool;
pub use dab::LiveDab;
use dab::dab_cmd;
pub use heal::history_mode as history_brush_mode;
#[cfg(test)]
use heal::proximity_source_patch;
pub(crate) use heal::spot_healing_admit;
pub use heal::spot_healing_mode_supported;
pub use heal::{
    HISTORY_BRUSH_CANVAS_SIZE, HISTORY_BRUSH_GROUP, HISTORY_BRUSH_LACKS_LAYER, HISTORY_BRUSH_LOCKED, HISTORY_BRUSH_MISSING_CHANNEL,
    HISTORY_BRUSH_MISSING_LAYER, HISTORY_BRUSH_NO_SOURCE, history_brush_greyed_modes, history_brush_refusal,
};
use heal::{heal_region, healing_brush, history_brush, history_source, spot_healing};
use sampling::sample;

/// The session's offer of a finished live retouching stroke.
pub trait LiveRetouchExt {
    /// [`LiveStrokeExt::offer_live_stroke`](crate::brush_cmds::LiveStrokeExt::offer_live_stroke)
    /// for a live Clone Stamp or History Brush stroke, taken by the `paint.cloneStamp` /
    /// `paint.historyBrush` it was drawn for. Refused for the Healing Brush (it blends on release)
    /// and when the brush, layer or clone source changed during the stroke.
    fn offer_live_retouch(&mut self, live: LiveRetouch) -> Result<()>;

    /// [`LiveStrokeExt::offer_live_stroke`](crate::brush_cmds::LiveStrokeExt::offer_live_stroke)
    /// for a live Dodge, Burn, Sponge, Blur, Sharpen or Smudge stroke, taken by the command it was
    /// drawn for: the stroke's finishing dabs are run first. Refused when the brush, tool options
    /// or layer changed during the stroke.
    fn offer_live_dab(&mut self, live: LiveDab) -> Result<()>;
}

impl LiveRetouchExt for Session {
    fn offer_live_retouch(&mut self, live: LiveRetouch) -> Result<()> {
        let commit = live.into_commit(self)?;
        self.live_commit = Some(commit);
        Ok(())
    }

    fn offer_live_dab(&mut self, live: LiveDab) -> Result<()> {
        // A refused offer withdraws the previous one too.
        self.live_commit = None;
        let commit = live.into_commit(self)?;
        self.live_commit = Some(commit);
        Ok(())
    }
}

/// Retouching command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "paint.cloneStamp",
            label: "Clone Stamp",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","source":[sx,sy] (sampled under the first point) | "offset":[dx,dy],"aligned":bool=true,"sampleLayer":"current|currentAndBelow|all"="current","sourceLayer":id? (Current Layer: this layer, else the picked slot's layer/document, else the paint target; explicit source/offset use this document),"mode":"normal|multiply|…|behind (paints beneath existing pixels)"="normal","wrap":bool=false (repeat source and stroke at document edges for Pattern Preview) → {"damage","offset","aligned","nextSource"}"#
            ),
            enabled: has_pixel_layer,
            run: clone_stamp,
            journal: true,
        },
        CommandSpec {
            id: "paint.patternStamp",
            label: "Pattern Stamp",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","pattern":id|name?=Patterns panel current,"scale":1..1000 %=100,"angle":deg=0,"aligned":bool=true,"impressionist":bool=false,"mode":"normal|multiply|…|behind (paints beneath existing pixels)"="normal","phase":[px,py]? → {"damage","phase","aligned","pattern"}"#
            ),
            enabled: pattern_stamp::enabled,
            run: pattern_stamp::run,
            journal: true,
        },
        CommandSpec {
            id: "paint.healingBrush",
            label: "Healing Brush",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","source":[sx,sy] | "offset":[dx,dy],"sourceMode":"sampled|pattern"="sampled" (pattern: the texture comes from "pattern", not from a sampled point; source/offset are then unused),"pattern":id|name? (with sourceMode "pattern": the document's, else the library's; an unknown one is an error),"aligned":bool=false,"sampleLayer":"current|currentAndBelow|all"="current","ignoreAdjustments":bool=false (skip adjustment layers when sampling the composite),"mode":"normal|…"="normal","wrap":bool=false (View › Pattern Preview: the stroke goes on across the canvas edges) → {"damage","offset","aligned","nextSource"}"#
            ),
            enabled: has_pixel_layer,
            run: healing_brush,
            journal: true,
        },
        CommandSpec {
            id: "paint.spotHealing",
            label: "Spot Healing Brush",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","type":"contentAware|createTexture|proximityMatch"="contentAware","mode":"normal|replace|multiply|screen|darken|lighten|color|luminosity"="normal","sampleAllLayers":bool=false"#
            ),
            enabled: has_pixel_layer,
            run: spot_healing,
            journal: true,
        },
        CommandSpec {
            id: "paint.patch",
            label: "Patch",
            menu: &[],
            shortcut: None,
            params: r#"{"offset":[dx,dy] (how far the selection was dragged; not needed with "pattern"),"pattern":id? (Use Pattern: heal the selection in place with this tiled pattern as the texture, as a Source patch; refused with "contentAware":true),"mode":"source|destination"="source","transparent":bool=false (Normal Patch option; does not change pixels yet),"diffusion":1..7=5 (Normal Patch; accepted as a whole number, preserving the current pixels at every level),"contentAware":bool=false (fill the whole selection from its surroundings in a background job),"structure":1..7=4 (content-aware: accepted but has no effect on the fill),"color":0..10=0 (content-aware: how far the copy's level adapts to the selection's surroundings),"sampleAllLayers":bool=false (content-aware),"layer":id?=active,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target} → {"damage","offset","pattern"?}"#,
            enabled: patch::enabled,
            run: patch::patch,
            journal: true,
        },
        CommandSpec {
            id: "paint.contentAwareMove",
            label: "Content-Aware Move",
            menu: &[],
            shortcut: None,
            params: r#"{"offset":[dx,dy] (how far the selection was dragged),"mode":"move|extend"="move","structure":1..7=4 (3..7 copy the content exactly but for a band about a patch wide along its edge; 2 widens the band, 1 re-synthesises the content too),"color":0..10=0 (0 keeps the content's level; higher values bring it towards its new place, by up to about 0.04 × color),"sampleAllLayers":bool=false,"scaleX":%=100,"scaleY":%=100 (Transform On Drop: 1..10000, negative flips),"rotate":deg=0 (Transform On Drop, clockwise; scale and rotation are about the selection's centre, before the offset; a plain or transformed patch may reach past the canvas edge: the part outside is dropped and the selection is cut at the edge; refused only when no selected pixel lands on the canvas),"layer":id?=active,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i}=Channels panel target} → {"damage","offset","mode","transformed"?} (a background job; the selection moves, and is transformed, with the content)"#,
            enabled: content_aware_move::enabled,
            run: content_aware_move::content_aware_move,
            journal: true,
        },
        CommandSpec {
            id: "paint.remove",
            label: "Remove",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","strokes":[[[x,y,pressure?],…]|{"points":[…],"size"?,"hardness"?,"spacing"?,"pressureSize"?:bool,"subtract"?},…]? (several strokes removed together, as one job and one undo step, each with its own size, hardness, spacing and pressure-size choice when given; "subtract":bool=false on an entry takes its footprint back out of the hole, as the options bar's Subtract from brushed area and an Alt-drag send it (#12543); else "points"),"closeLoops":bool=true (a stroke around an object removes what it encloses),"sampleAllLayers":bool=false,"newLayer":bool=false (the fill goes to a new layer above the target, which stays as it was, and comes from the visible picture where the target is see-through; always on for a Smart Object layer) → {"damage","layer"? (a new edits layer; with "smartObject":true when it holds edits taken from a Smart Object layer, which kept its own pixels)} (a background job)"#
            ),
            enabled: remove::enabled,
            run: remove::remove,
            journal: true,
        },
        CommandSpec {
            id: "paint.dodge",
            label: "Dodge",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","range":"shadows|midtones|highlights"="midtones","exposure":1..100=50,"protectTones":bool=true (no effect in 32-bit RGB documents),"altSwap":bool=false (a stroke the Burn tool swapped to with Alt held; with the bar's Airbrush on, points may carry a time as `paint.stroke` does: `[x,y,pressure,tiltX,tiltY,rotation,timeMs]`)"#
            ),
            enabled: has_pixel_layer,
            run: |s, p| dab_cmd(s, p, "paint.dodge"),
            journal: true,
        },
        CommandSpec {
            id: "paint.burn",
            label: "Burn",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","range":"shadows|midtones|highlights"="midtones","exposure":1..100=50,"protectTones":bool=true,"altSwap":bool=false (a stroke the Dodge tool swapped to with Alt held; with the bar's Airbrush on, points may carry a time as `paint.stroke` does: `[x,y,pressure,tiltX,tiltY,rotation,timeMs]`)"#
            ),
            enabled: has_pixel_layer,
            run: |s, p| dab_cmd(s, p, "paint.burn"),
            journal: true,
        },
        CommandSpec {
            id: "paint.sponge",
            label: "Sponge",
            menu: &[],
            shortcut: None,
            params: brush_params!(r#","mode":"desaturate|saturate"="desaturate","vibrance":bool=true (flow = sponge strength)"#),
            enabled: has_pixel_layer,
            run: |s, p| dab_cmd(s, p, "paint.sponge"),
            journal: true,
        },
        CommandSpec {
            id: "paint.blur",
            label: "Blur",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","mode":"normal|darken|lighten|hue|saturation|color|luminosity"="normal","strength":1..100=50,"sampleAllLayers":bool=false"#
            ),
            enabled: has_pixel_layer,
            run: |s, p| dab_cmd(s, p, "paint.blur"),
            journal: true,
        },
        CommandSpec {
            id: "paint.sharpen",
            label: "Sharpen",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","strength":1..100=50,"protectDetail":bool=true,"sampleAllLayers":bool=false,"mode":"normal|darken|lighten|hue|saturation|color|luminosity"="normal" (how the sharpened value combines with the pixel)"#
            ),
            enabled: has_pixel_layer,
            run: |s, p| dab_cmd(s, p, "paint.sharpen"),
            journal: true,
        },
        CommandSpec {
            id: "paint.smudge",
            label: "Smudge",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","strength":1..100=50,"fingerPainting":bool=false (starts with the foreground colour),"sampleAllLayers":bool=false,"mode":"normal|darken|lighten|hue|saturation|color|luminosity"="normal" (how the smudged colour replaces the pixel; 8-bit RGB, else Normal)"#
            ),
            enabled: has_pixel_layer,
            run: |s, p| dab_cmd(s, p, "paint.smudge"),
            journal: true,
        },
        CommandSpec {
            id: "paint.historyBrush",
            label: "History Brush",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","mode":"normal|dissolve|…|behind (paints the source beneath the layer's pixels, only where it is transparent)"="normal","state":row (a History panel row, as history.setSource: 0 = oldest state, then the current one, then the greyed redo states),"snapshot":id (a history.newSnapshot id; default: the History panel's source, else the oldest held state; a source of another canvas size is an error),"eraseToHistory":bool=false (a layer missing from a source state that holds a single layer paints that layer's own pixels, or a shape's solid colour, else white, outside its shape too, as the Eraser's Erase to History does, instead of an error),"pencil":bool=false and "block":bool=false with "zoom" and "displayScale" (with eraseToHistory: the hard aliased tip or the square, as paint.pencil's),"brush":{…}? (BrushSettings fields, deep-merged onto the session brush as paint.stroke's: the brush the stroke was pressed with, so a tool picked mid-stroke changes nothing; with eraseToHistory and brush-mode buildUp, points may be [x,y,pressure,0,0,0,timeMs] to build up at stationary RGB/8 layer pixels)"#
            ),
            enabled: heal::history_brush_enabled,
            run: history_brush,
            journal: true,
        },
        CommandSpec {
            id: "paint.artHistoryBrush",
            label: "Art History Brush",
            menu: &[],
            shortcut: None,
            params: brush_params!(
                r#","state":row (a History panel row, as history.setSource),"snapshot":id (a history.newSnapshot id; default: the History panel's source, as paint.historyBrush; a source of another canvas size or colour mode is an error),"style":"tightShort|tightMedium|tightLong|looseMedium|looseLong|dab|tightCurl|looseCurl"="tightShort","area":0..500=50,"tolerance":0..100=0,"opacity":0..100=100 (overrides the common 1..100: how strongly the history state is painted; 0 changes nothing; no flow, mode is Normal),"seed":0..4294967295=0 (the random series the strokes are drawn from: the same seed paints the same strokes, for one `state` row; the tool sends a new one with every press),"pressureOpacity":bool=false (hard RGB/8 pixel strokes: multiply opacity by point pressure, or by 1 for mouse input),"pressureSize":bool=false (RGB/8 pixel strokes: multiply each dab's diameter, and the length of each generated stroke, by its point's pressure),"pasteboardState":bool=true (false: a stroke that changes no pixel adds no History state; for a pointer that stayed beside the canvas)"#
            ),
            enabled: art_history::enabled,
            run: art_history::run,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod spot_healing_mode_tests;

#[cfg(test)]
mod heal_ignore_adjustments_tests;

#[cfg(test)]
mod live_dab_tilt_tests;

#[cfg(test)]
mod clone_source_layer_tests;

#[cfg(test)]
mod untagged_working_space_tests;

#[cfg(test)]
mod pattern_stamp_impressionist_tests;

#[cfg(test)]
mod patch_history_names_tests;

#[cfg(test)]
mod patch_diffusion_tests;

#[cfg(test)]
mod content_aware_move_history_names_tests;

#[cfg(test)]
mod remove_history_name_tests;

#[cfg(test)]
mod dodge_airbrush_tests;

#[cfg(test)]
mod burn_airbrush_tests;

#[cfg(test)]
mod burn_build_up_tests;

#[cfg(test)]
mod dodge_build_up_tests;

#[cfg(test)]
#[path = "../eraser_block_history_smoothing_tests.rs"]
mod eraser_block_history_smoothing_tests;
