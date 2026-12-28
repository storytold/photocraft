//! Move tool drags shown live (#128): while the pointer drags, the canvas shows the document with
//! the moving layers already at the pointer, exactly as `layer.translate` will leave them, and
//! recomposites only where they were and where they are. Releasing commits one `layer.translate`
//! (one history step) whose damage rect refreshes the same area.
//!
//! Pressed inside a selection, the Move tool drags the selected pixels instead (#578): they float
//! (`select.float`, the canvas shows the piece at the pointer) until ↩, Deselect or any other
//! command drops them, as one "Move" history step. A channel drag previews the selected
//! samples directly and commits on release. Automation can also float them until `select.drop`.

use photocraft_engine::color_cmds::ColorExt;
use std::sync::Arc;

use photocraft_doc::{DocId, Document, LayerId};
use photocraft_engine::channel_cmds::ChannelTarget;
use photocraft_engine::channel_transform::channel_move::MoveTarget;
use photocraft_engine::layer_multi_cmds::MoveAim;
use photocraft_geom::Rect;
use serde_json::json;

use super::channel_transform_preview::Geometry;
use crate::PhotocraftApp;
use crate::state::Tool;

pub(crate) const COPY_SET_DRAG_UNSUPPORTED: &str = "Copy-dragging selected colour channels is not supported; use Copy and Paste into the selected channels";

/// Match the release, including a viewed mask and the adjustment-layer selection rule (#27066).
fn move_aim(app: &PhotocraftApp) -> MoveAim {
    match app.with_mask_target("layer.translate", json!({})).get("target").and_then(serde_json::Value::as_str) {
        Some("vectorMask") => MoveAim::VectorMask,
        Some("mask") => MoveAim::Mask,
        _ => MoveAim::from(photocraft_engine::layer_multi_cmds::viewed_mask_is_target(&app.session)),
    }
}

fn mask_target(app: &PhotocraftApp) -> bool {
    move_aim(app) == MoveAim::Mask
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

/// A channel lifted by automation can differ from the current panel target.
pub(crate) fn floating_channel(app: &PhotocraftApp) -> Option<&photocraft_engine::float_cmds::Floating> {
    photocraft_engine::float_cmds::floating(app.session.active()?).filter(|f| matches!(&*f.parts, photocraft_engine::float_cmds::FloatingParts::Channel { .. }))
}

/// The Channels panel or a Layers mask thumbnail can override the ordinary layer drag.
pub(crate) fn channel_target(app: &PhotocraftApp) -> Option<MoveTarget> {
    let st = app.session.active()?;
    // A pending float owns this move. The panel may name a different channel
    // when the piece was lifted by automation with an explicit target.
    if photocraft_engine::float_cmds::floating(st).is_some() {
        return None;
    }
    if st.doc.selection.is_some() && mask_target(app) {
        return st.active_layer.map(MoveTarget::Mask);
    }
    match st.channel_view.target {
        ChannelTarget::Alpha(i) if !st.channel_view.all_inks => Some(MoveTarget::Alpha(i)),
        ChannelTarget::Composite | ChannelTarget::LayerMask if st.channel_view.quick_mask_takes_composite(&st.doc) => Some(MoveTarget::QuickMask),
        ChannelTarget::Color(_) => st.active_layer.zip(color_target(app)).map(|(id, colors)| MoveTarget::Color(id, colors)),
        _ => None,
    }
}

/// The drag's receiver stays bound to its starting document and selection.
pub(crate) struct ChannelDrag {
    target: MoveTarget,
    source: std::sync::Weak<Document>,
    piece: Option<std::sync::Weak<photocraft_engine::float_cmds::FloatingParts>>,
    generation: u64,
    copy: bool,
    invalidated: bool,
}

impl ChannelDrag {
    fn current(&self, app: &PhotocraftApp) -> bool {
        !self.invalidated
            && app.session.active_generation() == self.generation
            && app.session.active().is_some_and(|st| self.source.as_ptr() == Arc::as_ptr(&st.doc))
            && match &self.piece {
                Some(piece) => floating_channel(app).is_some_and(|f| piece.as_ptr() == Arc::as_ptr(&f.parts)),
                None => channel_target(app) == Some(self.target),
            }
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
    app.channel_drag =
        Some(ChannelDrag { target, piece: None, source: Arc::downgrade(&st.doc), generation: app.session.active_generation(), copy, invalidated: false });
    true
}

/// A press can duplicate a floating selection. Bind the resulting piece, so
/// Undo or a replacement during the drag cannot redirect its release.
pub(crate) fn bind_floating_drag(app: &mut PhotocraftApp) {
    let Some(st) = app.session.active() else { return };
    let Some(f) = floating_channel(app) else { return };
    let photocraft_engine::float_cmds::FloatingParts::Channel { target, copy, .. } = f.parts.as_ref() else { return };
    app.channel_drag = Some(ChannelDrag {
        target: *target,
        piece: Some(Arc::downgrade(&f.parts)),
        source: Arc::downgrade(&st.doc),
        generation: app.session.active_generation(),
        copy: *copy,
        invalidated: false,
    });
}

/// Selection tools still deliver a release after refusing a press. Keep the
/// old piece invalidated until then, even when a failed drop restored it.
pub(crate) fn begin_existing_float_drag(app: &mut PhotocraftApp, copy: bool) {
    bind_floating_drag(app);
    if copy {
        if float_selected_for_drag(app, true) {
            bind_floating_drag(app);
        } else {
            invalidate_channel_drag(app);
        }
    }
}

/// End only a floating drag. Direct channel drags still go through `finish`.
pub(crate) fn discard_stale_float_drag(app: &mut PhotocraftApp) -> bool {
    app.channel_drag.take_if(|drag| drag.piece.is_some()).is_some_and(|drag| !drag.current(app))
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
                    && st
                        .selected_layers()
                        .iter()
                        .all(|id| st.doc.layer(*id).is_some_and(|layer| photocraft_engine::layer_multi_cmds::moves_mask_alone(layer, MoveAim::Mask)))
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
/// several selected layers still move whole, as without one, and a targeted unlinked vector mask
/// moves alone. A press moves them only [inside the selection](inside_selection). The canvas cursor asks before the
/// press, and the ⌘ stand-in (the host's `StandInKey::Command`) runs the Move tool for a press made
/// with ⌘ held, also when ⌘ comes with the event (#2768).
pub(crate) fn floats_selected_pixels_with(app: &PhotocraftApp, tool: Tool) -> bool {
    let Some(st) = app.session.active() else { return false };
    if tool != Tool::Move || app.ui.transform.is_some() {
        return false;
    }
    // A channel can float without an active raster layer. Ordinary pixel pieces
    // still drop on a multi-layer drag so the selected layers move together.
    if floating_channel(app).is_some() {
        return true;
    }
    channel_target(app).is_none()
        && st.doc.selection.is_some()
        && st.selected_layers().len() <= 1
        && st
            .active_layer
            .and_then(|id| st.doc.layer(id))
            .is_some_and(|l| l.visible && !(app.vector_mask_targeted() && photocraft_engine::layer_multi_cmds::moves_mask_alone(l, MoveAim::VectorMask)))
        && app.session.is_enabled_with("select.float", &app.with_mask_target("select.float", serde_json::Value::Null))
}

/// Is document point `p` inside the selection, where it is shown: moved along with a floating piece?
pub(crate) fn inside_selection(app: &PhotocraftApp, p: [f64; 2]) -> bool {
    let Some(st) = app.session.active() else { return false };
    let Some(selection) = st.doc.selection.as_ref() else { return false };
    let (outline, (dx, dy)) = match photocraft_engine::float_cmds::floating(st) {
        Some(f) => (f.parts.outline().unwrap_or(selection), f.offset),
        None => (selection, (0, 0)),
    };
    let mut v = [0.0f32];
    outline.read_pixel((p[0].floor() as i32).saturating_sub(dx), (p[1].floor() as i32).saturating_sub(dy), &mut v);
    v[0] > 0.0
}

/// Auto-Select keeps an active layer for a press inside the selection (#27053).
/// An isolated channel or a captured channel piece owns the drag anywhere, even without an active layer.
pub(crate) fn press_keeps_target(app: &PhotocraftApp, in_selection: bool) -> bool {
    (in_selection && app.session.active().is_some_and(|st| st.active_layer.is_some())) || floating_channel(app).is_some() || channel_target(app).is_some()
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
    let mut params = json!({"dx": dx, "dy": dy, "copy": copy, "stepName": step_name});
    let dropped = if copy && let Some(f) = app.session.active().and_then(photocraft_engine::float_cmds::floating) {
        params["target"] = f.parts.target_param();
        app.run("select.drop", json!({}))
    } else {
        Ok(json!(null))
    };
    match dropped.and_then(|_| app.run("select.float", params)) {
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

/// The most pixel memory clearing the canvas an ink plate's move uncovers can write (`shift_inks`): none for a plate that
/// is empty where it stores no tile. One stored as solid ink gets a horizontal and a vertical strip, whose fully covered
/// tiles share one, so only the tiles along each strip's two long edges are written.
fn cleared_bytes(ink: &photocraft_raster::Surface, canvas: Rect) -> u64 {
    if ink.default_pixel().iter().all(|v| *v == 0.0) {
        return 0;
    }
    let t = photocraft_geom::TILE_SIZE as u64;
    let along = u64::from(canvas.width()).div_ceil(t) + u64::from(canvas.height()).div_ceil(t);
    (along * 2).saturating_mul(t * t).saturating_mul(ink.format().bytes_per_pixel() as u64)
}

/// The pixel memory a live drag frame writes for the move targets `ids` of `doc`, counting what
/// `moved_target` shifts: a target whose unlinked mask is dragged alone (`aim`) copies that mask
/// only (a vector mask is a path, no pixels) and its descendants stay put; any other target shifts
/// its content and linked mask (and a smart object's filter mask), and every layer inside it
/// likewise (a group's contents move whole).
fn live_bytes(doc: &Document, ids: &[LayerId], aim: MoveAim) -> u64 {
    let mut total = 0u64;
    for id in ids {
        let Some(root) = doc.layer(*id) else { continue };
        if photocraft_engine::layer_multi_cmds::moves_inks(doc, *id) {
            let inks = doc.channels.iter().filter(|c| c.spot.is_some());
            total = inks.fold(total, |sum, c| sum.saturating_add(shift_bytes(&c.surface)).saturating_add(cleared_bytes(&c.surface, doc.bounds())));
        }
        let moving = if photocraft_engine::layer_multi_cmds::moves_mask_alone(root, aim) {
            let mask = root.mask.as_ref().filter(|_| aim == MoveAim::Mask);
            total = total.saturating_add(mask.map_or(0, |m| shift_bytes(&m.surface)));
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
    }
    total
}

/// Whether the layers moving `whole` and the masks of `alone` moving by themselves write more than
/// `limit` between them.
fn over_live_limit(doc: &Document, whole: &[LayerId], alone: &[LayerId], aim: MoveAim, limit: u64) -> bool {
    live_bytes(doc, whole, MoveAim::Layer).saturating_add(live_bytes(doc, alone, aim)) > limit
}

#[cfg(test)]
fn exceeds(doc: &Document, ids: &[LayerId], limit: u64, aim: impl Into<MoveAim>) -> bool {
    over_live_limit(doc, &[], ids, aim.into(), limit)
}

/// Preview keys of move drags: `BASE + n`, one per offset shown (see `canvas::display_doc`).
/// [`PATTERN_BIT`] marks a wrapped preview so a mid-drag Pattern Preview toggle cannot reuse
/// the other mode's cached pixels (`is_preview_key` still holds: `BASE + bit + n < BASE << 1`).
const BASE: u64 = 1 << 39;
const PATTERN_BIT: u64 = 1 << 20;
/// Times the [`MoveAim`], so a mid-drag change of target cannot reuse the other's pixels either.
const AIM_STEP: u64 = 1 << 21;

pub(crate) struct MovePreview {
    doc: DocId,
    revision: u64,
    /// Layers that move: `whole` and `alone` together.
    ids: Vec<LayerId>,
    /// Layers that move whole, and those whose targeted mask moves alone
    /// ([`photocraft_engine::layer_multi_cmds::split_move`]).
    whole: Vec<LayerId>,
    alone: Vec<LayerId>,
    aim: MoveAim,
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
    floating: Option<(std::sync::Weak<photocraft_engine::float_cmds::FloatingParts>, u64)>,
    /// The moving layers hold more pixels than [`LIVE_LIMIT`]: they aren't copied for every frame
    /// of the drag, which shows its outline and arrow alone (#6114, #6163).
    too_big: bool,
    /// A drag too costly to show live ([`costly_to_redraw`], [`LIVE_LIMIT`]): a reduced picture
    /// of the moving layers follows the pointer instead, over the canvas with them hidden.
    snapshot: Option<Snapshot>,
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
    let colors = color_target(app);
    // Release the old capture even when the new target has only a CPU preview.
    match app.move_gpu_preview.as_mut() {
        Some(p) if Some(p.colors) == colors => p.shown = false,
        Some(_) => app.move_gpu_preview = None,
        None => {}
    }
    if offset == (0, 0)
        || app.ui.transform.is_some()
        || crate::view_cmds::pattern_preview_on(app)
        || app.session.prefs().interface.show_bounding_box_when_dragging_layer
        || mask_target(app)
    {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    let colors = colors?;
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

/// The reduced picture of the moving layers a costly drag shows at the pointer ([`snapshot_shapes`]).
pub(crate) struct Snapshot {
    /// The document area it shows, at offset (0, 0).
    rect: Rect,
    /// Where it may show wherever it is dragged: the artboard holding the layers, or the canvas
    /// ([`snapshot_clip`]).
    clip: Rect,
    /// The render, until it arrives from its thread.
    rx: Option<std::sync::mpsc::Receiver<photocraft_compose::Buffer>>,
    /// The render once arrived, as composited: each display converts its own texture from it.
    picture: Option<photocraft_compose::Buffer>,
    /// Its textures, by display (`CanvasDisplay::key`; 0 unconverted): two views on monitors
    /// with different profiles each show it in their own colours, and a profile changed
    /// mid-drag converts it again.
    textures: Vec<(u64, egui::TextureHandle)>,
}

/// Displays a snapshot keeps textures for at once (the oldest is dropped past that).
const SNAPSHOT_DISPLAYS: usize = 2;

/// Longest side of a drag snapshot: enough for the zooms at which a costly drag happens.
const SNAPSHOT_SIDE: u32 = 2048;

/// Starts rendering the layers `moving` of `doc` (and nothing else) over `rect`, reduced, on a
/// thread. `None` (the drag shows its outline and arrow) when the area is empty, the thread can't
/// start, another drag's render is still running ([`SnapshotSlot`]), or on the web, which has no
/// thread to render it on without stopping the pointer.
fn start_snapshot(doc: &Document, moving: &[LayerId], rect: Rect, clip: Rect) -> Option<Snapshot> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (doc, moving, rect, clip);
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    start_snapshot_thread(doc, moving, rect, clip)
}

/// [`start_snapshot`] off the web.
#[cfg(not(target_arch = "wasm32"))]
fn start_snapshot_thread(doc: &Document, moving: &[LayerId], rect: Rect, clip: Rect) -> Option<Snapshot> {
    if rect.is_empty() {
        return None;
    }
    let slot = SnapshotSlot::take()?;
    let only = snapshot_document(doc, moving);
    let (rect, w, h, proxy) = snapshot_plan(rect);
    let (tx, rx) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new().name("photocraft-drag-snapshot".into()).spawn(move || {
        // On a small pool apart: in the shared one its tiles queued ahead of the redraw
        // thread's uploads, and the canvas blocks drawn meanwhile took 100–260 ms each.
        let picture = match snapshot_pool() {
            Some(pool) => pool.install(|| snapshot_picture(&only, rect, (w, h), proxy)),
            None => snapshot_picture(&only, rect, (w, h), proxy),
        };
        // Freed once rendered, whether or not its drag still wants it.
        drop(slot);
        let _ = tx.send(picture);
    });
    started.ok()?;
    Some(Snapshot { rect, clip, rx: Some(rx), picture: None, textures: Vec::new() })
}

/// What a drag snapshot of the layers `moving` renders: `doc` with every other layer hidden (and
/// emptied, so the proxy in [`snapshot_picture`] skips its pixels), keeping the groups that hold
/// them. An artboard holding them but not moving with them neither clips them nor paints its
/// background into the picture: the picture is of the layers, wherever they reach. With the
/// board's clip a storyboard dragged while partly off its board showed the board's empty area
/// moving and left its own off-board part behind. The board cuts the picture where it is drawn
/// instead ([`snapshot_clip`]).
fn snapshot_document(doc: &Document, moving: &[LayerId]) -> Document {
    let walk = doc.walk();
    let paths: Vec<_> = walk.iter().filter(|(_, _, l)| moving.contains(&l.id)).map(|(p, _, _)| p.clone()).collect();
    let keep = |path: &[usize]| paths.iter().any(|m| m.starts_with(path) || path.starts_with(m));
    let hide: Vec<LayerId> = walk.iter().filter(|(p, _, _)| !keep(p)).map(|(_, _, l)| l.id).collect();
    let holders: Vec<LayerId> = walk.iter().filter(|(p, _, l)| keep(p) && !moving.contains(&l.id)).map(|(_, _, l)| l.id).collect();
    let mut only = doc.clone();
    let format = doc.pixel_format();
    for id in hide {
        if let Some(l) = only.layer_mut(id) {
            l.visible = false;
            if !matches!(l.content, photocraft_doc::LayerContent::Group(_)) {
                l.content = photocraft_doc::LayerContent::Raster(photocraft_raster::Surface::new(format));
            }
            l.mask = None;
        }
    }
    for id in holders {
        if let Some(l) = only.layer_mut(id)
            && let photocraft_doc::LayerContent::Group(g) = &mut l.content
        {
            g.artboard = None;
        }
    }
    only
}

/// Where a snapshot of `rect` is made and how large: `(rect, w, h, proxy)`, no side over
/// [`SNAPSHOT_SIDE`]. A reduction of 4× or more is made from a proxy scaled down `proxy`× first
/// ([`snapshot_picture`]), whose pixels each cover `proxy` × `proxy` document pixels from the
/// document's origin: the rect grows to that grid, so the picture covers it exactly. Drawn over the
/// rect as it was, the picture sat up to `proxy` document pixels off the layers, and a storyboard
/// dragged back into place by its picture landed that far off, leaving a white stripe.
#[cfg(not(target_arch = "wasm32"))]
fn snapshot_plan(rect: Rect) -> (Rect, u32, u32, u32) {
    let longest = rect.width().max(rect.height()).max(1);
    let k = longest.div_ceil(SNAPSHOT_SIDE).max(1);
    let proxy = k / 2;
    let rect = if proxy >= 2 {
        let p = proxy as i32;
        let down = |v: i32| v.div_euclid(p) * p;
        let up = |v: i32| (v + p - 1).div_euclid(p) * p;
        Rect::new(down(rect.x0), down(rect.y0), up(rect.x1), up(rect.y1))
    } else {
        rect
    };
    (rect, rect.width().div_ceil(k).max(1), rect.height().div_ceil(k).max(1), proxy)
}

/// The snapshot's pixels, `rect` of `only` reduced to `w`×`h`: from a proxy of the layers scaled
/// down `proxy`× first (as thumbnails are made) when `proxy` is 2 or more and the proxy composites
/// faithfully (no layer effects or vector masks, whose sizes are in document pixels). Averaging
/// every document pixel of 18 storyboard boards took longer than the drag itself, and the drag
/// showed nothing until the snapshot arrived. `rect` lies on the proxy's grid ([`snapshot_plan`]).
#[cfg(not(target_arch = "wasm32"))]
fn snapshot_picture(only: &Document, rect: Rect, (w, h): (u32, u32), proxy: u32) -> photocraft_compose::Buffer {
    if proxy >= 2 && photocraft_compose::proxy::proxy_faithful(only) {
        let shrunk = photocraft_compose::proxy::proxy_document(only, proxy);
        let p = proxy as i32;
        let r = Rect::new(rect.x0.div_euclid(p), rect.y0.div_euclid(p), rect.x1.div_euclid(p), rect.y1.div_euclid(p));
        return photocraft_compose::render_reduced_rect(&shrunk, r, w, h);
    }
    photocraft_compose::render_reduced_rect(only, rect, w, h)
}

/// One drag snapshot renders at a time: a drag released before its picture arrived leaves the
/// render running to its end, and repeated short drags would otherwise stack renders of the whole
/// area nobody will see. A drag starting meanwhile shows its outline and arrow. Per UI thread
/// (each test runs its own).
#[cfg(not(target_arch = "wasm32"))]
pub(super) struct SnapshotSlot(Arc<std::sync::atomic::AtomicBool>);

#[cfg(not(target_arch = "wasm32"))]
impl SnapshotSlot {
    /// The slot, unless a render holds it.
    pub(super) fn take() -> Option<Self> {
        thread_local! {
            static BUSY: Arc<std::sync::atomic::AtomicBool> = Arc::new(std::sync::atomic::AtomicBool::new(false));
        }
        BUSY.with(|busy| (!busy.swap(true, std::sync::atomic::Ordering::AcqRel)).then(|| SnapshotSlot(Arc::clone(busy))))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for SnapshotSlot {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// The thread pool drag snapshots render on, and drag steps during a redraw: half the cores, so the
/// redraw thread's work on the shared pool goes on meanwhile. `None` if it couldn't be built (the
/// shared pool is used).
#[cfg(not(target_arch = "wasm32"))]
fn snapshot_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1));
        // The stack of the main thread, on which a drag step runs otherwise.
        rayon::ThreadPoolBuilder::new().num_threads(n).stack_size(8 << 20).thread_name(|i| format!("photocraft-snapshot-{i}")).build().ok()
    })
    .as_ref()
}

/// A costly drag's snapshot at the pointer, once its render has arrived (taking it), as shapes for
/// the picture slot of a canvas showing document `idx` (over the picture, under the controls):
/// none unless the drag is in that document.
pub(crate) fn snapshot_shapes(app: &mut PhotocraftApp, ctx: &egui::Context, view: &craft::behavior::CanvasView, idx: usize) -> Vec<egui::Shape> {
    if !app.move_preview.as_ref().is_some_and(|p| app.session.documents().get(idx).is_some_and(|st| st.doc.id == p.doc)) {
        return Vec::new();
    }
    let offset = drag_offset(app);
    // Converted for the monitor the way the canvas is, so the layers keep their colours in the drag.
    let doc = app.move_preview.as_ref().and_then(|p| app.session.documents().iter().find(|st| st.doc.id == p.doc)).map(|st| st.doc.clone());
    let display = doc.and_then(|d| super::display::canvas_display(app, &d, crate::monitor_status::view_display(app, ctx)).0);
    let Some(p) = app.move_preview.as_mut() else { return Vec::new() };
    let Some(s) = p.snapshot.as_mut() else { return Vec::new() };
    if let Some(rx) = &s.rx {
        match rx.try_recv() {
            Ok(buf) => {
                let size = [buf.rect.width() as usize, buf.rect.height() as usize];
                if buf.px.len() == size[0] * size[1] {
                    s.picture = Some(buf);
                    // The next frame hides the layers under it (`display_doc`), with or without input.
                    ctx.request_repaint();
                }
                s.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => s.rx = None,
            // The render thread can't wake the UI: look again soon, even if the pointer rests.
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
        }
    }
    let key = display.as_ref().map_or(0, |d| d.key);
    if let Some(picture) = &s.picture
        && !s.textures.iter().any(|(k, _)| *k == key)
    {
        // Straight alpha, as the canvas's own textures take it.
        let image = super::display::display_image(display.as_deref(), picture);
        if s.textures.len() >= SNAPSHOT_DISPLAYS {
            drop(s.textures.remove(0));
        }
        s.textures.push((key, ctx.load_texture("move-drag-snapshot", image, egui::TextureOptions::LINEAR)));
    }
    let texture = s.textures.iter().find(|(k, _)| *k == key).map(|(_, t)| t);
    let (Some(texture), Some((dx, dy))) = (texture, offset) else { return Vec::new() };
    let Some((r, uvs)) = snapshot_quad(s.rect.translate(dx, dy), s.clip) else { return Vec::new() };
    let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
    let mut mesh = egui::Mesh::with_texture(texture.id());
    for ((x, y), uv) in corners.into_iter().zip(uvs) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: view.to_screen(craft::behavior::kurbo::Point::new(f64::from(x), f64::from(y))),
            uv,
            color: egui::Color32::WHITE,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    vec![egui::Shape::mesh(mesh)]
}

/// The part of a snapshot drawn at `full` that lies on `clip` (the canvas, or the artboard holding
/// the layers), and the texture coordinates of its corners (clockwise from the top left): the
/// layers' pixels beyond it stay hidden, as in the live preview and the result. In document space,
/// so rotated views clip it too.
fn snapshot_quad(full: Rect, clip: Rect) -> Option<(Rect, [egui::Pos2; 4])> {
    let r = full.intersect(&clip);
    if r.is_empty() || full.is_empty() {
        return None;
    }
    let (w, h) = (full.width() as f32, full.height() as f32);
    let (u0, v0) = ((r.x0 - full.x0) as f32 / w, (r.y0 - full.y0) as f32 / h);
    let (u1, v1) = ((r.x1 - full.x0) as f32 / w, (r.y1 - full.y0) as f32 / h);
    Some((r, [egui::pos2(u0, v0), egui::pos2(u1, v0), egui::pos2(u1, v1), egui::pos2(u0, v1)]))
}

impl MovePreview {
    fn key(&self) -> u64 {
        self.key_base() + self.offsets.len() as u64
    }
    fn key_base(&self) -> u64 {
        if let Some((_, base)) = self.floating {
            return base;
        }
        BASE + self.aim as u64 * AIM_STEP + if self.pattern { PATTERN_BIT } else { 0 }
    }
    fn offset_of(&self, key: u64) -> Option<(i32, i32)> {
        if key == 0 {
            return Some((0, 0));
        }
        // A key of another mode or target is far outside `offsets`.
        let i = usize::try_from(key.checked_sub(self.key_base() + 1)?).ok()?;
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
        // A layer whose mask moves alone stays put and changes there, however far the mask goes.
        let moved = b.translate(d.0, d.1);
        let reach = if !self.stationary && self.alone.is_empty() { moved } else { moved.union(&b) };
        Some(reach.inflate(1).intersect(&self.canvas))
    }
}

/// Capture Pattern Preview when lifting a channel. Scripts can explicitly opt out.
pub(crate) fn float_params(app: &PhotocraftApp, id: &str, params: serde_json::Value) -> serde_json::Value {
    if id != "select.float" || !crate::view_cmds::pattern_preview_on(app) || params.get("wrap").is_some() {
        return params;
    }
    pattern_wrap(app, if params.is_null() { json!({}) } else { params })
}

/// `layer.translate` params, plus `"wrap": true` while View › Pattern Preview is on.
pub(crate) fn pattern_wrap(app: &PhotocraftApp, mut args: serde_json::Value) -> serde_json::Value {
    if crate::view_cmds::pattern_preview_on(app)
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
    if channel_drag_stale(app) {
        return (0, 0);
    }
    app.canvas_tools.selection.drag_offset().or_else(|| app.canvas_tools.mover.offset()).unwrap_or((0, 0))
}

/// Native wrapped samples carry a wrapped outline, rather than a translated copy of its
/// old segments. The canvas caches that projection per source/offset, even with pixel preview off.
pub(crate) fn wrapped_selection_offset(app: &PhotocraftApp, idx: usize) -> Option<(i32, i32)> {
    if app.session.active_index() == Some(idx)
        && let Some(f) = floating_channel(app)
    {
        return f.wrapped_outline.as_ref().and_then(|_| floating_offset(app));
    }
    (crate::view_cmds::pattern_preview_on(app) && app.session.active_index() == Some(idx) && channel_target(app).is_some() && carries_selection(app))
        .then(|| drag_offset(app))
        .flatten()
}

/// Native channel placement also needs dense work buffers for a selected patch.
fn channel_over_live_limit(doc: &Document, target: MoveTarget) -> bool {
    if let MoveTarget::Color(id, _) = target {
        if live_bytes(doc, &[id], MoveAim::Layer) > LIVE_LIMIT {
            return true;
        }
        if doc.selection.is_none() {
            return false;
        }
    }
    target.bounds(doc).is_some_and(|b| b.size().area() > LIVE_LIMIT / 16)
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
    let aim = move_aim(app);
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
    let pattern = app.ui.view.pattern_preview_of(Some(doc_id));
    // A toggle of Pattern Preview (or of the targeted mask) mid-drag drops the old keys; `damage` is then `None` and the
    // canvas recomposites, so preview pixels and the release share the live mode.
    if app.move_preview.as_ref().is_some_and(|p| p.doc == doc_id && p.revision == revision && (p.floating.is_some() || p.pattern != pattern || p.aim != aim)) {
        app.move_preview = None;
    }
    let fresh = app.move_preview.as_ref().is_some_and(|p| p.doc == doc_id && p.revision == revision);
    if !fresh {
        let generation = photocraft_raster::spill::read_error_generation();
        let (alone, whole, ids) = if let Some((target, _)) = channel {
            (Vec::new(), Vec::new(), target.layer().into_iter().collect())
        } else {
            let (alone, whole) = photocraft_engine::layer_multi_cmds::split_move(&doc, st.selected_layers(), aim);
            let ids: Vec<_> = whole.iter().chain(alone.iter().filter(|id| !whole.contains(id))).copied().collect();
            (alone, whole, ids)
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
        let (bounds, too_big, live_mockup) = match channel {
            Some((target, _)) => {
                let reach = if matches!(target, MoveTarget::Color(..)) { bounds } else { None };
                (reach, channel_over_live_limit(&doc, target), false)
            }
            None => {
                let bounds = bounds.map(|b| moving.iter().filter_map(|id| shape_reach(doc.layer(*id)?, canvas)).fold(b, |acc, r| acc.union(&r)));
                // A surface mockup can extend differently on either side at its new position.
                let reach = moving
                    .iter()
                    .filter_map(|id| doc.layer(*id))
                    .filter_map(|layer| match &layer.content {
                        photocraft_doc::LayerContent::Smart(sm) if sm.filters_enabled => Some(sm),
                        _ => None,
                    })
                    .flat_map(|sm| sm.smart_filters.iter())
                    .filter(|f| f.visible && f.params["__mockupSurface"] == true)
                    .flat_map(|f| [&f.params["horizontal"], &f.params["vertical"]])
                    .filter_map(serde_json::Value::as_f64)
                    .map(|scale| (scale.abs().min(999.0) * 2.56).ceil() as i32)
                    .max()
                    .unwrap_or(0);
                let mockups = photocraft_engine::layer_multi_cmds::affected_mockups(&doc, &ids, false);
                let dependent = mockups.iter().any(|id| !moving.contains(id));
                // A Multichannel Background moves the inks, which can print anywhere on the canvas.
                let inks = ids.iter().any(|id| photocraft_engine::layer_multi_cmds::moves_inks(&doc, *id));
                let bounds = if dependent || inks { None } else { bounds };
                let bounds = bounds.map(|b| if b.is_empty() { b } else { b.inflate(reach) });
                let live_mockup = mockups.iter().filter_map(|id| doc.layer(*id)).any(|layer| {
                    matches!(&layer.content, photocraft_doc::LayerContent::Smart(sm) if sm.filters_enabled && sm.smart_filters.iter().any(|f|
                        f.visible && f.params["__mockupSurface"] == true
                    ))
                });
                (bounds, over_live_limit(&doc, &whole, &alone, aim, LIVE_LIMIT) || costly_to_redraw(&doc, bounds), live_mockup)
            }
        };
        // A whole-layer snapshot can follow a drag if it has one clip and plain alpha
        // compositing reproduces it. Wrapped tiles, lone masks and channels use their own preview.
        let snapshot = if channel.is_none()
            && !live_mockup
            && too_big
            && aim == MoveAim::Layer
            && !pattern
            && let Some(bounds) = bounds
            && let Some(clip) = snapshot_clip(&doc, &ids, canvas)
            && snapshot_composites_alike(&doc, &ids, &moving)
        {
            start_snapshot(&doc, &moving, bounds, clip)
        } else {
            None
        };
        if channel.is_none() && too_big {
            let shown = if snapshot.is_some() { "as a snapshot of the layers" } else { "as an outline" };
            log::info!("move: dragging {} layer(s) {shown} (too costly to redraw live), the release redraws once", ids.len());
        }
        photocraft_engine::channel_transform::check_capture(&doc, generation).ok()?;
        app.move_preview = Some(MovePreview {
            doc: doc_id,
            revision,
            ids,
            whole,
            alone,
            aim,
            moving,
            bounds,
            stationary: channel.is_some(),
            background,
            canvas,
            offsets: Vec::new(),
            shown: None,
            floating: None,
            too_big,
            snapshot,
            pattern,
        });
    }
    // The size from which the canvas redraws a step in the background, while such a redraw has shown nothing yet.
    let pending = app.gpu.as_ref().filter(|_| crate::background_redraw::view_pending(app, doc_id)).map(|gpu| gpu.defer_px());
    let p = app.move_preview.as_mut()?;
    if p.too_big {
        // Once its snapshot is ready (and the pointer has moved), the canvas shows the document
        // with the moving layers hidden, at one preview key: hiding them redraws where they were,
        // once; the snapshot follows the pointer; the release redraws where they were and are.
        let ready = p.snapshot.as_ref().is_some_and(|s| s.picture.is_some());
        if !ready || offset == (0, 0) && p.offsets.is_empty() {
            return None;
        }
        if p.shown.is_none() {
            let mut hidden = (*doc).clone();
            for id in &p.ids {
                if let Some(l) = hidden.layer_mut(*id) {
                    l.visible = false;
                }
            }
            let hidden = photocraft_engine::mode_cmds::display_document(&hidden).unwrap_or(hidden);
            p.shown = Some(Arc::new(hidden));
            // The key's offset is (0, 0): its damage is where the layers were.
            p.offsets = vec![(0, 0)];
        }
        return Some((p.shown.clone()?, p.key()));
    }
    if offset == (0, 0) && p.offsets.is_empty() {
        return None;
    }
    // A step would start the running redraw over: faster than it draws, the drag showed nothing until it
    // stopped. The canvas stays at the last step until its picture (or, with none to come, the blocks
    // in view of its change) lands, which asks for the next frame. The wait is sized on what the canvas
    // would redraw for the step, as `damage`, `damage_since` and the refresh size it: where the layers are
    // shown and would be, widened by the effects' reach and cut at the canvas, not on one position alone.
    if let (Some(limit), Some(shown), Some(&last)) = (pending, &p.shown, p.offsets.last())
        && step_redraw(p, last, offset, crate::canvas::textures::effect_reach(&doc.layers)).is_none_or(|r| r.size().area() >= limit)
    {
        return Some((shown.clone(), p.key()));
    }
    if p.shown.is_none() || p.offsets.last() != Some(&offset) || (channel.is_some() && p.background != background) {
        let generation = photocraft_raster::spill::read_error_generation();
        let t0 = crate::gpu_canvas::now_ms();
        let wrap = pattern.then_some(doc.bounds());
        use photocraft_engine::layer_multi_cmds::moved_wrapping;
        let (whole, alone) = (&p.whole, &p.alone);
        let shift = || {
            if let Some((target, copy)) = channel {
                let mut d = (*doc).clone();
                target.apply(&mut d, offset, background, wrap, copy)?;
                return Ok(d);
            }
            if whole.is_empty() {
                return moved_wrapping(&doc, alone, offset.0, offset.1, aim, wrap);
            }
            let d = moved_wrapping(&doc, whole, offset.0, offset.1, MoveAim::Layer, wrap)?;
            if alone.is_empty() { Ok(d) } else { moved_wrapping(&d, alone, offset.0, offset.1, aim, wrap) }
        };
        // A running redraw, of any document, keeps the shared pool full, and the UI thread would wait
        // behind its blocks. The slot: nor may it wait behind a snapshot still rendering.
        #[cfg(not(target_arch = "wasm32"))]
        let moved = {
            let slot = if app.redraws.is_empty() { None } else { SnapshotSlot::take() };
            match slot.as_ref().and_then(|_| snapshot_pool()) {
                Some(pool) => pool.install(shift),
                None => shift(),
            }
        };
        #[cfg(target_arch = "wasm32")]
        let moved = shift();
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

/// Fewest layers in a document for [`costly_to_redraw`] to count it as many-layered.
const MANY_LAYERS: usize = 64;
/// Smallest area (pixels) the moving layers cover for [`costly_to_redraw`].
const LARGE_AREA_PX: u64 = 16 << 20;

/// Whether showing a drag live would redraw a large area of a many-layered document every frame:
/// every pointer move recomposites where the layers were and are through the whole stack, which
/// on a storyboard of hundreds of layers took about 100 ms a frame and seconds of redrawing after
/// it. Such a drag shows its outline and arrow instead (as Preferences › Interface › Show
/// bounding box when dragging layer does) and the release redraws once.
fn costly_to_redraw(doc: &Document, bounds: Option<Rect>) -> bool {
    // A layer without bounds (an adjustment layer) shows over the whole canvas.
    let b = bounds.unwrap_or_else(|| doc.bounds()).intersect(&doc.bounds());
    let area = if b.is_empty() { 0 } else { u64::from(b.width()) * u64::from(b.height()) };
    area >= LARGE_AREA_PX && doc.walk().len() >= MANY_LAYERS
}

/// Whether a snapshot of the layers `moving` (the move targets `ids` and what they hold) of `doc`,
/// rendered alone and drawn over the canvas with plain alpha, looks as they will after the drop
/// (#16770). Not when a target, a group holding it or a layer blending through a pass-through
/// target blends other than Normal (Multiply over grey darkens the grey; the snapshot can't); when
/// a target or a group holding it is clipped to a base that stays put, or is the base of visible
/// clipped layers that stay put; when a visible adjustment layer, or a layer blending other than
/// Normal, that stays put applies to a target from above; or when a mask that stays put cuts
/// them: that of a group holding a target (the group stays, so its mask does, linked or not), or
/// a moving layer's unlinked mask.
fn snapshot_composites_alike(doc: &Document, ids: &[LayerId], moving: &[LayerId]) -> bool {
    use photocraft_doc::BlendMode;
    fn blends_normally(l: &photocraft_doc::Layer) -> bool {
        !l.visible
            || match l.blend {
                BlendMode::Normal => true,
                BlendMode::PassThrough => l.children().is_none_or(|c| {
                    c.iter().all(|c| {
                        // A visible adjustment inside the group composites onto the layers below it.
                        (!c.visible || !matches!(c.content, photocraft_doc::LayerContent::Adjustment(_))) && blends_normally(c)
                    })
                }),
                _ => false,
            }
    }
    /// Whether `l` has an enabled mask, of pixels or a vector one, that stays put while the layers
    /// in it move (`holder`: any) or while it moves itself (an unlinked one).
    fn mask_stays(l: &photocraft_doc::Layer, holder: bool) -> bool {
        l.mask.as_ref().is_some_and(|m| m.enabled && (holder || !m.linked)) || l.vector_mask.as_ref().is_some_and(|v| v.enabled && (holder || !v.linked))
    }
    let walk = doc.walk();
    let moving: std::collections::HashSet<LayerId> = moving.iter().copied().collect();
    // The drop leaves such a mask cutting the layers where it is; the snapshot, cut by it, would
    // carry it along.
    if walk.iter().any(|(_, _, l)| l.visible && moving.contains(&l.id) && mask_stays(l, false)) {
        return false;
    }
    let index: std::collections::HashMap<&[usize], usize> = walk.iter().enumerate().map(|(i, (p, _, _))| (p.as_slice(), i)).collect();
    let at = |path: &[usize]| index.get(path).map(|&i| walk[i].2);
    // Each clipped layer's clipping base (the nearest unclipped sibling below it), and whether a
    // base has a visible clipped layer above it that stays put. The walk lists a layer's lower
    // siblings before it, so one pass settles both.
    let mut base_of: Vec<Option<usize>> = vec![None; walk.len()];
    let mut stationary_clipped: Vec<bool> = vec![false; walk.len()];
    for (i, (path, _, l)) in walk.iter().enumerate() {
        let Some((&k, parent)) = path.split_last() else { continue };
        if !l.clipped || k == 0 {
            continue;
        }
        let Some(&below) = index.get([parent, &[k - 1]].concat().as_slice()) else { continue };
        base_of[i] = if walk[below].2.clipped { base_of[below] } else { Some(below) };
        if let Some(b) = base_of[i].filter(|_| l.visible && !moving.contains(&l.id)) {
            stationary_clipped[b] = true;
        }
    }
    for (i, (path, _, l)) in walk.iter().enumerate().filter(|(_, (_, _, l))| ids.contains(&l.id)) {
        if !blends_normally(l) {
            return false;
        }
        // The groups holding it: one blending other than Normal blends the picture against nothing.
        if (1..path.len()).filter_map(|n| at(&path[..n])).any(|g| !matches!(g.blend, BlendMode::Normal | BlendMode::PassThrough)) {
            return false;
        }
        // The groups holding it that stay put keep their masks where they are.
        if (1..path.len()).filter_map(|n| at(&path[..n])).any(|g| !moving.contains(&g.id) && mask_stays(g, true)) {
            return false;
        }
        // It and the groups holding it: clipped to a base that stays put (the snapshot hides the
        // base, so the compositor skips its clipping group), or the base of clipped layers that
        // stay put (the snapshot leaves them out, and hiding the base hides them on the canvas).
        for n in 1..=path.len() {
            let Some(&g) = index.get(&path[..n]) else { continue };
            if walk[g].2.clipped {
                if base_of[g].is_some_and(|b| !moving.contains(&walk[b].2.id)) {
                    return false;
                }
            } else if stationary_clipped[g] {
                return false;
            }
        }
        // Above it in the stack (later in the walk) and outside it, an adjustment or a layer
        // blending other than Normal applies to it when it sits beside it or beside a group
        // holding it, or inside pass-through groups there.
        let applies = |a_path: &[usize]| {
            let parent = &a_path[..a_path.len().saturating_sub(1)];
            let common = parent.iter().zip(path.iter()).take_while(|(x, y)| x == y).count();
            (common + 1..=parent.len()).filter_map(|n| at(&parent[..n])).all(|g| g.blend == BlendMode::PassThrough)
        };
        let affected = walk[i + 1..].iter().any(|(p, _, a)| {
            a.visible
                && (matches!(a.content, photocraft_doc::LayerContent::Adjustment(_)) || !blends_normally(a))
                && !moving.contains(&a.id)
                && !p.starts_with(path)
                && applies(p)
        });
        if affected {
            return false;
        }
    }
    true
}

/// Where a drag snapshot of the layers `ids` (the move targets) of `doc` may show on `canvas`
/// wherever it is dragged: the artboard holding them, which stays put and clips them there as the
/// document does (#13078), or the whole canvas for loose layers and for a board that moves itself.
/// `None` when they lie on different boards, or some on a board and some loose.
fn snapshot_clip(doc: &Document, ids: &[LayerId], canvas: Rect) -> Option<Rect> {
    let mut clips = ids.iter().map(|&id| {
        let board = doc.artboard_of(id).filter(|b| !ids.contains(b)).and_then(|b| doc.layer(b)?.artboard());
        board.map_or(canvas, |ab| ab.rect.intersect(&canvas))
    });
    let first = clips.next().unwrap_or(canvas);
    clips.all(|c| c == first).then_some(first)
}

/// Where shape layer `l` paints, effects included, not cut at the canvas as its rendered pixels
/// are: a drag brings the rest of it into view (#3946). `None` for other layers.
fn shape_reach(l: &photocraft_doc::Layer, canvas: Rect) -> Option<Rect> {
    let photocraft_doc::LayerContent::Shape(sh) = &l.content else { return None };
    let b = photocraft_vector::CompiledShape::new(sh, photocraft_vector::DEFAULT_TOLERANCE, canvas).bounds()?;
    Some(photocraft_compose::effects::output_bounds(l, b))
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
    let p = app.move_preview.as_ref().filter(|p| p.doc == doc && p.revision == revision && p.floating.is_none() && p.shown.is_some())?;
    if !p.moving.contains(&id) {
        return None;
    }
    // A snapshot drag's canvas shows the layers hidden; their outline follows the snapshot.
    if p.snapshot.is_some() {
        return drag_offset(app);
    }
    p.offsets.last().copied()
}

/// A floating selection's offset plus the offset of its active drag.
pub(crate) fn floating_offset(app: &PhotocraftApp) -> Option<(i32, i32)> {
    let st = app.session.active()?;
    let f = photocraft_engine::float_cmds::floating(st)?;
    Some(f.offset_by(&st.doc, drag_delta(app)))
}

fn projected_float<'a>(app: &'a PhotocraftApp, f: &photocraft_engine::float_cmds::Floating, (dx, dy): (i32, i32)) -> Option<&'a Document> {
    let st = app.session.active()?;
    app.move_preview
        .as_ref()
        .filter(|p| {
            p.doc == st.doc.id
                && p.revision == st.revision
                && p.offsets.last() == Some(&(dx, dy))
                && p.floating.as_ref().is_some_and(|(source, _)| source.ptr_eq(&Arc::downgrade(&f.parts)))
        })
        .and_then(|p| p.shown.as_deref())
}

/// The tint and the transform controls use the same wrapped coverage. Reuse the
/// cached outline at rest or the live preview during a drag.
pub(crate) fn wrapped_float_outline<'a>(
    app: &'a PhotocraftApp,
    f: &'a photocraft_engine::float_cmds::Floating,
) -> Option<std::borrow::Cow<'a, photocraft_raster::Surface>> {
    use std::borrow::Cow;
    let outline = f.wrapped_outline.as_ref()?;
    let (dx, dy) = floating_offset(app)?;
    if (dx, dy) == f.offset {
        return Some(Cow::Borrowed(outline));
    }
    if let Some(doc) = projected_float(app, f, (dx, dy)) {
        return doc.selection.as_ref().map(Cow::Borrowed);
    }
    let tile = app.session.active()?.doc.bounds();
    photocraft_engine::layer_multi_cmds::wrapped_selection(f.parts.outline()?, dx, dy, tile).ok().map(Cow::Owned)
}

/// A wrapped piece can occupy both canvas edges.
pub(crate) fn channel_piece_bounds(app: &PhotocraftApp, f: &photocraft_engine::float_cmds::Floating) -> Option<Rect> {
    let (dx, dy) = floating_offset(app)?;
    let st = app.session.active()?;
    let bounds =
        if f.wrapped_outline.is_some() { wrapped_float_outline(app, f)?.content_bounds() } else { f.parts.outline()?.content_bounds().translate(dx, dy) };
    if f.layer.is_none() || st.doc.bounds().contains_rect(&bounds) {
        return Some(bounds);
    }
    // Outside the canvas, copying default-valued colour samples may leave
    // the layer's native extent unchanged. Use the same clip as the box after drop.
    let moved;
    let doc = if let Some(doc) = projected_float(app, f, (dx, dy)) {
        doc
    } else {
        moved = f.parts.moved(&st.doc, dx, dy).ok()?;
        &moved
    };
    let params = json!({"target": f.parts.target_param()});
    photocraft_engine::channel_transform::source_bounds(doc, f.layer, &params).ok()?
}

/// The document shown while a selection floats. Layer pieces are placed over
/// the cut-out layer. Native colour moves update the region spanning the
/// original selection and the shifted patch.
fn floating_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let st = app.session.documents().get(idx)?;
    let f = photocraft_engine::float_cmds::floating(st)?;
    let (doc_id, revision) = (st.doc.id, st.revision);
    // Undo can return a piece and a script can float another channel at the same
    // offset without advancing the document revision or drawing an intervening frame.
    let parts = Arc::downgrade(&f.parts);
    let fresh = app
        .move_preview
        .as_ref()
        .is_some_and(|p| p.doc == doc_id && p.revision == revision && p.floating.as_ref().is_some_and(|(source, _)| source.ptr_eq(&parts)));
    if !fresh {
        let bounds = f.parts.outline().or(st.doc.selection.as_ref()).map(|s| s.content_bounds());
        // Separate successive pieces within the Move preview key range.
        let base = BASE + (BASE >> 1) + (app.ui.alloc_id() % ((BASE >> 1) / PATTERN_BIT)) * PATTERN_BIT;
        let canvas = st.doc.bounds();
        app.move_preview = Some(MovePreview {
            doc: doc_id,
            revision,
            ids: f.layer.into_iter().collect(),
            whole: f.layer.into_iter().collect(),
            alone: Vec::new(),
            aim: MoveAim::Layer,
            moving: Vec::new(),
            bounds,
            stationary: matches!(f.parts.as_ref(), photocraft_engine::float_cmds::FloatingParts::Channel { .. }),
            background: app.session.tools.background,
            canvas,
            offsets: Vec::new(),
            shown: None,
            floating: Some((parts, base)),
            too_big: matches!(f.parts.as_ref(), photocraft_engine::float_cmds::FloatingParts::Channel {target,..} if channel_over_live_limit(&st.doc,*target)),
            snapshot: None,
            pattern: f.wrapped_outline.is_some(),
        });
    }
    // Keep the resting picture while the outline follows the pointer. The
    // final offset displays normally after release, even on a large channel.
    let p = app.move_preview.as_ref()?;
    let outline_only = p.stationary && (p.too_big || app.session.prefs().interface.show_bounding_box_when_dragging_layer);
    let extra = if outline_only { (0, 0) } else { drag_delta(app) };
    let offset = f.offset_by(&st.doc, extra);
    if offset == (0, 0) && p.offsets.is_empty() {
        return None;
    }
    let st = app.session.documents().get(idx)?;
    let shown = app.move_preview.as_ref()?.offsets.last() != Some(&offset);
    if shown {
        let t0 = crate::gpu_canvas::now_ms();
        let d = photocraft_engine::float_cmds::displayed(st, extra)?;
        let d = photocraft_engine::mode_cmds::display_document(&d).unwrap_or(d);
        let p = app.move_preview.as_mut()?;
        p.shown = Some(Arc::new(d));
        p.offsets.push(offset);
        app.perf.span("floating preview", crate::gpu_canvas::now_ms() - t0);
    }
    let p = app.move_preview.as_ref()?;
    Some((p.shown.clone()?, p.key()))
}

/// The region the canvas redraws for a step of the drag from the layers at offset `from` to the ones at
/// `to`: the union of where they are at both (an empty side skipped, as in [`damage`]), widened by
/// `reach` unless empty (as `damage_since` does) and cut at the canvas (as `GpuCanvas::refresh_with` does).
/// `None` when the area is not known.
fn step_redraw(p: &MovePreview, from: (i32, i32), to: (i32, i32), reach: i32) -> Option<Rect> {
    let (a, b) = (p.area(from)?, p.area(to)?);
    let r = if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    };
    Some(if r.is_empty() { r } else { r.inflate(reach).intersect(&p.canvas) })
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

/// A Move drag's release, which made revision `revision` of document `doc`: what the canvas
/// showed at each of the drag's preview keys, so a cache that last drew one redraws only what
/// differs from the result ([`drop_damage`]).
pub(crate) struct MoveDrop {
    doc: DocId,
    revision: u64,
    key_base: u64,
    /// Where preview key `key_base + 1 + i` drew the moving layers, at `areas[i]`.
    areas: Vec<Option<Rect>>,
    /// A snapshot drag's: the key that showed the document with the layers hidden where they were,
    /// and where they landed, the only area that differs from it.
    landed: Option<(u64, Rect)>,
}

/// What a cache that last drew Move preview key `key` must redraw to show revision `revision` of
/// document `doc`, made by the drag's release: for a snapshot drag's hidden-layers key, where the
/// layers landed (widened by `reach` for their effects); for another preview, where it drew the
/// layers plus `moved`, the move's own damage (where they were and are), since the pointer may
/// have gone beyond both before the release. `None` when unknown: the caller redraws everything.
pub(crate) fn drop_damage(app: &PhotocraftApp, doc: DocId, revision: u64, key: u64, moved: Option<Rect>, reach: i32) -> Option<Rect> {
    let d = app.move_drop.as_ref().filter(|d| d.doc == doc && d.revision == revision)?;
    if let Some((k, r)) = d.landed
        && k == key
    {
        return Some(if r.is_empty() { r } else { r.inflate(reach) });
    }
    let shown = (*d.areas.get(usize::try_from(key.checked_sub(d.key_base + 1)?).ok()?)?)?;
    let moved = moved?;
    Some(if shown.is_empty() {
        moved
    } else if moved.is_empty() {
        shown
    } else {
        moved.union(&shown)
    })
}

/// Whether a Move drag shows (or is about to show) a snapshot of its layers rather than an arrow.
pub(crate) fn snapshot_drag(app: &PhotocraftApp) -> bool {
    app.move_preview.as_ref().is_some_and(|p| p.snapshot.is_some())
}

/// Whether the canvas shows a Move drag's layers at the pointer.
pub(crate) fn showing(app: &PhotocraftApp) -> bool {
    app.move_preview.as_ref().is_some_and(|p| p.shown.is_some()) || app.session.active_index().is_some_and(|idx| gpu_showing(app, idx))
}

/// Whether `key` is a Move drag preview key.
pub(crate) fn is_preview_key(key: u64) -> bool {
    key > BASE && key < BASE << 1
}

/// Does a Move drag of whole layers take the selection along? With several layers selected, as
/// in Photoshop (#7538), or a lone layer that moves whole (a shape or type layer, #21860): their
/// selected pixels can't float, so the layers move and the marching ants follow them. So does any
/// layer dragged from outside the selection (#27053).
/// A native channel drag takes the outline with its selected samples.
pub(crate) fn carries_selection(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| {
        let selected = st.selected_layers();
        st.doc.selection.is_some()
            && (app.move_mods.takes_selection()
                || selected.len() > 1
                || channel_target(app).is_some()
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
    let pattern = crate::view_cmds::pattern_preview_on(app);
    let drag = app.channel_drag.take();
    let preview = app.move_preview.take();
    // A snapshot drag's canvas shows the layers hidden, drawn where they were: after the move it
    // differs only where they land, so that is all the drop redraws (not one rectangle around
    // both places: up to 585 MP for a 108 MP photo moved across a storyboard).
    let landed = preview.as_ref().filter(|p| p.snapshot.is_some() && p.shown.is_some() && p.offsets == [(0, 0)]).and_then(|p| Some((p.key(), p.area(at)?)));
    // Where each preview the canvas may still show drew the layers.
    // Not under Pattern Preview: its pixels wrap, so a partial redraw would leave the far edge stale.
    let drawn = preview
        .as_ref()
        .filter(|p| !p.stationary && !p.pattern && !pattern)
        .map(|p| (p.doc, p.key_base(), p.offsets.iter().map(|o| p.area(*o)).collect::<Vec<_>>()));
    let shown = preview.filter(|p| {
        p.shown.is_some() && p.offsets.last() == Some(&at) && p.pattern == pattern && (!p.stationary || p.background == app.session.tools.background)
    });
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
    // A secondary CPU view can be ahead of the main canvas's fallback under the GPU overlay.
    // Recompose it from the committed samples.
    if had_gpu_preview {
        return;
    }
    // A layer that joined or left a board is clipped differently away from where the layers
    // landed (a loose layer a board was dropped on), so such a drop redraws the move's own damage.
    let landed = landed.filter(|_| result.get("nested").is_none());
    if let Some((doc, key_base, areas)) = drawn
        && let Some(st) = app.session.active().filter(|st| st.doc.id == doc)
    {
        if let Some((_, rect)) = landed {
            log::info!("move: the drop redraws only where the layers landed ({:.0} MP)", rect.size().area() as f64 / 1_048_576.0);
        }
        app.move_drop = Some(MoveDrop { doc, revision: st.revision, key_base, areas, landed });
    }
    // A layer that changed board is clipped by its new board, not the old one the preview showed,
    // so the canvas recomposites instead of keeping the preview.
    let Some(p) = shown.filter(|_| result.get("nested").is_none()) else { return };
    // An output that missed the last preview still needs to redraw where it saw the layer.
    crate::canvas::shown_as_document(app, p.doc, |key| key == p.key());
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
