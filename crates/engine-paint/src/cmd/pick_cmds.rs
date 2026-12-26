//! Move tool Auto-Select: pick the topmost visible, not fully locked layer with pixels at a canvas
//! point (Photoshop's options bar "Auto-Select: Layer | Group", ⌘-click with the Move tool, and the
//! canvas right-click layer list). Like Photoshop, Auto-Select hits a type layer anywhere inside its
//! text's bounds, so a click between letters picks the type rather than the layer under it (#2370).

use std::borrow::Cow;
use std::collections::HashMap;

use photocraft_doc::{BlendMode, Document, Layer, LayerContent, LayerId, ShapeLayer};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document".into())
}

/// Layers with visible pixels at (x, y), topmost first (hidden layers and hidden groups skipped, and
/// layers that a mask or their clipping base hides there).
pub fn layers_at(doc: &Document, x: i32, y: i32) -> Vec<LayerId> {
    layers_hit(doc, x, y, false, false)
}

/// [`layers_at`], but with `type_bounds` a type layer is hit anywhere inside the bounds of its
/// rendered text (the gaps between glyphs included), as Photoshop's Auto-Select does. With
/// `pasteboard`, a layer's own content outside the canvas is hit too, as Auto-Select does (#23499).
fn layers_hit(doc: &Document, x: i32, y: i32, type_bounds: bool, pasteboard: bool) -> Vec<LayerId> {
    // A 1×1 read at i32::MAX would be an empty rect (huge `x` params saturate there).
    if x.checked_add(1).is_none() || y.checked_add(1).is_none() {
        return Vec::new();
    }
    // Off the canvas nothing is drawn (only artboard documents show layers over the pasteboard,
    // #5712). Auto-Select still picks a layer's own pixels or shape there (#23499), but never a fill
    // layer, which covers only the canvas: a click on an empty spot of the pasteboard clears the
    // layer selection (#10665). The other users of the hit test see nothing there.
    let off_canvas = !doc.has_artboards() && !doc.bounds().contains(x, y);
    if off_canvas && !pasteboard {
        return Vec::new();
    }
    let rows = doc.walk();
    let mut out = Vec::new();
    let mut spot = Spot {
        doc,
        x,
        y,
        type_bounds,
        off_canvas,
        paints: photocraft_compose::shape_paint::ShapePaints::new(doc),
        groups: HashMap::new(),
        bases: HashMap::new(),
    };
    for (path, _, l) in rows.iter().rev() {
        // The layer and every enclosing group must be visible.
        if !(1..=path.len()).all(|n| doc.layer_at(&path[..n]).is_some_and(|a| a.visible)) {
            continue;
        }
        // An artboard clips its layers to the board (#1531): pixels past its edge aren't shown,
        // so they can't be picked. The board itself is hit anywhere on it, below its layers
        // (the walk lists them first), so the right-click list names it; Auto-Select stops there
        // and picks nothing (`pick_target`, #18150).
        let board = path.first().and_then(|i| doc.layers.get(*i)).and_then(|t| t.artboard());
        if board.is_some_and(|a| !a.rect.contains(x, y)) {
            continue;
        }
        let own = match &l.content {
            _ if l.artboard().is_some() => true,
            LayerContent::Group(_) | LayerContent::Adjustment(_) => false,
            _ => spot.content_alpha(l) > 0.0 && spot.mask(l) > 0.0,
        };
        if own && spot.reached(path) {
            out.push(l.id);
        }
    }
    out
}

/// One point of the hit test, with what is known about the groups and clipping bases there.
struct Spot<'a> {
    doc: &'a Document,
    x: i32,
    y: i32,
    type_bounds: bool,
    off_canvas: bool,
    /// Patterns that paint shapes off the canvas, converted once for every layer at the point.
    paints: photocraft_compose::shape_paint::ShapePaints<'a>,
    /// Whether a group lets its layers show here.
    groups: HashMap<LayerId, bool>,
    /// Whether a clipping base has pixels here.
    bases: HashMap<LayerId, bool>,
}

impl Spot<'_> {
    /// The alpha of a layer's own content, its masks and opacity left out.
    fn content_alpha(&self, l: &Layer) -> f32 {
        let (x, y) = (self.x, self.y);
        match &l.content {
            // Fill layers cover the canvas (their mask limits them).
            LayerContent::Fill(_) if self.off_canvas => 0.0,
            LayerContent::Fill(_) => 1.0,
            // A shape's rendered pixels stop at the canvas edge: off it, render its part there at the point in the
            // document's format, its gradients laid out in the document's frame as the cache does and a feather
            // blurred over its reach around the point.
            LayerContent::Shape(sh) if self.off_canvas => off_canvas_part(sh).map_or(0.0, |sh| {
                let r = Rect::from_xywh(x, y, 1, 1);
                let reach = photocraft_vector::feather::grow(r, photocraft_vector::feather::feather_sigma(sh.feather));
                let shape = self.paints.compile(&sh, photocraft_vector::DEFAULT_TOLERANCE, reach);
                let mut px = [[0.0f32; 4]; 1];
                shape.render(self.doc.pixel_format(), r).read_rgba_into(r, &mut px);
                px[0][3]
            }),
            // Reuse the compositor's tile-identity cache for text bounds: pointer movement must not rescan unchanged glyph pixels.
            LayerContent::Text(t) if self.type_bounds && t.cache.as_ref().is_some_and(|c| photocraft_compose::bounds::content_bounds(c).contains(x, y)) => 1.0,
            _ => match l.surface() {
                Some(s) => {
                    let mut px = [[0.0f32; 4]; 1];
                    s.read_rgba_into(Rect::from_xywh(x, y, 1, 1), &mut px);
                    px[0][3]
                }
                None => 0.0,
            },
        }
    }

    /// The layer's pixel and vector mask here as the compositor sees them: density and feather
    /// applied, all ones when a mask is disabled.
    fn mask(&self, l: &Layer) -> f32 {
        // The compositor's feathered mask ends at the canvas; past it the masks count unblurred.
        if !self.off_canvas && photocraft_compose::masks::has_feather(l) {
            return photocraft_compose::masks::feathered_value_at(l, self.doc.bounds(), self.x, self.y);
        }
        let pixel = l.mask.as_ref().map_or(1.0, |m| m.value(self.x, self.y));
        match &l.vector_mask {
            Some(vm) if pixel > 0.0 => {
                let v = photocraft_vector::CompiledVectorMask::new(vm).render_sequential(Rect::from_xywh(self.x, self.y, 1, 1));
                pixel * v.first().copied().unwrap_or(1.0)
            }
            _ => pixel,
        }
    }

    /// Whether what the layer at `path` draws here shows: the masks of the groups around it let it
    /// through, and where it (or a group around it) is clipped, the base has pixels (#27052). The
    /// layer's own pixels and masks, and that it and its groups are visible, are the caller's to check.
    fn reached(&mut self, path: &[usize]) -> bool {
        let doc = self.doc;
        let Some((&k, parent)) = path.split_last() else { return true };
        let Some(l) = doc.layer_at(path) else { return false };
        let siblings = if parent.is_empty() {
            &doc.layers[..]
        } else {
            let Some(group) = doc.layer_at(parent) else { return false };
            let open = match self.groups.get(&group.id) {
                Some(open) => *open,
                None => {
                    let open = self.mask(group) > 0.0 && self.reached(parent);
                    self.groups.insert(group.id, open);
                    open
                }
            };
            if !open {
                return false;
            }
            group.children().unwrap_or_default()
        };
        if !l.clipped {
            return true;
        }
        // A clipped run at the bottom of its list has no base: the compositor draws it unclipped.
        siblings.get(..k).and_then(|below| below.iter().rfind(|b| !b.clipped)).is_none_or(|base| self.base_shows(base))
    }

    /// Whether the clipping base `base` has pixels here. Its opacity doesn't count: a layer clipped
    /// to a base at 0 % opacity is still picked, as in the reference application, and so is one
    /// between the letters of a type base when type counts by its bounds.
    fn base_shows(&mut self, base: &Layer) -> bool {
        if !base.visible {
            return false;
        }
        if let Some(shows) = self.bases.get(&base.id) {
            return *shows;
        }
        let shows = match &base.content {
            _ if base.artboard().is_some_and(|a| !a.rect.contains(self.x, self.y)) => false,
            // These redraw what is beneath them, so their mask limits them. Where nothing is beneath
            // them either (over transparency) the clipped layer is still picked, though it draws nothing
            // there: not measured in the reference application, so kept as it was.
            LayerContent::Adjustment(_) | LayerContent::Filter(_) => self.mask(base) > 0.0,
            // Rendered as the compositor does, masks included: a gradient fades out, a group is what its
            // layers draw, and a frame's stroke lies over its mask. A board counts by what its layers
            // draw too, not by its background: the compositor clips to the layers' content.
            LayerContent::Fill(_) | LayerContent::Group(_) => {
                let mut plain = Layer {
                    opacity: 1.0,
                    fill_opacity: 1.0,
                    blend: BlendMode::Normal,
                    clipped: false,
                    effects: Default::default(),
                    excluded_channels: 0,
                    blend_if: Default::default(),
                    advanced: Default::default(),
                    ..base.clone()
                };
                if let LayerContent::Group(g) = &mut plain.content {
                    g.artboard = None;
                }
                let at = Rect::from_xywh(self.x, self.y, 1, 1);
                // A fill renders on past the canvas's bounds. That shows on a board there; without
                // boards a fill covers only the canvas, as for its own hit.
                if self.off_canvas {
                    photocraft_compose::layer_shape(self.doc, &plain, at).first().is_some_and(|a| *a > 0.0)
                } else {
                    photocraft_compose::render_layer_in(self.doc, &plain, at).px.first().is_some_and(|p| p[3] > 0.0)
                }
            }
            _ => self.content_alpha(base) > 0.0 && self.mask(base) > 0.0,
        };
        self.bases.insert(base.id, shows);
        shows
    }
}

/// The outermost group containing `id` (the layer itself when it isn't in a group). An artboard
/// is not a group here: Group mode stops at the outermost group on the board.
fn top_group(doc: &Document, id: LayerId) -> LayerId {
    let Some((path, _, _)) = doc.walk().into_iter().find(|(_, _, l)| l.id == id) else { return id };
    let depth = if path.get(..1).and_then(|p| doc.layer_at(p)).is_some_and(|t| t.artboard().is_some()) { 2 } else { 1 };
    path.get(..depth).and_then(|p| doc.layer_at(p)).map_or(id, |l| l.id)
}

/// The part of a shape that shows outside the canvas: all of it, or only its stroke when its fill shows
/// everywhere (an inverted path, or below 100 % density): such a fill covers only the canvas, like a fill layer.
fn off_canvas_part(sh: &ShapeLayer) -> Option<Cow<'_, ShapeLayer>> {
    if sh.fill.is_some() && (sh.path.inverted || (sh.density.is_finite() && sh.density < 1.0)) {
        sh.stroke.as_ref()?;
        return Some(Cow::Owned(ShapeLayer { fill: None, cache: None, ..sh.clone() }));
    }
    Some(Cow::Borrowed(sh))
}

/// The topmost selectable layer at (x, y), or its outermost group if `group` is set.
/// Type layers hit across their text bounds. Effective Lock All is skipped. Position-locked layers remain selectable.
pub fn auto_select_target(doc: &Document, x: i32, y: i32, group: bool) -> Option<LayerId> {
    pick_target(doc, x, y, group, false)
}

/// The Move tool's Auto-Select target, matching `layer.pickAt` with `moveAutoSelect` enabled.
/// Skip layers whose locks prevent the move before resolving the group.
pub fn move_auto_select_target(doc: &Document, x: i32, y: i32, group: bool) -> Option<LayerId> {
    pick_target(doc, x, y, group, true)
}

/// Choose the topmost hit eligible for selection before resolving its group. An effective Lock
/// All excludes a layer from selection here. Move Auto-Select uses the same lock check as the
/// move itself so it can pick an Indexed Color or Bitmap Background (#25482), and a Multichannel one anywhere on the
/// canvas: its picture is the inks, the row itself has no pixels to hit (#25413).
/// A board is never picked: a press on a spot of a board where no selectable layer has pixels
/// picks nothing, so the Move tool deselects every layer and moves nothing (#18150).
fn pick_target(doc: &Document, x: i32, y: i32, group: bool, move_auto_select: bool) -> Option<LayerId> {
    let is_board = |id: LayerId| doc.layer(id).is_some_and(|l| l.artboard().is_some());
    let inks = || {
        let id = doc.background().filter(|l| l.visible)?.id;
        let picks = move_auto_select && crate::layer_multi_cmds::moves_inks(doc, id) && doc.bounds().contains(x, y);
        (picks && !crate::layer_multi_cmds::locked_for_move(doc, id)).then_some(id)
    };
    let hit = layers_hit(doc, x, y, true, true).into_iter().find(|&id| {
        if is_board(id) {
            true
        } else if move_auto_select {
            !crate::layer_multi_cmds::locked_for_move(doc, id)
        } else {
            !crate::layer_multi_cmds::move_locks(doc, id).all
        }
    });
    let hit = hit.or_else(inks)?;
    if is_board(hit) {
        return None;
    }
    Some(if group { top_group(doc, hit) } else { hit })
}

/// The layers the Move tool's Show Previous / Next Layer Boundary keys step through at (x, y),
/// topmost first: the visible layers with pixels there that Auto-Select could pick (the same hit
/// test, the same locks skipped), never the Background or an artboard.
pub fn boundary_candidates(doc: &Document, x: i32, y: i32) -> Vec<LayerId> {
    layers_hit(doc, x, y, true, false)
        .into_iter()
        .filter(|id| {
            let locks = crate::layer_multi_cmds::move_locks(doc, *id);
            !locks.all && !locks.position && !doc.is_background(*id) && doc.layer(*id).is_some_and(|l| l.artboard().is_none())
        })
        .collect()
}

/// The layer the boundary box goes to from `from` among `candidates` (topmost first): `up` is one
/// layer up the stack, wrapping from the top to the bottom, else one down, wrapping from the bottom
/// to the top. A `from` that is not a candidate counts as the topmost. `None` when the next layer
/// is `active`: the active layer ends the cycle, it is never skipped.
pub fn next_boundary(candidates: &[LayerId], from: Option<LayerId>, up: bool, active: Option<LayerId>) -> Option<LayerId> {
    let n = candidates.len();
    if n == 0 {
        return None;
    }
    let at = from.and_then(|f| candidates.iter().position(|c| *c == f)).unwrap_or(0);
    let next = if up { (at + n - 1) % n } else { (at + 1) % n };
    let id = candidates[next];
    (Some(id) != active).then_some(id)
}

/// `move.showPreviousLayerBoundary` / `move.showNextLayerBoundary`: where the boundary box goes
/// from `from` at (x, y). Changes nothing; the shell shows the box and a click picks its layer.
fn boundary(s: &mut Session, p: &Value, up: bool) -> Result<Value> {
    let cmd = if up { "move.showPreviousLayerBoundary" } else { "move.showNextLayerBoundary" };
    let coord = |k: &str| {
        p.get(k)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("missing or invalid `{k}`") })
    };
    let px = |v: f64| v.floor().clamp(f64::from(i32::MIN / 2), f64::from(i32::MAX / 2)) as i32;
    let (x, y) = (px(coord("x")?), px(coord("y")?));
    let from = match p.get("from") {
        None | Some(Value::Null) => None,
        Some(v) => Some(LayerId(v.as_u64().ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "`from` must be a layer id".into() })?)),
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let candidates = boundary_candidates(&st.doc, x, y);
    let layer = next_boundary(&candidates, from, up, st.active_layer);
    Ok(json!({ "layer": layer.map(|l| l.0), "layers": candidates.iter().map(|l| l.0).collect::<Vec<_>>() }))
}

/// List the hits for a context menu or pick one layer or group. A probe leaves the selection
/// alone. A replace click on a selected member keeps the full multi-selection for dragging.
fn pick(s: &mut Session, p: &Value) -> Result<Value> {
    let x = p.get("x").and_then(Value::as_f64).ok_or_else(|| EngineError::BadParams { cmd: "layer.pickAt".into(), msg: "missing `x`".into() })?.floor() as i32;
    let y = p.get("y").and_then(Value::as_f64).ok_or_else(|| EngineError::BadParams { cmd: "layer.pickAt".into(), msg: "missing `y`".into() })?.floor() as i32;
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    // The right-click list includes type layers between glyphs, like Auto-Select.
    if p.get("list").and_then(Value::as_bool).unwrap_or(false) {
        let hits = layers_hit(&doc, x, y, true, false);
        let names: Vec<Value> = hits.iter().filter_map(|id| doc.layer(*id)).map(|l| json!({"layer": l.id.0, "name": l.name})).collect();
        return Ok(json!({ "layers": names }));
    }
    let group = p.get("target").and_then(Value::as_str) == Some("group");
    let move_auto_select = p.get("moveAutoSelect").and_then(Value::as_bool).unwrap_or(false);
    let Some(target) = pick_target(&doc, x, y, group, move_auto_select) else { return Ok(json!({ "layer": null })) };
    if p.get("select").and_then(Value::as_bool).unwrap_or(true) {
        let mode = p.get("mode").and_then(Value::as_str).unwrap_or("replace");
        // Like Photoshop, a plain click on one of several selected layers keeps them all
        // selected, so the drag that follows moves the whole selection.
        let keeps = mode == "replace" && s.active().is_some_and(|st| st.is_layer_selected(target) && st.selected_layers().len() > 1);
        if !keeps {
            s.execute("layer.select", json!({"layer": target.0, "mode": mode}))?;
        }
    }
    Ok(json!({ "layer": target.0 }))
}

/// Whether a solid-colour fill layer shows in `area` (within the canvas) through its pixel mask
/// (#28546); its own bounds are the canvas. `true` for every other layer: a pixel layer counts also
/// where its mask hides it, and other fills and a vector mask were not measured.
fn shows_through_mask(l: &photocraft_doc::Layer, canvas: Rect, area: Rect) -> bool {
    let Some(mask) = l.mask.as_ref().filter(|m| m.enabled && m.density >= 1.0) else { return true };
    if !matches!(l.content, LayerContent::Fill(photocraft_doc::Fill::Solid(_))) || l.vector_mask.is_some() {
        return true;
    }
    // With a feather the mask as the canvas shows it (the renderer's own copy), else its stored values.
    let feathered = photocraft_compose::masks::combined_mask(l, canvas);
    let shown = feathered.as_ref().unwrap_or(&mask.surface);
    area.tiles().any(|tile| shown.read_region(tile.rect().intersect(&area)).iter().any(|v| *v > 0.0))
}

/// Visible layers whose bounds touch document rect `r`, top to bottom, excluding the locked
/// Background and layers with effective All locks. A layer on an artboard counts only where the
/// board shows it. Without artboards a layer's own pixels or shape count also outside the canvas
/// (#23499), where a fill layer doesn't reach (#10665). Masks and clipping bases don't limit the
/// bounds: as in the reference application, a box over only the hidden part of a layer selects it.
/// With `group`, each counts as its outermost group (deduplicated).
pub fn layers_in_rect(doc: &Document, r: Rect, group: bool) -> Vec<LayerId> {
    layers_in_rect_with_locks(doc, r, group, false)
}

fn layers_in_rect_with_locks(doc: &Document, r: Rect, group: bool, skip_position_locked: bool) -> Vec<LayerId> {
    let mut out = Vec::new();
    let canvas = doc.bounds();
    if r.is_empty() {
        return out;
    }
    // Patterns that paint shapes off the canvas, converted once for every shape and probe tile of the box.
    let paints = photocraft_compose::shape_paint::ShapePaints::new(doc);
    for (path, _, l) in doc.walk().iter().rev() {
        // A filter layer covers the whole canvas, as an adjustment does: no marquee picks it.
        if matches!(l.content, LayerContent::Group(_) | LayerContent::Adjustment(_) | LayerContent::Filter(_))
            || doc.is_background(l.id)
            || {
                let locks = crate::layer_multi_cmds::move_locks(doc, l.id);
                locks.all || (skip_position_locked && locks.position)
            }
            || !(1..=path.len()).all(|n| doc.layer_at(&path[..n]).is_some_and(|a| a.visible))
        {
            continue;
        }
        let board = path.first().and_then(|i| doc.layers.get(*i)).and_then(|t| t.artboard()).map(|a| a.rect);
        let shown = |b: Rect| board.map_or(b, |board| b.intersect(&board));
        let mut b = shown(photocraft_compose::layer_bounds(l, canvas));
        // `layer_bounds` keeps a shape to the canvas, where it is drawn; what it draws past it (a feather or
        // miter included) is measured only when the canvas part misses the box and its reach meets it.
        if b.intersect(&r).is_empty()
            && let LayerContent::Shape(sh) = &l.content
            && let Some(part) = off_canvas_part(sh)
            && let Some(reach) = photocraft_compose::shape_bounds(&part).map(|s| s.inflate(1))
            && !shown(reach).intersect(&r).is_empty()
        {
            let px = |r: Rect| u64::from(r.width()) * u64::from(r.height());
            let drawn = if px(reach) > crate::layer_multi_cmds::SHAPE_BOUNDS_MAX_PX {
                // Too large to render whole: render it only where the box meets its reach (its gradients still laid
                // out in the document's frame, a feather blurred over its reach around there) and take that part
                // when it draws something there. For a paint that may draw, a box whose probe or total blur work
                // exceeds the cap counts as meeting it, unrendered; transparent shapes stay excluded.
                let probe = shown(reach).intersect(&r);
                probe_large_shape_draws(&part, probe, &paints, doc.pixel_format()).then_some(probe)
            } else {
                crate::layer_multi_cmds::shape_pixel_bounds_with(&part, &paints, doc.pixel_format().sample)
            };
            if let Some(drawn) = drawn.map(shown).filter(|d| !d.is_empty()) {
                b = if b.is_empty() { drawn } else { b.union(&drawn) };
            }
        }
        if b.is_empty() || b.intersect(&r).is_empty() || !shows_through_mask(l, canvas, b.intersect(&r)) {
            continue;
        }
        let id = if group { top_group(doc, l.id) } else { l.id };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// Total blurred-plane pixels a single large-shape marquee probe may rasterize across its tiles
/// before falling back to the shape's reach. Large enough for ordinary multi-tile probes (up to
/// four full-budget feather planes) while capping wide-feather grids that would otherwise blur
/// billions of pixels.
const PROBE_BLUR_MAX_PX: u64 = crate::layer_multi_cmds::SHAPE_BOUNDS_MAX_PX * 4;

/// Whether `part` (whose full reach exceeds `SHAPE_BOUNDS_MAX_PX`) draws inside `probe`.
///
/// Renders `probe` in tiles whose feather blur fits the working budget, but if the combined blurred
/// planes across all tiles would exceed `PROBE_BLUR_MAX_PX` (for example, a wide feather splitting
/// a large probe into dozens or hundreds of overlapping planes), falls back to the reach (`true`)
/// without rasterizing. Paints that cannot produce non-zero alpha in `format` always return `false`,
/// even when `probe` exceeds `SHAPE_BOUNDS_MAX_PX`.
fn probe_large_shape_draws(
    part: &photocraft_doc::ShapeLayer,
    probe: Rect,
    paints: &photocraft_compose::shape_paint::ShapePaints,
    format: photocraft_doc::PixelFormat,
) -> bool {
    // `shape_may_draw` sees a pattern paint as clear, so a shape painted with one the document holds is always probed.
    // A stroke without width or opacity draws nothing, whatever it is painted with.
    let with_pattern = part.fill.as_ref().is_some_and(|f| paints.paints_pattern(f))
        || part.stroke.as_ref().is_some_and(|s| s.width > 0.0 && s.opacity > 0.0 && paints.paints_pattern(&s.paint));
    if !(with_pattern || photocraft_vector::shape_may_draw(part, format.sample)) {
        return false;
    }
    let px = |r: Rect| u64::from(r.width()) * u64::from(r.height());
    if px(probe) > crate::layer_multi_cmds::SHAPE_BOUNDS_MAX_PX {
        return true;
    }
    let sigma = photocraft_vector::feather::feather_sigma(part.feather);
    let fits = |side: u32| {
        let g = photocraft_vector::feather::grow(Rect::from_xywh(0, 0, side, side), sigma);
        photocraft_vector::fits_feather_budget(g.width() as usize, g.height() as usize)
    };
    let mut side = probe.width().max(probe.height());
    while side > 1 && !fits(side) {
        side /= 2;
    }
    let step = i32::try_from(side).unwrap_or(i32::MAX);
    let tiles = || {
        (probe.y0..probe.y1).step_by(side as usize).flat_map(move |y| {
            (probe.x0..probe.x1).step_by(side as usize).map(move |x| Rect::new(x, y, x.saturating_add(step), y.saturating_add(step)).intersect(&probe))
        })
    };
    let mut total_blur_px = 0u64;
    for tile in tiles() {
        total_blur_px = total_blur_px.saturating_add(px(photocraft_vector::feather::grow(tile, sigma)));
        if total_blur_px > PROBE_BLUR_MAX_PX {
            return true;
        }
    }
    tiles().any(|tile| {
        let coverage = photocraft_vector::feather::grow(tile, sigma);
        let shape = paints.compile(part, photocraft_vector::DEFAULT_TOLERANCE, coverage);
        !shape.render(format, tile).covered_bounds().is_empty()
    })
}

/// `layer.selectInRect`: the Move tool's marquee with Auto-Select, dragged from an empty spot.
fn select_in_rect(s: &mut Session, p: &Value) -> Result<Value> {
    let num = |k: &str| {
        p.get(k)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .ok_or_else(|| EngineError::BadParams { cmd: "layer.selectInRect".into(), msg: format!("missing or invalid `{k}`") })
    };
    let (x, y, w, h) = (num("x")?, num("y")?, num("width")?, num("height")?);
    let px = |v: f64| v.clamp(f64::from(i32::MIN / 2), f64::from(i32::MAX / 2)) as i32;
    // A rect dragged up or left has a negative size.
    let r = Rect::new(px(x.min(x + w).floor()), px(y.min(y + h).floor()), px(x.max(x + w).ceil()), px(y.max(y + h).ceil()));
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let group = p.get("target").and_then(Value::as_str) == Some("group");
    let move_auto_select = p.get("moveAutoSelect").and_then(Value::as_bool).unwrap_or(false);
    let clear_on_empty = p.get("clearOnEmpty").and_then(Value::as_bool).unwrap_or(false);
    let hits = layers_in_rect_with_locks(&doc, r, group, move_auto_select);
    let add = match p.get("mode").and_then(Value::as_str).unwrap_or("replace") {
        "replace" => false,
        "add" => true,
        other => return Err(EngineError::BadParams { cmd: "layer.selectInRect".into(), msg: format!("unknown mode `{other}`") }),
    };
    if !hits.is_empty() || (clear_on_empty && !add) {
        let mut ids = if add { s.active().map(|st| st.selected_layers().to_vec()).unwrap_or_default() } else { Vec::new() };
        ids.extend(hits.iter().filter(|id| !ids.contains(id)).copied().collect::<Vec<_>>());
        crate::layer_multi_cmds::set_selection(s, ids, hits.first().copied(), hits.first().copied())?;
    }
    Ok(json!({ "layers": hits.iter().map(|id| id.0).collect::<Vec<_>>() }))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "layer.selectInRect",
            label: "Select Layers in Marquee",
            menu: &[],
            shortcut: None,
            params: r##"{"x":px,"y":px,"width":px,"height":px,"target":"layer|group"="layer","mode":"replace|add"="replace","moveAutoSelect":bool=false (also skip effective Position locks),"clearOnEmpty":bool=false (clear on no hits in replace mode only)} → {layers} (layers whose content touches the rect, topmost first, skipping effective All locks and Background)"##,
            enabled: has_doc,
            journal: true,
            run: select_in_rect,
        },
        CommandSpec {
            id: "move.showPreviousLayerBoundary",
            label: "Show Previous Layer Boundary",
            menu: &[],
            shortcut: None,
            params: r##"{"x":px,"y":px,"from":layer id|null (the layer the box shows now; none = the topmost)} → {layer (one layer up the stack from `from`, wrapping to the bottom; null when that is the active layer), layers (the candidates, topmost first)}"##,
            enabled: has_doc,
            journal: false,
            run: |s, p| boundary(s, p, true),
        },
        CommandSpec {
            id: "move.showNextLayerBoundary",
            label: "Show Next Layer Boundary",
            menu: &[],
            shortcut: None,
            params: r##"{"x":px,"y":px,"from":layer id|null (the layer the box shows now; none = the topmost)} → {layer (one layer down the stack from `from`, wrapping to the top; null when that is the active layer), layers (the candidates, topmost first)}"##,
            enabled: has_doc,
            journal: false,
            run: |s, p| boundary(s, p, false),
        },
        CommandSpec {
            id: "layer.pickAt",
            label: "Auto-Select Layer",
            menu: &[],
            shortcut: None,
            params: r##"{"x":px,"y":px,"target":"layer|group"="layer","select":bool=true,"mode":"replace|toggle|add"="replace","moveAutoSelect":bool=false (also skip Position locks except on Indexed Color and Bitmap Backgrounds),"list":bool=false (return visible layers at the point, including text bounds, topmost first)} → {layer} | {layers}"##,
            enabled: has_doc,
            journal: false,
            run: pick,
        },
    ]
}

#[cfg(test)]
#[path = "pick_artboard_empty_spot_tests.rs"]
mod pick_artboard_empty_spot_tests;

#[cfg(test)]
#[path = "pick_marquee_fill_mask_tests.rs"]
mod pick_marquee_fill_mask_tests;

#[cfg(test)]
#[path = "pick_board_position_lock_tests.rs"]
mod pick_board_position_lock_tests;

#[cfg(test)]
#[path = "pick_hidden_part_tests.rs"]
mod pick_hidden_part_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_topmost_layer_with_pixels() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        let a = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({"name": "B"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        // Empty B is skipped; A wins inside its square, the Background elsewhere.
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5})).unwrap()["layer"], a.0);
        assert_eq!(s.active().unwrap().active_layer, Some(a));
        assert_eq!(s.execute("layer.pickAt", json!({"x": 30, "y": 30, "select": false})).unwrap()["layer"], bg.0);
        let list = s.execute("layer.pickAt", json!({"x": 5, "y": 5, "list": true})).unwrap();
        assert_eq!(list["layers"].as_array().unwrap().len(), 2);
        // Hidden layers are ignored.
        s.execute("layer.setProps", json!({"layer": a.0, "visible": false})).unwrap();
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "select": false})).unwrap()["layer"], bg.0);
    }

    /// Two filled squares: A at (0..10), B at (20..30), both in their own layers.
    fn two_squares() -> (Session, LayerId, LayerId) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let mut ids = Vec::new();
        for (name, x) in [("A", 0), ("B", 20)] {
            s.execute("layer.new.layer", json!({"name": name})).unwrap();
            s.execute("select.rect", json!({"x": x, "y": x, "width": 10, "height": 10})).unwrap();
            s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
            ids.push(s.active().unwrap().active_layer.unwrap());
        }
        s.execute("select.deselect", json!({})).unwrap();
        (s, ids[0], ids[1])
    }

    #[test]
    fn group_target_selects_the_outermost_group() {
        let (mut s, a, _) = two_squares();
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        let inner = s.execute("layer.new.groupFromLayers", json!({"name": "Inner"})).unwrap()["layer"].as_u64().unwrap();
        let outer = s.execute("layer.new.groupFromLayers", json!({"name": "Outer"})).unwrap()["layer"].as_u64().unwrap();
        assert_ne!(inner, outer);
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "target": "group"})).unwrap()["layer"], outer);
        assert_eq!(s.active().unwrap().active_layer, Some(LayerId(outer)));
        // Layer mode reaches through the groups to the pixels.
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "target": "layer"})).unwrap()["layer"], a.0);
        // Hiding the outer group hides its layers from the pick.
        s.execute("layer.setProps", json!({"layer": outer, "visible": false})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "select": false})).unwrap()["layer"], bg.0);
    }

    #[test]
    fn a_click_on_a_selected_layer_keeps_the_multi_selection() {
        let (mut s, a, b) = two_squares();
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
        assert_eq!(s.active().unwrap().selected_layers().len(), 2);
        // Clicking A (selected) keeps both so the drag moves both.
        s.execute("layer.pickAt", json!({"x": 5, "y": 5})).unwrap();
        let st = s.active().unwrap();
        assert!(st.is_layer_selected(a) && st.is_layer_selected(b));
        // Clicking the Background (not selected) replaces the selection.
        s.execute("layer.pickAt", json!({"x": 35, "y": 5})).unwrap();
        assert_eq!(s.active().unwrap().selected_layers().len(), 1);
        assert!(!s.active().unwrap().is_layer_selected(a));
        // Shift-click (add) builds a selection up again.
        s.execute("layer.pickAt", json!({"x": 5, "y": 5})).unwrap();
        s.execute("layer.pickAt", json!({"x": 25, "y": 25, "mode": "add"})).unwrap();
        let st = s.active().unwrap();
        assert!(st.is_layer_selected(a) && st.is_layer_selected(b));
    }

    #[test]
    fn a_click_on_an_artboard_picks_the_layers_on_it_not_the_board() {
        // #1531: an empty spot on a board picked the Background under it, so a Move-tool drag
        // there never moved the board.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.new.layer", json!({"name": "A"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let a = s.active().unwrap().active_layer.unwrap();
        let board = s.execute("layer.new.artboardFromLayers", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.artboard.set", json!({"width": 30, "height": 30})).unwrap();
        // A's pixels past the board's edge are clipped away, so they can't be picked either.
        s.edit("paint outside", |doc, _| {
            doc.layer_mut(a).unwrap().surface_mut().unwrap().fill_rect(Rect::new(32, 32, 36, 36), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let pick =
            |s: &mut Session, x: i32, y: i32, target: &str| s.execute("layer.pickAt", json!({"x": x, "y": y, "target": target})).unwrap()["layer"].clone();
        assert_eq!(pick(&mut s, 5, 5, "layer"), a.0, "the layer on the board");
        assert_eq!(pick(&mut s, 5, 5, "group"), a.0, "Group mode stops inside the board");
        // #18150: an empty spot on the board picks nothing, neither the board nor the layer under it.
        assert_eq!(pick(&mut s, 20, 20, "layer"), Value::Null, "an empty spot on the board picks nothing");
        assert_eq!(pick(&mut s, 33, 33, "layer"), bg.0, "off the board: the Background, not A's clipped pixels");
        let list = s.execute("layer.pickAt", json!({"x": 5, "y": 5, "list": true})).unwrap();
        let ids: Vec<u64> = list["layers"].as_array().unwrap().iter().map(|l| l["layer"].as_u64().unwrap()).collect();
        assert_eq!(ids, vec![a.0, board, bg.0]);
        // A hidden board is skipped with its layers.
        s.execute("layer.setProps", json!({"layer": board, "visible": false})).unwrap();
        assert_eq!(pick(&mut s, 5, 5, "layer"), bg.0);
    }

    #[test]
    fn position_and_fully_locked_layers_are_clicked_through() {
        // #1641: a locked layer on top was picked, so the drag couldn't reach the layer under it.
        let (mut s, a, _) = two_squares();
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let top = s.active().unwrap().active_layer.unwrap();
        let lock = |s: &mut Session, id: u64, locks: Value| s.execute("layer.setProps", json!({"layer": id, "locks": locks})).unwrap();
        let pick = |s: &mut Session| s.execute("layer.pickAt", json!({"x": 5, "y": 5, "moveAutoSelect": true})).unwrap()["layer"].clone();
        let direct = |s: &Session| auto_select_target(&s.active().unwrap().doc, 5, 5, false);
        assert_eq!(pick(&mut s), top.0);
        // Position and All locks are both skipped; Image Pixels still permits picking.
        lock(&mut s, top.0, json!({"position": true}));
        assert_eq!(direct(&s), Some(top), "ordinary Rust callers can select a position-locked layer");
        assert_eq!(pick(&mut s), a.0);
        lock(&mut s, top.0, json!({"position": false, "pixels": true}));
        assert_eq!(pick(&mut s), top.0);
        lock(&mut s, top.0, json!({"all": true}));
        assert_eq!(direct(&s), Some(a));
        assert_eq!(pick(&mut s), a.0);
        assert_eq!(s.active().unwrap().active_layer, Some(a));
        // The right-click layer list still names it.
        let list = s.execute("layer.pickAt", json!({"x": 5, "y": 5, "list": true})).unwrap();
        assert_eq!(list["layers"][0]["layer"], top.0);
        // A locked group locks the layers inside it.
        lock(&mut s, top.0, json!({"all": false, "position": false}));
        s.execute("layer.select", json!({"layer": top.0})).unwrap();
        let g = s.execute("layer.new.groupFromLayers", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(pick(&mut s), top.0);
        lock(&mut s, g, json!({"position": true}));
        assert_eq!(direct(&s), Some(top), "inherited Position has the same ordinary default");
        assert_eq!(pick(&mut s), a.0);
        lock(&mut s, g, json!({"all": true}));
        assert_eq!(direct(&s), Some(a));
        assert_eq!(pick(&mut s), a.0);
        // Nothing unlocked under the point: no pick.
        lock(&mut s, a.0, json!({"all": true}));
        let bg = s.active().unwrap().doc.layers[0].id;
        assert_eq!(pick(&mut s), Value::Null, "the Background's effective position lock also excludes it");
        lock(&mut s, bg.0, json!({"all": true}));
        assert_eq!(pick(&mut s), Value::Null);
    }

    #[test]
    fn auto_select_hits_a_type_layer_between_its_letters() {
        // #2370: a click in the gap between two glyphs picked the layer under the type.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        let mut text = None;
        s.edit("type", |doc, _| {
            // Two "glyphs", (10..14)×(10..20) and (20..24)×(10..20), with a gap between them.
            let mut cache = photocraft_raster::Surface::new(doc.pixel_format());
            for x in [10, 20] {
                cache.fill_rect(Rect::new(x, 10, x + 4, 20), &[0.0, 0.0, 0.0, 1.0]);
            }
            let l = photocraft_doc::Layer::new("T", LayerContent::Text(photocraft_doc::TextLayer { cache: Some(cache), ..Default::default() }));
            text = Some(l.id);
            doc.layers.push(l);
            Ok(())
        })
        .unwrap();
        let t = text.unwrap();
        let pick = |s: &mut Session, x: i32, y: i32| s.execute("layer.pickAt", json!({"x": x, "y": y, "select": false})).unwrap()["layer"].clone();
        assert_eq!(pick(&mut s, 12, 15), t.0, "on a glyph");
        assert_eq!(pick(&mut s, 17, 15), t.0, "between the glyphs: the type layer, not the one under it");
        assert_eq!(pick(&mut s, 17, 20), bg.0, "below the text bounds");
        // The context menu also reaches this type layer between the glyphs (#4259).
        let list = s.execute("layer.pickAt", json!({"x": 17, "y": 15, "list": true})).unwrap();
        assert_eq!(list["layers"][0]["layer"], t.0);
        assert_eq!(list["layers"][1]["layer"], bg.0);
        // A new text rendering changes tile identity; undo restores the old cached bounds.
        assert_eq!(pick(&mut s, 28, 15), bg.0, "outside the original text");
        s.edit("extend type", |doc, _| {
            let LayerContent::Text(text) = &mut doc.layer_mut(t).unwrap().content else { panic!("text layer") };
            text.cache.as_mut().unwrap().fill_rect(Rect::new(30, 10, 34, 20), &[0.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        assert_eq!(pick(&mut s, 28, 15), t.0, "inside the expanded glyph bounds");
        assert!(s.undo());
        assert_eq!(pick(&mut s, 28, 15), bg.0, "undo restores the original bounds");
    }

    #[test]
    fn auto_select_hits_typed_text_in_a_gap_between_letters() {
        // The same through the type engine: "I I" leaves a transparent gap inside its bounds.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 200, "height": 100})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        let t = s.execute("type.create", json!({"text": "I   I", "size": 48, "x": 20, "y": 70})).unwrap()["layer"].as_u64().unwrap();
        let doc = s.active().unwrap().doc.clone();
        let Some(LayerContent::Text(tl)) = doc.layer(LayerId(t)).map(|l| &l.content) else { panic!("a type layer") };
        let cache = tl.cache.as_ref().expect("rendered type");
        let b = cache.content_bounds();
        // A transparent point on the middle row inside the bounds (none: no font to render with).
        let y = (b.y0 + b.y1) / 2;
        let gap = (b.x0..b.x1).find(|&x| {
            let mut px = [[0.0f32; 4]; 1];
            cache.read_rgba_into(Rect::from_xywh(x, y, 1, 1), &mut px);
            px[0][3] == 0.0
        });
        let Some(x) = gap else { return };
        assert_eq!(layers_at(&doc, x, y), vec![bg], "no type pixels at the gap");
        assert_eq!(s.execute("layer.pickAt", json!({"x": x, "y": y, "select": false})).unwrap()["layer"], t);
        let menu = s.execute("layer.pickAt", json!({"x": x, "y": y, "list": true})).unwrap();
        assert_eq!(menu["layers"][0]["layer"], t, "type layer stays above its background in the menu");
        assert_eq!(menu["layers"][1]["layer"], bg.0);
    }

    /// A marquee normalizes reversed bounds and extends the existing selection in add mode.
    /// An empty direct rectangle pick preserves the selection in both modes by default.
    #[test]
    fn a_marquee_selects_the_layers_it_touches() {
        let (mut s, a, b) = two_squares();
        s.execute("layer.new.layer", json!({"name": "Empty"})).unwrap();
        let sel = |s: &mut Session, r: [f64; 4], target: &str, mode: &str| {
            let p = json!({"x": r[0], "y": r[1], "width": r[2], "height": r[3], "target": target, "mode": mode});
            let hit: Vec<u64> = s.execute("layer.selectInRect", p).unwrap()["layers"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
            let mut now: Vec<u64> = s.active().unwrap().selected_layers().iter().map(|l| l.0).collect();
            now.sort_unstable();
            (hit, now)
        };
        // Touching A's corner only (dragged up and left); never the empty layer or the Background.
        assert_eq!(sel(&mut s, [-5.0, -5.0, 6.0, 6.0], "layer", "replace"), (vec![a.0], vec![a.0]));
        assert_eq!(sel(&mut s, [50.0, 50.0, -27.0, -27.0], "layer", "replace"), (vec![b.0], vec![b.0]));
        // Adding extends the selection; a direct empty box preserves it in either mode.
        assert_eq!(sel(&mut s, [0.0, 0.0, 5.0, 5.0], "layer", "add"), (vec![a.0], vec![a.0, b.0]));
        assert_eq!(sel(&mut s, [11.0, 11.0, 8.0, 8.0], "layer", "add"), (vec![], vec![a.0, b.0]));
        assert_eq!(sel(&mut s, [11.0, 11.0, 8.0, 8.0], "layer", "replace"), (vec![], vec![a.0, b.0]));
        let empty = s.execute("layer.selectInRect", json!({"x": 11, "y": 11, "width": 8, "height": 8, "clearOnEmpty": true})).unwrap();
        assert_eq!(empty["layers"], json!([]));
        assert!(s.active().unwrap().selected_layers().is_empty());
        s.execute("layer.setProps", json!({"layer": a.0, "locks": {"position": true}})).unwrap();
        assert_eq!(sel(&mut s, [0.0, 0.0, 5.0, 5.0], "layer", "replace"), (vec![a.0], vec![a.0]));
        s.execute("layer.setProps", json!({"layer": a.0, "locks": {"position": false}})).unwrap();
        assert_eq!(sel(&mut s, [-10.0, -10.0, 60.0, 60.0], "layer", "replace"), (vec![b.0, a.0], vec![a.0, b.0]));
        // Group mode selects the outermost group; a hidden or fully locked layer is skipped.
        s.execute("layer.select", json!({"layer": a.0})).unwrap();
        let g = s.execute("layer.new.groupFromLayers", json!({"name": "G"})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(sel(&mut s, [0.0, 0.0, 40.0, 40.0], "group", "replace").0, vec![b.0, g]);
        s.execute("layer.setProps", json!({"layer": b.0, "locks": {"all": true}})).unwrap();
        s.execute("layer.setProps", json!({"layer": g, "visible": false})).unwrap();
        assert_eq!(sel(&mut s, [0.0, 0.0, 40.0, 40.0], "layer", "replace").0, Vec::<u64>::new());
        for bad in [json!({}), json!({"x": 0, "y": 0, "width": f64::NAN, "height": 1}), json!({"x": 0, "y": 0, "width": 1, "height": 1, "mode": "x"})] {
            assert!(s.execute("layer.selectInRect", bad).is_err());
        }
        assert!(s.execute("layer.selectInRect", json!({"x": -1e300, "y": 1e300, "width": 1e308, "height": -1e308})).is_ok());
    }

    #[test]
    fn hostile_params_are_errors_or_misses_not_panics() {
        let (mut s, _, _) = two_squares();
        assert!(s.execute("layer.pickAt", json!({})).is_err());
        assert!(s.execute("layer.pickAt", json!({"x": "5", "y": 5})).is_err());
        for (x, y) in [(-1e12, 5.0), (1e12, 1e12), (-0.5, -0.5), (40.0, 40.0)] {
            assert_eq!(s.execute("layer.pickAt", json!({"x": x, "y": y})).unwrap()["layer"], Value::Null, "({x}, {y})");
        }
        let mut empty = crate::session();
        assert!(empty.execute("layer.pickAt", json!({"x": 1, "y": 1})).is_err());
    }

    /// #10665, #23499: off the canvas Auto-Select picks a layer's own pixels or shape, as a click or a
    /// marquee on the pasteboard does in the reference application, but never a fill layer, which
    /// covers only the canvas. The right-click list there stays empty.
    #[test]
    fn auto_select_hits_layer_content_off_the_canvas_but_not_fills() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
        let fill = s.execute("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.new.layer", json!({"name": "Off"})).unwrap();
        let off = s.active().unwrap().active_layer.unwrap();
        s.edit("paint past the edge", |doc, _| {
            doc.layer_mut(off).unwrap().surface_mut().unwrap().fill_rect(Rect::new(-20, 0, 10, 20), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [-30, 25, 10, 10], "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
        let pick = |s: &mut Session, x: i32, y: i32| s.execute("layer.pickAt", json!({"x": x, "y": y, "select": false})).unwrap()["layer"].clone();
        assert_eq!(pick(&mut s, 5, 5), off.0, "on the canvas");
        assert_eq!(pick(&mut s, 20, 5), fill, "the fill layer covers the canvas");
        assert_eq!(pick(&mut s, -10, 5), off.0, "the pasteboard, over Off's pixels past the edge");
        assert_eq!(pick(&mut s, -25, 30), shape, "the pasteboard, inside a shape that lies off the canvas");
        assert_eq!(pick(&mut s, -10, 30), Value::Null, "an empty spot of the pasteboard: not the fill");
        assert_eq!(s.execute("layer.pickAt", json!({"x": -10, "y": 5, "list": true})).unwrap()["layers"], json!([]));
        let in_rect =
            |s: &mut Session, x: f64, y: f64| s.execute("layer.selectInRect", json!({"x": x, "y": y, "width": 5, "height": 5})).unwrap()["layers"].clone();
        assert_eq!(in_rect(&mut s, -15.0, 0.0), json!([off.0]), "a marquee on the pasteboard touching Off's pixels");
        assert_eq!(in_rect(&mut s, -24.0, 28.0), json!([shape]), "a marquee on the pasteboard touching the shape");
        assert_eq!(in_rect(&mut s, -15.0, 28.0), json!([]), "a marquee on an empty spot of the pasteboard");
        assert_eq!(in_rect(&mut s, -3.0, 0.0), json!([off.0, fill]), "a marquee reaching onto the canvas");
    }

    /// Review of #23500: off the canvas a shape is probed as it renders. A gradient not aligned with
    /// the layer lays out in the document's frame (its opacity stop hides the shape near the canvas
    /// and shows it past it), and a feather reaches past the path, for a click and for a marquee.
    #[test]
    fn off_canvas_shapes_are_hit_as_they_render() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
        let gradient = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#ff0000"]], "angle": 0, "scale": 100, "align": false, "opacityStops": [[0, 0], [0.25, 0], [1, 1]]}});
        let faded = s.execute("shape.create", json!({"kind": "rect", "rect": [-20, 0, 80, 20], "fill": gradient})).unwrap()["layer"].as_u64().unwrap();
        let pick = |s: &mut Session, x: i32, y: i32| s.execute("layer.pickAt", json!({"x": x, "y": y, "select": false})).unwrap()["layer"].clone();
        assert_eq!(pick(&mut s, 45, 5), faded, "past the canvas the gradient is opaque");
        assert_eq!(pick(&mut s, -10, 5), Value::Null, "before the canvas its opacity stop hides it");
        let soft = s.execute("shape.create", json!({"kind": "rect", "rect": [-40, 25, 10, 10], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("feather", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(soft)).map(|l| &mut l.content) {
                sh.feather = 4.0;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(pick(&mut s, -28, 30), soft, "the feather past the path's edge");
        let in_rect = |s: &mut Session, x: f64| s.execute("layer.selectInRect", json!({"x": x, "y": 28, "width": 2, "height": 4})).unwrap()["layers"].clone();
        assert_eq!(in_rect(&mut s, -28.0), json!([soft]), "a marquee on the feather past the path's edge");
        assert_eq!(in_rect(&mut s, -12.0), json!([]), "past the feather");
        // Alpha the document can't store (an 8-bit document rounds 0.001 to nothing) isn't hit.
        let faint = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#ff0000"]], "angle": 0, "opacityStops": [[0, 0.001], [1, 0.001]]}});
        s.execute("shape.create", json!({"kind": "rect", "rect": [-60, 0, 10, 10], "fill": faint})).unwrap();
        assert_eq!(pick(&mut s, -55, 5), Value::Null, "a faint fill the document rounds to nothing");
        // A fill below 100 % density shows everywhere, so it covers only the canvas; its stroke still counts.
        let stroked = s.execute("shape.create", json!({"kind": "rect", "rect": [-30, 70, 10, 20], "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("density and stroke", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(stroked)).map(|l| &mut l.content) {
                sh.density = 0.5;
                sh.stroke = Some(photocraft_doc::ShapeStroke { width: 4.0, ..Default::default() });
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(pick(&mut s, -30, 80), stroked, "the stroke of a fill below full density");
        assert_eq!(pick(&mut s, -10, 80), Value::Null, "the fill below full density, off the canvas");
        let in_rect = |s: &mut Session, x: f64| s.execute("layer.selectInRect", json!({"x": x, "y": 78, "width": 2, "height": 4})).unwrap()["layers"].clone();
        assert_eq!(in_rect(&mut s, -31.0), json!([stroked]), "a marquee on that stroke");
        assert_eq!(in_rect(&mut s, -12.0), json!([]), "a marquee on that fill, off the canvas");
    }

    /// #25136: off the canvas a shape painted only with a pattern is hit where the pattern draws, for a
    /// click and for a marquee, as the canvas shows it (the pattern was read as clear there).
    #[test]
    fn off_canvas_pattern_shapes_are_hit() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
        let shape = s.execute("shape.create", json!({"kind": "rect", "rect": [-30, 10, 10, 10], "fill": "#0000ff"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("pattern fill", |doc, _| {
            let mut tile = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA8);
            tile.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 0.0, 1.0]);
            let mut pattern = photocraft_doc::pattern::Pattern::new("blocks", tile, 4, 4);
            pattern.id = "blocks".into();
            doc.patterns.push(pattern);
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(shape)).map(|l| &mut l.content) {
                sh.fill =
                    Some(photocraft_doc::Fill::Pattern { name: "blocks".into(), id: "blocks".into(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) });
            }
            Ok(())
        })
        .unwrap();
        let pick = |s: &mut Session, x: i32, y: i32| s.execute("layer.pickAt", json!({"x": x, "y": y, "select": false})).unwrap()["layer"].clone();
        assert_eq!(pick(&mut s, -25, 15), shape, "the pasteboard, inside a pattern-filled shape");
        assert_eq!(pick(&mut s, -10, 15), Value::Null, "an empty spot of the pasteboard");
        let in_rect = |s: &mut Session, x: f64| s.execute("layer.selectInRect", json!({"x": x, "y": 12, "width": 4, "height": 4})).unwrap()["layers"].clone();
        assert_eq!(in_rect(&mut s, -26.0), json!([shape]), "a marquee on the pasteboard touching the pattern-filled shape");
        assert_eq!(in_rect(&mut s, -14.0), json!([]), "a marquee on an empty spot of the pasteboard");
    }

    /// Review of #23500: a shape too large to render whole for the marquee is rendered where the box
    /// meets its reach (its feather included), so it counts where it draws and not where it is transparent.
    #[test]
    fn a_marquee_meets_the_feather_of_a_shape_above_the_render_cap() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
        let huge = s.execute("shape.create", json!({"kind": "rect", "rect": [-8232, 0, 8192, 8192], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("feather", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(huge)).map(|l| &mut l.content) {
                sh.feather = 4.0;
            }
            Ok(())
        })
        .unwrap();
        let in_rect = |s: &mut Session, x: f64| s.execute("layer.selectInRect", json!({"x": x, "y": 28, "width": 2, "height": 4})).unwrap()["layers"].clone();
        assert_eq!(in_rect(&mut s, -38.0), json!([huge]), "the feather past the path's edge");
        assert_eq!(in_rect(&mut s, -100.0), json!([huge]), "inside the shape");
        assert_eq!(in_rect(&mut s, -12.0), json!([]), "past the feather");
        // As large but fully transparent: its reach meets the box, yet it draws nothing there.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
        let clear = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#ff0000"]], "angle": 0, "opacityStops": [[0, 0], [1, 0]]}});
        s.execute("shape.create", json!({"kind": "rect", "rect": [-8232, 0, 8192, 8192], "fill": clear})).unwrap();
        assert_eq!(in_rect(&mut s, -100.0), json!([]), "a transparent shape above the render cap");
        // Its colour under an alpha an 8-bit document stores as zero draws nothing either.
        let faint = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#ff0000"]], "angle": 0, "opacityStops": [[0, 0.001], [1, 0.001]], "dither": false}});
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [-8232, 0, 8192, 8192], "fill": faint})).unwrap()["layer"].clone();
        assert_eq!(in_rect(&mut s, -100.0), json!([]), "a shape whose alpha rounds to zero");
        s.execute("layer.delete", json!({"layer": id})).unwrap();
        // A feather so wide that blurring the whole probe would pass its working budget (and lose the
        // feather) still reaches the box past the path's edge.
        let wide = s.execute("shape.create", json!({"kind": "rect", "rect": [-8232, 0, 8192, 8192], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
        s.edit("feather", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(wide)).map(|l| &mut l.content) {
                sh.feather = 700.0;
            }
            Ok(())
        })
        .unwrap();
        let tall = s.execute("layer.selectInRect", json!({"x": -38, "y": 0, "width": 2, "height": 8192})).unwrap()["layers"].clone();
        assert_eq!(tall, json!([wide]), "a tall marquee on a wide feather");
        // #23853: a large marquee over an empty corner of a widely feathered ellipse's reach would
        // otherwise split into dozens of overlapping full-budget blur planes; capping total blur
        // work at PROBE_BLUR_MAX_PX falls back to the reach without rasterizing, while a cheap
        // two-tile probe in the same empty corner still rasterizes and excludes the shape, and a
        // transparent shape stays excluded even when the probe itself exceeds SHAPE_BOUNDS_MAX_PX.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
        // Ellipse in [-34000..-10000]^2 (center (-22000, -22000), radius 12000). With feather 1000
        // (3*sigma + 2 = 3002), its reach covers [-37003..-6997]^2, while the top-left corner
        // [-37000..-33000]^2 lies > 3500 px outside the ellipse and draws zero alpha everywhere.
        let max_feathered = s.execute("shape.create", json!({"kind": "ellipse", "rect": [-34000, -34000, 24000, 24000], "fill": "#00ff00"})).unwrap()["layer"]
            .as_u64()
            .unwrap();
        s.edit("max feather", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(max_feathered)).map(|l| &mut l.content) {
                sh.feather = 1000.0;
            }
            Ok(())
        })
        .unwrap();
        // Cheap 2-tile probe (~78M total blur px <= PROBE_BLUR_MAX_PX) over the empty corner still
        // rasterizes and excludes the ellipse.
        let cheap_empty = s.execute("layer.selectInRect", json!({"x": -37000, "y": -37000, "width": 1000, "height": 1})).unwrap()["layers"].clone();
        assert_eq!(cheap_empty, json!([]), "cheap multi-tile probe over empty reach still excludes the shape");
        // 4000x4000 probe (16M px < SHAPE_BOUNDS_MAX_PX) in the same empty corner needs 64 tiles
        // (~2.7B total blur px > PROBE_BLUR_MAX_PX) and falls back to the reach without rasterizing.
        let wide_empty = s.execute("layer.selectInRect", json!({"x": -37000, "y": -37000, "width": 4000, "height": 4000})).unwrap()["layers"].clone();
        assert_eq!(wide_empty, json!([max_feathered]), "wide-feather marquee above total blur budget falls back to reach");
        let clear = json!({"gradient": {"stops": [[0, "#ff0000"], [1, "#ff0000"]], "angle": 0, "opacityStops": [[0, 0], [1, 0]]}});
        let clear_id =
            s.execute("shape.create", json!({"kind": "ellipse", "rect": [-34000, -34000, 24000, 24000], "fill": clear})).unwrap()["layer"].as_u64().unwrap();
        s.edit("max feather clear", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(clear_id)).map(|l| &mut l.content) {
                sh.feather = 1000.0;
            }
            Ok(())
        })
        .unwrap();
        // Even with a probe above SHAPE_BOUNDS_MAX_PX (10000x10000 = 100M px), the transparent
        // shape is excluded by shape_may_draw.
        let over_cap_both = s.execute("layer.selectInRect", json!({"x": -37000, "y": -37000, "width": 10000, "height": 10000})).unwrap()["layers"].clone();
        assert_eq!(over_cap_both, json!([max_feathered]), "transparent shape stays excluded even when probe exceeds SHAPE_BOUNDS_MAX_PX");
        // A patterned stroke that is switched off doesn't make that transparent shape one to probe.
        s.edit("unseen pattern stroke", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(clear_id)).map(|l| &mut l.content) {
                let paint = photocraft_doc::Fill::Pattern { name: "none".into(), id: String::new(), scale: 1.0, angle: 0.0, link: true, phase: (0.0, 0.0) };
                sh.stroke = Some(photocraft_doc::ShapeStroke { paint, opacity: 0.0, ..Default::default() });
            }
            Ok(())
        })
        .unwrap();
        let unseen_stroke = s.execute("layer.selectInRect", json!({"x": -37000, "y": -37000, "width": 4000, "height": 4000})).unwrap()["layers"].clone();
        assert_eq!(unseen_stroke, json!([max_feathered]), "an invisible patterned stroke triggers no reach fallback");
        // Nor does an opaque stroke whose pattern the document doesn't hold: it paints nothing.
        s.edit("missing pattern stroke", |doc, _| {
            if let Some(LayerContent::Shape(sh)) = doc.layer_mut(LayerId(clear_id)).map(|l| &mut l.content)
                && let Some(stroke) = &mut sh.stroke
            {
                stroke.opacity = 1.0;
            }
            Ok(())
        })
        .unwrap();
        let missing_pattern = s.execute("layer.selectInRect", json!({"x": -37000, "y": -37000, "width": 4000, "height": 4000})).unwrap()["layers"].clone();
        assert_eq!(missing_pattern, json!([max_feathered]), "a stroke with a missing pattern triggers no reach fallback");
    }

    /// A hide-all mask at density 0 hides nothing (the compositor applies density through
    /// `LayerMask::value`), so the layer stays pickable; at full density it is clicked through.
    #[test]
    fn mask_density_is_honoured_when_picking() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.new.layer", json!({"name": "Red"})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        let red = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.layerMask.hideAll", json!({})).unwrap();
        // Full density: the mask hides the layer, so the click reaches the Background.
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "select": false})).unwrap()["layer"], bg.0);
        s.execute("layer.layerMask.edit", json!({"density": 0})).unwrap();
        assert_eq!(s.execute("layer.pickAt", json!({"x": 5, "y": 5, "select": false})).unwrap()["layer"], red.0);
        let list = s.execute("layer.pickAt", json!({"x": 5, "y": 5, "list": true})).unwrap();
        let ids: Vec<_> = list["layers"].as_array().unwrap().iter().map(|l| l["layer"].clone()).collect();
        assert_eq!(ids, vec![json!(red.0), json!(bg.0)]);
    }
}
