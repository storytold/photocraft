//! Filter › Liquify, Edit › Puppet Warp and Edit › Perspective Warp (plus their Layer › Smart
//! Objects twins).
//!
//! All three take their whole edit as data, so each is one replayable command and one history
//! step: Liquify the brush strokes (replayed onto a fresh displacement field,
//! `photocraft_algo::liquify`), Puppet Warp the pins (`photocraft_algo::puppet`, ARAP on a mesh
//! of the opaque region), Perspective Warp the planes (`photocraft_algo::perspective`). On a
//! smart object each becomes a smart filter (as in Photoshop): the params are stored with the
//! smart object and re-applied to a fresh render of the source, so editing never accumulates
//! resampling. The params are the data in every case (strokes, pins and planes are small
//! compared with a field or a mesh, and replay is deterministic), so nothing needs a blob.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use photocraft_algo::liquify::{LiquifyField, LiquifyStroke, apply_liquify, apply_liquify_with, auto_cell};
use photocraft_algo::perspective::{PerspectiveMap, Plane, Straighten, straighten};
use photocraft_algo::puppet::{
    PuppetDensity, PuppetMesh, PuppetMode, PuppetPin, PuppetWarp, build_mesh, puppet_warp_with_mask_with, puppet_warp_with_mesh_source, warp_with_mesh_with,
};
use photocraft_algo::transform::Interp;
use photocraft_algo::warp::{Fold, Outline, warp_mesh_gray_checked, warp_mesh_surface_checked};
use photocraft_color::PixelFormat;
use photocraft_doc::{Document, Layer, LayerContent, LayerId, Locks, SmartFilter};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::photo_cmds::Stopwatch;
use crate::{EngineError, Result, Session};

pub const LIQUIFY: &str = "filter.liquify";
pub const PUPPET: &str = "edit.puppetWarp";
pub const PUPPET_SMART: &str = "layer.smartObjects.puppetWarp";
pub const PERSPECTIVE: &str = "edit.perspectiveWarp";
pub const PERSPECTIVE_SMART: &str = "layer.smartObjects.perspectiveWarp";

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

// ---------- params ----------

/// Liquify params: the strokes and the field resolution (`meshSize`, px per field node).
pub fn liquify_params(cmd: &str, p: &Value, canvas: Rect) -> Result<(Vec<LiquifyStroke>, f64)> {
    let strokes: Vec<LiquifyStroke> = match p.get("strokes") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("bad `strokes`: {e}")))?,
        None => Vec::new(),
    };
    for s in &strokes {
        s.validate().map_err(|e| bad(cmd, e))?;
    }
    let cell = match p.get("meshSize") {
        None | Some(Value::Null) => auto_cell(canvas),
        Some(v) => {
            let c = v.as_f64().ok_or_else(|| bad(cmd, "`meshSize` is px per field node (1..64)"))?;
            if !(1.0..=64.0).contains(&c) {
                return Err(bad(cmd, "`meshSize` must be 1..64"));
            }
            c
        }
    };
    Ok((strokes, cell))
}

/// Puppet Warp params.
pub fn puppet_params(cmd: &str, p: &Value) -> Result<PuppetWarp> {
    let pins: Vec<PuppetPin> = match p.get("pins") {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| bad(cmd, format!("bad `pins` (each {{\"src\":[x,y],\"dst\":[x,y],\"rotate\":deg?,\"depth\":n?}}): {e}")))?,
        None => Vec::new(),
    };
    if pins.iter().any(|q| q.src.iter().chain(&q.dst).any(|v| !v.is_finite()) || q.rotate.is_some_and(|r| !r.is_finite())) {
        return Err(bad(cmd, "pin coordinates must be finite"));
    }
    let mode = match p.get("mode").and_then(Value::as_str) {
        Some(m) => PuppetMode::parse(m).ok_or_else(|| bad(cmd, format!("unknown mode \"{m}\" (rigid|normal|distort)")))?,
        None => PuppetMode::Normal,
    };
    let density = match p.get("density").and_then(Value::as_str) {
        Some(d) => PuppetDensity::parse(d).ok_or_else(|| bad(cmd, format!("unknown density \"{d}\" (fewer|normal|more)")))?,
        None => PuppetDensity::Normal,
    };
    let expansion = p.get("expansion").and_then(Value::as_f64).unwrap_or(2.0);
    if !expansion.is_finite() || expansion.abs() > 200.0 {
        return Err(bad(cmd, "`expansion` must be -200..200 px"));
    }
    Ok(PuppetWarp { pins, mode, density, expansion })
}

/// The most vertices a stored Puppet Warp mesh may have (Photoshop's meshes have hundreds); the
/// PSD importer reads no more.
const MAX_STORED_VERTS: usize = 1 << 16;

/// A Puppet Warp's stored mesh, as a Photoshop file keeps it (`mesh`: `{"pins", "verts",
/// "deformed", "tris"}`, document pixels): the mesh solved for `pins`, drawn as it is instead of
/// solving again. `None` when there is none, it is malformed, or the filter was edited since: its
/// pins are no longer the ones it was solved for, or a solver setting is set (imported params
/// set none).
pub fn stored_puppet_mesh(p: &Value) -> Option<(PuppetMesh, Vec<[f64; 2]>)> {
    let m = p.get("mesh")?;
    if m.get("pins") != p.get("pins") || ["mode", "density", "expansion"].iter().any(|k| p.get(*k).is_some()) {
        return None;
    }
    let points = |k: &str| -> Option<Vec<[f64; 2]>> {
        let v = m.get(k)?.as_array()?;
        if v.len() > MAX_STORED_VERTS {
            return None;
        }
        v.iter().map(|q| serde_json::from_value::<[f64; 2]>(q.clone()).ok()).collect()
    };
    let (verts, deformed) = (points("verts")?, points("deformed")?);
    let tris = m.get("tris")?.as_array()?;
    if tris.len() > 2 * MAX_STORED_VERTS {
        return None;
    }
    let tris: Vec<[usize; 3]> = tris.iter().map(|t| serde_json::from_value(t.clone()).ok()).collect::<Option<_>>()?;
    Some((PuppetMesh { verts, tris, spacing: 0.0 }, deformed))
}

/// `params` of smart filter `command` on `sm`, without a stored Puppet Warp mesh made for another
/// placement than `sm`'s (`mesh.placement`, recorded on import): a mesh in document pixels doesn't
/// fit a smart object moved, transformed or warped since, so its pins are solved instead.
pub fn placed_puppet_params<'a>(command: &str, params: &'a Value, sm: &photocraft_doc::SmartObject) -> std::borrow::Cow<'a, Value> {
    let stale = command == PUPPET_SMART && params.get("mesh").is_some_and(|m| m.get("placement") != Some(&sm.placement_json()));
    if !stale {
        return std::borrow::Cow::Borrowed(params);
    }
    let mut p = params.clone();
    if let Some(o) = p.as_object_mut() {
        o.remove("mesh");
    }
    std::borrow::Cow::Owned(p)
}

/// Perspective Warp params (planes, after the optional straighten).
pub fn perspective_params(cmd: &str, p: &Value) -> Result<Vec<Plane>> {
    let mut planes: Vec<Plane> = match p.get("planes") {
        Some(v) => serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("bad `planes` (each {{\"src\":[4×[x,y]],\"dst\":[4×[x,y]]}}): {e}")))?,
        None => return Err(bad(cmd, "pass `planes`: [{\"src\":[[x,y]×4],\"dst\":[[x,y]×4]}]")),
    };
    if planes.is_empty() {
        return Err(bad(cmd, "`planes` is empty"));
    }
    if planes.iter().any(|q| q.src.iter().chain(&q.dst).flatten().any(|v| !v.is_finite())) {
        return Err(bad(cmd, "plane corners must be finite"));
    }
    if let Some(s) = p.get("straighten").and_then(Value::as_str) {
        let mode = Straighten::parse(s).ok_or_else(|| bad(cmd, format!("unknown straighten \"{s}\" (horizontal|vertical|auto)")))?;
        straighten(&mut planes, mode);
    }
    if PerspectiveMap::new(&planes).is_none() {
        return Err(bad(cmd, "a plane is degenerate (its corners must form a quad)"));
    }
    Ok(planes)
}

fn interp(p: &Value) -> Interp {
    Interp::parse(p.get("interpolation").and_then(Value::as_str).unwrap_or("bicubic"))
}

// ---------- pixel operations ----------

/// Rows [`mix_by_selection`] reads, blends and writes at a time, checking for a cancel before each.
const MIX_BAND_ROWS: i32 = 64;

/// Tiles [`mix_by_selection`] prunes between cancel checks.
const MIX_PRUNE_TILES: usize = 64;

/// Mixes `new` over `old` by the selection's coverage (premultiplied when there is alpha).
///
/// Where the selection covers nothing the result is `old`, so only the part of the content
/// bounds the selection reaches is blended into a copy of `old`: a small selection over distant
/// sparse content no longer expands the empty space between them. Refused, before any pixel is
/// read, when that part would still pass the working budget. Works in bands of
/// [`MIX_BAND_ROWS`] rows: each band reads its rows of both inputs, blends them and writes them
/// into the result, so no full-area buffer is held. Checks `ctl` before the first band, before
/// each band and between batches of the final prune; `Err(Cancelled)` once it is cancelled (#210).
fn mix_by_selection(old: &Surface, new: &Surface, sel: &Surface, ctl: &Interrupt) -> Result<Surface> {
    let cancelled = || if ctl.cancelled() { Err(EngineError::Cancelled) } else { Ok(()) };
    cancelled()?;
    let content = old.content_bounds().union(&new.content_bounds());
    // Outside its tiles the selection's coverage is its default: an empty default lets the
    // blend keep to the selection's bounds.
    let sel_default_empty = sel.default_pixel().first().is_none_or(|v| *v <= 0.0);
    let area = if sel_default_empty { content.intersect(&sel.content_bounds()) } else { content };
    if area.is_empty() {
        return Ok(old.clone());
    }
    let fmt = old.format();
    let n = fmt.channels();
    // Refuses what it refused before banding, so the refusal doesn't change; the bands no longer
    // hold the three full-area f32 buffers this budget was sized for.
    crate::allocation::check_dense(area, (n as u64).saturating_mul(12), "blending Liquify through the selection")?;
    // Shares `old`'s tiles until a band writes to them.
    let mut out = old.clone();
    let aw = area.width() as usize;
    let (mut o, mut w, mut r) = (Vec::new(), Vec::new(), Vec::new());
    let mut y0 = area.y0;
    while y0 < area.y1 {
        cancelled()?;
        let band = Rect::new(area.x0, y0, area.x1, y0.saturating_add(MIX_BAND_ROWS).min(area.y1));
        old.read_region_into(band, &mut o);
        new.read_region_into(band, &mut w);
        r.clear();
        r.resize(o.len(), 0.0f32);
        for (i, ((op, np), rp)) in o.chunks_exact(n).zip(w.chunks_exact(n)).zip(r.chunks_exact_mut(n)).enumerate() {
            let k = sel.sample_channel(band.x0 + (i % aw) as i32, band.y0 + (i / aw) as i32, 0).clamp(0.0, 1.0);
            if !fmt.alpha {
                for c in 0..n {
                    rp[c] = op[c] + (np[c] - op[c]) * k;
                }
                continue;
            }
            let a = n - 1;
            let oa = op[a] + (np[a] - op[a]) * k;
            rp[a] = oa;
            for c in 0..a {
                let pm = op[c] * op[a] + (np[c] * np[a] - op[c] * op[a]) * k;
                rp[c] = if oa > 0.0 { (pm / oa).clamp(0.0, 1.0) } else { 0.0 };
            }
        }
        out.write_region(band, &r);
        y0 = band.y1;
    }
    let mut cursor = out.prune_cursor();
    loop {
        cancelled()?;
        if out.prune_batch(&mut cursor, MIX_PRUNE_TILES) {
            return Ok(out);
        }
    }
}

/// Liquifies a surface over `canvas` (the field's extent).
pub fn liquify_surface(surf: &Surface, strokes: &[LiquifyStroke], cell: f64, canvas: Rect) -> Surface {
    let field = LiquifyField::from_strokes(canvas, cell, strokes);
    apply_liquify(surf, &field)
}

/// Puppet-warps a surface's content; `None` when the result would span more than
/// [`photocraft_algo::puppet::MAX_WARP_PIXELS`].
pub fn puppet_surface(surf: &Surface, w: &PuppetWarp, interp: Interp) -> Option<Surface> {
    puppet_surface_with(surf, w, interp, &Interrupt::NONE).ok().flatten()
}

/// [`puppet_surface`], checking `ctl` around the solve and per destination tile while drawing;
/// `Err(Cancelled)` once it is cancelled.
pub fn puppet_surface_with(surf: &Surface, w: &PuppetWarp, interp: Interp, ctl: &Interrupt) -> Result<Option<Surface>> {
    let b = surf.content_bounds();
    if w.is_identity() || b.is_empty() {
        return Ok(Some(surf.clone()));
    }
    let warped = puppet_warp_with_mask_with(surf, b, w, interp, None, ctl).map_err(|_| EngineError::Cancelled)?;
    Ok(warped.map(|(out, _)| out))
}

/// Perspective-warps a surface's content.
pub fn perspective_surface(surf: &Surface, planes: &[Plane], interp: Interp) -> Surface {
    perspective_surface_with(surf, planes, interp, &Interrupt::NONE).ok().flatten().unwrap_or_else(|| surf.clone())
}

/// [`perspective_surface`], checking `ctl` per destination tile; `None` once it is cancelled.
pub fn perspective_surface_with(surf: &Surface, planes: &[Plane], interp: Interp, ctl: &Interrupt) -> Result<Option<Surface>> {
    let b = surf.content_bounds();
    if PerspectiveMap::is_identity(planes) || b.is_empty() {
        return Ok(Some(surf.clone()));
    }
    let Some(m) = PerspectiveMap::new(planes) else { return Ok(Some(surf.clone())) };
    Ok(warp_mesh_surface_checked(surf, b, &|x, y| m.map(x, y), Fold::Rows, interp, Outline::Antialiased, ctl)?)
}

/// Smart-filter hook: re-applies a stored Liquify / Puppet / Perspective Warp to a rendered
/// smart object (`None` for other ids).
pub fn apply_to_surface(id: &str, params: &Value, surf: &Surface, canvas: Rect) -> Option<Surface> {
    // Nothing cancels `Interrupt::NONE`, so the warp always completes.
    apply_to_surface_with(id, params, surf, canvas, &Interrupt::NONE).map(|r| r.unwrap_or_else(|_| surf.clone()))
}

/// [`apply_to_surface`] under the replaying job's `ctl` (#210): the warp checks it as it goes and
/// gives `Some(Err(Cancelled))` once it is cancelled, so Cancel reaches a smart object's
/// re-render mid-warp as it reaches a pixel layer's.
pub fn apply_to_surface_with(id: &str, params: &Value, surf: &Surface, canvas: Rect, ctl: &Interrupt) -> Option<Result<Surface>> {
    let cancelled = || if ctl.cancelled() { Err(EngineError::Cancelled) } else { Ok(()) };
    match id {
        LIQUIFY => {
            let (strokes, cell) = liquify_params(id, params, canvas).ok()?;
            let Some(field) = LiquifyField::from_strokes_with(canvas, cell, &strokes, ctl) else { return Some(Err(EngineError::Cancelled)) };
            Some(cancelled().and_then(|()| apply_liquify_with(surf, &field, ctl).ok_or(EngineError::Cancelled)))
        }
        // A stored warp too far to render leaves the smart object as it is (#1019).
        PUPPET | PUPPET_SMART => {
            // A mesh stored with the filter (from a Photoshop file) is drawn as it is; one that
            // can't be drawn leaves the pins to solve.
            let b = surf.content_bounds();
            if let Some((mesh, deformed)) = stored_puppet_mesh(params).filter(|_| !b.is_empty()) {
                match warp_with_mesh_with(surf, b, &mesh, &deformed, interp(params), ctl) {
                    Err(_) => return Some(Err(EngineError::Cancelled)),
                    Ok(Some(out)) => return Some(Ok(out)),
                    Ok(None) => {}
                }
            }
            let w = puppet_params(id, params).ok()?;
            Some(puppet_surface_with(surf, &w, interp(params), ctl).map(|out| out.unwrap_or_else(|| surf.clone())))
        }
        PERSPECTIVE | PERSPECTIVE_SMART => {
            let planes = perspective_params(id, params).ok()?;
            Some(perspective_surface_with(surf, &planes, interp(params), ctl).and_then(|s| s.ok_or(EngineError::Cancelled)))
        }
        _ => None,
    }
}

// ---------- commands ----------

fn target(s: &Session, p: &Value) -> Result<LayerId> {
    crate::commands::layer_param(s, p)
}

/// Whether the selection is more than one layer for Puppet Warp, Perspective Warp and
/// Content-Aware Scale: several plain layers, a group plus a layer (not the Background), or a layer
/// with a linked partner. A group alone, or with the Background, is not measured and stays allowed.
pub fn several_layers_selected(doc: &Document, selected: &[LayerId]) -> bool {
    let layers: Vec<&Layer> = selected.iter().filter_map(|id| doc.layer(*id)).collect();
    if layers.len() > 1 && layers.iter().all(|l| !l.is_group()) {
        return true;
    }
    if layers.len() > 1 && layers.iter().any(|l| l.is_group()) && layers.iter().any(|l| !l.is_group() && !doc.is_background(l.id)) {
        return true;
    }
    layers.iter().any(|l| !l.is_group() && l.link_group.is_some_and(|g| doc.walk().iter().any(|(_, _, o)| o.id != l.id && o.link_group == Some(g))))
}

pub(crate) fn one_layer_distort(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if several_layers_selected(&d.doc, d.selected_layers()) {
        return Err("select a single layer: this command works on one layer at a time".into());
    }
    Ok(())
}

/// Does the call name its own `"layer"`? Puppet Warp, Perspective Warp and Content-Aware Scale
/// then act on that layer whatever else is selected, as the commit of an open session does.
pub(crate) fn names_layer(p: &Value) -> bool {
    p.get("layer").is_some_and(|l| !l.is_null())
}

const CONTENT_AWARE_SCALE: &str = "edit.contentAwareScale";

/// The precondition of Puppet / Perspective Warp / Content-Aware Scale for a call that names its
/// `"layer"`: the selection no longer matters and the kind is that of the named layer, which is
/// the one the command acts on. `None` for other commands or calls without a layer.
pub(crate) fn named_layer_enabled(id: &str, s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    if !(matches!(id, PUPPET | PERSPECTIVE | CONTENT_AWARE_SCALE) && names_layer(p)) {
        return None;
    }
    Some(target(s, p).map_err(|e| e.to_string()).and_then(|layer| match id {
        CONTENT_AWARE_SCALE => crate::edit_menu_cmds::content_aware_scale_layer(s, layer).map(|_| ()),
        PERSPECTIVE => pixel_layer_kind_of(s, layer, "layer").and_then(|()| perspective_selection(s, layer)),
        _ => pixel_layer_kind_of(s, layer, "layer"),
    }))
}

fn pixel_layer(s: &Session) -> std::result::Result<(), String> {
    one_layer_distort(s)?;
    pixel_layer_kind(s)
}

/// Puppet Warp without a named layer: also not on a pixel layer with Lock all, nor on a pixel layer or smart object
/// hidden by its own eye (#29665), as the menu greys it. A lock or eye of its group was not measured. An open session
/// commits by naming its layer.
fn puppet_layer(s: &Session) -> std::result::Result<(), String> {
    pixel_layer(s)?;
    let Some(layer) = s.active().and_then(|d| d.doc.layer(d.active_layer?)) else { return Ok(()) };
    if crate::transform_cmds::hidden_blocks_transform(layer) {
        return Err(crate::transform_cmds::HIDDEN_LAYER.into());
    }
    if layer.locks.all && matches!(layer.content, LayerContent::Raster(_)) {
        return Err(format!("the layer \"{}\" is locked", layer.name));
    }
    Ok(())
}

fn pixel_layer_kind(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    pixel_layer_kind_of(s, id, "active layer")
}

/// `id` is a pixel layer or a smart object with a rendered cache; `who` names it in the refusal.
fn pixel_layer_kind_of(s: &Session, id: LayerId, who: &str) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    match &d.doc.layer(id).ok_or("no active layer")?.content {
        LayerContent::Raster(_) => Ok(()),
        LayerContent::Smart(sm) if sm.cache.is_some() => Ok(()),
        other => Err(format!("needs a pixel layer or smart object ({who} is {} {} layer)", other.article(), other.kind_name())),
    }
}

fn smart_layer(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    match d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Smart(_)) => Ok(()),
        _ => Err("the active layer is not a smart object".into()),
    }
}

/// Perspective Warp warps a pixel layer whole, whatever the selection, but is unavailable on a
/// smart object while there is a selection, as in the reference application (#25055).
fn perspective_selection(s: &Session, id: LayerId) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.selection.is_some() && matches!(d.doc.layer(id).map(|l| &l.content), Some(LayerContent::Smart(_))) {
        return Err("Perspective Warp can't be used on a smart object while there is a selection: deselect first".into());
    }
    Ok(())
}

fn active_perspective_selection(s: &Session) -> std::result::Result<(), String> {
    let id = s.active().and_then(|d| d.active_layer).ok_or("no active layer")?;
    perspective_selection(s, id)
}

fn check_locks(l: &Layer, group: Locks, position: bool) -> Result<()> {
    let locks = l.locks.union(group);
    if locks.all || locks.pixels || (position && locks.position) {
        return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)));
    }
    Ok(())
}

/// Deforms a linked layer mask the same way, limited to the selection when there is one.
type MaskFn = Option<Box<dyn Fn(&Surface, Option<&Surface>, &Interrupt) -> Result<Surface> + Send>>;
/// Deforms a layer's pixels (with the selection and canvas); `None` when they would not change.
/// A warp that carries the selection along leaves the moved one in its place.
/// An `Err` leaves the layer as it was.
type LayerFn = Box<dyn Fn(&Surface, &mut Option<Surface>, Rect, &Interrupt) -> Result<Option<Surface>> + Send>;
/// Work run on the worker before a smart object records its smart filter (Liquify measures its
/// field there for the result).
type SmartFn = Option<Box<dyn FnOnce(&Interrupt) -> Result<()> + Send>>;

/// Whether `cmd` deforms the mask or channel `p` targets instead of the layer, as in Photoshop:
/// Liquify a layer mask, alpha channel or the Quick Mask (#10457), Puppet Warp a layer mask (Adobe
/// documents it on layer masks). Perspective Warp and the smart-object warps ignore a target, and
/// a smart object's filter mask takes none of them: Liquify adds a smart filter there, as from the
/// menu (`follows_filter_mask`).
fn follows_target(cmd: &str, p: &Value) -> bool {
    use crate::channel_cmds::Target;
    match crate::channel_cmds::target_of(p) {
        Target::Pixels | Target::FilterMask => false,
        Target::Mask => cmd == LIQUIFY || cmd == PUPPET,
        _ => cmd == LIQUIFY,
    }
}

/// `out`, a deformed mask or channel, in the format of `like`, the surface it was made from. A
/// warp that lifts the values with an alpha (Puppet Warp's) leaves the area it vacated at the
/// mask's default value, as a linked mask moved with its layer does (`render_mask`).
fn onto_default(out: Surface, like: &Surface) -> Result<Surface> {
    let fmt = like.format();
    if out.format() == fmt {
        return Ok(out);
    }
    if fmt.channels() != 1 || out.format() != PixelFormat::new(fmt.mode, fmt.sample, true) {
        return Err(EngineError::Other("the deformed mask has an unexpected format".into()));
    }
    let default = like.default_pixel().first().copied().unwrap_or(0.0);
    let mut flat = Surface::with_default(fmt, &[default]);
    let b = out.content_bounds();
    if !b.is_empty() {
        let px = crate::allocation::read_region(&out, b, "flattening a deformed mask")?;
        let mut v = crate::allocation::filled(px.len() / 2, 0.0, "flattening a deformed mask")?;
        for (d, p) in v.iter_mut().zip(px.as_chunks::<2>().0) {
            *d = p[0] * p[1] + default * (1.0 - p[1]);
        }
        flat.try_write_region(b, &v)?;
    }
    flat.prune();
    Ok(flat)
}

/// Shared driver: a smart object records `cmd` as a smart filter; a pixel layer is edited in
/// place by `f(surface, selection)`. A background job when started with `Session::start` (#210):
/// the edit runs on a worker against a copy of the document, with progress, and can be
/// cancelled; its result applies as one undo step. When `f` changes nothing there is no step
/// (`changed: false`). `smart` runs on the worker before a smart filter is recorded. `finish`
/// completes the command's result.
#[allow(clippy::too_many_arguments)]
fn run_on_layer(
    s: &mut Session,
    cmd: &str,
    label: &str,
    p: &Value,
    moves: bool,
    f: LayerFn,
    mask: MaskFn,
    smart: SmartFn,
    finish: impl FnOnce(Value) -> Value + Send + 'static,
) -> Result<Value> {
    let id = target(s, p)?;
    let colors = crate::color_channels::target(s, p)?.is_some();
    let mut params = p.clone();
    if let Value::Object(m) = &mut params {
        m.remove("layer");
    }
    let base = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    // Liquify and Puppet Warp deform a targeted mask or channel instead of the layer (#10457).
    let on_channel = follows_target(cmd, p).then(|| p.clone());
    let (cmd, name, step) = (cmd.to_string(), label.to_string(), label.to_string());
    // `jobs::edit_job` without its unconditional step: the worker's copy comes back only when
    // the layer changed (as `edit_job`, inline for `execute` and on the web).
    crate::jobs::run(
        s,
        label,
        true,
        move |ctx| {
            ctx.check()?;
            let mut doc = (*base).clone();
            let canvas = doc.bounds();
            let mut selection = doc.selection.clone();
            if let Some(target) = &on_channel {
                let Some(surf) = crate::channel_cmds::channel_surface_for_filter(&mut doc, Some(id), target)? else { return Ok(None) };
                let Some(out) = ctx.stage(0.0, 1.0, &name, |ctl| f(surf, &mut selection, canvas, ctl))? else {
                    return Ok(None);
                };
                ctx.check()?;
                *surf = onto_default(out, surf)?;
                return Ok(Some(doc));
            }
            let group = crate::transform_cmds::group_locks(&doc, id);
            // A Background gains transparency when the distortion moves pixels (as in Photoshop).
            if moves && !colors {
                crate::extra_cmds::background_to_layer(&mut doc, id);
            }
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            if let LayerContent::Smart(_) = l.content {
                // As filters do: a pixel or full lock refuses the smart filter (the position lock
                // doesn't, since the smart object itself stays put).
                check_locks(l, group, false)?;
                let sf = SmartFilter { command: cmd, params, blend: photocraft_color::BlendMode::Normal, opacity: 1.0, visible: true };
                ctx.stage(0.0, 1.0, &name, |ctl| {
                    if let Some(smart) = smart {
                        smart(ctl)?;
                    }
                    // The job's context, so Cancel and progress reach the re-render.
                    crate::smart_cmds::add_smart_filter_in(&mut doc, id, sf, selection.as_ref(), ctx)
                })?;
                return Ok(Some(doc));
            }
            check_locks(l, group, moves && !colors)?;
            let LayerContent::Raster(surf) = &mut l.content else {
                return Err(EngineError::Other(format!("{name} needs a pixel layer (rasterize it first)")));
            };
            let Some(out) = ctx.stage(0.0, 0.9, &name, |ctl| f(surf, &mut selection, canvas, ctl))? else {
                return Ok(None);
            };
            ctx.check()?;
            // A linked layer mask follows a geometric warp, only where the pixels moved (#3083).
            let moved_mask = match (&mask, l.mask.as_ref()) {
                (Some(mf), Some(m)) if !colors && m.linked => Some(ctx.stage(0.9, 1.0, &name, |ctl| mf(&m.surface, selection.as_ref(), ctl))?),
                _ => None,
            };
            ctx.check()?;
            *surf = out;
            if let (Some(moved), Some(m)) = (moved_mask, l.mask.as_mut()) {
                m.surface = moved;
            }
            if !colors {
                doc.selection = selection;
            }
            Ok(Some(doc))
        },
        move |s, doc: Option<Document>| {
            let changed = doc.is_some();
            if let Some(doc) = doc {
                s.edit(&step, move |d, _| {
                    *d = doc;
                    Ok(())
                })?;
            }
            Ok(finish(json!({"layer": id.0, "changed": changed})))
        },
    )
}

fn liquify(s: &mut Session, p: &Value) -> Result<Value> {
    let canvas = s.active().ok_or(EngineError::NoDocument)?.doc.bounds();
    let (strokes, cell) = liquify_params(LIQUIFY, p, canvas)?;
    let id = target(s, p)?;
    if strokes.is_empty() {
        return Ok(json!({"layer": id.0, "changed": false}));
    }
    let t0 = Stopwatch::start();
    // The field is built on the worker with the warp: replaying the strokes over a large canvas
    // takes a while. Its largest displacement comes back with the result. A smart object's
    // filter builds its own field when it renders, so for the result it is measured on the
    // worker too, before the filter is recorded.
    let found: Arc<OnceLock<f32>> = Arc::default();
    let report = found.clone();
    let measured = found.clone();
    let smart_strokes = strokes.clone();
    run_on_layer(
        s,
        LIQUIFY,
        "Liquify",
        p,
        false,
        Box::new(move |surf, sel, _, ctl| {
            // Checked before the field is allocated and between strokes, so Cancel stops the
            // replay instead of waiting for the rest of the strokes.
            let field = LiquifyField::from_strokes_with(canvas, cell, &strokes, ctl).ok_or(EngineError::Cancelled)?;
            let _ = report.set(field.max_displacement());
            if field.is_identity() {
                return Ok(None);
            }
            let out = apply_liquify_with(surf, &field, ctl).ok_or(EngineError::Cancelled)?;
            Ok(Some(match sel {
                Some(sel) => mix_by_selection(surf, &out, sel, ctl)?,
                None => out,
            }))
        }),
        None,
        Some(Box::new(move |ctl: &Interrupt| {
            let field = LiquifyField::from_strokes_with(canvas, cell, &smart_strokes, ctl).ok_or(EngineError::Cancelled)?;
            if ctl.cancelled() {
                return Err(EngineError::Cancelled);
            }
            let _ = measured.set(field.max_displacement());
            Ok(())
        })),
        move |mut r| {
            if let Some(max) = found.get() {
                r["maxDisplacement"] = json!(max);
            }
            r["ms"] = json!(t0.ms());
            r
        },
    )
}

/// Lifts the selected pixels (when there is a selection), deforms them with `f` and puts them
/// back over the rest; without a selection deforms the whole surface. `canvas` counts only with a
/// selection: given for a layer's pixels, `None` for a mask's.
fn deform_selected(
    cmd: &str,
    label: &str,
    surf: &Surface,
    sel: Option<&Surface>,
    canvas: Option<Rect>,
    f: impl FnOnce(&Surface) -> Result<Surface>,
) -> Result<Surface> {
    match sel {
        Some(sel) => {
            let (lifted, mut rest) = match canvas {
                Some(canvas) => crate::transform_cmds::split_layer_pixels(surf, sel, canvas)?,
                None => crate::transform_cmds::split_selected(surf, sel)?,
            };
            if lifted.content_bounds().is_empty() {
                return Err(bad(cmd, format!("Could not use {label} because the selected area is empty.")));
            }
            let moved = f(&lifted)?;
            crate::transform_cmds::composite_over(&mut rest, &moved);
            rest.prune();
            Ok(rest)
        }
        None => {
            let fmt = surf.format();
            let src = if fmt.alpha { surf.clone() } else { surf.convert(PixelFormat::new(fmt.mode, fmt.sample, true)) };
            f(&src)
        }
    }
}

/// The same linked raster mask coverage feeds the live Puppet Warp texture and both mesh builders.
/// Work one populated source tile at a time so sparse layers don't allocate their whole extent.
pub fn puppet_masked_source(src: &Surface, layer: &Layer) -> Result<Surface> {
    let Some(mask) = layer.mask.as_ref().filter(|m| m.linked && m.enabled) else { return Ok(src.clone()) };
    if mask.surface.tile_count() == 0 && mask.value(0, 0) >= 1.0 {
        return Ok(src.clone());
    }
    let generation = photocraft_raster::spill::read_error_generation();
    let bounds = src.content_bounds();
    let feathered = puppet_feathered_mask(mask, bounds)?;
    let fmt = src.format();
    let alpha = fmt.mode.color_channels();
    let mut out = Surface::new(PixelFormat { alpha: true, ..fmt });
    let mut coverage = Vec::new();
    for (tile, _) in src.tiles() {
        let area = tile.rect().intersect(&bounds);
        if area.is_empty() {
            continue;
        }
        if let Some(feathered) = &feathered {
            feathered.read_region_into(area, &mut coverage);
        } else {
            mask.values_into(area, &mut coverage);
        }
        if coverage.iter().all(|&v| v <= 0.0) {
            continue;
        }
        let pixels = src.try_read_region(area)?;
        let mut masked = crate::allocation::capacity(coverage.len() * (alpha + 1), "Puppet Warp masked pixels")?;
        for (pixel, &weight) in pixels.chunks_exact(fmt.channels()).zip(&coverage) {
            let a = pixel.get(alpha).copied().unwrap_or(1.0) * weight;
            if a > 0.0 {
                masked.extend_from_slice(&pixel[..alpha]);
                masked.push(a);
            } else {
                masked.resize(masked.len() + alpha + 1, 0.0);
            }
        }
        out.try_write_region(area, &masked)?;
    }
    out.prune();
    // This also runs before creating the UI preview, outside the engine job's spill guard.
    let scratch_error = photocraft_raster::AllocationError::ScratchRead;
    photocraft_raster::spill::check_since(generation).map_err(scratch_error)?;
    src.scratch_health().map_err(scratch_error)?;
    mask.surface.scratch_health().map_err(scratch_error)?;
    if let Some(feathered) = &feathered {
        feathered.scratch_health().map_err(scratch_error)?;
    }
    out.scratch_health().map_err(scratch_error)?;
    Ok(out)
}

fn puppet_feathered_mask(mask: &photocraft_doc::LayerMask, bounds: Rect) -> Result<Option<Surface>> {
    use photocraft_vector::feather::{feather_sigma, grow};
    let sigma = feather_sigma(mask.feather);
    if sigma <= 0.0 {
        return Ok(None);
    }
    // Sample the halo around the raster too: the blur must see nearby painted mask pixels
    // instead of repeating the clipped raster-edge value.
    photocraft_compose::masks::checked_feathered_pixel_mask(mask, grow(bounds, sigma))
        .map_err(|error| EngineError::Other(format!("Puppet Warp cannot compute the feathered linked mask: {error}")))
}

/// Subtract alpha weighted by the mesh footprint. Feathering can also change coverage
/// over stationary pixels beyond the mesh, inside the supplied support bounds.
fn puppet_subtract(
    src: &mut Surface,
    footprint: &Surface,
    feather_support: Option<Rect>,
    ctl: &Interrupt,
    amount: impl Fn(i32, i32, f32) -> f32,
) -> Result<()> {
    let bounds = src.content_bounds();
    let channels = src.format().channels();
    let alpha = channels - 1;
    let mut tiles = if feather_support.is_some() {
        crate::allocation::capacity(src.tile_count(), "Puppet Warp feather support")?
    } else {
        crate::allocation::capacity(footprint.tile_count(), "Puppet Warp footprint")?
    };
    let area = if let Some(support) = feather_support {
        tiles.extend(src.tiles().filter(|(tile, _)| !tile.rect().intersect(&support).is_empty()).map(|(&tile, _)| tile));
        bounds.intersect(&support)
    } else {
        tiles.extend(footprint.tiles().filter(|(tile, _)| src.tile(**tile).is_some()).map(|(&tile, _)| tile));
        bounds
    };
    for tile in tiles {
        ctl.check().map_err(|_| EngineError::Cancelled)?;
        let area = tile.rect().intersect(&area);
        if area.is_empty() {
            continue;
        }
        let w = area.width() as usize;
        let cover = footprint.try_read_region(area)?;
        let mut pixels = src.try_read_region(area)?;
        for (i, (pixel, coverage)) in pixels.chunks_exact_mut(channels).zip(cover.as_chunks::<2>().0).enumerate() {
            let weight = if coverage[1] <= 0.0 && feather_support.is_some() { 1.0 } else { coverage[1] };
            if weight <= 0.0 || pixel[alpha] <= 0.0 {
                continue;
            }
            let (x, y) = (area.x0 + (i % w) as i32, area.y0 + (i / w) as i32);
            let a = pixel[alpha];
            pixel[alpha] = (a - weight * amount(x, y, a)).max(0.0);
            if pixel[alpha] <= 0.0 {
                pixel.fill(0.0);
            }
        }
        src.try_write_region(area, &pixels)?;
    }
    Ok(())
}

fn puppet(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    if cmd == PUPPET && !names_layer(p) {
        one_layer_distort(s).map_err(EngineError::Other)?;
    }
    let w = puppet_params(cmd, p)?;
    let id = target(s, p)?;
    let smart = matches!(s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content), Some(LayerContent::Smart(_)));
    if w.is_identity() && !smart {
        return Ok(json!({"layer": id.0, "changed": false}));
    }
    let it = interp(p);
    let name = cmd.to_string();
    // A linked layer mask moves with the pixels on the same mesh (#4910): the layer's warp
    // solves the mesh once and leaves the moved mask here for the mask step. A targeted mask is
    // warped by itself.
    let layer = s.active().and_then(|d| d.doc.layer(id));
    let on_mask = follows_target(cmd, p);
    let carries = !on_mask && crate::color_channels::target(s, p)?.is_none();
    let linked = layer.and_then(|l| l.mask.as_ref()).filter(|m| m.linked && carries).map(|m| m.surface.clone());
    let masked_layer = layer.filter(|l| carries && l.mask.as_ref().is_some_and(|m| m.linked && m.enabled)).cloned();
    let moved_mask: Arc<Mutex<Option<Surface>>> = Arc::default();
    let left = moved_mask.clone();
    let layer_fn: LayerFn = Box::new(move |surf, sel, canvas, ctl| {
        let too_far = || bad(&name, "the pins stretch the content too far: the result would cover more than 2^30 pixels");
        if let Some((layer, mask)) = masked_layer.as_ref().and_then(|layer| layer.mask.as_ref().map(|mask| (layer, mask))) {
            let fmt = surf.format();
            let mut rest = surf.try_convert(PixelFormat { alpha: true, ..fmt })?;
            let piece = match sel {
                Some(sel) => crate::transform_cmds::split_layer_pixels(surf, sel, canvas)?.0,
                None => rest.clone(),
            };
            let bounds = piece.content_bounds();
            if bounds.is_empty() {
                return Err(bad(&name, "Could not use Puppet Warp because the selected area is empty."));
            }
            let mesh_src = puppet_masked_source(&piece, layer)?;
            if mesh_src.content_bounds().is_empty() {
                return Err(bad(&name, "the linked mask leaves no visible pixels to warp"));
            }
            let warp = puppet_warp_with_mesh_source(&piece, bounds, &w, it, Some(&mask.surface), Some(&mesh_src), ctl)
                .map_err(|_| EngineError::Cancelled)?
                .ok_or_else(too_far)?;
            let Some([source, destination]) = warp.footprints else { return Ok(None) };
            // Start with the full raster, not the two selection shares composited together.
            // Only the share actually lifted by the source mesh is subtracted.
            puppet_subtract(&mut rest, &source, None, ctl, |x, y, a| sel.as_ref().map_or(a, |s| a.min(s.sample_channel(x, y, 0).max(0.0))))?;
            // Only compensate where the moved mask reveals more of the destination. The
            // new mask multiplies the stored alpha, so retain old/new of its prior alpha
            // there. Equal or reduced mask coverage must not attenuate the raster.
            let mut after_mask = mask.clone();
            if let Some(surface) = &warp.mask {
                after_mask.surface = surface.clone();
            }
            let bounds = rest.content_bounds();
            let before_feather = puppet_feathered_mask(mask, bounds)?;
            let after_feather = puppet_feathered_mask(&after_mask, bounds)?;
            let feather_support = before_feather.as_ref().zip(after_feather.as_ref()).map(|_| {
                use photocraft_vector::feather::{feather_sigma, reach};
                let reach = reach(feather_sigma(mask.feather)) as i32;
                source.content_bounds().union(&destination.content_bounds()).inflate(reach)
            });
            puppet_subtract(&mut rest, &destination, feather_support, ctl, |x, y, a| {
                let coverage = |m: &photocraft_doc::LayerMask, feather: Option<&Surface>| {
                    feather.map_or_else(|| m.value(x, y), |s| s.sample_channel(x, y, 0)).clamp(0.0, 1.0)
                };
                let before = coverage(mask, before_feather.as_ref());
                let after = coverage(&after_mask, after_feather.as_ref());
                if after > before { a * (after - before) / after } else { 0.0 }
            })?;
            crate::transform_cmds::composite_over_checked(&mut rest, &warp.pixels, ctl)?;
            rest.prune();
            if let Some(selection) = sel.as_ref() {
                let outline = crate::float_cmds::piece_outline(&warp.pixels, selection.format().sample)?;
                *sel = (!outline.content_bounds().is_empty()).then_some(outline);
            }
            *left.lock().unwrap_or_else(PoisonError::into_inner) = warp.mask;
            return Ok(Some(rest));
        }
        let mut moved_selection = None;
        let pixels = deform_selected(&name, "Puppet Warp", surf, sel.as_ref(), (!on_mask).then_some(canvas), |x| {
            let b = x.content_bounds();
            if b.is_empty() {
                return Ok(x.clone());
            }
            let (out, mask) = puppet_warp_with_mask_with(x, b, &w, it, linked.as_ref(), ctl).map_err(|_| EngineError::Cancelled)?.ok_or_else(too_far)?;
            *left.lock().unwrap_or_else(PoisonError::into_inner) = mask;
            // The selection becomes what the moved pixels cover, as a move leaves it: its part
            // over transparent pixels goes, and soft pixels stay softly selected (#31167). Not
            // when the selection is not written back (a targeted mask or colour channel), nor
            // when the mesh is empty (the lifted pixels come back as they were). A warp with a
            // mesh moves the selection even when its pixels render the same (a sub-pixel move
            // with nearest sampling); the mesh is only rebuilt to tell, when the pixels match.
            let moved = || out != *x || !build_mesh(x, b, w.density, w.expansion).tris.is_empty();
            if let Some(sel) = sel.as_ref().filter(|_| carries && moved()) {
                moved_selection = Some(crate::float_cmds::piece_outline(&out, sel.format().sample)?);
            }
            Ok(out)
        })?;
        if moved_selection.is_some() {
            *sel = moved_selection.filter(|s| !s.content_bounds().is_empty());
        }
        Ok(Some(pixels))
    });
    let mask_fn: MaskFn = Some(Box::new(move |m, _, _| Ok(moved_mask.lock().unwrap_or_else(PoisonError::into_inner).take().unwrap_or_else(|| m.clone()))));
    run_on_layer(s, cmd, "Puppet Warp", p, true, layer_fn, mask_fn, None, |r| r)
}

fn perspective(s: &mut Session, p: &Value, cmd: &str) -> Result<Value> {
    if cmd == PERSPECTIVE && !names_layer(p) {
        one_layer_distort(s).map_err(EngineError::Other)?;
    }
    let planes = perspective_params(cmd, p)?;
    let id = target(s, p)?;
    perspective_selection(s, id).map_err(EngineError::Other)?;
    let smart = matches!(s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content), Some(LayerContent::Smart(_)));
    if PerspectiveMap::is_identity(&planes) && !smart {
        return Ok(json!({"layer": id.0, "changed": false, "planes": planes}));
    }
    let it = interp(p);
    let map = PerspectiveMap::new(&planes);
    // The whole layer and its linked mask warp, whatever the selection (#25055): the preview shows
    // the whole layer, and the reference application ignores the selection here.
    let mask_fn: MaskFn = Some(Box::new(move |m, _, ctl| {
        let Some(map) = &map else { return Ok(m.clone()) };
        warp_mesh_gray_checked(m, &|x, y| map.map(x, y), Fold::Rows, Interp::Bilinear, ctl)?.ok_or(EngineError::Cancelled)
    }));
    let warped = planes.clone();
    let name = cmd.to_owned();
    run_on_layer(
        s,
        cmd,
        "Perspective Warp",
        p,
        true,
        Box::new(move |surf, _, _, ctl| {
            deform_selected(&name, "Perspective Warp", surf, None, None, |x| perspective_surface_with(x, &warped, it, ctl)?.ok_or(EngineError::Cancelled))
                .map(Some)
        }),
        mask_fn,
        None,
        move |mut r| {
            r["planes"] = json!(planes);
            r
        },
    )
}

pub fn specs() -> Vec<CommandSpec> {
    const L: &str = r##"{"strokes":[{"tool":"forwardWarp|reconstruct|smooth|twirlCw|twirlCcw|pucker|bloat|pushLeft|freeze|thaw|lassoMask|reconstructAll","size":px=100,"density":0-100=50,"pressure":0-100=100,"rate":0-100=80,"points":[[x,y,pressure?,ms?]…] (ms: milliseconds since the previous point; a point with it follows the pointer exactly and times the stationary tools in real time, as the dialog records them),"amount":%? (twirlCcw: twirlCw reversed, what an Alt-drag with Twirl Clockwise records; reconstructAll; lassoMask: 1 freezes the polygon in points, 0 thaws it)}…],"meshSize":px? (field resolution, px per node; default 2, or 4 above 4 MP),"layer":id?} — strokes replay in order on a fresh field; a selection limits the effect; on a smart object it becomes a smart filter"##;
    const P: &str = r##"{"pins":[{"src":[x,y],"dst":[x,y],"rotate":deg?,"depth":n?}…],"mode":"rigid|normal|distort"="normal","density":"fewer|normal|more"="normal","expansion":px=2,"interpolation":"bicubic|bilinear|nearest","layer":id?} — mesh over the opaque region, as-rigid-as-possible; on a smart object it becomes a smart filter"##;
    const Q: &str = r##"{"planes":[{"src":[[x,y]×4],"dst":[[x,y]×4]}…] (corners clockwise from top-left; corners that coincide in src are linked),"straighten":"horizontal|vertical|auto"?,"interpolation":"bicubic|bilinear|nearest","layer":id?}"##;
    vec![
        CommandSpec {
            id: LIQUIFY,
            label: "Liquify…",
            menu: &["Filter"],
            shortcut: Some("Cmd+Shift+X"),
            params: L,
            enabled: crate::filters::has_filterable_layer,
            journal: true,
            run: liquify,
        },
        CommandSpec {
            id: PUPPET,
            label: "Puppet Warp",
            menu: &["Edit"],
            shortcut: None,
            params: P,
            enabled: puppet_layer,
            journal: true,
            run: |s, p| puppet(s, p, PUPPET),
        },
        CommandSpec {
            id: PUPPET_SMART,
            label: "Puppet Warp",
            menu: &[],
            shortcut: None,
            params: P,
            enabled: smart_layer,
            journal: true,
            run: |s, p| puppet(s, p, PUPPET_SMART),
        },
        CommandSpec {
            id: PERSPECTIVE,
            label: "Perspective Warp",
            menu: &["Edit"],
            shortcut: None,
            params: Q,
            enabled: |s| pixel_layer(s).and_then(|()| active_perspective_selection(s)),
            journal: true,
            run: |s, p| perspective(s, p, PERSPECTIVE),
        },
        CommandSpec {
            id: PERSPECTIVE_SMART,
            label: "Perspective Warp",
            menu: &[],
            shortcut: None,
            params: Q,
            enabled: |s| smart_layer(s).and_then(|()| active_perspective_selection(s)),
            journal: true,
            run: |s, p| perspective(s, p, PERSPECTIVE_SMART),
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "distort_selection_follows_tests.rs"]
mod distort_selection_follows_tests;

#[cfg(test)]
#[path = "distort_several_layers_refused_tests.rs"]
mod distort_several_layers_refused_tests;

#[cfg(test)]
#[path = "distort_group_or_linked_refused_tests.rs"]
mod distort_group_or_linked_refused_tests;
