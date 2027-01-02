//! The Remove Tool as a command: paint over something and it is replaced by its surroundings.
//!
//! The stroke's footprint is the hole. A stroke that closes around an object also removes what it
//! encloses (`closeLoops`). The hole is every pixel the brush covers at all, its soft rim included,
//! and nothing beyond it (#9987). The hole is completed from a window around the stroke by patch-based
//! completion with texture features (`photocraft_algo::remove`, `photocraft_algo::nonlocal`). The
//! selection, when there is one, limits what changes. Large holes take seconds, so the command
//! runs as a background job (#210): with progress, cancellable, and the document unchanged until
//! it applies, in one undo step.
//!
//! Several strokes can go in one removal (`strokes`): Photoshop's *Remove after each stroke*
//! off, where the strokes collect and are applied together, so the fill sees every hole at once
//! instead of sampling from an area the next stroke is about to remove. An entry can carry
//! `"subtract": true` (Photoshop's *Subtract from brushed area*, and what an Alt-drag of the Remove
//! tool sends, #12543): its footprint comes back out of the hole, so those pixels stay as they were.
//! With `newLayer` the fill lands on a new layer above the target, only where the hole is, and the
//! target stays as it was (Photoshop's *Create a new layer*; with Sample All Layers it fills from the
//! composite, and so it does where the target has no pixels of its own around the stroke; that
//! fallback leaves out the adjustment and filter layers above the target that act on the new layer
//! once it lands below them). On an ordinary layer, a fill that would leave the new layer fully transparent adds no layer and no
//! history step. A Smart Object layer is never painted into: its fill goes to a new layer above it,
//! with the option on or off, and the smart object keeps its content (#12555).

use super::content_aware_move::{Target, replace_weighted};
use super::patch::coverage;
use super::{
    Document, EngineError, LayerId, PixelFormat, Rect, Region, Result, SampleLayers, Session, Stroke, Surface, Value, alpha_index, bad, clamp_samples,
    composite_region, damage_json, flag, json, parse_brush, reject_huge_stroke, targets_pixels,
};
use photocraft_doc::{Layer, LayerContent};

const CMD: &str = "paint.remove";

/// The History step of an applied removal, as Photoshop names it (#12541). The job and its
/// progress keep the command's label.
const HISTORY: &str = "Remove Tool";

/// The refusal in an Indexed Color document (#32973), as the interface's alert says it.
const INDEXED: &str = "Could not use the remove tool because it does not work with Indexed Color images (convert image to RGB Color mode to edit).";

/// Largest stroke, in pixels of its bounding box (as the Patch Tool's and Content-Aware Move's).
/// Checked before the stroke's coverage is rendered, which allocates its whole bounding box, also
/// where it leaves the canvas.
const MAX_PIXELS: u64 = 16 << 20;

/// Cap on the sampling margin around the stroke (the window grows with the stroke).
const MAX_MARGIN: i32 = 512;

/// How far around the hole the target layer needs pixels of its own for a new layer's fill to come
/// from them ([`fills_from_own_pixels`]).
const OWN_RING: usize = 8;

/// Seed of the completion, so a removal is reproducible.
const SEED: u64 = 0x0052_e30e;

/// The sampling margin around the stroke: three quarters of its larger side, at least 32 pixels
/// (in u64, so a huge extent can't overflow; a margin beyond i32 saturates).
fn sampling_margin(area: Rect) -> i32 {
    let ext = u64::from(area.width().max(area.height()));
    i32::try_from(ext * 3 / 4).unwrap_or(i32::MAX).max(32)
}

/// What a removal does, checked before any work starts.
struct Plan {
    id: Option<LayerId>,
    /// One stroke (`points`), or several applied together (`strokes`).
    strokes: Vec<Stroke>,
    /// The `strokes` entries marked `"subtract": true` (#12543): their footprints come out of the
    /// hole the ones above built, so those pixels stay as they were.
    subtracts: Vec<Stroke>,
    /// The wear of the tool's erodible tip by every stroke, for when the removal is applied.
    wear: Option<Wear>,
    /// Where the fill samples from: the strokes plus a margin, on the canvas.
    window: Rect,
    close_loops: bool,
    all_layers: bool,
    /// The fill goes to a new layer above the target instead of into it.
    new_layer: bool,
    /// The target is a Smart Object with pixels to sample: its own content is only read, so
    /// `new_layer` is on whatever the options bar says (#12555).
    smart: bool,
}

/// The layer the stroke addresses, when it is a Smart Object whose rendered pixels can be sampled.
/// A Smart Object has no writable surface, so this is also what lets the command past the shared
/// "needs a pixel layer" precondition (#12555).
fn smart_object(doc: &Document, id: Option<LayerId>) -> bool {
    id.and_then(|id| doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)) && l.surface().is_some())
}

/// `paint.remove` runs where a stroke can go: the shared pixel-layer check, plus a Smart Object
/// layer, whose fill lands on a new layer above it (#12555).
pub(super) fn enabled(s: &Session) -> std::result::Result<(), String> {
    match s.active() {
        Some(d) if smart_object(&d.doc, d.active_layer) => Ok(()),
        _ => super::has_pixel_layer(s),
    }
}

/// The stroke's bounding box (points ± the brush radius), before any coverage is rendered.
fn stroke_bounds(stroke: &Stroke) -> Rect {
    let r = f64::from(stroke.brush.size) / 2.0 + 2.0;
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for q in &stroke.points {
        (x0, y0, x1, y1) = (x0.min(q.x), y0.min(q.y), x1.max(q.x), y1.max(q.y));
    }
    // `check_coords` keeps points within ±MAX_COORD and sizes are capped, so these fit an i32.
    Rect::new((x0 - r).floor() as i32, (y0 - r).floor() as i32, (x1 + r).ceil() as i32, (y1 + r).ceil() as i32)
}

/// The strokes of the request: `strokes` (several, each a list of points, sharing the brush
/// and the target) or the one in `points`. An entry may carry `"subtract": true`; its stroke goes
/// in the second list, whose footprints come out of the hole again (#12543).
///
/// An erodible tip wears along the strokes in the order they were drawn: each stroke starts with the tip the ones before it
/// left (`wear_in_order`), before the list is split into Add and Subtract strokes. The last tip is the second part of the
/// result, for the tool's tip once the removal is applied.
pub(super) fn parse_strokes(s: &Session, p: &Value) -> Result<Queued> {
    let Some(list) = p.get("strokes") else {
        let (stroke, id) = parse_brush(s, p, CMD)?;
        reject_huge_stroke(CMD, &stroke)?;
        let mut strokes = vec![stroke];
        let wear = wear_in_order(&mut strokes);
        return Ok(Queued { strokes, subtracts: Vec::new(), id, wear });
    };
    const ENTRY: &str = "each `strokes` entry is a point list or {\"points\", \"size\"?, \"hardness\"?, \"spacing\"?, \"pressureSize\"?, \"subtract\"?}";
    let list = list.as_array().ok_or_else(|| bad(CMD, ENTRY))?;
    if list.is_empty() {
        return Err(bad(CMD, "`strokes` is empty"));
    }
    let mut queued = Vec::with_capacity(list.len());
    let mut id = None;
    for entry in list {
        let mut one = p.clone();
        let Some(o) = one.as_object_mut() else { return Err(bad(CMD, "params must be an object")) };
        o.remove("strokes");
        let mut subtract = false;
        match entry {
            // A stroke drawn with another brush than the rest (the waiting strokes of Remove after
            // each stroke off keep the size, hardness, spacing and pressure-size choice).
            Value::Object(e) => {
                let points = e.get("points").ok_or_else(|| bad(CMD, ENTRY))?;
                o.insert("points".into(), points.clone());
                for k in ["size", "hardness", "spacing"] {
                    if let Some(v) = e.get(k) {
                        o.insert(k.into(), v.clone());
                    }
                }
                if e.get("pressureSize").is_some_and(|v| !v.is_boolean()) {
                    return Err(bad(CMD, "`pressureSize` must be true or false"));
                }
                // A `subtract` that is no boolean is a malformed entry: an error, never a guess.
                subtract = match e.get("subtract") {
                    None => false,
                    Some(Value::Bool(on)) => *on,
                    Some(v) => return Err(bad(CMD, format!("\"subtract\" must be true or false, not {v}"))),
                };
            }
            points => {
                o.insert("points".into(), points.clone());
            }
        }
        let (mut stroke, layer) = parse_brush(s, &one, CMD)?;
        stroke.brush.pressure_size = super::queued_remove_pressure_size(stroke.brush.pressure_size, entry);
        reject_huge_stroke(CMD, &stroke)?;
        queued.push((stroke, subtract));
        id = layer;
    }
    let mut drawn: Vec<Stroke> = queued.iter().map(|(stroke, _)| stroke.clone()).collect();
    let wear = wear_in_order(&mut drawn);
    let (mut strokes, mut subtracts) = (Vec::new(), Vec::new());
    for (stroke, (_, subtract)) in drawn.into_iter().zip(queued) {
        if subtract {
            subtracts.push(stroke);
        } else {
            strokes.push(stroke);
        }
    }
    Ok(Queued { strokes, subtracts, id, wear })
}

/// The strokes of a request, Add and Subtract apart, the layer they address and what they do to the tool's tip.
pub(super) struct Queued {
    strokes: Vec<Stroke>,
    subtracts: Vec<Stroke>,
    id: Option<LayerId>,
    wear: Option<Wear>,
}

/// What a removal does to the tool's erodible tip: the tip it began with, and the tip after its last stroke.
#[derive(Clone, Copy)]
pub(super) struct Wear {
    from: photocraft_paint::ErodibleTip,
    to: photocraft_paint::ErodibleTip,
}

/// Wear the tip along `strokes`, in the order they were drawn: every stroke takes the tip as the ones before it left it,
/// so a later stroke paints as worn as the tool's tip would have been. `None`, with the strokes as they are, when they
/// don't all paint with one erodible tip.
fn wear_in_order(strokes: &mut [Stroke]) -> Option<Wear> {
    let from = *strokes.first()?.brush.tip.erodible()?;
    if strokes.iter().any(|stroke| stroke.brush.tip.erodible() != Some(&from)) {
        return None;
    }
    let mut worn = from;
    for stroke in strokes.iter_mut() {
        stroke.brush.tip = photocraft_paint::TipShape::Erodible(worn).into();
        worn = photocraft_paint::worn_tip(stroke, 1.0)?;
    }
    Some(Wear { from, to: worn })
}

/// An Indexed Color image is refused before anything changes (#32973), at admission (before a floating selection drops)
/// and again in planning. A mask or channel target there, and Bitmap,
/// Duotone and Multichannel images, were not measured and keep running.
pub(crate) fn refuse_indexed(s: &Session, p: &Value) -> Result<()> {
    let indexed = s.active().is_some_and(|d| d.doc.mode == photocraft_color::ColorMode::Indexed);
    if indexed && targets_pixels(p) { Err(EngineError::Other(INDEXED.into())) } else { Ok(()) }
}

fn plan(s: &Session, p: &Value) -> Result<Plan> {
    refuse_indexed(s, p)?;
    let Queued { strokes, subtracts, id, wear } = parse_strokes(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let canvas = d.doc.bounds();
    // The Add strokes span the work: a Subtract footprint only cuts into theirs (stamped inside the window, `hole`), so
    // one far away neither widens the window nor makes the removal too large.
    if strokes.is_empty() {
        return Err(bad(CMD, "nothing to remove: every stroke subtracts"));
    }
    let bounds = strokes.iter().map(stroke_bounds).reduce(|a, b| a.union(&b)).ok_or_else(|| bad(CMD, "`strokes` is empty"))?;
    let pixels = u64::from(bounds.width()) * u64::from(bounds.height());
    if pixels > MAX_PIXELS {
        return Err(bad(CMD, format!("the stroke is too large to remove ({pixels} pixels, at most {MAX_PIXELS})")));
    }
    let area = bounds.intersect(&canvas);
    if area.is_empty() {
        return Err(bad(CMD, "the stroke is outside the canvas"));
    }
    let window = area.inflate(sampling_margin(area).min(MAX_MARGIN)).intersect(&canvas);
    let close_loops = flag(p, "closeLoops", true);
    let all_layers = flag(p, "sampleAllLayers", false) && targets_pixels(p);
    // A mask or channel has no "above": the fill goes where the stroke went. A Smart Object is never
    // painted into, so its fill goes to a new layer above it whatever the option says (#12555).
    let smart = targets_pixels(p) && smart_object(&d.doc, id);
    let new_layer = (flag(p, "newLayer", false) || smart) && targets_pixels(p);
    Ok(Plan { id, strokes, subtracts, wear, window, close_loops, all_layers, new_layer, smart })
}

/// The footprints of `strokes` over `win`, in `m` (the window's rows are `w` pixels wide): every
/// pixel a dab of the stroke covers.
fn stamp_footprints(win: &Rect, w: usize, strokes: &[Stroke], m: &mut [bool]) -> Result<()> {
    for stroke in strokes {
        let (bounds, cov) = super::coverage(CMD, stroke)?;
        let bw = bounds.width() as usize;
        for (i, c) in cov.iter().enumerate() {
            let (x, y) = (bounds.x0 + (i % bw.max(1)) as i32, bounds.y0 + (i / bw.max(1)) as i32);
            if *c > 0.0 && win.contains(x, y) {
                let j = (y - win.y0) as usize * w + (x - win.x0) as usize;
                if let Some(v) = m.get_mut(j) {
                    *v = true;
                }
            }
        }
    }
    Ok(())
}

/// The hole over the plan's window: the Add strokes' footprints and their enclosed areas, less the
/// Subtract strokes' footprints (#12543) and limited to the selection. A footprint already holds the
/// brush's soft rim, so the hole does not grow past it (#9987). Empty when nothing would change.
fn hole(plan: &Plan, sel: Option<&Surface>) -> Result<Vec<bool>> {
    let win = plan.window;
    let (w, h) = (win.width() as usize, win.height() as usize);
    let mut m = vec![false; w * h];
    stamp_footprints(&win, w, &plan.strokes, &mut m)?;
    if plan.close_loops {
        m = photocraft_algo::remove::close_loops(w, h, &m);
    }
    if !plan.subtracts.is_empty() {
        let mut cut = vec![false; w * h];
        stamp_footprints(&win, w, &plan.subtracts, &mut cut)?;
        for (keep, gone) in m.iter_mut().zip(&cut) {
            *keep &= !gone;
        }
    }
    if let Some(sel) = sel {
        for (v, c) in m.iter_mut().zip(coverage(sel, win)) {
            *v &= c > 0.0;
        }
    }
    Ok(m)
}

/// Whether the layer's own pixels (`img` over the window, alpha in channel `alpha`) reach all over
/// the hole and [`OWN_RING`] pixels around it. Where they don't, the fill would copy transparency.
fn fills_from_own_pixels(win: Rect, hole: &[bool], img: &Region, alpha: usize) -> bool {
    let near = photocraft_algo::remove::dilate(win.width() as usize, win.height() as usize, hole, OWN_RING);
    near.iter().zip(img.data.chunks_exact(img.ch)).all(|(near, px)| !near || px.get(alpha).is_some_and(|a| *a > 0.0))
}

/// Whether `layers[i]`, an unclipped group, composites its children straight onto what is beneath
/// it, so an adjustment or filter layer among them acts on the layers below the group. Otherwise
/// the group renders on its own and what it holds stays inside it: a group that isn't pass-through,
/// has a Fill under 100%, effects, Blend If or a frame, holds a visible filter layer, or is the base
/// of a clipping group and holds an adjustment layer (as the compositor decides, `composite.rs`).
fn passes_through(doc: &Document, layers: &[Layer], i: usize) -> bool {
    let layer = &layers[i];
    let LayerContent::Group(g) = &layer.content else { return false };
    let clip_base_adjusts = layers[i + 1..].iter().take_while(|c| c.clipped).any(|c| c.visible)
        && g.children.iter().any(|c| c.visible && matches!(c.content, LayerContent::Adjustment(_)));
    g.artboard.is_none()
        && layer.frame.is_none()
        && layer.blend == photocraft_color::BlendMode::PassThrough
        && layer.fill_opacity >= 1.0
        && !photocraft_compose::effects::has_effects(layer)
        && !photocraft_compose::blend_if_active(layer, doc.mode)
        && !clip_base_adjusts
        && !g.children.iter().any(|c| c.visible && matches!(c.content, LayerContent::Filter(_)))
}

/// The adjustment and filter layers inside the group `layers[i]` that act on what is beneath the
/// group: its own unclipped ones, and those of the pass-through groups it holds. Clipped ones act
/// on their own base only.
fn reaching_inside(doc: &Document, layers: &[Layer], prefix: &[usize], out: &mut Vec<Vec<usize>>) {
    for (i, l) in layers.iter().enumerate() {
        if l.clipped {
            continue;
        }
        let mut path = prefix.to_vec();
        path.push(i);
        match &l.content {
            LayerContent::Adjustment(_) | LayerContent::Filter(_) => out.push(path),
            LayerContent::Group(g) if passes_through(doc, layers, i) => reaching_inside(doc, &g.children, &path, out),
            _ => {}
        }
    }
}

/// The paths of the adjustment and filter layers above `target` that act on a layer inserted
/// directly above it: in each stack from the target's own up to the document's, the layers after
/// the one holding the target, unclipped or in the same clipping run as the new layer, and what a
/// pass-through group among them holds (a clipped one when its children composite onto the
/// clipping group's content). A layer inside a group that renders on its own, or clipped to
/// another base, doesn't reach it.
fn adjustments_reaching_above(doc: &Document, target: LayerId) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let Some(path) = doc.path_of(target) else { return out };
    let mut layers: &[Layer] = &doc.layers;
    for (depth, &at) in path.iter().enumerate() {
        let mut in_run = true;
        for (j, l) in layers.iter().enumerate().skip(at + 1) {
            in_run &= l.clipped;
            if l.clipped && !in_run {
                continue;
            }
            let mut p = path[..depth].to_vec();
            p.push(j);
            match &l.content {
                LayerContent::Adjustment(_) | LayerContent::Filter(_) => out.push(p),
                LayerContent::Group(g) if !l.clipped && passes_through(doc, layers, j) => reaching_inside(doc, &g.children, &p, &mut out),
                // A clipped group in the new layer's clipping run whose children composite onto the
                // clipping group's content (as the compositor decides): they act on the new layer.
                LayerContent::Group(g) if l.clipped && photocraft_compose::clipped_group_passes_through(l, doc.mode) => {
                    reaching_inside(doc, &g.children, &p, &mut out);
                }
                _ => {}
            }
        }
        match layers.get(at).and_then(Layer::children) {
            Some(children) => layers = children,
            None => break,
        }
    }
    out
}

/// A copy of `doc` without the adjustment and filter layers that act on a layer inserted directly
/// above `target` ([`adjustments_reaching_above`]). The new layer lands below them, so a fill
/// sampled with them applied would get them a second time. Those below the target stay: they don't
/// apply to the new layer again.
fn without_adjustments_above(doc: &Document, target: Option<LayerId>) -> Document {
    let mut copy = doc.clone();
    for path in target.map(|t| adjustments_reaching_above(doc, t)).unwrap_or_default() {
        if let Some(l) = copy.layer_at_mut(&path) {
            l.visible = false;
        }
    }
    copy
}

/// The filled window and the hole it fills, computed on `doc` (a snapshot). `None` when the
/// sampled window is fully transparent: nothing to remove and nothing to fill from.
fn run_remove(doc: &mut Document, plan: &Plan, p: &Value, ctx: &crate::jobs::JobCtx, label: &str) -> Result<Option<(Region, Vec<bool>)>> {
    let hole = hole(plan, doc.selection.as_ref())?;
    if !hole.iter().any(|m| *m) {
        return Err(bad(CMD, "the stroke doesn't cover anything that can change (check the selection)"));
    }
    if hole.iter().all(|m| *m) {
        return Err(bad(CMD, "nothing is left around the stroke to fill it from"));
    }
    ctx.check()?;
    let win = plan.window;
    let (img, fmt, composite) = {
        // The sample comes from the layer the stroke addresses. A Smart Object has no writable
        // surface, so its rendered pixels are read instead; the locks that keep a stroke off a
        // Smart Object are the ones that keep it off a pixel layer (#12555).
        let surf = if plan.smart {
            if let Some(id) = plan.id {
                crate::commands::check_pixels_unlocked(doc, id)?;
            }
            crate::channel_cmds::read_target_surface(doc, plan.id, p)?
        } else {
            let (surf, _) = crate::channel_cmds::target_surface(doc, plan.id, p)?;
            surf
        };
        let fmt = surf.format();
        if plan.all_layers {
            (composite_region(doc, None, SampleLayers::All, win, fmt), fmt, true)
        } else {
            let own = Region::read(surf, win);
            // The second stroke with Create new layer lands on the first one's result, which holds
            // that fill and nothing else: such a layer shows the picture below, so the fill comes
            // from what is visible (#32979). A layer without any pixel stays a no-op.
            let see_through = plan.new_layer && !plan.smart && alpha_index(&fmt).is_some_and(|a| !fills_from_own_pixels(win, &hole, &own, a));
            if see_through && !surf.covered_bounds().is_empty() {
                (composite_region(&without_adjustments_above(doc, plan.id), None, SampleLayers::All, win, fmt), fmt, true)
            } else {
                (own, fmt, false)
            }
        }
    };
    // A no-op without the fill or a history step, as the other retouch tools on an empty layer. An
    // ordinary layer's new layer with nothing to sample would come out empty, so it needs no fill
    // either. A Smart Object stroke sampling the composite adds its layer all the same (#12555).
    if ((plan.new_layer && !plan.smart) || !composite)
        && alpha_index(&fmt).is_some_and(|a| img.data.chunks_exact(img.ch).all(|px| px.get(a).is_none_or(|v| *v <= 0.0)))
    {
        return Ok(None);
    }
    let (w, h) = (win.width() as usize, win.height() as usize);
    let mut data = ctx
        .stage(0.0, 1.0, label, |ctl| photocraft_algo::remove::remove_with(w, h, img.ch, &img.data, &hole, SEED, ctl))
        .map_err(|_| EngineError::Cancelled)?;
    // The fill's seam blending can step slightly past the storable range.
    clamp_samples(&fmt, &mut data);
    Ok(Some((Region { rect: win, ch: img.ch, data }, hole)))
}

/// The solver needs a binary hole, but its result must respect fractional coverage (#8975).
/// Read the selection a row at a time instead of retaining another window-sized buffer.
fn fill_weights<'a>(hole: &'a [bool], rect: Rect, selection: Option<&'a Surface>) -> impl ExactSizeIterator<Item = f32> + 'a {
    let width = (rect.width() as usize).max(1);
    let mut row = vec![0.0; if selection.is_some() { width } else { 0 }];
    hole.iter().enumerate().map(move |(i, &inside)| {
        let Some(sel) = selection else { return f32::from(inside) };
        if i % width == 0 {
            sel.sample_row_strided(rect.y0 + (i / width) as i32, rect.x0, 1, 0, &mut row);
        }
        if inside { row[i % width].clamp(0.0, 1.0) } else { 0.0 }
    })
}

/// The new layer holding the fill: the hole's pixels at the selection's coverage, transparent
/// elsewhere.
fn new_fill_layer(doc: &Document, out: &Region, weights: impl ExactSizeIterator<Item = f32>) -> Result<Layer> {
    let base = doc.pixel_format();
    let fmt = PixelFormat::new(base.mode, base.sample, true);
    let n = fmt.channels();
    let colours = n.saturating_sub(1);
    if out.ch != n && out.ch != colours {
        return Err(EngineError::Other("internal error: the fill's channels don't match the document".into()));
    }
    let mut data = vec![0.0f32; weights.len().saturating_mul(n)];
    for ((dst, src), weight) in data.chunks_exact_mut(n).zip(out.data.chunks_exact(out.ch)).zip(weights) {
        if weight <= 0.0 {
            continue;
        }
        for (d, s) in dst.iter_mut().zip(src.iter().take(colours)) {
            *d = *s;
        }
        if let Some(a) = dst.last_mut() {
            *a = src.get(colours).copied().unwrap_or(1.0) * weight;
        }
    }
    let mut l = Layer::raster(result_layer_name(doc), fmt);
    crate::pixels_mut(&mut l)?.write_region(out.rect, &data);
    Ok(l)
}

/// The new layer's name, as Photoshop names it (#12542): "Remove tool edits" while it is free,
/// then the first free "Remove tool edits N" from 1.
fn result_layer_name(doc: &Document) -> String {
    const BASE: &str = "Remove tool edits";
    if doc.walk().into_iter().any(|(_, _, l)| l.name == BASE) { doc.next_layer_name(BASE) } else { BASE.to_string() }
}

pub(super) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let plan = plan(s, p)?;
    let label = "Remove";
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let doc = d.doc.clone();
    let p = p.clone();
    let id = plan.id;
    let new_layer = plan.new_layer;
    let smart = plan.smart;
    // The wear as planned from the brush at the start: the tip wears by what the job painted, not by the brush the
    // session has when the job ends.
    let wear = plan.wear;
    crate::jobs::run(
        s,
        label,
        true,
        {
            let p = p.clone();
            let doc = doc.clone();
            move |ctx| {
                ctx.progress(0.0, label);
                let mut work = (*doc).clone();
                run_remove(&mut work, &plan, &p, ctx, label)
            }
        },
        move |s, filled| {
            let applied = apply(s, filled, &doc, &p, id, new_layer, smart)?;
            if let Some(wear) = wear {
                crate::brush_cmds::wear_tip_from(s, &wear.from, wear.to);
            }
            Ok(applied)
        },
    )
}

/// Put the filled hole into the document.
fn apply(s: &mut Session, filled: Option<(Region, Vec<bool>)>, doc: &Document, p: &Value, id: Option<LayerId>, new_layer: bool, smart: bool) -> Result<Value> {
    let Some((out, hole)) = filled else { return Ok(json!({"changed": false})) };
    let weights = fill_weights(&hole, out.rect, doc.selection.as_ref());
    if new_layer {
        let live = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let layer = new_fill_layer(live, &out, weights)?;
        // The stroke covered everything there was to see, so the fill is transparent as
        // stored. A Smart Object stroke adds its layer all the same (#12555).
        if !smart && layer.surface().is_some_and(|s| s.covered_bounds().is_empty()) {
            return Ok(json!({"changed": false}));
        }
        let (damage, nid) = s.edit(HISTORY, |doc, active| {
            // Above the sampled layer and in its clipping mask, like Layer via Copy.
            let nid = crate::layer_place::insert_new(doc, id, layer, crate::layer_place::Place::Above);
            *active = Some(nid);
            Ok((out.rect, nid))
        })?;
        s.hint_damage(damage);
        // The caller runs this as a job, so the result is the only place the interface can
        // learn what landed: `smartObject` says the new layer holds a Smart Object's edits
        // and the smart object itself was left alone (#12555).
        let edits = if smart {
            json!({ "damage": damage_json(damage), "layer": nid.0, "smartObject": true })
        } else {
            json!({ "damage": damage_json(damage), "layer": nid.0 })
        };
        return Ok(edits);
    }
    let damage = s.edit(HISTORY, |doc, _| replace_weighted(doc, Target { id, all_layers: false }, p, &out, weights))?;
    s.hint_damage(damage);
    Ok(json!({ "damage": damage_json(damage) }))
}

#[cfg(test)]
#[path = "remove_new_layer_name_tests.rs"]
mod remove_new_layer_name_tests;

#[cfg(test)]
#[path = "remove_smart_object_tests.rs"]
mod remove_smart_object_tests;

#[cfg(test)]
#[path = "remove_subtract_grow_tests.rs"]
mod remove_subtract_grow_tests;
