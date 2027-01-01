//! Incremental Mixer Brush transaction. Source pixels are composed before each dab;
//! only the selected target changes. Dropping the transaction cancels it.
use super::{
    EngineError, LiveCommit, MIN_MIXER_FRACTION, MixerSettings, Rect, Result, Session, Stroke, StrokePoint, Surface, Value, bad, check_coords, color,
    damage_json, doc_cmyk_space, flag, has_paintable, json, layer_id, num, parse_points, pct, resolve_brush,
};
use photocraft_color::{PixelFormat, SampleType};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_paint::dynamics::{DabGenerator, resolve_no_pen};
use photocraft_paint::mixer::{MixerState, apply_mixer_dab_region};
use photocraft_paint::retouch::{Region, mix_back};
use photocraft_paint::{BrushContext, Dab};
use std::collections::BTreeSet;
use std::sync::Arc;

#[cfg(test)]
#[path = "../../mixer_alt_click_empty_tests.rs"]
mod mixer_alt_click_empty_tests;

const CMD: &str = "paint.mixerBrush";
const MAX_TILES: usize = 256;
/// The most dabs the live preview renders. Lower in this crate's unit tests, where 250,000 dabs take seconds.
const MAX_PREVIEW_DABS: usize = if cfg!(test) { 20_000 } else { 250_000 };
/// The largest tip the live preview renders; larger valid tips render on release.
const PREVIEW_SIZE: f32 = 1024.0;
const TILE: i32 = 256;

/// The most pixels one previewed or sampled dab may cover, before a leaning pen stretches it.
const MAX_FOOTPRINT: u64 = 4_194_304;

/// Whether `dab` is over [`MAX_FOOTPRINT`]. It is measured upright: the box of a turned or soft tip
/// grows by more than its stretch, and a tip that paints upright must still paint when the pen leans.
fn over_footprint(ctx: &BrushContext, dab: &Dab) -> bool {
    let rect = ctx.dab_rect(&Dab { height: 1.0, proj_scale: dab.proj_scale.min(1.0), ..*dab }, false);
    u64::from(rect.width()).saturating_mul(u64::from(rect.height())) > MAX_FOOTPRINT
}

/// The working tiles a non-empty `rect` touches.
fn tiles_of(rect: Rect) -> impl Iterator<Item = (i32, i32)> {
    (rect.y0.div_euclid(TILE)..=(rect.y1 - 1).div_euclid(TILE))
        .flat_map(move |ty| (rect.x0.div_euclid(TILE)..=(rect.x1 - 1).div_euclid(TILE)).map(move |tx| (tx, ty)))
}

fn interpolate_preview_point(start: &StrokePoint, point: &StrokePoint, f: f64) -> StrokePoint {
    let ff = f as f32;
    StrokePoint {
        x: start.x + (point.x - start.x) * f,
        y: start.y + (point.y - start.y) * f,
        pressure: start.pressure + (point.pressure - start.pressure) * ff,
        pressure_present: start.pressure_present || point.pressure_present,
        tilt_x: start.tilt_x + (point.tilt_x - start.tilt_x) * ff,
        tilt_y: start.tilt_y + (point.tilt_y - start.tilt_y) * ff,
        rotation: start.rotation + (point.rotation - start.rotation) * ff,
        // Resolve the original endpoint before subdivision can create a nonzero angle residue.
        rotation_present: Some(point.rotation_present.unwrap_or(point.rotation != 0.0)),
        wheel: start.wheel + (point.wheel - start.wheel) * ff,
        time: start.time + (point.time - start.time) * f,
    }
}

/// Let the Mixer Brush report its adjustment-content refusal even if the layer has no mask.
/// The selected surface and its locks are still checked when the stroke starts.
pub(super) fn accepts_stroke_context(s: &Session) -> std::result::Result<(), String> {
    if crate::active_layer_of(s).is_ok_and(|layer| matches!(layer.content, LayerContent::Adjustment(_))) { Ok(()) } else { has_paintable(s) }
}

/// Accept bounded finite channels, including HDR values, without admitting unsafe arithmetic inputs.
fn valid_color(color: &[f32; 4]) -> bool {
    color.iter().all(|v| v.is_finite() && v.abs() <= 1_000_000.0)
}

/// Validate finite paint-load values and the exact 64 by 64 shape of a spatial reservoir.
fn valid_state(state: &MixerState) -> bool {
    state.amount.is_finite()
        && state.reservoir.as_ref().is_none_or(valid_color)
        && state.pickup.as_ref().is_none_or(valid_color)
        && state.color.as_ref().is_none_or(valid_color)
        && state.sampled_over.as_ref().is_none_or(valid_color)
        && state.spatial.as_ref().is_none_or(|colors| colors.len() == 4096 && colors.iter().all(valid_color))
}

#[derive(Clone)]
struct Core {
    doc: Arc<Document>,
    generator: DabGenerator,
    ctx: BrushContext,
    pre: Surface,
    work: Surface,
    tiles: BTreeSet<(i32, i32)>,
    preview_limits: bool,
    state: MixerState,
    settings: MixerSettings,
    layer: Option<LayerId>,
    params: Value,
    selection: Option<Surface>,
    lock: bool,
    color_restrict: Option<crate::color_channels::Restriction>,
    count: usize,
    last: Option<StrokePoint>,
    bounds: Rect,
}

impl Core {
    /// Apply a batch against evolving working pixels and return its damage bounds.
    /// Dab, footprint and tile budgets apply only to live previews; the release replays without them.
    fn apply(&mut self, dabs: &[Dab]) -> Result<Rect> {
        if self.preview_limits && self.count.saturating_add(dabs.len()) > MAX_PREVIEW_DABS {
            return Err(bad(CMD, format!("stroke exceeds {MAX_PREVIEW_DABS} dabs; start another stroke")));
        }
        let mut damage = Rect::EMPTY;
        for dab in dabs {
            let index = self.count;
            self.count += 1;
            let r = self.ctx.dab_rect(dab, false);
            if r.is_empty() {
                continue;
            }
            if self.preview_limits && over_footprint(&self.ctx, dab) {
                return Err(bad(CMD, "Mixer Brush footprint exceeds 4194304 pixels"));
            }
            // Float working tiles avoid repeated integer-depth quantization. Initialize only
            // touched tiles, keeping unchanged source tiles shared by the document snapshots.
            for (tx, ty) in tiles_of(r) {
                if !self.tiles.contains(&(tx, ty)) {
                    if self.preview_limits && self.tiles.len() >= MAX_TILES {
                        return Err(bad(CMD, "Mixer Brush stroke working set exceeds 256 tiles"));
                    }
                    let tile = Rect::new(tx * TILE, ty * TILE, (tx + 1) * TILE, (ty + 1) * TILE);
                    self.work.write_region(tile, &self.pre.read_region(tile));
                    self.tiles.insert((tx, ty));
                }
            }
            // Render the visible document including the active layer exactly once, before
            // deposition. Masks, transforms, blend modes and adjustments use the compositor.
            let sample = (self.settings.sample_all_layers && self.settings.samples_canvas(dab)).then(|| {
                let buf = photocraft_compose::render(&self.doc, r);
                let fmt = self.pre.format();
                let mut sample = Region::new(r, fmt.channels());
                for (src, dst) in buf.px.iter().zip(sample.data.chunks_exact_mut(sample.ch)) {
                    photocraft_raster::from_rgba_into(&fmt, *src, dst);
                }
                sample
            });
            let fp = self.ctx.footprint(dab, index);
            let mut region = Region::read(&self.work, r);
            apply_mixer_dab_region(&mut region, &fp, self.pre.format(), sample.as_ref(), &self.settings, &mut self.state, self.lock);
            region.write(&mut self.work);
            let original = Region::read(&self.pre, r);
            let (target, _) = crate::channel_cmds::target_surface(Arc::make_mut(&mut self.doc), self.layer, &self.params)?;
            mix_back(target, &original, &region, r, 1.0, self.selection.as_ref(), self.lock);
            if let Some(restrict) = self.color_restrict {
                crate::color_channels::restrict_region(&self.pre, target, restrict.colors, r)?;
            }
            damage = damage.union(&r);
        }
        self.bounds = self.bounds.union(&damage);
        Ok(damage)
    }
}

/// A real, cancellable paint result, displayed by the existing damage-aware canvas.
pub struct LiveMixer {
    pub doc: Arc<Document>,
    pub seed: u64,
    core: Core,
    state: MixerState,
    tail: Rect,
    cmyk: Option<Arc<photocraft_color::convert::CmykSpace>>,
    original: Arc<Document>,
    points: Vec<StrokePoint>,
    point_bounds: crate::retouch_cmds::PointBounds,
    original_state: MixerState,
}

impl LiveMixer {
    /// Capture the current document and paint load, then render the initial samples with live-preview limits.
    pub fn begin(s: &Session, p: &Value) -> Result<Self> {
        Self::begin_with_limits(s, p, true)
    }

    /// Share initialization between live previews and command replay while keeping their tile budgets distinct.
    fn begin_with_limits(s: &Session, p: &Value, preview_limits: bool) -> Result<Self> {
        let (mut live, points) = Self::prepare(s, p, preview_limits)?;
        live.push(&points)?;
        Ok(live)
    }

    /// Whether a stroke the live preview refuses only for its tip size, or for how far a leaning pen
    /// stretches the tip at the press, still paints on release.
    /// `Err` when the stroke can't be painted at all (locked layer, bad params...).
    pub fn defers_to_release(s: &Session, p: &Value) -> Result<bool> {
        let (mut live, points) = Self::prepare(s, p, false)?;
        if live.core.ctx.brush.size > PREVIEW_SIZE {
            return Ok(true);
        }
        let Some(&(mut point)) = points.first() else { return Ok(false) };
        if !point.pressure_present {
            point = resolve_no_pen(&live.core.ctx.brush, point);
        }
        let (mut dabs, mut dual) = (Vec::new(), Vec::new());
        live.core.generator.push(&[point], &mut dabs, &mut dual);
        live.core.generator.finish(&mut dabs, &mut dual);
        let rects = dabs.iter().map(|dab| live.core.ctx.dab_rect(dab, false)).filter(|r| !r.is_empty());
        let tiles: BTreeSet<_> = rects.flat_map(tiles_of).collect();
        Ok(dabs.iter().any(|dab| dab.height_factor() > 1.0 || dab.proj_scale > 1.0) && tiles.len() > MAX_TILES)
    }

    /// Validate the params and capture the document and paint load, without rendering a dab.
    fn prepare(s: &Session, p: &Value, preview_limits: bool) -> Result<(Self, Vec<StrokePoint>)> {
        mode_refusal(s)?;
        let captured = crate::channel_cmds::inject_target(s, CMD, p.clone());
        let p = &captured;
        accepts_stroke_context(s).map_err(EngineError::Other)?;
        if preview_limits && p.get("points").and_then(Value::as_array).is_some_and(|v| v.len() > 65_536) {
            return Err(bad(CMD, "stroke exceeds 65536 recorded input samples"));
        }
        let points = parse_points(p, CMD)?;
        let brush = resolve_brush(s, p, CMD)?;
        // Dabs are tiled, but a stroke far beyond the canvas still means an unbounded dab count (#8666).
        crate::retouch_cmds::reject_huge_stroke(CMD, &Stroke { brush: brush.clone(), points: points.clone() })?;
        let bm = &brush.mixer;
        let settings = MixerSettings {
            wet: pct(p, "wet", bm.wet * 100.0),
            // Load and Flow hold 1 to 100 %, as the options bar does (#11951); Wet and Mix take 0.
            load: pct(p, "load", bm.load * 100.0).max(MIN_MIXER_FRACTION),
            mix: pct(p, "mix", bm.mix * 100.0),
            flow: pct(p, "flow", bm.flow * 100.0).max(MIN_MIXER_FRACTION),
            sample_all_layers: flag(p, "sampleAllLayers", bm.sample_all_layers) && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels,
            clean_after_stroke: flag(p, "cleanAfterStroke", bm.clean_after_stroke),
            load_after_stroke: flag(p, "loadAfterStroke", bm.load_after_stroke),
            solid_colors_only: bm.solid_colors_only,
        };
        let initial_state = if let Some(value) = p.get("mixerState") {
            if value.get("spatial").and_then(Value::as_array).is_some_and(|v| v.len() != 4096) {
                return Err(bad(CMD, "spatial reservoir must contain exactly 4096 colors"));
            }
            serde_json::from_value::<MixerState>(value.clone()).map_err(|e| bad(CMD, e.to_string()))?
        } else {
            s.tools.mixer.clone()
        };
        let mut state = initial_state;
        if !valid_state(&state) {
            return Err(bad(CMD, "loaded paint must be finite and color magnitudes at most 1000000"));
        }
        let paint = color(p.get("color"), s.tools.foreground);
        if !valid_color(&paint) {
            return Err(bad(CMD, "loaded color must be finite and magnitudes at most 1000000"));
        }
        // Earlier captured replay states had no foreground marker. Keep their loaded paint.
        if p.get("mixerState").is_some_and(|v| v.get("color").is_none()) && (state.reservoir.is_some() || state.spatial.is_some()) {
            state.color = Some(paint);
        }
        state.begin_stroke(paint);
        let layer = if crate::channel_cmds::is_channel_target(p) { None } else { Some(layer_id(s, p)?) };
        let current = s.active().ok_or(EngineError::NoDocument)?;
        if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
            && let Some(id) = layer
            && current.doc.layer(id).is_some_and(|layer| matches!(layer.content, LayerContent::Adjustment(_)))
        {
            crate::commands::check_pixels_unlocked(&current.doc, id)?;
            return Err(EngineError::Other("Could not use the Mixer Brush tool because the content of the layer is not directly editable.".into()));
        }
        let mut doc = (*current.doc).clone();
        let selection = doc.selection.clone();
        let (target, lock) = crate::channel_cmds::target_surface(&mut doc, layer, p)?;
        let pre = target.clone();
        let work = Surface::new(PixelFormat { sample: SampleType::F32, ..pre.format() });
        let core = Core {
            doc: Arc::new(doc),
            generator: DabGenerator::new(&brush, num(p, "zoom").unwrap_or(1.0)),
            ctx: BrushContext::new(&brush),
            pre,
            work,
            tiles: BTreeSet::new(),
            preview_limits,
            state: state.clone(),
            settings,
            layer,
            params: p.clone(),
            selection,
            lock,
            color_restrict: crate::channel_cmds::color_restriction(s, CMD, p),
            count: 0,
            last: None,
            bounds: Rect::EMPTY,
        };
        // Checked last, so a tip that is too big is the only reason left (`defers_to_release`),
        // and before `push` allocates a dense brush footprint.
        if preview_limits && core.ctx.brush.size > PREVIEW_SIZE {
            return Err(bad(CMD, "the live Mixer Brush preview is limited to 1024 px tips"));
        }
        let live = Self {
            doc: core.doc.clone(),
            seed: brush.seed,
            core,
            state,
            tail: Rect::EMPTY,
            cmyk: doc_cmyk_space(s),
            original: s.active().ok_or(EngineError::NoDocument)?.doc.clone(),
            points: Vec::new(),
            point_bounds: crate::retouch_cmds::PointBounds::EMPTY,
            original_state: s.tools.mixer.clone(),
        };
        Ok((live, points))
    }

    /// Return all damaged pixels, including the provisional smoothing tail currently shown by the preview.
    pub fn bounds(&self) -> Rect {
        self.core.bounds.union(&self.tail)
    }
    /// Whether the dab generator needs stationary time samples, as for a continuing airbrush stroke.
    pub fn wants_time(&self) -> bool {
        self.core.generator.wants_time()
    }

    /// Batches and individual input samples produce identical results. The speculative end
    /// dab / smoothing tail is displayed but never fed into the next accepted input.
    pub fn push(&mut self, points: &[StrokePoint]) -> Result<Rect> {
        check_coords(points, CMD)?;
        if self.core.preview_limits && self.points.len().saturating_add(points.len()) > 65_536 {
            return Err(bad(CMD, "stroke exceeds 65536 recorded input samples"));
        }
        // A live stroke grows after it starts: admit the grown box before anything is mutated (#8666).
        if !points.is_empty() {
            let mut grown = self.point_bounds;
            grown.add(points);
            grown.reject_huge(CMD, &self.core.ctx.brush)?;
            self.point_bounds = grown;
        }
        let cmyk = self.cmyk.clone();
        photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || {
            let old_tail = self.tail;
            let mut damage = Rect::EMPTY;
            for point in points {
                // Bound each temporary dab batch without rejecting sparse mouse events or
                // long Shift-click lines. Live and recorded replay use identical interpolation.
                let mut point = *point;
                if !point.pressure_present {
                    point = resolve_no_pen(&self.core.ctx.brush, point);
                }
                let start = self.core.last.unwrap_or(point);
                let steps = ((point.x - start.x).hypot(point.y - start.y) / 2048.0).ceil().max(1.0) as usize;
                for step in 1..=steps {
                    let f = step as f64 / steps as f64;
                    let q = if step == steps { point } else { interpolate_preview_point(&start, &point, f) };
                    let (mut dabs, mut dual) = (Vec::new(), Vec::new());
                    self.core.generator.push(&[q], &mut dabs, &mut dual);
                    damage = damage.union(&self.core.apply(&dabs)?);
                }
                self.core.last = Some(point);
            }
            let mut finished = self.core.clone();
            let (mut dabs, mut dual) = (Vec::new(), Vec::new());
            finished.generator.finish(&mut dabs, &mut dual);
            self.tail = finished.apply(&dabs)?;
            self.doc = finished.doc;
            self.state = finished.state;
            self.points.extend_from_slice(points);
            Ok(damage.union(&old_tail).union(&self.tail))
        })
    }

    /// Keep the same compact journal params as other paint tools: UI settings, points and seed.
    fn commit_params(&self) -> Result<Value> {
        let mut params = self.core.params.clone();
        params["points"] = serde_json::to_value(&self.points).map_err(|e| bad(CMD, e.to_string()))?;
        params["seed"] = json!(self.seed);
        Ok(params)
    }

    /// Stage the already rendered pixels for the ordinary journaled command. Refuse stale
    /// document/tool state. The command consumes this single-use cache only for identical params.
    pub fn prepare_commit(self, session: &mut Session) -> Result<Value> {
        if !session.active().is_some_and(|st| Arc::ptr_eq(&st.doc, &self.original) && (self.core.layer.is_none() || st.active_layer == self.core.layer))
            || session.tools.mixer != self.original_state
        {
            return Err(bad(CMD, "document or loaded paint changed during the stroke"));
        }
        let params = self.commit_params()?;
        let base = session.active().map(|st| (st.doc.id, st.revision)).ok_or(EngineError::NoDocument)?;
        let bounds = self.bounds();
        let mut doc = (*self.doc).clone();
        let surface = crate::channel_cmds::target_surface(&mut doc, self.core.layer, &params)?.0.clone();
        let mut after = self.state;
        after.end_stroke(self.core.ctx.brush.color, self.core.settings.clean_after_stroke, self.core.settings.load_after_stroke);
        session.live_commit = Some(LiveCommit {
            cmd: CMD.into(),
            base,
            params: params.clone(),
            seed: Some(self.seed),
            points: self.points,
            surface,
            bounds,
            mixer: Some((self.original_state, after)),
            layer: self.core.layer,
            colors: self.core.color_restrict.map(|r| r.colors),
        });
        Ok(params)
    }
}

/// The reference's alert for a Mixer Brush press in an Indexed Color document (#11958).
pub const INDEXED_REFUSAL: &str =
    "Could not use the Mixer Brush tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";
/// The reference's alert for a Mixer Brush press in a Bitmap document (#11958).
pub const BITMAP_REFUSAL: &str = "Could not use the Mixer Brush tool because it does not work with Bitmap images (convert image to Grayscale mode to edit).";

/// The Mixer Brush refuses Indexed Color and Bitmap documents before anything is painted, with the
/// reference's alert text; other modes (Duotone and Multichannel were not measured) paint as before.
fn mode_refusal(s: &Session) -> Result<()> {
    match s.active().map(|st| st.doc.mode) {
        Some(photocraft_color::ColorMode::Indexed) => Err(EngineError::Other(INDEXED_REFUSAL.into())),
        Some(photocraft_color::ColorMode::Bitmap) => Err(EngineError::Other(BITMAP_REFUSAL.into())),
        _ => Ok(()),
    }
}

/// Consume a matching prepared result or replay without the preview tile cap, then commit one history step.
/// The completed stroke also applies the automatic clean/load settings to the stored paint load.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    mode_refusal(s)?;
    let points = parse_points(p, CMD)?;
    let cached =
        s.live_commit.take().filter(|live| live.matches(s, CMD, p, &points) && live.mixer.as_ref().is_some_and(|(before, _)| *before == s.tools.mixer));
    if let Some(live) = cached {
        let id = if crate::channel_cmds::is_channel_target(p) { None } else { Some(layer_id(s, p)?) };
        s.edit("Mixer Brush", |doc, _| {
            *crate::channel_cmds::target_surface(doc, id, p)?.0 = live.surface;
            Ok(())
        })?;
        if let Some((_, after)) = live.mixer {
            s.tools.mixer = after;
        }
        let mut result = damage_json(s, live.bounds);
        result["fromLive"] = json!(true);
        return Ok(result);
    }
    let live = LiveMixer::begin_with_limits(s, p, false)?;
    let damage = live.bounds();
    s.edit("Mixer Brush", |doc, _| {
        *doc = (*live.doc).clone();
        Ok(())
    })?;
    let mut state = live.state;
    let paint = live.core.ctx.brush.color;
    state.end_stroke(paint, live.core.settings.clean_after_stroke, live.core.settings.load_after_stroke);
    s.tools.mixer = state;
    Ok(damage_json(s, damage))
}

/// Sampling loads the session's tool state and never changes document pixels. A load adds one
/// "Mixer Brush" history state with the pixels as they are, as the reference's ⌥-click does
/// (#11954); a failed sample adds none. Over a floating selection the move is dropped first as its
/// own state, so a load then adds two: the move, then "Mixer Brush".
pub(super) fn sample(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("points").and_then(Value::as_array).is_some_and(|v| v.len() != 1) {
        return Err(bad("brush.mixer.sample", "exactly one sample point is required"));
    }
    let points = parse_points(p, "brush.mixer.sample")?;
    if points.len() != 1 {
        return Err(bad("brush.mixer.sample", "exactly one sample point is required"));
    }
    let mut brush = resolve_brush(s, p, "brush.mixer.sample")?;
    if brush.size > 1024.0 {
        return Err(bad("brush.mixer.sample", "sampling size is limited to 1024 pixels"));
    }
    brush.flow = 1.0;
    let dabs = photocraft_paint::dabs(&Stroke { brush: brush.clone(), points });
    let dab = dabs.first().ok_or_else(|| bad("brush.mixer.sample", "brush has no contact"))?;
    let ctx = BrushContext::new(&brush);
    if over_footprint(&ctx, dab) {
        return Err(bad("brush.mixer.sample", "sampling footprint is too large"));
    }
    let rect = ctx.dab_rect(dab, false);
    let fp = ctx.footprint(dab, 0);
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let mut doc = crate::float_cmds::displayed(st, (0, 0)).unwrap_or_else(|| (*st.doc).clone());
    let id = if crate::channel_cmds::is_channel_target(p) { None } else { Some(layer_id(s, p)?) };
    let cmyk = doc_cmyk_space(s);
    let load = photocraft_color::convert::with_cmyk_space(cmyk.as_ref(), || -> Result<Vec<[f32; 4]>> {
        let surface = if flag(p, "sampleAllLayers", brush.mixer.sample_all_layers) && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels {
            let buf = photocraft_compose::render(&doc, rect);
            let mut surface = Surface::new(PixelFormat::RGBA32F);
            surface.write_region(rect, &buf.px.iter().flatten().copied().collect::<Vec<_>>());
            surface
        } else if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels {
            id.and_then(|id| doc.layer(id))
                .and_then(|layer| layer.surface())
                .cloned()
                .ok_or_else(|| bad("brush.mixer.sample", "current layer has no raster pixels to sample"))?
        } else {
            crate::channel_cmds::target_surface(&mut doc, id, p)?.0.clone()
        };
        let mut load = Vec::with_capacity(4096);
        let (sin, cos) = dab.angle.sin_cos();
        for row in 0..64 {
            for col in 0..64 {
                let mut u = ((col as f32 + 0.5) / 32.0 - 1.0) * dab.radius;
                let mut v = ((row as f32 + 0.5) / 32.0 - 1.0) * dab.half_height();
                if dab.flip_x {
                    u = -u;
                }
                if dab.flip_y {
                    v = -v;
                }
                let (mut dx, mut up) = (u * cos + v * sin, u * sin - v * cos);
                if !(0.999..=1.0).contains(&dab.proj_scale) {
                    let (sin, cos) = dab.proj_angle.sin_cos();
                    let along = (dx * cos + up * sin) * (dab.proj_scale.max(0.05) - 1.0);
                    dx += along * cos;
                    up += along * sin;
                }
                let x = (dab.center.x as f32 + dx).floor() as i32;
                let y = (dab.center.y as f32 - up).floor() as i32;
                let mut color = surface.rgba(x, y);
                let coverage = if x >= fp.rect.x0 && x < fp.rect.x1 && y >= fp.rect.y0 && y < fp.rect.y1 { fp.at(x, y) } else { 0.0 };
                color[3] *= coverage.clamp(0.0, 1.0);
                load.push(color);
            }
        }
        Ok(load)
    })?;
    let mut average = [0.0f32; 4];
    for c in &load {
        for k in 0..3 {
            average[k] += c[k] * c[3];
        }
        average[3] += c[3];
    }
    if average[3] <= 0.0 {
        // With Load after each stroke off an empty Alt+click is not measured: keep the refusal.
        if !brush.mixer.load_after_stroke {
            return Err(bad("brush.mixer.sample", "the sampled area contains no paint; the previous brush load is unchanged"));
        }
        // An empty sample empties the brush like Clean Brush. Its transparent tip image stays
        // as the spatial load, so the automatic Load reloads it (painting nothing) until a new
        // foreground colour or Load Brush.
        s.tools.mixer.clean();
        s.tools.mixer.spatial = Some(load);
        s.tools.mixer.color = Some(s.tools.foreground);
        return Ok(json!({"width":64,"height":64,"color":null}));
    }
    for k in 0..3 {
        average[k] /= average[3];
    }
    average[3] = 1.0;
    // A floating selection's move is dropped as its own state first, so the load's state comes
    // after it and Undo steps back over the load before the move.
    crate::float_cmds::drop_floating(s)?;
    s.edit("Mixer Brush", |_, _| Ok(()))?;
    s.tools.mixer.load(average);
    s.tools.mixer.spatial = Some(load);
    s.tools.mixer.pickup = None;
    s.tools.mixer.color = Some(s.tools.foreground);
    Ok(json!({"width":64,"height":64,"color":average}))
}

#[cfg(test)]
mod preview_rotation_tests {
    use super::*;

    #[test]
    fn preview_subdivision_resolves_rotation_from_the_incoming_endpoint() {
        let start = StrokePoint { x: 0.0, rotation: 90.0, rotation_present: Some(true), ..Default::default() };
        for (rotation, rotation_present, expected) in [(0.0, None, false), (90.0, None, true), (90.0, Some(false), false), (0.0, Some(true), true)] {
            let point = StrokePoint { x: 4096.0, rotation, rotation_present, ..Default::default() };
            let midpoint = interpolate_preview_point(&start, &point, 0.5);
            assert_eq!(midpoint.x, 2048.0);
            assert_eq!(midpoint.rotation, (90.0 + rotation) * 0.5, "numeric interpolation for other controls stays unchanged");
            assert_eq!(midpoint.rotation_present.unwrap_or(midpoint.rotation != 0.0), expected, "subdivision must not invent a reading from a residual angle");
        }
    }
}
