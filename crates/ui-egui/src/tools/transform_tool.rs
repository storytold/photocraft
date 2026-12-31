//! Free Transform (⌘T): bounding box with handles over the canvas, live preview, commit via the
//! engine's `edit.transform` (one quad for scale/rotate/skew/distort/perspective).
//!
//! The box, its gestures, cursors, snapping and the session's own undo steps are the framework's
//! `TransformSession` and `TransformOverlay`; this module opens the session, previews the moving
//! pixels and commits through the engine. ↩ commits, Esc cancels. Undo and Redo step through the
//! session's own changes, not the document's history.

use std::sync::Arc;

use craft::behavior::geometry::{SnapLine, TransformMode};
use craft::draw::ui::transform::{Interpolation, TransformPreset, TransformSettings, TransformTool};
use craft::imaging::ui::transform_preview::{PreviewPixels, PreviewTextures, StyledPreview};
use craft::imaging::ui::warp::WarpSplit;
use egui::Color32;
use photocraft_algo::transform::Homography;
use photocraft_doc::{DocId, Document, LayerContent, LayerId};
use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome};
use photocraft_geom::warp::{BezierMesh, Warp, WarpStyle};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::{FreeTransform, MadeLayer, SessionWarp, Tool};

mod begin;
mod clip;
#[cfg(test)]
pub(crate) use begin::{SMART_FILTERS_GROUP, SMART_FILTERS_KEPT, SMART_FILTERS_ONE, SMART_FILTERS_PREF, SMART_FILTERS_SEVERAL};
pub(crate) use begin::{refuses_linked, video_canvas_frame, video_layer_to_convert};
mod commit;
mod draw;
mod in_place;
mod live_mask;
pub(crate) use draw::committed_columns;
mod options_bar;
mod preview;
mod sharp_type;
mod warp;

#[cfg(test)]
pub(crate) use begin::moving_texel;
pub(crate) use begin::{HeldNotice, refuse_locked, show_held_notice};
pub use begin::{
    WARP_ONE_LAYER, begin, begin_copy, begin_distorting, begin_from_frame, begin_placed, begin_rotating, begin_scaling, begin_selection, begin_symmetry,
    begin_warp, enter_warp, hold_warp, leave_warp, warps_active_layer, warps_type,
};
pub(crate) use begin::{begin_content_aware, begin_from_controls, begin_layer_warp, begin_path_target};
pub(crate) use begin::{moving_layers, several_box};
use clip::ClipSource;
pub(crate) use commit::apply_waiting_warp;
pub(crate) use commit::{
    COMMIT_FIRST, SAVE_FOR_WEB, TASK_BAR_CLICK, answer_live_shape, before_save, commit_for_save, committing, greys_layer_menu, on_screen, points_preset,
    transform_document, unsaved_transform, work_path_preset,
};
pub use commit::{apply_box, apply_click, auto_commit, cancel, commit, end_if_left, follow_edits, intercept, is_enabled, on_job_event};
#[cfg(test)]
pub(crate) use draw::styled_composite;
#[cfg(test)]
pub(crate) use draw::{NavigatorAbove, navigator_above_key};
pub use draw::{SessionShown, show_in_canvas};
pub(crate) use draw::{forget_navigator_above, navigator_shapes};
pub(crate) use draw::{moves_selection, selection_map, warp_grid_menu};
pub(crate) use live_mask::{live_mask_damage, live_mask_doc, live_mask_drawn, live_mask_key};
pub(crate) use options_bar::{
    bar_key, bar_layout_key, check_custom_grid, custom_grid_command, note_press, owns_custom_grid, popup_just_clicked, run_custom_grid,
};
pub use options_bar::{options_bar, reset_warp};
pub(crate) use preview::show_only;
use preview::{Above, composite_image, detach_unkept_clips};
#[cfg(test)]
use preview::{covering, preview_image};
pub(crate) use preview::{has_adjustments_over, has_clipped_over, has_uncovered_over, has_visible_under, solo_layer};
pub(crate) use preview::{poll_preview, read_surface};
pub(crate) use sharp_type::sharpen_type;
pub(crate) use warp::{cylinder_values, flat_warp_grid, nudge_step, nudge_warp};
pub use warp::{edit_session_warp, picked_inner_anchor, picked_split_point, split};

/// Whether the open box holds back `id`: Cut, Copy and Copy Merged read the document's pixels, which
/// don't have the transform yet, so the reference application greys them until the box is committed
/// or cancelled (#12876). Only in the box's own document: one still being applied in the background
/// doesn't stop a copy in another tab. Layer via Copy and Cut make a layer and are a different case.
pub(crate) fn holds_clipboard(app: &PhotocraftApp, id: &str) -> bool {
    matches!(id, "edit.copy" | "edit.cut" | "edit.copyMerged")
        && app.ui.transform.is_some()
        && transform_document(app).is_none_or(|home| app.active_doc_id().ok() == Some(home))
}

/// Opens a prepared box once its job has landed (see [`Preparing`]).
type FinishPrepared = Box<dyn FnOnce(&mut PhotocraftApp, preview::Prepared) -> Result<(), String>>;

/// A large layer's box being prepared as a job (`begin::on_prepared` opens it when it lands).
pub(crate) struct Preparing {
    job: JobId,
    out: Arc<std::sync::Mutex<Option<preview::Prepared>>>,
    finish: FinishPrepared,
    /// The id the box gets when it opens.
    session: u64,
    /// The document and layer the box is for.
    layer: (DocId, LayerId),
    /// The layer was made for this box (⌥⌘T's copy, a placed file): the opened session gets the
    /// marker, and a box that never opens takes the layer back, as Esc would.
    made: Option<MadeLayer>,
    /// The Edit ▸ Transform ▸ Warp entry point should enter Warp as soon as the box opens.
    warp: bool,
}

/// The canvas key of an open box's preview document (`display_doc`).
pub(crate) fn preview_key(session: u64) -> u64 {
    (1 << 40) + session
}

/// Where the document under an open box differs from the document itself: the moving layer
/// (hidden, or its selected pixels lifted out) and the layers drawn over the box instead
/// ([`preview::Above`]). Kept from when the box opens until the next one, so opening, canceling
/// and committing redraw that area instead of the whole canvas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenArea {
    pub doc: DocId,
    pub key: u64,
    /// The document revision the preview was built from.
    pub revision: u64,
    pub area: photocraft_geom::Rect,
}

/// The canvas damage between the document and an open box's preview of it, either way, at the
/// revision the box opened on; on a commit (one revision later) also what the commit changed.
/// `None` (redraw everything) for anything else, e.g. a box that followed an edit while open.
pub(crate) fn damage(
    app: &PhotocraftApp,
    doc: DocId,
    seen: (u64, u64),
    now: (u64, u64),
    last_damage: Option<photocraft_geom::Rect>,
) -> Option<photocraft_geom::Rect> {
    let o = app.transform_area.filter(|o| o.doc == doc)?;
    let opening = seen.1 == 0 && now.1 == o.key && seen.0 == o.revision && now.0 == o.revision;
    let canceled = seen.1 == o.key && now.1 == 0 && seen.0 == o.revision && now.0 == o.revision;
    if opening || canceled {
        return Some(o.area);
    }
    // Committed: the box's preview, replaced by the document with the transform applied.
    if seen.1 == o.key && now.1 == 0 && seen.0 == o.revision && now.0 == o.revision + 1 {
        let done = last_damage?;
        return Some(if done.is_empty() { o.area } else { o.area.union(&done) });
    }
    None
}

/// Preview state that isn't serialisable: the document without the transformed pixels, and
/// full-resolution textures of those pixels.
pub struct OpenPreview {
    pub session: u64,
    pub doc: Arc<Document>,
    pub textures: PreviewTextures,
    pub opacity: f32,
    /// The moving texture's original document bounds when different from the box's frame.
    texture_frame: Option<craft::behavior::kurbo::Rect>,
    /// The file policy of the request that opened the preview, including across later frames.
    source_authorize: Option<crate::services::AutomationAuthorizeFn>,
    preparation: preview::Preparation,
    /// The layers stacked over the moving one, drawn over its pixels ([`Above`]).
    above: Option<Above>,
    /// A layer with a style (#3653) or in a clipping group (#6700): its pixels composited with the
    /// style, or with the group, as the box has them now, drawn instead of the bare pixels.
    styled: Option<StyledPreview>,
    /// The clipping group's, or several layers' stack, composite at the Navigator's scale, made when the Navigator
    /// first draws it.
    navigator_styled: std::sync::OnceLock<StyledPreview>,
    /// The moving texels are read without the layer's style and the adjustments over it, for a
    /// composite that lays those on itself (flattened texels never hold its opacity and fill). A layer
    /// composited only for its unlinked mask (#4560) or a group's (#27058) is `styled` with texels that
    /// still hold the adjustments over it.
    bare: bool,
    /// The moving texels were read for the in-place composite ([`preview::Flat::in_place`]): the
    /// layer needs its place in the stack ([`in_place::needed`]). Read again when that changes ([`follow_edits`]).
    in_place_texels: bool,
    /// The armed split tool of the Warp phase, one-shot (#12498). Hover, placing and the quick split are the
    /// warp grid's.
    split: Option<WarpSplit>,
    warp_grid: warp::GridSelection,
    /// The tool the session began with: picking another one applies the transform.
    tool: Tool,
    /// Free Transform Path: the path as it was, drawn through the box instead of pixels.
    path: Option<photocraft_doc::vector::Path>,
    /// Free Transform Points (#13209): the anchors of that path the box moves, `[subpath, knot]`.
    /// Set, the outline follows the box only there and the rest of the path stays put.
    path_points: Option<Vec<[usize; 2]>>,
    /// A layer's session keeps `doc` and `opacity` up to date with edits made while the box is
    /// open ([`follow_edits`]); `None` for a lone mask or channel and Transform Selection.
    follow: Option<Follow>,
    /// The part of the Background the box moves: `doc` shows the background colour where it was.
    vacated: Option<VacatedPart>,
    /// The commit running as a background job (#1015): the moving pixels stay on screen, without
    /// the box, until it lands; Esc cancels it. The session ends with the job.
    pub(crate) committing: Option<JobId>,
    /// Content-Aware Scale's live preview (cas_transform.rs).
    pub(crate) content_aware: Option<crate::cas_transform::Live>,
    /// While a smart object's stored warp is edited (begin.rs `preview_without_smart_warp`):
    /// the texels of the mode the session is not in. Warp mode shows the source without the
    /// warp, Free Transform the layer's render with it; leaving or re-entering Warp mode, and
    /// Undo across it, swap them.
    other_texels: Option<OtherTexels>,
    /// Stored-warp preview pair set aside while editing a later ordinary Warp (`keep_placed_masks_in_warp`),
    /// restored when Undo steps back into that stored warp (`commit.rs`).
    saved_stored_warp: Option<OtherTexels>,
    /// Ordinary-warp preview pair set aside when Undo steps back into an earlier stored warp,
    /// restored on Redo forward into the ordinary Warp (`commit.rs`).
    saved_ordinary_warp: Option<OtherTexels>,
    /// A box over several layers (#6501): their composite, which `textures` holds.
    several: Option<Several>,
    /// The moving layer's clipping group (#6700), composited through `styled`.
    clip: Option<clip::ClipPreview>,
    /// The document area `textures` cover when it is more than the box's frame: a paragraph's
    /// letters that draw outside its text box, or point type's ink past its text box (faux italic,
    /// baseline shift, overhanging glyphs, #20036). They are mapped through the frame's transform.
    texture_rect: Option<photocraft_geom::Rect>,
    /// The pixels of the smart objects one layer's box moves (the layer, or those in the group) drawn
    /// without their smart filters; empty when it moves none, or shows them filtered.
    unfiltered: preview::Unfiltered,
    /// The layers under a moving layer whose blend mode reaches them, rendered for its composite
    /// (#11588).
    backdrop: crate::transform_fx::Backdrop,
    /// A warp kept while the box is in a box mode picked in Warp mode ([`hold_warp`], #12493).
    held: Option<HeldWarp>,
    /// One entry per Undo that came back into Warp mode, newest last: whether it undid a hold, so its Redo holds the
    /// warp again instead of dropping it (commit.rs `step`). Emptied once the session has nothing to redo.
    redo_holds: Vec<bool>,
    /// Each warp Warp mode went on as from a held one, with that hold ([`enter_warp`]): an Undo of that step holds
    /// it again.
    resumed: Vec<(Warp, HeldWarp)>,
    /// The session was opened by the Warp command, not switched to Warp from an open box: Undo stops at the
    /// Warp it opened with (#29243, commit.rs `undo_leaves_opening_warp`).
    opened_in_warp: bool,
    /// Editable type set again at the box's scale in the background (#5901, #25135).
    sharpening: Option<sharp_type::Sharpening>,
    /// The composites of content that has to show in its place in the stack ([`in_place`], #17296).
    in_place: in_place::InPlace,
    /// A lone layer mask's live preview ([`live_mask_doc`]).
    live_mask: Option<live_mask::LiveMask>,
}

/// Whether the open box can draw its moving pixels and the document underneath them.
pub fn preview_ready(app: &PhotocraftApp) -> bool {
    app.transform_preview.as_ref().is_some_and(OpenPreview::ready)
}

/// The size of the open box's moving texels, which changes when editable type set again at the
/// box's scale replaces them (sharp_type.rs): the canvas is drawn again to show them.
pub fn preview_texels(app: &PhotocraftApp) -> Option<[usize; 2]> {
    app.transform_preview.as_ref().map(|pv| pv.textures.size())
}

impl OpenPreview {
    pub(crate) fn ready(&self) -> bool {
        matches!(self.preparation, preview::Preparation::Ready)
    }

    /// A preview of `doc` with `textures` as the moving pixels, with nothing else shown or running.
    fn new(session: u64, doc: Arc<Document>, textures: PreviewTextures, tool: Tool) -> Self {
        Self {
            session,
            doc,
            textures,
            opacity: 1.0,
            texture_frame: None,
            source_authorize: None,
            preparation: preview::Preparation::Ready,
            above: None,
            styled: None,
            navigator_styled: Default::default(),
            bare: false,
            in_place_texels: false,
            split: None,
            warp_grid: warp::GridSelection::default(),
            tool,
            path: None,
            path_points: None,
            follow: None,
            vacated: None,
            committing: None,
            content_aware: None,
            other_texels: None,
            saved_stored_warp: None,
            saved_ordinary_warp: None,
            several: None,
            clip: None,
            texture_rect: None,
            unfiltered: preview::Unfiltered::new(),
            backdrop: crate::transform_fx::Backdrop::default(),
            held: None,
            redo_holds: Vec::new(),
            resumed: Vec::new(),
            opened_in_warp: false,
            sharpening: None,
            in_place: in_place::InPlace::new(session),
            live_mask: None,
        }
    }

    /// The canvas key of `doc` ([`preview_key`]), another one each time the background colour in it changed.
    pub(crate) fn key(&self) -> u64 {
        preview_key(self.session) + self.vacated.as_ref().map_or(0, |v| (v.changes & 0x7fff) << 24)
    }

    pub(crate) fn backdrop(&self) -> &crate::transform_fx::Backdrop {
        &self.backdrop
    }

    /// Whether the box moves the whole layer, not only its selected part.
    pub(crate) fn moves_whole(&self) -> bool {
        self.clip.is_some()
    }
}

/// The moving pixels of a box over several layers ([`begin_several`]): the layers composited on
/// their own, with their styles, opacity and masks. Composited again when an edit made while the
/// box is open changes how they look ([`follow_edits`]), since nothing is tinted at draw time.
struct Several {
    name: String,
    max_side: usize,
    ids: Vec<LayerId>,
    /// The pixels a selection lifted out of moving pixel layers, as the box opened. Every other
    /// moving layer (groups, type, shapes, smart objects, pixel layers without a selection) moves
    /// whole, so the live document holds what it moves, children and their looks included.
    lifted: Vec<(LayerId, photocraft_raster::Surface)>,
    /// The moving smart objects without their smart filters, kept so that an edit elsewhere does not render them again.
    unfiltered: preview::Unfiltered,
    /// The document showing only the moving layers, as last composited.
    moving: Document,
    /// The box's frame.
    frame: photocraft_geom::Rect,
    /// The document area the texture covers: the frame grown by the reach of the moving layers'
    /// styles, so a shadow, glow or outside stroke past their content moves with the box.
    rect: photocraft_geom::Rect,
    /// Each moving layer on its own over `rect`, from the bottom up, when a shown layer that
    /// stays lies between two of them in the stack (#17842) or blends over them (#27067): the
    /// preview then composites the stack with them where the box puts them
    /// ([`preview::StackSource`]), so that layer keeps its place. `None` otherwise: one texture moves over the layers it covers.
    stack: Option<Vec<(LayerId, PreviewTextures)>>,
    /// The documents the stack is composited from, at the scales it was last asked for ([`preview::StackSource`]).
    reduced: std::sync::Mutex<Vec<Arc<preview::Reduced>>>,
}

/// Preview preparation can outlive the automation request that opened the box. Respect the
/// session's file access policy whenever a preview needs to read a linked source.
fn preview_authorization(app: &PhotocraftApp) -> Option<crate::services::AutomationAuthorizeFn> {
    app.session.authorize.or_else(|| if app.automation_input { app.session.automation_gate.or(app.services.automation_authorize) } else { None })
}

impl Several {
    /// `live` showing only the layers `ids`, with the `lifted` pixels in place of their layers' and the
    /// smart objects as `unfiltered` holds them, which is brought up to date first.
    /// Clipped layers whose clipping base is not moving are detached so the hidden base does not
    /// clip them away (#5239); clipping groups whose base moves with them stay clipped (#22617), except those
    /// moving whole over a base that lifts only its selected pixels: the rest of that base stays on
    /// the canvas, so clipped to the lifted part they would vanish over it.
    fn shown(live: &Document, ids: &[LayerId], lifted: &[(LayerId, photocraft_raster::Surface)], unfiltered: &mut preview::Unfiltered) -> Document {
        let mut d = live.clone();
        // Before `show_only`: whether a group base moves whole reads its children's own visibility.
        let lifted_ids: Vec<LayerId> = lifted.iter().map(|(id, _)| *id).collect();
        detach_unkept_clips(&mut d.layers, ids, &lifted_ids);
        show_only(&mut d.layers, ids);
        for id in ids {
            if let Some(l) = d.layer_mut(*id)
                && l.visible
            {
                preview::render_unfiltered(live, l, unfiltered);
                preview::show_unfiltered(l, unfiltered);
            }
        }
        for (id, surf) in lifted {
            if let Some(s) = d.layer_mut(*id).and_then(|l| l.surface_mut()) {
                *s = surf.clone();
            }
        }
        d
    }

    /// The bounds of the visible Smart Objects previewed without their filters, those in groups included.
    fn unfiltered_bounds(moving: &Document, ids: &[LayerId]) -> photocraft_geom::Rect {
        ids.iter()
            .filter_map(|&id| moving.layer(id).filter(|layer| layer.visible))
            .flat_map(preview::shown_within)
            .filter_map(|layer| match &layer.content {
                LayerContent::Smart(smart) if !smart.filters_enabled && !smart.smart_filters.is_empty() => {
                    smart.cache.as_ref().map(photocraft_raster::Surface::content_bounds)
                }
                _ => None,
            })
            .filter(|bounds| !bounds.is_empty())
            .fold(photocraft_geom::Rect::EMPTY, |rect, bounds| rect.union(&bounds))
    }

    /// Composite the moving layers over their frame and their styles' reach.
    fn render(&mut self, serials: &mut craft::ui::primitives::Serials) -> PreviewTextures {
        PreviewTextures::new(serials, self.name.clone(), self.pixels())
    }

    fn pixels(&mut self) -> PreviewPixels {
        // An unfiltered source can extend past the live layer bounds, for example after Offset.
        let extent = self.frame.union(&Self::unfiltered_bounds(&self.moving, &self.ids));
        // A paragraph's frame is its text box, but its letters can draw outside it: the texture keeps them.
        let ink = self
            .ids
            .iter()
            .filter_map(|id| self.moving.layer(*id))
            .filter(|l| matches!(l.content, LayerContent::Text(_)))
            .map(|l| photocraft_engine::transform_cmds::transform_bounds(&self.moving, l))
            .filter(|b| !b.is_empty())
            .fold(extent, |a, b| a.union(&b));
        self.rect = ink.inflate(style_reach(&self.moving, &self.ids));
        if self.stack.is_some() {
            let alone = self
                .ids
                .iter()
                .map(|id| {
                    let lifted = self.lifted.iter().any(|(l, _)| l == id);
                    let (image, uv) = composite_image(&preview::alone(&self.moving, *id, lifted), self.rect, self.max_side);
                    // Never painted, only resampled from: its name and serial key no texture.
                    let name = format!("{}-stack-{}", self.name, id.0);
                    (*id, PreviewTextures::new(&mut Default::default(), name, PreviewPixels::new(image, uv)))
                })
                .collect();
            self.stack = Some(alone);
        }
        let (image, uv) = composite_image(&self.moving, self.rect, self.max_side);
        PreviewPixels::new(image, uv)
    }
}

/// How far past their content the styles of the layers `ids` can draw, in document pixels: their
/// own, the layers' inside them and the groups' around them, since a group's style draws around
/// its children's composite and so adds to theirs.
fn style_reach(doc: &Document, ids: &[LayerId]) -> i32 {
    // An explicit stack rather than recursion: documents can nest deeply.
    let mut stack: Vec<(&photocraft_doc::Layer, i32)> = ids.iter().filter_map(|id| Some((doc.layer(*id)?, style_reach_around(doc, *id)))).collect();
    let mut reach = 0;
    while let Some((l, outer)) = stack.pop() {
        let here = outer.saturating_add(own_style_reach(l));
        reach = reach.max(here);
        if let LayerContent::Group(g) = &l.content {
            stack.extend(g.children.iter().map(|c| (c, here)));
        }
    }
    reach
}

/// How far past its content the style of `l` itself can draw.
fn own_style_reach(l: &photocraft_doc::Layer) -> i32 {
    if l.visible && photocraft_compose::effects::has_effects(l) { photocraft_compose::effects::margin(l).max(0) } else { 0 }
}

/// How far past layer `id`'s pixels the styles of the groups around it can draw: everything on its path but itself.
fn style_reach_around(doc: &Document, id: LayerId) -> i32 {
    let Some(path) = doc.path_of(id) else { return 0 };
    (1..path.len()).filter_map(|n| doc.layer_at(path.get(..n)?)).fold(0, |reach, group| reach.saturating_add(own_style_reach(group)))
}

/// The preview texels of the transform mode the session is not in ([`OpenPreview::other_texels`]).
/// The box each covers is the session's own: its undo steps bring the box with the warp.
struct OtherTexels {
    texture: PreviewTextures,
    /// The document area `texture` covers when it is more than the frame ([`OpenPreview::texture_rect`]).
    texture_rect: Option<photocraft_geom::Rect>,
    /// The pair is a stored smart-object warp's: the source without the warp and the render with
    /// it (`preview_without_smart_warp` in begin.rs). Texels kept for an ordinary Warp (an unlinked
    /// mask applied, a type layer read again) are not an unwarped source for the stored warp.
    stored_warp: bool,
    /// `texture` could not be read again after an edit (the source can't be rendered any more): it has the right shape
    /// for the other mode, so a step into it ([`swap_mode_texels`]) shows it, but picking the mode from the menu
    /// reads its texels anew instead.
    stale: bool,
}

/// What Warp mode the session is in: Free Transform's box, a smart object's stored warp, or an
/// ordinary Warp (including Warp Text and unstored meshes).
#[derive(Clone, Copy, PartialEq, Eq)]
enum WarpKind {
    Box,
    Ordinary,
    Stored,
}

fn warp_kind(warp: Option<&SessionWarp>) -> WarpKind {
    match warp {
        None => WarpKind::Box,
        Some(w) if !w.on_type && (w.replaces_stored || w.flat_over_stored.is_some()) => WarpKind::Stored,
        Some(_) => WarpKind::Ordinary,
    }
}

/// Swaps the session's texels with the other mode's, when there are any: the stored warp's edit
/// shows the source without the warp, the box the render with it.
fn swap_mode_texels(pv: &mut OpenPreview) {
    if let Some(o) = pv.other_texels.as_mut() {
        std::mem::swap(&mut pv.textures, &mut o.texture);
        std::mem::swap(&mut pv.texture_rect, &mut o.texture_rect);
        // What is kept now are the texels the session had, read after the last edit.
        o.stale = false;
    }
}

/// Swaps `pv.textures` across a Warp boundary between `had` and `now` without letting an ordinary
/// Warp overwrite or stand in for a stored warp's unwarped pair (#29635).
fn transition_mode_texels(pv: &mut OpenPreview, had: WarpKind, now: WarpKind) {
    if had == now {
        return;
    }
    match had {
        WarpKind::Box => {}
        WarpKind::Stored if pv.other_texels.as_ref().is_some_and(|o| o.stored_warp) => swap_mode_texels(pv),
        WarpKind::Ordinary if pv.other_texels.as_ref().is_some_and(|o| !o.stored_warp) => swap_mode_texels(pv),
        WarpKind::Stored | WarpKind::Ordinary => {}
    }
    match now {
        WarpKind::Box => {}
        WarpKind::Stored => {
            if !pv.other_texels.as_ref().is_some_and(|o| o.stored_warp) {
                if pv.other_texels.is_some() {
                    pv.saved_ordinary_warp = pv.other_texels.take();
                }
                pv.other_texels = pv.saved_stored_warp.take();
            }
            if pv.other_texels.as_ref().is_some_and(|o| o.stored_warp) {
                swap_mode_texels(pv);
            }
        }
        WarpKind::Ordinary => {
            if pv.other_texels.as_ref().is_some_and(|o| o.stored_warp) {
                pv.saved_stored_warp = pv.other_texels.take();
            }
            if pv.other_texels.is_none() {
                pv.other_texels = pv.saved_ordinary_warp.take();
            }
            if pv.other_texels.as_ref().is_some_and(|o| !o.stored_warp) {
                swap_mode_texels(pv);
            }
        }
    }
}

/// A warp kept when Edit › Transform's box modes are picked in Warp mode (#12493): the reference application keeps
/// the warp, shows it moving with the box, goes on with it when Warp mode comes back and applies both together.
#[derive(Clone, Debug)]
struct HeldWarp {
    /// The warp as Warp mode left it: its control points in the document, over its bounds.
    warp: Warp,
    /// Its grid with no edits, in the same patches ([`SessionWarp::flat_grid`]).
    flat: BezierMesh,
    /// The box when the warp was held; the warp moves with the box from there.
    start: [[f64; 2]; 4],
}

impl HeldWarp {
    /// The warp moved with the box from where it was held to `quad`: its control points carried through the box's
    /// map (exact for an affine move; under Distort or Perspective the curves between the points are carried as
    /// the points are). `None` when the box has no such map (a Distort corner on the line through its neighbours) or
    /// it sends a point to infinity: there is no warp to apply, as `edit.transform` refuses that box.
    fn carried(&self, quad: [[f64; 2]; 4]) -> Option<Warp> {
        if quad == self.start {
            return Some(self.warp.clone());
        }
        self.carry(&self.warp.to_mesh(1, 1), quad).map(|mesh| Warp::custom(mesh, self.warp.bounds).with_corners(&self.warp.corners))
    }

    /// The warp's grid with no edits, moved as [`carried`](Self::carried) moves the warp.
    fn carried_flat(&self, quad: [[f64; 2]; 4]) -> Option<BezierMesh> {
        if quad == self.start { Some(self.flat.clone()) } else { self.carry(&self.flat, quad) }
    }

    fn carry(&self, mesh: &BezierMesh, quad: [[f64; 2]; 4]) -> Option<BezierMesh> {
        let h = quad_to_quad(self.start, quad)?;
        let mesh = mesh.map_points(|p| {
            let (x, y) = h.apply(p[0], p[1]);
            [x, y]
        });
        mesh.points.iter().flatten().all(|v| v.is_finite()).then_some(mesh)
    }
}

/// The map taking quad `from` onto quad `to`, corner for corner; `None` when either is degenerate.
fn quad_to_quad(from: [[f64; 2]; 4], to: [[f64; 2]; 4]) -> Option<Homography> {
    let unit = [0.0, 0.0, 1.0, 1.0];
    Some(Homography::rect_to_quad(unit, to)?.mul(&Homography::rect_to_quad(unit, from)?.inverse()?))
}

/// Whether the open box holds a bend while a box mode is picked: it is still on screen and commits with the box.
pub(crate) fn holds_bend(app: &PhotocraftApp) -> bool {
    app.transform_preview.as_ref().is_some_and(|pv| pv.held.is_some())
}

/// The warp held under the open box's mode, carried to where the box is now ([`HeldWarp`]); `None` in Warp mode, with
/// no warp held, or when the box is degenerate ([`holds_warp`] tells that apart).
pub(crate) fn held_warp(t: &FreeTransform, pv: &OpenPreview) -> Option<Warp> {
    pv.held.as_ref().filter(|_| holds_warp(t, pv)).and_then(|h| h.carried(t.quad_array()))
}

/// Whether the open box holds a warp under its mode ([`HeldWarp`]), wherever the box is.
fn holds_warp(t: &FreeTransform, pv: &OpenPreview) -> bool {
    pv.held.is_some() && t.session.warp().is_none()
}

/// The Background an open box moves a selected part of, and the colour its preview shows behind that part.
struct VacatedPart {
    /// The document as the box opened.
    source: Arc<Document>,
    layer: LayerId,
    /// The colour `OpenPreview::doc` shows.
    fill: photocraft_engine::transform_cmds::Vacated,
    /// A colour that could not be filled in: reported once, and tried again only when the colour changes.
    failed: Option<photocraft_engine::transform_cmds::Vacated>,
    /// How often the colour changed while the box was open.
    changes: u64,
}

/// The background colour while an open box shows it: a change draws the canvas again.
pub(crate) fn vacated_colour(app: &PhotocraftApp) -> Option<[u32; 4]> {
    app.transform_preview.as_ref().and_then(|pv| pv.vacated.as_ref()).map(|_| app.session.tools.background.map(f32::to_bits))
}

/// What [`follow_edits`] needs to rebuild the preview document.
#[derive(Clone, Debug)]
struct Follow {
    /// The document revision `doc` was built from.
    revision: u64,
    /// The moving layers hidden in `doc` (nothing was lifted out of them).
    hidden: Vec<LayerId>,
    /// The Layers panel's selection when the box opened, sorted; `None` when the box doesn't
    /// follow it. Any change to it applies the box (`end_if_left`, #11101).
    selected: Option<Vec<LayerId>>,
    /// The layer View › Show Active Layer Only showed when the covering layers were built; a change of it builds them
    /// again, as the view's command makes no new revision.
    view: Option<LayerId>,
}

/// Photoshop's alert when Free Transform (⌘T, Edit › Transform, the Move tool's transform controls)
/// starts on a layer locked in place, by its own lock or a group's.
pub const LOCKED: &str = "Could not complete the Free Transform command because the layer is locked.";

/// [`LOCKED`] when only a layer linked to the selection is locked in place (#28317).
pub const LINKED_LOCKED: &str = "Could not complete the Free Transform command because linked layers are locked.";

/// The text of Edit › Transform › Scale when a selected layer is linked to the Background (#28317).
pub const TRANSFORM_LINKED_LOCKED: &str = "Could not transform because linked layers are locked.";

/// Why Edit › Transform's modes and Warp refuse while Content-Aware Scale's box is open.
pub const CAS_ONLY_SCALES: &str = "Content-Aware Scale only scales: commit or cancel it first";

#[cfg(test)]
pub(crate) fn corners(r: [f64; 4]) -> [[f64; 2]; 4] {
    [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]]
}

/// The interpolation a new session starts with: the General preference. The bar's own pick is
/// `TransformSettings::interpolation`, which the session reads first.
pub(crate) fn default_interpolation(app: &PhotocraftApp) -> Interpolation {
    use photocraft_engine::prefs::Interpolation as General;
    match app.session.prefs().general.image_interpolation {
        General::Nearest => Interpolation::NearestNeighbor,
        General::Bilinear => Interpolation::Bilinear,
        General::BicubicSmoother => Interpolation::BicubicSmoother,
        General::BicubicSharper => Interpolation::BicubicSharper,
        General::BicubicAutomatic => Interpolation::BicubicAutomatic,
        _ => Interpolation::Bicubic,
    }
}

/// The mode an `edit.transform.*` / `edit.freeTransform` menu id starts.
pub fn mode_for_command(id: &str) -> TransformMode {
    match id {
        "edit.transform.scale" => TransformMode::Scale,
        "edit.transform.rotate" => TransformMode::Rotate,
        "edit.transform.skew" => TransformMode::Skew,
        "edit.transform.distort" => TransformMode::Distort,
        "edit.transform.perspective" => TransformMode::Perspective,
        _ => TransformMode::Free,
    }
}

/// Sets the mode on an open box, or adds it to the job's box-opening callback.
pub(crate) fn apply_menu_mode(app: &mut PhotocraftApp, ctx: &egui::Context, mode: TransformMode) {
    let apply = move |app: &mut PhotocraftApp, ctx: &egui::Context| {
        if let Some(transform) = app.ui.transform.as_mut() {
            let now = ctx.input(|input| input.time);
            let _ = transform.session.apply(craft::draw::ui::transform::TransformEdit::Mode(mode), now);
        }
    };
    if app.ui.transform.is_some() {
        apply(app, ctx);
    } else if let Some(preparing) = app.transform_preparing.take() {
        let ctx = ctx.clone();
        let open = preparing.finish;
        let finish = Box::new(move |app: &mut PhotocraftApp, prepared| {
            open(app, prepared)?;
            apply(app, &ctx);
            Ok(())
        });
        app.transform_preparing = Some(Preparing { finish, ..preparing });
    }
}

/// The Rotate and Flip preset an `edit.transform.*` menu id runs on an open box.
pub fn preset_for_command(id: &str) -> Option<TransformPreset> {
    Some(match id {
        "edit.transform.rotate180" => TransformPreset::Rotate180,
        "edit.transform.rotate90Cw" => TransformPreset::Rotate90Clockwise,
        "edit.transform.rotate90Ccw" => TransformPreset::Rotate90CounterClockwise,
        "edit.transform.flipHorizontal" => TransformPreset::FlipHorizontal,
        "edit.transform.flipVertical" => TransformPreset::FlipVertical,
        _ => return None,
    })
}

/// The split a Split Warp menu id arms.
pub fn split_for_command(id: &str) -> Option<WarpSplit> {
    Some(match id {
        "edit.transform.splitWarpCrosswise" => WarpSplit::Cross,
        "edit.transform.splitWarpVertically" => WarpSplit::Vertical,
        "edit.transform.splitWarpHorizontally" => WarpSplit::Horizontal,
        _ => return None,
    })
}

/// The id salt the session's `TransformOverlay` and the Move tool's transform controls share in the canvas body, so
/// a drag begun on the controls carries on in the session's box.
const BOX_ID_SALT: &str = "transform-box";

/// The id the session's `TransformOverlay` and the Move tool's transform controls share, resolved against the canvas
/// body's `ui`. It is passed as an explicit id, so a child `Ui` (the session's scoped words) does not change it.
pub(crate) fn box_id(ui: &egui::Ui) -> egui::Id {
    ui.scope_id().with(BOX_ID_SALT)
}

/// The Free Transform settings, including the two choices shared with Preferences.
pub(crate) fn settings(app: &PhotocraftApp) -> TransformSettings {
    // PLAN: `ToolOptions::transform: TransformSettings` is written by tools-w71 (M14); the errors in this set come from it and from hub-w1's `state.rs` re-exports, not from this file.
    let mut settings = app.ui.tool_options.transform.clone();
    settings.legacy = app.session.prefs().general.use_legacy_free_transform;
    settings.show_reference_point = app.session.prefs().tools.show_reference_point;
    // A Content-Aware Scale session has a link of its own (#30922).
    if let Some(options) = app.ui.transform.as_ref().and_then(|t| t.content_aware.as_ref()) {
        settings.aspect_linked = options.aspect_linked;
    }
    settings
}

/// Change the shared preference as part of a tool reset or preset selection command.
pub(crate) fn set_reference_point(app: &mut PhotocraftApp, show: bool) {
    if app.session.prefs().tools.show_reference_point != show {
        app.session.prefs.edit(|p| p.tools.show_reference_point = show);
        app.ctx().request_repaint();
    }
}

/// The canvas tool of an open session (Enter and Escape in the Warp phase), with the box's snap lines of this frame's
/// body ([`show_in_canvas`]). The canvas pass holds the session while it runs, so the tool borrows it, not the app.
pub fn canvas_tool(session: &FreeTransform, snapped: Vec<SnapLine>) -> TransformTool<'_, SessionWarp> {
    TransformTool::new(&session.session, snapped)
}

/// Escape in the session: with a Split button armed on the warp grid it only ends that mode, else it cancels the
/// session. A commit that runs keeps Escape for itself, and a warp with no grid has nothing to split (#27832).
fn escape(app: &mut PhotocraftApp) {
    if warp_grid_menu(app) && app.transform_preview.as_mut().and_then(|pv| pv.split.take()).is_some() {
        app.ctx().request_repaint();
        return;
    }
    cancel(app);
}

/// Applies what the tool's keys asked for: `(apply, discard)` from `TransformTool::take_keys`.
pub fn tool_keys(app: &mut PhotocraftApp, (apply, discard): (bool, bool)) {
    if discard {
        escape(app);
    } else if apply && !app.properties_transform_holds_enter {
        apply_box(app);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod background_selection_preview_tests;

#[cfg(test)]
mod selection_preview_tests;

#[cfg(test)]
mod locked_alert_text_tests;

#[cfg(test)]
mod scale_rotate_locked_alert_tests;

#[cfg(test)]
mod linked_locked_tests;

#[cfg(test)]
mod warp_position_lock_selection_tests;

#[cfg(test)]
mod sharp_type_tests;

#[cfg(test)]
mod reference_point_pref_tests;

#[cfg(test)]
mod custom_reference_point_bar_tests;

#[cfg(test)]
mod smart_object_bar_tests;

#[cfg(test)]
mod smart_object_mode_bar_tests;

#[cfg(test)]
mod smart_object_reopen_bar_tests;

#[cfg(test)]
mod position_decimals_tests;

#[cfg(test)]
mod distorted_box_fields_tests;

#[cfg(test)]
mod distorted_box_position_tests;

#[cfg(test)]
mod typed_size_on_distorted_box_tests;

#[cfg(test)]
mod bar_mode_key_tests;

#[cfg(test)]
mod warp_split_escape_tests;

#[cfg(test)]
mod image_rotation_tests;
