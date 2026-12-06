//! `paint.projectedTool`: a flat-canvas painting or retouch tool (the Healing Brush, Spot Healing
//! Brush and Patch, the Pencil, Mixer Brush, Color Replacement, History Brush, Pattern Stamp,
//! Background Eraser, Remove Tool and the Blur to Sponge tools) in View › 360° View (#15726). The Gradient and the
//! Paint Bucket cover the whole latlong instead (`projected_fill`): the Gradient's live preview is the view's part
//! of it.
//!
//! The document is resampled into the view once — the target layer (and its mask), every pixel
//! layer when the tool samples all layers, and the selection — as a small temporary document. The
//! ordinary command runs there on view-space points, untouched; what it changed (`post − pre`)
//! is written back onto the equirect pixels like a projected Brush stroke, clipped by the
//! selection, as one History step. Tools that read a source elsewhere on the sphere (Healing,
//! Patch) get a second view-sized half holding the source — the view rotated by the source
//! rotation — and an offset of one view width pointing at it.

use std::sync::Arc;

use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::brush_cmds::projected::{MAX_VIEW_PIXELS, PreviewOverlay, overlay, resample, write_back};
use crate::equirect::{Camera, ViewProjection, rot_from_value};
use crate::{EngineError, Result, Session};

const CMD: &str = "paint.projectedTool";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

/// The tools this runs, and their History labels.
fn label_of(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "paint.healingBrush" => "Healing Brush",
        "paint.spotHealing" => "Spot Healing Brush",
        "paint.patch" => "Patch",
        "paint.pencil" => "Pencil",
        "paint.mixerBrush" => "Mixer Brush",
        "paint.colorReplacement" => "Color Replacement",
        "paint.historyBrush" => "History Brush",
        "paint.patternStamp" => "Pattern Stamp",
        "paint.backgroundEraser" => "Background Eraser",
        "paint.remove" => "Remove Tool",
        "paint.blur" => "Blur",
        "paint.sharpen" => "Sharpen",
        "paint.smudge" => "Smudge",
        "paint.dodge" => "Dodge",
        "paint.burn" => "Burn",
        "paint.sponge" => "Sponge",
        "paint.gradient" => "Gradient",
        "paint.bucket" => "Paint Bucket",
        _ => return None,
    })
}

/// The tools whose every change stays near the stroke's points: their view copy is resampled a block at a time as
/// the stroke reaches it. The rest (the Patch, Spot Healing, Remove and fill tools, which look further) resample the
/// whole view the first time they run.
fn local(cmd: &str) -> bool {
    matches!(
        cmd,
        "paint.healingBrush"
            | "paint.pencil"
            | "paint.mixerBrush"
            | "paint.colorReplacement"
            | "paint.historyBrush"
            | "paint.patternStamp"
            | "paint.backgroundEraser"
            | "paint.blur"
            | "paint.sharpen"
            | "paint.smudge"
            | "paint.dodge"
            | "paint.burn"
            | "paint.sponge"
    )
}

/// What the view copy is resampled from: the document, its layers' parts the tool reads, and the projections of
/// the view and (Healing, History Brush) of its source half.
struct Resampler {
    doc: Arc<Document>,
    /// The layers resampled: the target, or every layer when the tool samples all of them.
    layers: Vec<LayerId>,
    target: Option<LayerId>,
    history: Option<Surface>,
    proj: ViewProjection,
    src_proj: Option<ViewProjection>,
    size: (i32, i32),
    blocks: crate::brush_cmds::projected::Blocks,
    /// The targeted alpha channel, resampled like the layer.
    channel: Option<usize>,
    /// The view pixels of the target layer that held an `inf` or `NaN` before they were made finite. The tool
    /// changes their stand-ins (a healed sun is a normal colour); that change is not written back, or it would be
    /// added to the finite pixels that share the view pixel and turn them black (or huge).
    replaced: Vec<(i32, i32)>,
    /// The History Brush paints the target's mask: its history state is the mask's, not the pixels'.
    mask_target: bool,
}

/// A resampled block: its rect, its pixels, the source half's, and the view pixels that held an `inf` or `NaN`.
type Resampled = (Rect, Vec<f32>, Option<Vec<f32>>, Vec<(i32, i32)>);

/// Real HDR latlongs carry `inf` (the sun) and `NaN` pixels: the healing solves and patch searches spread one of
/// them over the whole fill (written back as black). The view copy holds finite values; write-back only adds
/// finite deltas, so those pixels stay as they were.
fn finite(mut data: Vec<f32>) -> Vec<f32> {
    for v in &mut data {
        if !v.is_finite() {
            *v = if v.is_nan() { 0.0 } else { v.signum() * 65504.0 };
        }
    }
    data
}

impl Resampler {
    /// Resamples the blocks of `r` not yet resampled into `doc`, the view copy: each layer's pixels and mask, the
    /// source half beside them, and the selection.
    fn ensure(&mut self, doc: &mut Document, r: Rect) {
        use rayon::prelude::*;
        let blocks = self.blocks.take(r);
        if blocks.is_empty() {
            return;
        }
        let (iw, ih) = self.size;
        let width = self.blocks_width();
        // Fills `out` over the blocks; with `record`, returns the view pixels that held an `inf` or `NaN`.
        let fill = |src: &Surface, out: &mut Surface, src_from: Option<&Surface>, proj: &ViewProjection, src_proj: Option<&ViewProjection>, record: bool| {
            let done: Vec<Resampled> = blocks
                .par_iter()
                .map(|b| {
                    let raw = resample(src, proj, *b, iw, ih);
                    let mut bad = Vec::new();
                    if record {
                        let (n, w) = (src.channels(), b.width().max(1) as usize);
                        for (k, px) in raw.chunks(n).enumerate() {
                            if px.iter().any(|v| !v.is_finite()) {
                                bad.push((b.x0 + (k % w) as i32, b.y0 + (k / w) as i32));
                            }
                        }
                    }
                    let half = src_proj.map(|sp| finite(resample(src_from.unwrap_or(src), sp, *b, iw, ih)));
                    (*b, finite(raw), half, bad)
                })
                .collect();
            let mut bad = Vec::new();
            for (b, main, half, found) in done {
                out.write_region(b, &main);
                if let Some(h) = half {
                    out.write_region(Rect::new(b.x0 + width, b.y0, b.x1 + width, b.y1), &h);
                }
                bad.extend(found);
            }
            bad
        };
        for &id in &self.layers {
            let Some(l) = self.doc.layer(id) else { continue };
            let history = self.history.as_ref().filter(|_| Some(id) == self.target);
            let (pixels_from, mask_from) = if self.mask_target { (None, history) } else { (history, None) };
            if let (Some(src), Some(out)) = (l.surface(), doc.layer_mut(id).and_then(|l| l.surface_mut())) {
                let target = Some(id) == self.target;
                self.replaced.extend(fill(src, out, pixels_from, &self.proj, self.src_proj.as_ref(), target && !self.mask_target));
            }
            if let (Some(m), Some(out)) = (l.mask.as_ref(), doc.layer_mut(id).and_then(|l| l.mask.as_mut())) {
                let target = Some(id) == self.target;
                self.replaced.extend(fill(&m.surface, &mut out.surface, mask_from, &self.proj, self.src_proj.as_ref(), target && self.mask_target));
            }
        }
        if let (Some(m), Some(out)) = (self.doc.selection.as_ref(), doc.selection.as_mut()) {
            fill(m, out, None, &self.proj, None, false);
        }
        if let Some(i) = self.channel
            && let (Some(c), Some(out)) = (self.doc.channels.get(i), doc.channels.get_mut(i))
        {
            // The source half too: a rotated Healing Brush reads the patch from there.
            fill(&c.surface, &mut out.surface, None, &self.proj, self.src_proj.as_ref(), false);
        }
    }

    /// Where the source half starts: the view's width.
    fn blocks_width(&self) -> i32 {
        self.proj.w as i32
    }
}

/// A flat tool ready to run on the view: see the module docs.
pub struct ProjectedTool {
    temp: Session,
    base: Arc<Document>,
    resampler: Resampler,
    /// The tool's changes stay near its points ([`local`]): resampled and compared only there.
    local: bool,
    /// How far from its points a stroke can change pixels: the brush size and a margin.
    reach: f64,
    pre: Surface,
    proj: ViewProjection,
    view: Rect,
    layer: Option<LayerId>,
    cmd: String,
    params: Value,
    label: &'static str,
    /// The source half: the offset the command reads it through.
    offset: Option<[i32; 2]>,
}

impl ProjectedTool {
    /// From `paint.projectedTool` params: `command`, its `params` (without `points`), the
    /// view's `projection`, and for Healing / Patch the sphere `rotation` from destination to
    /// source (row-major 3×3).
    pub fn new(s: &Session, p: &Value) -> Result<Self> {
        let cmd = p.get("command").and_then(Value::as_str).ok_or_else(|| bad("missing `command`"))?.to_owned();
        let label = label_of(&cmd).ok_or_else(|| bad(format!("{cmd} does not run in the projection view")))?;
        let mut params = match p.get("params") {
            None | Some(Value::Null) => json!({}),
            Some(v @ Value::Object(_)) => v.clone(),
            Some(_) => return Err(bad("`params` must be an object")),
        };
        let q = p.get("projection").ok_or_else(|| bad("missing `projection`"))?;
        let g = |k: &str, d: f64| q.get(k).and_then(Value::as_f64).unwrap_or(d);
        let (w, h) = (g("width", 0.0), g("height", 0.0));
        if !(w >= 1.0 && h >= 1.0 && w <= 16384.0 && h <= 16384.0) {
            return Err(bad("`projection.width` and `height` must be 1..=16384"));
        }
        let proj = ViewProjection::new(Camera { yaw: g("yaw", 0.0), pitch: g("pitch", 0.0), fov: g("fov", 90.0) }, w, h);
        let view = Rect::new(0, 0, w as i32, h as i32);
        let st = s.active().ok_or(EngineError::NoDocument)?;
        // The layer the tool's own params name, else the active one: both snapshots and the write-back use it.
        // The top-level `layer` the command documents wins over one inside the tool's own params.
        let layer = match crate::commands::explicit_layer(s, p)? {
            Some(id) => Some(id),
            None => crate::commands::explicit_layer(s, &params)?,
        }
        .or(st.active_layer);
        // The tool edits the layer read back and written: its own params name that one too.
        if let (Some(id), Some(m)) = (layer, params.as_object_mut()) {
            m.insert("layer".into(), json!(id.0));
        }
        let (iw, ih) = (st.doc.size.width as i32, st.doc.size.height as i32);
        if iw < 2 || ih < 1 {
            return Err(EngineError::Other("document too small for a projected stroke".into()));
        }
        // The source half: the view rotated onto the source, or (History Brush) the state.
        let rotation = match p.get("rotation") {
            None | Some(Value::Null) => None,
            Some(v) => Some(rot_from_value(v).ok_or_else(|| bad("`rotation` must be a 3×3 rotation (9 numbers, row-major)"))?),
        };
        // Patch's Destination mode writes into the source half, which nothing reads back.
        if cmd == "paint.patch" && rotation.is_some() && params.get("mode").and_then(Value::as_str) == Some("destination") {
            return Err(bad("Patch runs in Source mode in the projection view"));
        }
        let history = cmd == "paint.historyBrush";
        let src_proj = if history { Some(proj) } else { rotation.map(|r| proj.rotated(&r)) };
        let history_src = if history { Some(crate::retouch_cmds::history_source(s, layer, &params, &cmd)?) } else { None };
        let all = params.get("sampleAllLayers").and_then(Value::as_bool).unwrap_or(false)
            || params.get("sampleLayer").and_then(Value::as_str).is_some_and(|v| v != "current");
        // The view copy starts empty: [`Resampler::ensure`] fills it where the tool needs it. Each kept layer is a view (two with a source) of floats: refuse a request past the budget before resampling.
        let halves = if src_proj.is_some() { 2.0 } else { 1.0 };
        // (A layer keeps its pixels and its mask: a group has a mask and no pixels. The targeted channel is one more.)
        let held = |l: &photocraft_doc::Layer| usize::from(l.surface().is_some()) + usize::from(l.mask.is_some());
        let kept = if all { st.doc.walk().iter().map(|(_, _, l)| held(l)).sum::<usize>() } else { layer.and_then(|id| st.doc.layer(id)).map_or(1, held) };
        let kept = kept.max(1) + usize::from(params.get("target").and_then(|t| t.get("channel")).is_some());
        if w * h * halves > MAX_VIEW_PIXELS || w * h * halves * kept as f64 > 4.0 * MAX_VIEW_PIXELS {
            return Err(bad("the projection view is larger than a projected tool can work in"));
        }
        let mut doc = (*st.doc).clone();
        let ids: Vec<LayerId> = doc.walk().iter().map(|(_, _, l)| l.id).collect();
        let mut kept = Vec::new();
        for id in ids {
            if Some(id) == layer || all {
                kept.push(id);
            }
            let Some(l) = doc.layer_mut(id) else { continue };
            if let Some(sf) = l.surface_mut() {
                *sf = Surface::new(sf.format());
            }
            if let Some(m) = l.mask.as_mut() {
                m.surface = Surface::new(m.surface.format());
            }
        }
        doc.selection = doc.selection.take().map(|m| Surface::new(m.format()));
        // A targeted alpha channel is what the tool edits: it is resampled like the layer. The rest stay empty.
        let channel = params.get("target").and_then(|t| t.get("channel")).and_then(Value::as_u64).map(|i| i as usize);
        for c in &mut doc.channels {
            c.surface = Surface::new(c.surface.format());
        }
        let width = if src_proj.is_some() { 2 * view.x1 } else { view.x1 };
        let resampler = Resampler {
            doc: Arc::clone(&st.doc),
            layers: kept,
            target: layer,
            history: history_src,
            proj,
            src_proj,
            size: (iw, ih),
            blocks: crate::brush_cmds::projected::Blocks::new(view),
            channel,
            replaced: Vec::new(),
            mask_target: crate::channel_cmds::target_of(&params) == crate::channel_cmds::Target::Mask,
        };
        let local = local(&cmd);
        doc.size.width = width as u32;
        doc.size.height = view.y1 as u32;
        let mut temp = Session::new();
        temp.tools = s.tools.clone();
        // A command run for this one goes through the same gate.
        temp.authorize = s.authorize;
        // The patterns the tools read.
        temp.patterns = s.patterns.clone();
        let i = temp.add_document(doc, None);
        temp.set_active(i);
        if let Some(d) = temp.active_mut() {
            d.set_active_layer(layer);
        }
        let offset = src_proj.as_ref().map(|_| [view.x1, 0]);
        if let Some(o) = offset {
            if let Some(m) = params.as_object_mut() {
                m.remove("source");
            }
            params["offset"] = json!(o);
            if history {
                params["aligned"] = json!(true);
            }
        }
        let base = temp.active().ok_or(EngineError::NoDocument)?.doc.clone();
        let pre = crate::channel_cmds::read_target_surface(&base, layer, &params)?.clone();
        // The size the dab will have: the params', else the captured brush's (the History Brush), else the session's.
        let size = params
            .get("size")
            .and_then(Value::as_f64)
            .or_else(|| params.get("brush").and_then(|b| b.get("size")).and_then(Value::as_f64))
            .unwrap_or(f64::from(s.tools.brush.size));
        Ok(Self { temp, base, resampler, local, reach: size * 1.5 + 16.0, pre, proj, view, layer, cmd, params, label, offset })
    }

    /// Run the tool on `points` (view px, `[x, y, pressure]`) from the resampled state: the
    /// target as it then is, and the view rect it changed.
    fn run(&mut self, points: &[[f64; 3]]) -> Result<(Surface, Rect)> {
        // Where the stroke can change pixels (the whole view, for a tool that looks further): only there is the view
        // resampled and compared.
        let area = if self.local { self.area(points) } else { self.view };
        // The view copy is filled when the tool first runs, not on the press: a Gradient the screen draws itself never
        // needs one.
        if self.resampler.blocks.missing(area) {
            let mut doc = (*self.base).clone();
            self.resampler.ensure(&mut doc, area);
            self.base = Arc::new(doc);
            self.pre = crate::channel_cmds::read_target_surface(&self.base, self.layer, &self.params)?.clone();
        }
        if let Some(d) = self.temp.active_mut() {
            *d.doc_mut() = self.base.clone();
        }
        let mut p = self.params.clone();
        match self.cmd.as_str() {
            // Selection-driven: the selection (and the offset in the params) say where.
            "paint.patch" | "paint.contentAwareMove" => {}
            // Drawn in the view: from the first point to the last, measured on the sphere.
            "paint.gradient" => {
                let (a, b) = (points.first().copied().unwrap_or_default(), points.last().copied().unwrap_or_default());
                crate::projected_fill::gradient_view(&mut self.temp, &p, &self.proj, [a[0], a[1]], [b[0], b[1]])?;
                let doc = self.temp.active().ok_or(EngineError::NoDocument)?.doc.clone();
                let post = crate::channel_cmds::read_target_surface(&doc, self.layer, &p)?.clone();
                let damage = diff_bounds(&self.pre, &post, area);
                return Ok((post, damage));
            }
            _ => p["points"] = json!(points),
        }
        // The History Brush paints the state from the source half through the Clone Stamp.
        let cmd = if self.cmd == "paint.historyBrush" { "paint.cloneStamp" } else { self.cmd.as_str() };
        if self.cmd == "paint.historyBrush"
            && let Some(gate) = self.temp.authorize
        {
            gate(cmd, &p)?;
        }
        // The brush captured at press, which the flat History Brush merges onto the session brush; the Clone Stamp
        // doesn't read it, so it is applied here.
        if self.cmd == "paint.historyBrush"
            && let Some(brush) = p.as_object_mut().and_then(|o| o.remove("brush"))
        {
            self.temp.execute("tools.setBrush", json!({ "brush": brush }))?;
        }
        if cmd == "paint.cloneStamp" {
            // An explicit opacity (the History Brush's own 0..100) stands, as it does on the flat canvas.
            if p.get("opacity").is_none() {
                p["opacity"] = json!(self.temp.tools.brush.opacity * 100.0);
            }
            if p.get("flow").is_none() {
                p["flow"] = json!(self.temp.tools.brush.flow * 100.0);
            }
            p["sampleLayer"] = json!("current");
        }
        self.temp.execute(cmd, p.clone())?;
        let doc = self.temp.active().ok_or(EngineError::NoDocument)?.doc.clone();
        let mut post = crate::channel_cmds::read_target_surface(&doc, self.layer, &p)?.clone();
        self.keep_replaced(&mut post);
        let damage = diff_bounds(&self.pre, &post, area);
        Ok((post, damage))
    }

    /// Puts the view pixels that stand in for an `inf` or `NaN` back as they were in `post`: what the tool did to a
    /// stand-in is not a change to write back.
    fn keep_replaced(&self, post: &mut Surface) {
        let n = post.channels();
        for &(x, y) in &self.resampler.replaced {
            let r = Rect::new(x, y, x + 1, y + 1);
            let was = self.pre.read_region(r);
            if was.len() == n {
                post.write_region(r, &was);
            }
        }
    }

    /// The view rect `points` can change, out to the blocks it falls in: the points' bounds grown by the brush's
    /// reach.
    fn area(&self, points: &[[f64; 3]]) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for q in points {
            (x0, y0, x1, y1) = (x0.min(q[0]), y0.min(q[1]), x1.max(q[0]), y1.max(q[1]));
        }
        if x0 > x1 {
            return Rect::EMPTY;
        }
        let e = self.reach;
        // Clipped to the view in floats first: a point far outside it would saturate the integer bounds.
        let (vx1, vy1) = (f64::from(self.view.x1), f64::from(self.view.y1));
        let (x0, y0, x1, y1) = ((x0 - e).max(0.0), (y0 - e).max(0.0), (x1 + e).min(vx1), (y1 + e).min(vy1));
        if !(x0 < x1 && y0 < y1) {
            return Rect::EMPTY;
        }
        let r = Rect::new(x0.floor() as i32, y0.floor() as i32, x1.ceil() as i32, y1.ceil() as i32);
        let b = crate::brush_cmds::projected::BLOCK;
        let down = |v: i32| v.div_euclid(b) * b;
        Rect::new(down(r.x0), down(r.y0), down(r.x1 - 1) + b, down(r.y1 - 1) + b).intersect(&self.view)
    }

    /// One live preview frame: what the stroke so far changes, as an overlay.
    pub fn preview(&mut self, points: &[[f64; 3]]) -> Option<PreviewOverlay> {
        let (post, damage) = self.run(points).ok()?;
        if damage.is_empty() {
            return None;
        }
        overlay(&self.pre, &post, damage)
    }

    /// Whether the tool reads a source half (needs a source rotation).
    pub fn has_source(&self) -> bool {
        self.offset.is_some()
    }
}

/// Bounding box (inside `view`) of the pixels that differ between `a` and `b`.
fn diff_bounds(a: &Surface, b: &Surface, view: Rect) -> Rect {
    let (x, y) = (a.read_region(view), b.read_region(view));
    let n = a.channels();
    let w = view.width() as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (i, (p, q)) in x.chunks_exact(n).zip(y.chunks_exact(n)).enumerate() {
        if p != q {
            let (px, py) = ((i % w) as i32, (i / w) as i32);
            (x0, y0, x1, y1) = (x0.min(px), y0.min(py), x1.max(px + 1), y1.max(py + 1));
        }
    }
    if x0 > x1 { Rect::EMPTY } else { Rect::new(view.x0 + x0, view.y0 + y0, view.x0 + x1, view.y0 + y1) }
}

/// `paint.projectedTool` — see the module docs; `points` in view pixels.
pub fn projected_tool(s: &mut Session, p: &Value) -> Result<Value> {
    // A point is `[x, y]` or `[x, y, pressure]`; a malformed one is an error, not a stroke without it.
    let points: Vec<[f64; 3]> = match p.get("points").and_then(Value::as_array) {
        None => Vec::new(),
        Some(a) => a
            .iter()
            .map(|q| {
                let q = q.as_array()?;
                Some([q.first()?.as_f64()?, q.get(1)?.as_f64()?, q.get(2).and_then(Value::as_f64).unwrap_or(1.0)])
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("each point must be [x, y] or [x, y, pressure] with numbers"))?,
    };
    // The Gradient and the Paint Bucket cover the whole latlong, not just the view.
    if let Some(cmd @ ("paint.gradient" | "paint.bucket")) = p.get("command").and_then(Value::as_str) {
        let (Some(a), Some(b)) = (points.first(), points.last()) else { return Err(bad("no points")) };
        let params = match p.get("params") {
            None | Some(Value::Null) => json!({}),
            Some(v @ Value::Object(_)) => v.clone(),
            Some(_) => return Err(bad("`params` must be an object")),
        };
        let vp = crate::projected_transform::projection_of(p, CMD)?;
        // The host's gate decides on the command these edits stand for, as it would for the flat one.
        if let Some(gate) = s.authorize {
            gate(cmd, &params)?;
        }
        let dmg = if cmd == "paint.gradient" {
            crate::projected_fill::gradient(s, &params, &vp, [a[0], a[1]], [b[0], b[1]])?
        } else {
            let (iw, ih) = s.active().map(|d| (f64::from(d.doc.size.width), f64::from(d.doc.size.height))).ok_or(EngineError::NoDocument)?;
            let [u, v] = vp.view_to_equirect(a[0].floor() + 0.5, a[1].floor() + 0.5, iw, ih);
            let seed = ((u.floor() as i32).rem_euclid(iw as i32), (v.floor() as i32).clamp(0, ih as i32 - 1));
            crate::projected_fill::bucket(s, &params, seed)?
        };
        if let Some(st) = s.active_mut() {
            st.last_damage = Some(dmg);
        }
        return Ok(json!({"damage": [dmg.x0, dmg.y0, dmg.width(), dmg.height()]}));
    }
    // Checked before the view is resampled.
    let cmd = p.get("command").and_then(Value::as_str).unwrap_or_default();
    if points.is_empty() && !matches!(cmd, "paint.patch" | "paint.contentAwareMove") {
        return Err(bad("no points"));
    }
    let mut t = ProjectedTool::new(s, p)?;
    let (post, damage) = t.run(&points)?;
    let (layer, params, proj, pre, label) = (t.layer, t.params.clone(), t.proj, t.pre, t.label);
    let dmg = s.edit(label, |doc, _| {
        let (iw, ih) = (doc.size.width as i32, doc.size.height as i32);
        if damage.is_empty() {
            return Ok(Rect::EMPTY);
        }
        // The tool already ran clipped by the selection (resampled into the view, as the preview shows it): weighting
        // the change by it again would apply it twice. A coarse view can still carry the change a little past a hard
        // edge, so the selection keeps it out of the pixels it doesn't reach.
        let selection = doc.selection.clone();
        let (surf, _) = crate::channel_cmds::target_surface(doc, layer, &params)?;
        Ok(write_back(surf, &proj, (&pre, &post), damage, (iw, ih), selection.as_ref().map(|m| (m, true)), None))
    })?;
    // The canvas uploads only the last damage to the GPU: without it the view keeps showing the
    // old pixels (or a previous stroke's rect) and the tool looks like it did nothing.
    if let Some(st) = s.active_mut() {
        st.last_damage = Some(dmg);
    }
    Ok(json!({"damage": [dmg.x0, dmg.y0, dmg.width(), dmg.height()]}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equirect::{IDENTITY, rotation_between};

    fn doc() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 720, "height": 360, "background": "white"})).unwrap();
        // A black band left of the centre, and a patch of grey dots to heal.
        s.execute("select.rect", json!({"x": 300, "y": 150, "width": 30, "height": 60})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s
    }
    fn view() -> Value {
        json!({"yaw": 0.0, "pitch": 0.0, "fov": 60.0, "width": 200, "height": 200})
    }
    fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
    }

    #[test]
    fn a_malformed_point_is_an_error() {
        let mut s = doc();
        for points in [json!([[45, 100], "x"]), json!([[45, 100], [46]]), json!([[45, 100], [46, "y"]])] {
            let p = json!({"command": "paint.spotHealing", "params": {}, "projection": view(), "points": points});
            assert!(s.execute(CMD, p).is_err(), "{points} is refused");
        }
    }

    #[test]
    fn healing_reads_its_source_through_the_rotation() {
        let mut s = doc();
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 60.0 }, 200.0, 200.0);
        // Heal the band (view ~x 60) from plain white 40 view px to the right.
        let q = rotation_between(vp.view_to_dir(45.0, 100.0), vp.view_to_dir(150.0, 100.0));
        let p = json!({"command": "paint.healingBrush", "params": {"size": 30, "hardness": 100}, "rotation": q.concat(), "projection": view(), "points": [[45, 100], [46, 100]]});
        let t = ProjectedTool::new(&s, &p).unwrap();
        assert!(t.has_source());
        let _ = IDENTITY;
        s.execute(CMD, p).unwrap();
        let best = (322..330).map(|x| rgba(&s, x, 180)[0]).fold(0.0f32, f32::max);
        assert!(best > 0.3, "the band healed toward white: {best}");
    }

    /// A coarse view reads several document pixels as one: a Spot Healing stroke across a hard selection edge must
    /// still leave the first pixels past the edge as they were.
    #[test]
    fn spot_healing_stays_inside_a_hard_selection_edge() {
        let mut s = doc();
        // The band is black from x = 300 to 330; the selection ends at 315.
        s.execute("select.rect", json!({"x": 0, "y": 100, "width": 315, "height": 160, "antiAlias": false})).unwrap();
        let coarse = json!({"yaw": 0.0, "pitch": 0.0, "fov": 140.0, "width": 60, "height": 60});
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 140.0 }, 60.0, 60.0);
        let at = (0..60)
            .map(f64::from)
            .min_by(|a, b| {
                (vp.view_to_equirect(*a, 30.0, 720.0, 360.0)[0] - 320.0).abs().total_cmp(&(vp.view_to_equirect(*b, 30.0, 720.0, 360.0)[0] - 320.0).abs())
            })
            .unwrap();
        let p = json!({"command": "paint.spotHealing", "params": {"size": 40, "hardness": 100}, "projection": coarse, "points": [[at, 30], [at + 1.0, 30]]});
        s.execute(CMD, p).unwrap();
        let outside: Vec<f32> = (315..326).map(|x| rgba(&s, x, 180)[0]).collect();
        assert!(outside.iter().all(|v| *v < 0.01), "pixels past the selection edge changed: {outside:?}");
        let inside: Vec<f32> = (300..315).map(|x| rgba(&s, x, 180)[0]).collect();
        assert!(inside.iter().any(|v| *v > 0.05), "the selected part of the blemish was repaired: {inside:?}");
    }

    /// The layer the command names at its top level is the one retouched, even when another is active.
    #[test]
    fn the_top_level_layer_is_the_one_retouched() {
        let mut s = doc();
        let target = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let other = s.active().unwrap().active_layer.unwrap();
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 60.0 }, 200.0, 200.0);
        let q = rotation_between(vp.view_to_dir(45.0, 100.0), vp.view_to_dir(150.0, 100.0));
        let p = json!({"command": "paint.healingBrush", "layer": target.0, "params": {"size": 30, "hardness": 100, "sampleLayer": "current", "layer": other.0},
            "rotation": q.concat(), "projection": view(), "points": [[45, 100], [46, 100]]});
        s.execute(CMD, p).unwrap();
        let px = |id| s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(326, 180)[0];
        assert!(px(target) > 0.3, "the named layer's band healed, whatever the nested params name");
        assert!(px(other) < 0.01, "the active layer, which had nothing, stayed empty");
    }

    /// A command the host's gate denies is denied when the tool runs it on its own copy too.
    #[test]
    fn the_authorize_gate_covers_the_direct_fills() {
        fn deny(id: &str, _: &Value) -> Result<()> {
            if id == "paint.gradient" || id == "paint.bucket" { Err(EngineError::BadParams { cmd: id.into(), msg: "denied".into() }) } else { Ok(()) }
        }
        let mut s = doc();
        s.authorize = Some(deny);
        for (command, points) in [("paint.gradient", json!([[45, 100], [80, 100]])), ("paint.bucket", json!([[45, 100]]))] {
            let p = json!({"command": command, "params": {}, "projection": view(), "points": points});
            assert!(s.execute(CMD, p).is_err(), "{command} is denied by the gate");
        }
    }

    #[test]
    fn the_authorize_gate_covers_the_nested_command() {
        fn deny(id: &str, _: &Value) -> Result<()> {
            if id == "paint.healingBrush" { Err(EngineError::BadParams { cmd: id.into(), msg: "denied".into() }) } else { Ok(()) }
        }
        let mut s = doc();
        s.authorize = Some(deny);
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 60.0 }, 200.0, 200.0);
        let q = rotation_between(vp.view_to_dir(45.0, 100.0), vp.view_to_dir(150.0, 100.0));
        let p = json!({"command": "paint.healingBrush", "params": {"size": 30, "hardness": 100}, "rotation": q.concat(), "projection": view(), "points": [[45, 100], [46, 100]]});
        assert!(s.execute(CMD, p).is_err());
        assert!(rgba(&s, 326, 180)[0] < 0.01, "nothing was written back");
    }

    /// Malformed requests fail with an error before anything is resampled, rather than panicking or being
    /// misread: tool params that aren't an object, a rotation that isn't nine numbers, Patch's Destination mode.
    #[test]
    fn malformed_requests_are_refused() {
        let mut s = doc();
        let q = IDENTITY.concat();
        for p in [
            json!({"command": "paint.healingBrush", "params": [], "rotation": q, "projection": view(), "points": [[45, 100]]}),
            json!({"command": "paint.spotHealing", "params": [], "projection": view(), "points": [[45, 100]]}),
            json!({"command": "paint.healingBrush", "params": {}, "rotation": "turn", "projection": view(), "points": [[45, 100]]}),
            json!({"command": "paint.healingBrush", "params": {}, "rotation": [1, 0, 0, 0, 1, 0, 0, 0, 1, null], "projection": view(), "points": [[45, 100]]}),
            json!({"command": "paint.patch", "params": {"mode": "destination"}, "rotation": q, "projection": view()}),
            json!({"command": "paint.bucket", "params": [], "projection": view(), "points": [[45, 100]]}),
            json!({"command": "paint.gradient", "params": "red", "projection": view(), "points": [[45, 100], [80, 100]]}),
        ] {
            assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
        }
    }

    /// The History Brush applies the brush captured at press: a brush that can't be applied is refused rather than
    /// ignored in favour of the session's.
    #[test]
    fn the_history_brush_applies_its_captured_brush() {
        let mut s = doc();
        let q = IDENTITY.concat();
        let run = |s: &mut Session, brush: Value| {
            s.execute(
                CMD,
                json!({"command": "paint.historyBrush", "params": {"brush": brush}, "rotation": q, "projection": view(), "points": [[45, 100], [60, 100]]}),
            )
        };
        assert!(run(&mut s, json!({"size": 6})).is_ok(), "a good brush paints");
        assert!(run(&mut s, json!("round")).is_err(), "a malformed brush is refused");
    }

    /// A 32-bit float (EXR-like) latlong: smooth HDR gradient with texture, and a black dot.
    fn float_doc() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 720, "height": 360, "depth": 32, "background": "white"})).unwrap();
        let id = s.active().unwrap().doc.walk().iter().find(|(_, _, l)| l.surface().is_some()).map(|(_, _, l)| l.id).unwrap();
        s.select_layer(id).unwrap();
        s.edit("fill", |doc, _| {
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            let r = Rect::new(0, 0, 720, 360);
            let n = surf.channels();
            let mut d = vec![0f32; 720 * 360 * n];
            for y in 0..360 {
                for x in 0..720 {
                    let i = (y * 720 + x) * n;
                    let t = ((x * 7 + y * 13) % 17) as f32 / 17.0;
                    d[i] = 0.2 + 1.5 * x as f32 / 720.0 + 0.1 * t;
                    d[i + 1] = 0.3 + 0.1 * t;
                    d[i + 2] = 0.6 * y as f32 / 360.0 + 0.05;
                    if n == 4 {
                        d[i + 3] = 1.0;
                    }
                    if (x as i32 - 330).pow(2) + (y as i32 - 180).pow(2) < 36 {
                        d[i] = 0.0;
                        d[i + 1] = 0.0;
                        d[i + 2] = 0.0;
                    }
                }
            }
            surf.write_region(r, &d);
            Ok(())
        })
        .unwrap();
        s
    }

    #[test]
    fn float_doc_healing_group_runs_and_reports_damage() {
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 0.0, fov: 60.0 }, 200.0, 200.0);
        let dot = vp.equirect_to_view(330.5, 180.5, 720.0, 360.0).unwrap();
        for ty in ["contentAware", "proximityMatch", "createTexture"] {
            let mut s = float_doc();
            let r = s.execute(CMD, json!({"command": "paint.spotHealing", "params": {"type": ty, "sampleAllLayers": false, "target": "pixels"}, "projection": view(), "points": [[dot[0], dot[1], 1.0], [dot[0] + 0.5, dot[1], 1.0]]}));
            assert!(r.is_ok() && rgba(&s, 330, 180)[0] > 0.5, "F32 spot {ty}: {r:?} -> {:?}", rgba(&s, 330, 180));
            assert!(s.active().unwrap().last_damage.is_some_and(|d| d.contains(330, 180)), "the canvas is told what changed");
        }
        let mut s = float_doc();
        let q = rotation_between(vp.view_to_dir(dot[0], dot[1]), vp.view_to_dir(dot[0] + 30.0, dot[1]));
        let r = s.execute(CMD, json!({"command": "paint.healingBrush", "params": {"aligned": true, "sampleLayer": "current", "target": "pixels"}, "rotation": q.concat(), "projection": view(), "points": [[dot[0], dot[1], 1.0], [dot[0] + 0.5, dot[1], 1.0]]}));
        assert!(r.is_ok() && rgba(&s, 330, 180)[0] > 0.5, "F32 healing: {r:?} -> {:?}", rgba(&s, 330, 180));
        let mut s = float_doc();
        s.execute("select.rect", json!({"x": 322, "y": 172, "width": 16, "height": 16})).unwrap();
        let r =
            s.execute(CMD, json!({"command": "paint.patch", "params": {"mode": "source", "target": "pixels"}, "rotation": q.concat(), "projection": view()}));
        assert!(r.is_ok() && rgba(&s, 330, 180)[0] > 0.5, "F32 patch: {r:?} -> {:?}", rgba(&s, 330, 180));
    }
}

#[cfg(test)]
mod realistic {
    use super::*;
    use crate::equirect::rotation_between;

    /// Ed's material, scaled: a 4096×2048 F32 latlong (multi-tile) with a gradient, per-pixel
    /// noise, HDR sky up to ~30 and a dark blemish.
    pub(crate) fn hdr_session() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4096, "height": 2048, "depth": 32})).unwrap();
        let id = s.active().unwrap().doc.walk().iter().find(|(_, _, l)| l.surface().is_some()).map(|(_, _, l)| l.id).unwrap();
        s.select_layer(id).unwrap();
        s.edit("fill", |doc, _| {
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            let n = surf.channels();
            let (w, h) = (4096usize, 2048usize);
            let mut d = vec![0f32; w * h * n];
            let mut seed = 0x1234_5678u32;
            for y in 0..h {
                for x in 0..w {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let t = (seed % 1000) as f32 / 1000.0;
                    let i = (y * w + x) * n;
                    let sky = if y < h / 2 { 30.0 * (1.0 - y as f32 / (h / 2) as f32).powi(3) } else { 0.0 };
                    d[i] = 0.2 + 0.8 * x as f32 / w as f32 + 0.2 * t + sky;
                    d[i + 1] = 0.3 + 0.2 * t + sky * 0.9;
                    d[i + 2] = 0.05 + 0.6 * y as f32 / h as f32 + sky * 0.8;
                    if n == 4 {
                        d[i + 3] = 1.0;
                    }
                    if (x as i32 - 2048).pow(2) + (y as i32 - 1000).pow(2) < 25 {
                        d[i..i + 3].fill(0.0);
                    }
                    // As in real HDR files: an `inf` sun pixel and a `NaN` near the blemish.
                    if (x, y) == (2070, 990) {
                        d[i..i + 3].fill(f32::INFINITY);
                    }
                    if (x, y) == (2030, 1012) {
                        d[i] = f32::NAN;
                    }
                }
            }
            surf.write_region(Rect::new(0, 0, w as i32, h as i32), &d);
            Ok(())
        })
        .unwrap();
        s
    }

    fn bad_pixels(s: &Session, r: Rect) -> (usize, usize) {
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        let b = surf.read_region(r);
        let n = surf.channels();
        let nan = b.iter().filter(|v| !v.is_finite()).count();
        let nan = nan.saturating_sub(if r.contains(2030, 1012) { 1 } else { 0 });
        let black = b.chunks_exact(n).filter(|p| p[0] <= 1e-6 && p[1] <= 1e-6 && p[2] <= 1e-6).count();
        (nan, black)
    }

    /// Healing the sun (an `inf` pixel) changes its stand-in in the view a great deal; the pixels next to it must not
    /// take that change.
    #[test]
    fn healing_an_inf_pixel_leaves_its_neighbours_alone() {
        let view = json!({"yaw": 0.0, "pitch": 5.0, "fov": 70.0, "width": 1920, "height": 1080});
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 5.0, fov: 70.0 }, 1920.0, 1080.0);
        let sun = vp.equirect_to_view(2070.5, 990.5, 4096.0, 2048.0).unwrap();
        let mut s = hdr_session();
        s.tools.brush.size = 30.0;
        let around = Rect::new(2066, 986, 2075, 995);
        let before: Vec<f32> = {
            let d = s.active().unwrap();
            d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(around)
        };
        let pts = [[sun[0] - 6.0, sun[1], 1.0], [sun[0], sun[1], 1.0], [sun[0] + 6.0, sun[1], 1.0]];
        let p = json!({"command": "paint.spotHealing", "params": {"type": "proximityMatch", "sampleAllLayers": false, "target": "pixels"}, "projection": view, "points": pts});
        s.execute(CMD, p).unwrap();
        let d = s.active().unwrap();
        let after = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(around);
        let n = 4;
        for (i, (a, b)) in after.chunks(n).zip(before.chunks(n)).enumerate() {
            if b.iter().any(|v| !v.is_finite()) {
                continue;
            }
            // A neighbour may change a little by healing; it must not be driven to black or to a huge value.
            assert!(a[..3].iter().all(|v| v.is_finite() && *v < 1000.0), "pixel {i} is huge or not a number: {a:?}");
            assert!(a[..3].iter().any(|v| *v > 1e-3) || b[..3].iter().all(|v| *v <= 1e-3), "pixel {i} went black: {b:?} to {a:?}");
        }
    }

    #[test]
    fn spot_healing_and_healing_on_a_big_hdr_f32_leave_no_black_or_nan() {
        let view = json!({"yaw": 0.0, "pitch": 5.0, "fov": 70.0, "width": 1920, "height": 1080});
        let vp = ViewProjection::new(Camera { yaw: 0.0, pitch: 5.0, fov: 70.0 }, 1920.0, 1080.0);
        let dot = vp.equirect_to_view(2048.5, 1000.5, 4096.0, 2048.0).unwrap();
        let blem = Rect::new(2040, 992, 2057, 1009);
        for size in [30.0, 80.0, 200.0] {
            for ty in ["contentAware", "proximityMatch", "createTexture"] {
                let mut s = hdr_session();
                s.tools.brush.size = size;
                let pts: Vec<[f64; 3]> = (0..12).map(|i| [dot[0] - 20.0 + i as f64 * 4.0, dot[1], 1.0]).collect();
                let p = json!({"command": "paint.spotHealing", "params": {"type": ty, "sampleAllLayers": false, "target": "pixels"}, "projection": view, "points": pts});
                let mut t = ProjectedTool::new(&s, &p).unwrap();
                let o = t.preview(&pts).expect("a preview");
                let dark = o.px.iter().filter(|q| q[3] > 0 && q[0] < 4 && q[1] < 4 && q[2] < 4).count();
                s.execute(CMD, p).unwrap();
                let (nan, black) = bad_pixels(&s, blem);
                eprintln!("spot {ty} size {size}: nan {nan} black {black} preview-dark {dark}/{}", o.px.len());
                assert!(nan == 0 && black == 0 && dark == 0, "spot {ty} size {size}: nan {nan} black {black} preview-dark {dark}");
            }
        }
        let mut s = hdr_session();
        s.tools.brush.size = 80.0;
        let q = rotation_between(vp.view_to_dir(dot[0], dot[1]), vp.view_to_dir(dot[0] + 150.0, dot[1]));
        let pts: Vec<[f64; 3]> = (0..12).map(|i| [dot[0] - 20.0 + i as f64 * 4.0, dot[1], 1.0]).collect();
        let r = s.execute(CMD, json!({"command": "paint.healingBrush", "params": {"aligned": true, "sampleLayer": "current", "target": "pixels"}, "rotation": q.concat(), "projection": view, "points": pts}));
        let (nan, black) = bad_pixels(&s, blem);
        assert!(r.is_ok() && nan == 0 && black == 0, "healing: {r:?} nan {nan} black {black}");
    }
}
