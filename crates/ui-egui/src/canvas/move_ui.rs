//! Move tool drags shown live (#128): while the pointer drags, the canvas shows the document with
//! the moving layers already at the pointer, exactly as `layer.translate` will leave them, and
//! recomposites only where they were and where they are. Releasing commits one `layer.translate`
//! (one history step) whose damage rect refreshes the same area.
//!
//! With a selection, the Move tool drags the selected pixels instead (#578): they float
//! (`select.float`, the canvas shows the piece at the pointer) until ↩, Deselect or any other
//! command drops them, as one "Move" history step. A selected native colour set cannot float;
//! its selected samples preview directly and commit on release, with the same drag feedback.

use photocraft_engine::color_cmds::ColorExt;
use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerId};
use photocraft_engine::channel_cmds::ChannelTarget;
use photocraft_engine::channel_transform::channel_move::MoveTarget;
use photocraft_geom::Rect;
use serde_json::json;

use super::channel_transform_preview::Geometry;
use crate::PhotocraftApp;
use crate::state::Tool;

pub(crate) const COPY_SET_DRAG_UNSUPPORTED: &str = "Copy-dragging selected colour channels is not supported; use Copy and Paste into the selected channels";

/// Thumbnail targeting supplements the engine's viewed-mask decision, shared with commit.
fn mask_target(app: &PhotocraftApp) -> bool {
    app.layer_mask_targeted() || photocraft_engine::layer_multi_cmds::viewed_mask_is_target(&app.session)
}

/// Effective native colour target; mask viewing and mask thumbnails take precedence.
pub(crate) fn color_target(app: &PhotocraftApp) -> Option<photocraft_engine::color_channels::ColorChannels> {
    if app.layer_mask_targeted() {
        return None;
    }
    let st = app.session.active()?;
    if photocraft_engine::mask_view_cmds::current(st).is_some() || !matches!(st.channel_view.target, ChannelTarget::Color(_)) {
        return None;
    }
    photocraft_engine::color_channels::selected(&app.session)
}

/// The Channels panel or a Layers mask thumbnail can override the ordinary layer drag.
pub(crate) fn channel_target(app: &PhotocraftApp) -> Option<MoveTarget> {
    let st = app.session.active()?;
    if st.doc.selection.is_some() && mask_target(app) {
        return st.active_layer.map(MoveTarget::Mask);
    }
    match st.channel_view.target {
        ChannelTarget::Alpha(i) => Some(MoveTarget::Alpha(i)),
        ChannelTarget::Composite | ChannelTarget::LayerMask if st.doc.quick_mask.is_some() => Some(MoveTarget::QuickMask),
        ChannelTarget::Color(_) => st.active_layer.zip(color_target(app)).map(|(id, colors)| MoveTarget::Color(id, colors)),
        _ => None,
    }
}

/// The drag's receiver stays bound to its starting document and selection.
pub(crate) struct ChannelDrag {
    target: MoveTarget,
    source: std::sync::Weak<Document>,
    generation: u64,
    copy: bool,
    invalidated: bool,
}

impl ChannelDrag {
    fn current(&self, app: &PhotocraftApp) -> bool {
        !self.invalidated
            && app.session.active_generation() == self.generation
            && app.session.active().is_some_and(|st| self.source.as_ptr() == Arc::as_ptr(&st.doc))
            && channel_target(app) == Some(self.target)
    }
}

/// Returns true for channel drags committed directly on release, including a press without travel.
pub(crate) fn begin_channel_drag(app: &mut PhotocraftApp, copy: bool) -> bool {
    cancel_channel_drag(app);
    let Some(st) = app.session.active() else { return false };
    let Some(target) = channel_target(app) else { return false };
    if matches!(target, MoveTarget::Color(..)) && st.doc.selection.is_none() {
        return false;
    }
    app.channel_drag = Some(ChannelDrag { target, source: Arc::downgrade(&st.doc), generation: app.session.active_generation(), copy, invalidated: false });
    true
}

/// Capture-less translations still handle the fast, unselected colour Move path.
fn preview_target(app: &PhotocraftApp) -> Option<(MoveTarget, bool)> {
    app.channel_drag.as_ref().map(|drag| (drag.target, drag.copy)).or_else(|| channel_target(app).map(|target| (target, false)))
}

pub(crate) fn cancel_channel_drag(app: &mut PhotocraftApp) {
    app.channel_drag = None;
    app.move_preview = None;
    app.move_gpu_preview = None;
}

/// An isolated sample edit does not move linked-layer partners.
pub(crate) fn moves_isolated_samples(app: &PhotocraftApp) -> bool {
    channel_target(app).is_some()
        || (mask_target(app)
            && app.session.active().is_some_and(|st| {
                !st.selected_layers().is_empty()
                    && st.selected_layers().iter().all(|id| st.doc.layer(*id).is_some_and(photocraft_engine::layer_multi_cmds::moves_mask_alone))
            }))
}

/// Without a selection, copy-dragging several colour components has no layer-copy equivalent.
pub(crate) fn native_copy_unsupported(app: &PhotocraftApp) -> bool {
    color_target(app).is_some_and(|colors| colors.len() > 1) && app.session.active().is_some_and(|st| st.doc.selection.is_none())
}

/// The native selected samples use the framework's selection cursors without floating RGBA.
pub(crate) fn native_selection_cursor(app: &PhotocraftApp, mods: craft::keymap::Mods, dragging: bool) -> Option<craft::behavior::Cursor> {
    use craft::behavior::{CursorBadge, CursorIcon, PaintedCursor};
    if color_target(app).is_none() || !app.session.active().is_some_and(|st| st.doc.selection.is_some()) {
        return None;
    }
    if app.channel_drag.as_ref().map_or(mods.alt, |drag| drag.copy) {
        return Some(CursorIcon::Copy.into());
    }
    Some(if dragging { PaintedCursor::arrow(true).into() } else { PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors).into() })
}

/// Copying for a geometric edit keeps a shown mask on the copy. Otherwise changing the active layer
/// ends the mask view and can expose retained colour rows as a different movement target.
pub(crate) fn duplicate_for_geometry(app: &mut PhotocraftApp, with_links: bool) -> Result<serde_json::Value, String> {
    if color_target(app).is_some_and(|colors| colors.len() > 1 || app.session.active().is_some_and(|st| st.doc.selection.is_some())) {
        return Err(COPY_SET_DRAG_UNSUPPORTED.into());
    }
    let viewed = app.session.active().and_then(photocraft_engine::mask_view_cmds::current);
    let with_links = with_links && !moves_isolated_samples(app);
    let copied = app.run("layer.duplicate", json!({"inPlace": true, "withLinks": with_links}))?;
    if let Some(viewed) = viewed {
        let mode = match viewed.mode {
            photocraft_engine::mask_view_cmds::MaskViewMode::Gray => "gray",
            photocraft_engine::mask_view_cmds::MaskViewMode::Overlay => "overlay",
        };
        app.run("view.layerMask", json!({"mask": if viewed.filter { "filter" } else { "layer" }, "mode": mode}))?;
    }
    Ok(copied)
}

/// Does the gesture move selected pixels, either as a floating piece or as native colour samples?
/// Feedback (snapping, cursor, outline and constraints) must not depend on whether they can float.
pub(crate) fn moves_selected_pixels_with(app: &PhotocraftApp, tool: Tool) -> bool {
    floats_selected_pixels_with(app, tool)
        || (tool == Tool::Move
            && app.ui.transform.is_none()
            && channel_target(app).is_some()
            && app.session.active().is_some_and(|st| st.doc.selection.is_some()))
}

/// Does the Move tool float (and do the arrow keys nudge) the selected pixels of the active layer
/// rather than the whole layer, with `tool` in effect? With a selection, as in Photoshop; a layer
/// whose pixels can't float (type, shape, Smart Object, group, position-locked), a hidden layer or
/// several selected layers still move whole, as without one. The canvas cursor asks before the
/// press, and a pointer event passes `canvas::event_tool`, which also sees a ⌘ sent with the event
/// (#2768).
pub(crate) fn floats_selected_pixels_with(app: &PhotocraftApp, tool: Tool) -> bool {
    let Some(st) = app.session.active() else { return false };
    tool == Tool::Move
        && app.ui.transform.is_none()
        && channel_target(app).is_none()
        && st.doc.selection.is_some()
        && st.selected_layers().len() <= 1
        && st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| l.visible)
        && app.session.is_enabled("select.float")
}

/// Floats the selected pixels and moves them by (dx, dy) (`select.float`): cuts them the first
/// time, or with `copy` (⌥) floats a duplicate and leaves them; `copy` on a piece already floating
/// drops it where it is and floats a copy of it. False when it failed (reported in the status bar).
pub(crate) fn float_selected(app: &mut PhotocraftApp, copy: bool, dx: f64, dy: f64) -> bool {
    float_selected_as(app, copy, dx, dy, None)
}

/// The start of a Move-tool drag of the selected pixels. An ⌥-drag copy is one "Duplicate" step,
/// as in Photoshop (#11383); a plain drag is "Move".
pub(crate) fn float_selected_for_drag(app: &mut PhotocraftApp, copy: bool) -> bool {
    float_selected_as(app, copy, 0.0, 0.0, copy.then(|| tl!("Duplicate")))
}

fn float_selected_as(app: &mut PhotocraftApp, copy: bool, dx: f64, dy: f64, step_name: Option<&str>) -> bool {
    let floating = app.session.active().is_some_and(|st| photocraft_engine::float_cmds::floating(st).is_some());
    let dropped = if copy && floating { app.run("select.drop", json!({})) } else { Ok(json!(null)) };
    match dropped.and_then(|_| app.run("select.float", json!({"dx": dx, "dy": dy, "copy": copy, "stepName": step_name}))) {
        Ok(_) => true,
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
            false
        }
    }
}

/// Most pixel memory the layers of a live Move drag may hold. Every frame of the drag shifts
/// copies of them by a pixel offset that is rarely a whole tile, so a multi-gigabyte layer would
/// copy gigabytes per pointer event on the UI thread and could run the machine out of memory
/// (#6114, #6163). Past it the drag shows the outline and arrow, as with Preferences › Interface ›
/// Show bounding box when dragging layer, and the release moves the layers once.
const LIVE_LIMIT: u64 = 512 << 20;

/// Pixel memory a shift of `s` by a pixel offset that isn't a whole tile writes, as
/// `Surface::translated` builds it: each target tile reads a 2 × 2 block of source tiles (one for
/// every block holding a stored tile, so isolated tiles each straddle four), and a block inside the
/// content whose four tiles are all stored is built once per distinct set of tiles. The inside of
/// a solid fill (one shared tile, `fill_rect`, PSD import) therefore costs one tile however large
/// it is; only its edge is written. Counts tile identities, never pixels: cheap at drag start.
fn shift_bytes(s: &photocraft_raster::Surface) -> u64 {
    let b = photocraft_compose::bounds::content_bounds(s);
    if b.is_empty() {
        return 0;
    }
    let stored: std::collections::HashMap<(i32, i32), usize> =
        s.tiles().filter(|(c, _)| !c.rect().intersect(&b).is_empty()).map(|(c, t)| ((c.tx, c.ty), Arc::as_ptr(t) as usize)).collect();
    let blocks: std::collections::HashSet<(i32, i32)> =
        stored.keys().flat_map(|&(x, y)| [(x.saturating_sub(1), y.saturating_sub(1)), (x, y.saturating_sub(1)), (x.saturating_sub(1), y), (x, y)]).collect();
    let mut built = std::collections::HashSet::new();
    let mut written = 0u64;
    for (x, y) in blocks {
        let (x1, y1) = (x.saturating_add(1), y.saturating_add(1));
        let corners = [(x, y), (x1, y), (x, y1), (x1, y1)].map(|c| stored.get(&c).copied());
        let inside = b.contains_rect(&photocraft_geom::TileCoord::new(x, y).rect().union(&photocraft_geom::TileCoord::new(x1, y1).rect()));
        let shared = match corners {
            [Some(p0), Some(p1), Some(p2), Some(p3)] if inside => !built.insert([p0, p1, p2, p3]),
            _ => false,
        };
        if !shared {
            written += 1;
        }
    }
    // Blocks are not trimmed to the moved content; the targets `translated` builds are, so they
    // never exceed the tiles the content can reach either.
    let t = photocraft_geom::TILE_SIZE as u64;
    let reach = (u64::from(b.width()).div_ceil(t) + 1).saturating_mul(u64::from(b.height()).div_ceil(t) + 1);
    written.min(reach).saturating_mul(t * t).saturating_mul(s.format().bytes_per_pixel() as u64)
}

/// Whether the pixel memory a live drag frame writes for the move targets `ids` of `doc` exceeds
/// `limit`, counting what `moved_target` shifts: a target whose unlinked mask is dragged alone
/// (`mask_target`) copies that mask only and its descendants stay put; any other target shifts its
/// content and linked mask (and a smart object's filter mask), and every layer inside it likewise (a group's contents move whole).
fn exceeds(doc: &Document, ids: &[LayerId], limit: u64, mask_target: bool) -> bool {
    let mut total = 0u64;
    for id in ids {
        let Some(root) = doc.layer(*id) else { continue };
        let moving = if mask_target && photocraft_engine::layer_multi_cmds::moves_mask_alone(root) {
            total = total.saturating_add(root.mask.as_ref().map_or(0, |m| shift_bytes(&m.surface)));
            Vec::new()
        } else {
            with_descendants(doc, &[*id])
        };
        for l in moving.iter().filter_map(|d| doc.layer(*d)) {
            let content = l.surface().map_or(0, shift_bytes);
            let mask = l.mask.as_ref().filter(|m| m.linked).map_or(0, |m| shift_bytes(&m.surface));
            // `shift_smart` shifts a smart object's filter mask too, linked or not.
            let filter_mask = match &l.content {
                photocraft_doc::LayerContent::Smart(sm) => sm.filter_mask.as_ref().map_or(0, |m| shift_bytes(&m.surface)),
                _ => 0,
            };
            total = total.saturating_add(content).saturating_add(mask).saturating_add(filter_mask);
        }
        if total > limit {
            return true;
        }
    }
    false
}

/// Preview keys of move drags: `BASE + n`, one per offset shown (see `canvas::display_doc`).
/// [`PATTERN_BIT`] marks a wrapped preview so a mid-drag Pattern Preview toggle cannot reuse
/// the other mode's cached pixels (`is_preview_key` still holds: `BASE + bit + n < BASE << 1`).
const BASE: u64 = 1 << 39;
const PATTERN_BIT: u64 = 1 << 20;

pub(crate) struct MovePreview {
    doc: DocId,
    revision: u64,
    /// Layers that move ([`photocraft_engine::layer_multi_cmds::move_targets`]).
    ids: Vec<LayerId>,
    /// `ids` and every layer inside them: the layers shown at the drag's offset.
    moving: Vec<LayerId>,
    /// What moving them can change at offset (0, 0), not clipped to the canvas: a layer larger
    /// than the canvas brings its pixels from beyond the edge into view (`None` = anything).
    bounds: Option<Rect>,
    /// Native component edits keep transparency in place, so their original extent can change
    /// between offsets too (selected default samples can replace a vacated background value).
    stationary: bool,
    background: [f32; 4],
    canvas: Rect,
    /// Offsets shown so far, by preview key (`BASE + index`, with [`PATTERN_BIT`] when wrapping).
    offsets: Vec<(i32, i32)>,
    /// The document at the latest offset.
    shown: Option<Arc<Document>>,
    /// Shows a floating selection (`select.float`): offsets are the piece's, from where it was cut.
    floating: bool,
    /// The moving layers hold more pixels than [`LIVE_LIMIT`]: they aren't copied for every frame
    /// of the drag, which shows its outline and arrow alone (#6114, #6163).
    too_big: bool,
    /// View › Pattern Preview: pixels wrap, so a partial damage rect would leave the far edge stale.
    pattern: bool,
}

/// An immutable, reduced source for a Move drag on a native colour set. The per-frame offset
/// changes only the affine shader's uniforms; the full-resolution edit still goes through
/// `layer.translate` on release. `gpu: None` caches an unsupported source for this snapshot.
pub(crate) struct MoveGpuPreview {
    doc: DocId,
    /// Eye changes bump the session revision without changing native pixels. Match the
    /// document snapshot so those changes only rerun the shader, never upload the source.
    snapshot: std::sync::Weak<Document>,
    layer: LayerId,
    colors: photocraft_engine::color_channels::ColorChannels,
    background: [f32; 4],
    factor: u32,
    bounds: Rect,
    gpu: Option<crate::channel_transform_gpu::Preview>,
    pending: bool,
    shown: bool,
}

/// Use the existing native-component shader for a Move drag when the captured RGB stack has
/// a faithful GPU representation. Unsupported stacks, profiles and selections use the CPU.
pub(crate) fn channel_texture(app: &mut PhotocraftApp, idx: usize, output: Option<u32>) -> Option<egui::TextureId> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let Some(offset) = drag_offset(app) else {
        app.move_gpu_preview = None;
        return None;
    };
    // A single GPU texture is shared by document windows. A window on another output can
    // require a different display encoding; let its CPU preview own that conversion.
    if output != app.session.color().main_display {
        return None;
    }
    if let Some(p) = app.move_gpu_preview.as_mut() {
        p.shown = false;
    }
    if offset == (0, 0)
        || app.ui.transform.is_some()
        || app.ui.view.pattern_preview
        || app.session.prefs().interface.show_bounding_box_when_dragging_layer
        || mask_target(app)
    {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    let colors = color_target(app)?;
    let layer = st.active_layer?;
    if st.doc.selection.is_some() || photocraft_engine::float_cmds::floating(st).is_some() {
        return None;
    }
    let (doc, view) = (st.doc.clone(), st.channel_view.clone());
    photocraft_engine::channel_transform::retry_capture(&doc).ok()?;
    let background = app.session.tools.background;
    let factor = if photocraft_compose::proxy::proxy_faithful(&doc) { crate::proxy::preview_factor(&doc, crate::proxy::reduced_previews(app)) } else { 1 };
    let (display, _) = crate::canvas::canvas_display(app, &doc, output);
    let fast_view = display.as_ref().is_none_or(|d| d.transform.is_none())
        && view.shown_layer_mask(&doc).is_none()
        && (0..doc.channels.len()).all(|i| !view.alpha_shown(i))
        && (doc.quick_mask.is_none() || view.quick_mask_hidden);
    if !fast_view {
        return None;
    }
    let gpu = app.gpu.as_ref().filter(|g| g.health().is_ok())?;
    let fresh = app.move_gpu_preview.as_ref().is_some_and(|p| {
        p.doc == doc.id
            && !p.pending
            && p.snapshot.ptr_eq(&Arc::downgrade(&doc))
            && p.layer == layer
            && p.colors == colors
            && p.background == background
            && p.factor == factor
    });
    if !fresh {
        let generation = photocraft_raster::spill::read_error_generation();
        let native_bounds = photocraft_compose::bounds::content_bounds(doc.layer(layer)?.surface()?);
        // The shader uploads the document only. An off-canvas source can move pixels in from
        // beyond that upload, so retain the CPU oracle for it.
        let (bounds, mut preview) = if native_bounds.is_empty() || !doc.bounds().contains_rect(&native_bounds) {
            (Rect::EMPTY, None)
        } else {
            let preview = crate::channel_transform_gpu::Preview::new_move(gpu, &doc, Some(layer), background, factor);
            (native_bounds, preview)
        };
        let source_ok = photocraft_engine::channel_transform::check_capture(&doc, generation).is_ok();
        if !source_ok {
            preview = None;
        }
        app.move_gpu_preview = Some(Box::new(MoveGpuPreview {
            doc: doc.id,
            snapshot: Arc::downgrade(&doc),
            layer,
            colors,
            background,
            factor,
            bounds,
            pending: preview.is_none() && (crate::channel_transform_gpu::validation_pending(gpu) || !source_ok),
            gpu: preview,
            shown: false,
        }));
    }
    let p = app.move_gpu_preview.as_mut()?;
    photocraft_engine::channel_cmds::color_move_destination(p.bounds, offset.0, offset.1).ok()?;
    let rect = [p.bounds.x0, p.bounds.y0, p.bounds.x1, p.bounds.y1].map(f64::from);
    let quad =
        [[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]].map(|[x, y]| [x + f64::from(offset.0), y + f64::from(offset.1)]);
    let t = Geometry { session: 0, layer: layer.0, rect, quad, interpolation: "nearest".into(), warp: None, target: Some(colors.params()) };
    let texture = p.gpu.as_mut().and_then(|g| {
        g.texture_move(&t, &view, app.session.prefs().interface.show_channels_in_color, display.as_ref().is_some_and(|d| d.encode_srgb), factor, p.bounds)
    });
    if p.gpu.as_ref().is_some_and(crate::channel_transform_gpu::Preview::allocation_failed) {
        p.gpu = None;
    }
    p.shown = texture.is_some();
    // Other displays and the Navigator share the CPU document cache. The main canvas
    // paints this texture directly, so retaining that cache cannot apply the move twice.
    texture
}

pub(crate) fn gpu_showing(app: &PhotocraftApp, idx: usize) -> bool {
    app.session.active_index() == Some(idx) && drag_offset(app).is_some() && app.move_gpu_preview.as_ref().is_some_and(|p| p.shown)
}

pub(crate) fn channel_drag_stale(app: &PhotocraftApp) -> bool {
    app.channel_drag.as_ref().is_some_and(|drag| !drag.current(app))
}

/// Keep the invalidated gesture until release so it cannot fall through to a layer move.
fn invalidate_channel_drag(app: &mut PhotocraftApp) {
    if let Some(drag) = &mut app.channel_drag {
        drag.invalidated = true;
    }
    app.move_preview = None;
    app.move_gpu_preview = None;
}

/// Closing/switching the document or cancelling a drag can bypass the normal pointer release.
pub(crate) fn cancel_stale_preview(app: &mut PhotocraftApp) {
    if channel_drag_stale(app) {
        invalidate_channel_drag(app);
        return;
    }
    if app.move_gpu_preview.as_ref().is_some_and(|p| drag_offset(app).is_none() || app.session.active().is_none_or(|st| st.doc.id != p.doc)) {
        app.move_gpu_preview = None;
    }
}

impl MovePreview {
    fn key(&self) -> u64 {
        BASE + self.offsets.len() as u64 + if self.pattern { PATTERN_BIT } else { 0 }
    }
    fn offset_of(&self, key: u64) -> Option<(i32, i32)> {
        if key == 0 {
            return Some((0, 0));
        }
        if (key & PATTERN_BIT != 0) != self.pattern {
            return None;
        }
        let i = usize::try_from((key & !PATTERN_BIT).checked_sub(BASE + 1)?).ok()?;
        self.offsets.get(i).copied()
    }
    fn area(&self, d: (i32, i32)) -> Option<Rect> {
        if self.pattern {
            return Some(self.canvas);
        }
        let b = self.bounds?;
        if b.is_empty() {
            return Some(b);
        }
        let shifted = b.translate(d.0, d.1);
        Some(if self.stationary { b.union(&shifted) } else { shifted }.inflate(1).intersect(&self.canvas))
    }
}

/// `layer.translate` params, plus `"wrap": true` while View › Pattern Preview is on.
pub(crate) fn pattern_wrap(app: &PhotocraftApp, mut args: serde_json::Value) -> serde_json::Value {
    if app.ui.view.pattern_preview
        && let Some(obj) = args.as_object_mut()
    {
        obj.insert("wrap".into(), json!(true));
    }
    args
}

/// The whole-pixel offset of the current Move drag on document `idx`, if one is under way.
pub(super) fn drag_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    app.canvas_tools.mover.offset().or_else(|| channel_target(app).and_then(|_| app.canvas_tools.selection.pixel_drag_offset()))
}

/// The offset of the drag in progress: the selection tools' drag of the selection, else the Move
/// tool's drag of the selected pixels.
fn drag_delta(app: &PhotocraftApp) -> (i32, i32) {
    app.canvas_tools.selection.drag_offset().or_else(|| app.canvas_tools.mover.offset()).unwrap_or((0, 0))
}

/// Native wrapped samples carry a wrapped outline, rather than a translated copy of its
/// old segments. The canvas caches that projection per source/offset, even with pixel preview off.
pub(crate) fn wrapped_selection_offset(app: &PhotocraftApp, idx: usize) -> Option<(i32, i32)> {
    (app.ui.view.pattern_preview && app.session.active_index() == Some(idx) && channel_target(app).is_some() && carries_selection(app))
        .then(|| drag_offset(app))
        .flatten()
}

/// The document to show while a Move drag is under way on document `idx`: the moving layers at
/// the pointer. `None` without a drag (or when the layers can't move: locked, say; the drag then
/// shows its arrow and the release reports why).
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    if app.session.active_index() == Some(idx)
        && let Some(st) = app.session.documents().get(idx)
        && photocraft_engine::float_cmds::floating(st).is_some()
    {
        return floating_doc(app, idx);
    }
    // Preferences › Interface › Show bounding box when dragging layer: outline and arrow only.
    if app.session.active_index() != Some(idx) || app.session.prefs().interface.show_bounding_box_when_dragging_layer {
        return None;
    }
    let Some(offset) = drag_offset(app) else {
        app.move_preview = None;
        return None;
    };
    let mask_target = mask_target(app);
    let background = app.session.tools.background;
    let st = app.session.documents().get(idx)?;
    let (doc_id, revision, doc) = (st.doc.id, st.revision, st.doc.clone());
    // A native colour target (#6068): the drag moves those components of the active layer, as
    // `layer.translate` will on release, and the layer itself stays.
    if channel_drag_stale(app) {
        invalidate_channel_drag(app);
        return None;
    }
    let channel = preview_target(app);
    if channel.is_some() {
        photocraft_engine::channel_transform::retry_capture(&doc).ok()?;
    }
    let pattern = app.ui.view.pattern_preview;
    // A toggle of Pattern Preview mid-drag drops the old keys; `damage` is then `None` and the
    // canvas recomposites, so preview pixels and the release share the live mode.
    if app.move_preview.as_ref().is_some_and(|p| p.doc == doc_id && p.revision == revision && p.pattern != pattern) {
        app.move_preview = None;
    }
    let fresh = app.move_preview.as_ref().is_some_and(|p| p.doc == doc_id && p.revision == revision);
    if !fresh {
        let generation = photocraft_raster::spill::read_error_generation();
        let ids = match channel {
            Some((target, _)) => target.layer().into_iter().collect(),
            None => photocraft_engine::layer_multi_cmds::move_targets(&doc, st.selected_layers()),
        };
        if ids.is_empty() && channel.is_none() {
            return None;
        }
        let all = Rect::new(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2);
        // The context-free bound: it moves with the layer. `change_bounds_in` is an in-place bound
        // (the layers beneath an adjustment, or a clip base, stay put), so it can't be translated.
        let bounds = ids.iter().try_fold(Rect::EMPTY, |acc, id| Some(acc.union(&photocraft_compose::change_bounds(doc.layer(*id)?, all)?)));
        let canvas = doc.bounds();
        // A channel move leaves the layer (and its Layer Edges outline) where it is.
        let moving = if channel.is_some() { Vec::new() } else { with_descendants(&doc, &ids) };
        let (bounds, too_big) = if let Some((target, _)) = channel.filter(|(target, _)| !matches!(target, MoveTarget::Color(..))) {
            let too_big = target.bounds(&doc).is_some_and(|b| b.size().area() > LIVE_LIMIT / 16);
            (None, too_big)
        } else {
            let bounds = bounds.map(|b| moving.iter().filter_map(|id| shape_reach(doc.layer(*id)?, canvas)).fold(b, |acc, r| acc.union(&r)));
            (bounds, exceeds(&doc, &ids, LIVE_LIMIT, mask_target))
        };
        photocraft_engine::channel_transform::check_capture(&doc, generation).ok()?;
        app.move_preview = Some(MovePreview {
            doc: doc_id,
            revision,
            ids,
            moving,
            bounds,
            stationary: channel.is_some(),
            background,
            canvas,
            offsets: Vec::new(),
            shown: None,
            floating: false,
            too_big,
            pattern,
        });
    }
    let p = app.move_preview.as_mut()?;
    if p.too_big {
        return None;
    }
    if offset == (0, 0) && p.offsets.is_empty() {
        return None;
    }
    if p.shown.is_none() || p.offsets.last() != Some(&offset) || (channel.is_some() && p.background != background) {
        let generation = photocraft_raster::spill::read_error_generation();
        let t0 = crate::gpu_canvas::now_ms();
        let wrap = pattern.then_some(doc.bounds());
        let moved = match channel {
            Some((target, copy)) => {
                let mut d = (*doc).clone();
                target.apply(&mut d, offset, background, wrap, copy).map(|()| d)
            }
            None => photocraft_engine::layer_multi_cmds::moved_wrapping(&doc, &p.ids, offset.0, offset.1, mask_target, wrap),
        };
        match moved {
            Ok(d) => {
                // Duotone documents display through their inks.
                let d = photocraft_engine::mode_cmds::display_document(&d).unwrap_or(d);
                if photocraft_engine::channel_transform::check_capture(&doc, generation).is_err() || d.scratch_health().is_err() {
                    p.shown = None;
                    return None;
                }
                p.shown = Some(Arc::new(d));
                p.offsets.push(offset);
                p.background = background;
            }
            Err(_) => {
                p.shown = None;
                return None;
            }
        }
        app.perf.span("move preview", crate::gpu_canvas::now_ms() - t0);
    }
    let p = app.move_preview.as_ref()?;
    Some((p.shown.clone()?, p.key()))
}

/// Where shape layer `l` paints, effects included, not cut at the canvas as its rendered pixels
/// are: a drag brings the rest of it into view (#3946). `None` for other layers.
fn shape_reach(l: &photocraft_doc::Layer, canvas: Rect) -> Option<Rect> {
    let photocraft_doc::LayerContent::Shape(sh) = &l.content else { return None };
    let b = photocraft_vector::CompiledShape::new(sh, photocraft_vector::DEFAULT_TOLERANCE, canvas).bounds()?;
    let m = if photocraft_compose::effects::has_effects(l) { photocraft_compose::effects::margin(l) } else { 0 };
    Some(b.inflate(m))
}

/// `ids` and every layer inside them (groups move their contents), in document order. Only the
/// subtrees of `ids` are visited.
pub(crate) fn with_descendants(doc: &Document, ids: &[LayerId]) -> Vec<LayerId> {
    fn push(l: &photocraft_doc::Layer, out: &mut Vec<LayerId>) {
        out.push(l.id);
        l.children().into_iter().flatten().for_each(|c| push(c, out));
    }
    let mut out = Vec::new();
    for id in doc.layers.index().roots(ids) {
        if let Some(l) = doc.layer(id) {
            push(l, &mut out);
        }
    }
    out
}

/// Where the canvas shows layer `id` of document `doc` at `revision` relative to where it is: the
/// offset of the latest Move drag frame drawn ([`display_doc`]) when the layer moves with the drag,
/// so its Layer Edges outline moves in lockstep with its pixels (#2413). `None` when it shows
/// where it is.
pub(crate) fn shown_layer_offset(app: &PhotocraftApp, doc: DocId, revision: u64, id: LayerId) -> Option<(i32, i32)> {
    let p = app.move_preview.as_ref().filter(|p| p.doc == doc && p.revision == revision && !p.floating && p.shown.is_some())?;
    if !p.moving.contains(&id) {
        return None;
    }
    p.offsets.last().copied()
}

/// A floating selection's offset plus a drag of it in progress (`canvas::selection_drag_delta`).
pub(crate) fn floating_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    let f = photocraft_engine::float_cmds::floating(app.session.active()?)?;
    let d = drag_delta(app);
    Some((f.offset.0 + d.0, f.offset.1 + d.1))
}

/// The document shown while a selection floats: the cut piece at its offset, over the cut-out
/// layer. Only the piece's area changes between offsets, so each move costs the piece, not the
/// layer.
fn floating_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let offset = floating_offset(app)?;
    let st = app.session.documents().get(idx)?;
    let f = photocraft_engine::float_cmds::floating(st)?;
    let (doc_id, revision) = (st.doc.id, st.revision);
    let fresh = app.move_preview.as_ref().is_some_and(|p| p.doc == doc_id && p.revision == revision && p.floating);
    if !fresh {
        let bounds = st.doc.selection.as_ref().map(|s| s.content_bounds());
        let canvas = st.doc.bounds();
        app.move_preview = Some(MovePreview {
            doc: doc_id,
            revision,
            ids: vec![f.layer],
            moving: Vec::new(),
            bounds,
            stationary: false,
            background: app.session.tools.background,
            canvas,
            offsets: Vec::new(),
            shown: None,
            floating: true,
            too_big: false,
            pattern: false,
        });
    }
    if offset == (0, 0) && app.move_preview.as_ref().is_none_or(|p| p.offsets.is_empty()) {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    let shown = app.move_preview.as_ref()?.offsets.last() != Some(&offset);
    if shown {
        let t0 = crate::gpu_canvas::now_ms();
        let d = photocraft_engine::float_cmds::displayed(st, drag_delta(app))?;
        let d = photocraft_engine::mode_cmds::display_document(&d).unwrap_or(d);
        let p = app.move_preview.as_mut()?;
        p.shown = Some(Arc::new(d));
        p.offsets.push(offset);
        app.perf.span("floating preview", crate::gpu_canvas::now_ms() - t0);
    }
    let p = app.move_preview.as_ref()?;
    Some((p.shown.clone()?, p.key()))
}

/// What changed between preview (or document) key `seen` and `now` of the current Move drag on
/// document `doc` at `revision`: where the moving layers were in both. `None` when either key
/// isn't one of this drag's (the canvas then recomposites everything).
pub(crate) fn damage(app: &PhotocraftApp, doc: DocId, revision: u64, seen: u64, now: u64) -> Option<Rect> {
    let p = app.move_preview.as_ref().filter(|p| p.doc == doc && p.revision == revision)?;
    if seen == now || (seen < BASE && seen != 0) || (now < BASE && now != 0) {
        return None;
    }
    let (a, b) = (p.area(p.offset_of(seen)?)?, p.area(p.offset_of(now)?)?);
    Some(if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    })
}

/// Whether the canvas shows a Move drag's layers at the pointer.
pub(crate) fn showing(app: &PhotocraftApp) -> bool {
    app.move_preview.as_ref().is_some_and(|p| p.shown.is_some()) || app.session.active_index().is_some_and(|idx| gpu_showing(app, idx))
}

/// Whether `key` is a Move drag preview key.
pub(crate) fn is_preview_key(key: u64) -> bool {
    key > BASE && key < BASE << 1
}

/// The marching ants follow selected channel samples and layers dragged whole (#7538, #21860).
pub(crate) fn carries_selection(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| {
        let selected = st.selected_layers();
        st.doc.selection.is_some()
            && (selected.len() > 1
                || moves_selected_pixels_with(app, Tool::Move)
                || selected.iter().filter_map(|&id| st.doc.layer(id)).any(photocraft_engine::transform_cmds::moves_whole))
    })
}

/// Release: one `layer.translate` by the drag's offset. The canvas already shows the result, so
/// its caches are told it showed the document: the command's damage rect refreshes that area.
pub(crate) fn finish(app: &mut PhotocraftApp, dx: f64, dy: f64) {
    // Within the range the preview and the ΔX/ΔY readout show (`drag_offset`), so the release
    // commits the offset they showed even at the lowest zoom of a huge document.
    let (dx, dy) = (dx.clamp(-1e7, 1e7), dy.clamp(-1e7, 1e7));
    let had_gpu_preview = app.move_gpu_preview.as_ref().is_some_and(|p| p.shown);
    app.move_gpu_preview = None;
    // Only when the canvas shows this very offset (else it recomposites everything once).
    let at = (dx as i32, dy as i32);
    let pattern = app.ui.view.pattern_preview;
    let shown = app.move_preview.take().filter(|p| {
        p.shown.is_some() && p.offsets.last() == Some(&at) && p.pattern == pattern && (!p.stationary || p.background == app.session.tools.background)
    });
    let drag = app.channel_drag.take();
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    if let Some(drag) = drag {
        if drag.current(app) {
            if let Err(error) = app.run("layer.translate", channel_params(app, drag.target, dx, dy, drag.copy)) {
                app.ui.status = error;
                app.ui.status_error = true;
            }
        } else {
            app.ui.status = tl!("The channel or selection changed during the drag").into();
            app.ui.status_error = true;
        }
        return;
    }
    // `nest`: a layer dropped on another artboard joins it, one dropped off every board leaves for
    // the top level. Always, as in the reference application: the Artboard tool's Auto-nest Layers
    // does not change what a Move drag does (#18155).
    let Ok(result) = app.run("layer.translate", pattern_wrap(app, json!({"dx": dx, "dy": dy, "selection": carries_selection(app), "nest": true}))) else {
        return;
    };
    // The preview uses the old board's clip. A secondary CPU view can also be ahead of
    // the main canvas's fallback under the GPU overlay. Recompose in either case.
    if had_gpu_preview || result.get("nested").is_some() {
        return;
    }
    let Some(p) = shown else { return };
    crate::canvas::shown_as_document(app, p.doc, is_preview_key);
}

/// The same explicit receiver is used for preview, pointer release and keyboard moves.
pub(crate) fn channel_params(app: &PhotocraftApp, target: MoveTarget, dx: f64, dy: f64, copy: bool) -> serde_json::Value {
    let mut params = target.params();
    params["dx"] = json!(dx);
    params["dy"] = json!(dy);
    params["copy"] = json!(copy);
    pattern_wrap(app, params)
}

#[cfg(test)]
mod tests;
