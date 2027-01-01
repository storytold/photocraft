use craft::behavior::geometry::{BoxAllow, BoxState};
use craft::behavior::kurbo::{Point, Rect};
use craft::draw::ui::transform::{Interpolation, TransformEdit, TransformRequest, TransformSession};
use craft::imaging::ui::transform_preview::{PreviewPixels, PreviewTextures};

use super::commit::{DEGENERATE_BOX, STILL_APPLYING, cancel, commit, committing};
#[cfg(test)]
use super::draw::texture_quad;
use super::preview::{
    Above, AbovePlan, LayerPreview, Prepared, bare_texels, covers_of, drawn_in, finish_preview, has_rendered_smart_filters, open_pending_preview, open_preview,
    prepare_layer, prepare_lone, prepare_several, shows_smart_filters, view_of, warp_preview_image,
};
use super::{
    Arc, BezierMesh, CAS_ONLY_SCALES, Color32, DocId, Document, Follow, Homography, LINKED_LOCKED, LOCKED, LayerContent, LayerId, MadeLayer, OpenPreview,
    OtherTexels, PhotocraftApp, TRANSFORM_LINKED_LOCKED, Warp, WarpStyle, default_interpolation, json, settings, swap_mode_texels,
};
use crate::state::{FreeTransform, Placed, SessionWarp, placed_state};

/// The source frame `r` (`[x0, y0, x1, y1]`) as the session's frame.
fn frame_of(r: [f64; 4]) -> Rect {
    Rect::new(r[0], r[1], r[2], r[3])
}

/// What the content allows: editable type refuses distort and perspective, so ⌘ on a corner shears its box (#25351);
/// everything else allows all.
fn type_allow(typed: bool) -> BoxAllow {
    if typed { BoxAllow::new(true, true, false).with_corner_shear(true) } else { BoxAllow::default() }
}

/// The session over the source frame `rect`: the stored settings, the interpolation default and the nudge pause.
/// `warp_ok` is false for frames, groups, layers linked to the Background, several whole layers and Content-Aware Scale.
fn open_session(app: &PhotocraftApp, rect: [f64; 4], allow: BoxAllow, warp_ok: bool) -> TransformSession<SessionWarp> {
    configured(app, TransformSession::new(frame_of(rect)), allow, warp_ok, None)
}

/// The Interpolation entries the active document's depth lists greyed (#17881): Bicubic, Smoother and Sharper on a
/// 32-bit RGB or Grayscale document, as the reference does there. Type, shape and smart object layers keep every entry
/// when the box moves the layer itself (not measured); a box over a targeted layer mask or alpha channel (`target`, the
/// session's `target` value) is sampled by the document's rule whatever the active layer is.
pub(crate) fn depth_unavailable_interpolations(app: &PhotocraftApp, target: Option<&serde_json::Value>) -> &'static [Interpolation] {
    use photocraft_engine::channel_cmds::{Target, target_of};
    let on_mask_or_channel = target.is_some_and(|t| matches!(target_of(&json!({ "target": t })), Target::Mask | Target::Alpha(_) | Target::QuickMask));
    let limited = app.session.active().is_some_and(|st| {
        matches!(st.doc.mode, photocraft_color::ColorMode::Rgb | photocraft_color::ColorMode::Grayscale)
            && st.doc.depth == photocraft_color::SampleType::F32
            && (on_mask_or_channel
                || st
                    .active_layer
                    .and_then(|id| st.doc.layer(id))
                    .is_none_or(|l| !matches!(l.content, LayerContent::Text(_) | LayerContent::Shape(_) | LayerContent::Smart(_))))
    });
    if limited { &[Interpolation::Bicubic, Interpolation::BicubicSmoother, Interpolation::BicubicSharper] } else { &[] }
}

/// `session` with what [`open_session`] gives every session. A stored interpolation the document's depth cannot use
/// opens as Bilinear for this session only; the stored choice stays for the next document (#17881). `target` is the
/// session's `target` value, when it has one.
fn configured(
    app: &PhotocraftApp,
    session: TransformSession<SessionWarp>,
    allow: BoxAllow,
    warp_ok: bool,
    target: Option<&serde_json::Value>,
) -> TransformSession<SessionWarp> {
    let mut stored = settings(app);
    let default = default_interpolation(app);
    if depth_unavailable_interpolations(app, target).contains(&stored.interpolation.unwrap_or(default)) {
        stored.interpolation = Some(Interpolation::Bilinear);
    }
    // Two same-way quarter turns read W and H -100 % at 0° instead of 180°, as the reference does (#19623).
    session.allow(allow.with_warp(warp_ok)).settings(&stored, default).nudge_pause(crate::nudge_bundle::pause(app)).paired_quarter_turn_readout()
}

/// A warped Smart Object has no placed quad. When filtering empties its cache,
/// the prepared source supplies the first usable frame, including after a worker job.
pub(super) fn frame_empty_box(app: &mut PhotocraftApp, frame: Rect) {
    let Some(t) = app.ui.transform.as_ref() else { return };
    let old = t.session.rect();
    if t.layers.is_empty() && (old.width() <= 0.0 || old.height() <= 0.0) {
        // The new box refuses what the content still cannot do: a group does not warp.
        let allow = t.session.allows();
        let session = configured(app, TransformSession::new(frame), allow, allow.warp, t.target.as_ref()).placement_menu(t.session.has_placement_menu());
        if let Some(t) = app.ui.transform.as_mut() {
            t.session = session;
        }
    }
}

/// A smart object's box over its own bounds: the source rect (the session's frame, in source
/// pixels) and what the box needs to map document points ([`Placed`]), when `layer` has one
/// (`smart_cmds::placed_box`). `b` is the document-space rect the preview texture covers.
fn placed_of(doc: &Document, layer: &photocraft_doc::Layer, b: photocraft_geom::Rect) -> Option<([f64; 4], [[f64; 2]; 4], Placed)> {
    let (source, quad, placement) = photocraft_engine::smart_cmds::placed_box_with_placement(doc, layer)?;
    let inverse = placement.inverse()?;
    let frame = Rect::new(f64::from(b.x0), f64::from(b.y0), f64::from(b.x1), f64::from(b.y1));
    Some((source, quad, Placed { inverse, quad: placed_state(quad).quad, frame }))
}

/// The session over a smart object's own bounds, starting on the box its placement gives them.
fn placed_session(app: &PhotocraftApp, source: [f64; 4], quad: [[f64; 2]; 4], allow: BoxAllow, warp_ok: bool) -> TransformSession<SessionWarp> {
    configured(app, TransformSession::with_state(frame_of(source), placed_state(quad)), allow, warp_ok, None)
}

/// The "Don't show again" preference of the smart-filter notice.
pub(crate) const SMART_FILTERS_PREF: &str = "edit.freeTransform.smartFilters";
/// The smart-filter notice over one smart object.
pub(crate) const SMART_FILTERS_ONE: &str =
    "This layer has smart filters. They are turned off during the preview and applied again when you commit the transform.";
/// The smart-filter notice over several layers, one or more of the layers it moves filtered.
pub(crate) const SMART_FILTERS_SEVERAL: &str =
    "Some of the layers you are transforming have smart filters. They are turned off during the preview and applied again when you commit the transform.";
/// The smart-filter notice over one group holding a filtered smart object, however deep. The exception is a Pass Through group
/// composited in its place, whose filters stay on while its sources are over the transform limit.
pub(crate) const SMART_FILTERS_GROUP: &str = "This group holds layers with smart filters. The filters are turned off during the preview, except while the layers would be too large without them, and applied again when you commit the transform.";
/// The smart-filter notice over a box whose preview keeps the filters: the Frame tool's drag of a frame's
/// content, which reuses the pixels it has.
pub(crate) const SMART_FILTERS_KEPT: &str = "This layer has smart filters. They are applied again to the result when you commit the transform.";

/// Tells, with OK and "Don't show again", what happens to the smart filters of the smart objects the
/// box over `ids` moves, when one of them has any (#17909, #21137): they are off during the preview
/// and applied again on commit, or only the second when the preview shows them (`kept`). A group
/// counts the layers in it. The notice adds no History step. A box opened by a press that is still
/// held (a drag on the Move tool's transform controls) gets it when the button is let go
/// ([`show_held_notice`]), so the modal does not open in the middle of the drag. `session` is the id of
/// the box being opened over `active` in `doc`.
fn warn_smart_filters(app: &mut PhotocraftApp, ctx: &egui::Context, doc: &Document, ids: &[LayerId], session: u64, active: LayerId, kept: bool) {
    if !photocraft_engine::transform_cmds::smart_filtered_among(doc, ids) {
        return;
    }
    let message = match ids {
        [_] if kept => SMART_FILTERS_KEPT,
        [id] if doc.layer(*id).is_some_and(|l| l.is_group()) => SMART_FILTERS_GROUP,
        [_] => SMART_FILTERS_ONE,
        _ => SMART_FILTERS_SEVERAL,
    };
    if ctx.input(|i| i.pointer.any_down()) {
        app.held_notice = Some(HeldNotice { message, session, doc: doc.id, layer: active });
    } else {
        let _ = crate::dialogs::alerts::info_once(app, tl!(message), SMART_FILTERS_PREF);
    }
}

/// The smart-filter notice of a box that a held press opened, with the box it belongs to: the box's
/// session id, its document and its active layer. It shows only on that box ([`show_held_notice`]).
pub(crate) struct HeldNotice {
    message: &'static str,
    session: u64,
    doc: DocId,
    layer: LayerId,
}

/// Shows the smart-filter notice [`warn_smart_filters`] held back while the press that opened the box was down, once
/// no button is down, if that same box is still open or still preparing over the same document and layer. A box the
/// drag already closed, or another box opened in its place before the release, drops it. It also waits for a Frame
/// drag's automatic commit: a refusal can leave the box open.
pub(crate) fn show_held_notice(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if app.held_notice.is_none() || ctx.input(|i| i.pointer.any_down()) || app.ui.frame_tool.auto_transform || committing(app).is_some() {
        return;
    }
    let Some(held) = app.held_notice.take() else { return };
    let same_doc = app.session.active().is_some_and(|st| st.doc.id == held.doc);
    let open = app.ui.transform.as_ref().is_some_and(|t| t.id == held.session && t.layer == held.layer.0);
    let preparing = app.transform_preparing.as_ref().is_some_and(|p| p.session == held.session && p.layer == (held.doc, held.layer));
    if same_doc && (open || preparing) {
        let _ = crate::dialogs::alerts::info_once(app, tl!(held.message), SMART_FILTERS_PREF);
    }
}

/// The Frame tool's entry: [`begin`] with the session marked to commit when the press that opened it is released.
pub fn begin_from_frame(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Frame)?;
    // Only a box open during the press commits on release. A box still preparing needs an explicit commit.
    app.ui.frame_tool.auto_transform = app.ui.transform.is_some();
    Ok(())
}

/// Start Free Transform on the active layer or selection, or on the targeted colour channels,
/// raster layer mask, alpha channel or Quick Mask.
pub fn begin(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Command)
}

pub(crate) fn resolved_params(app: &PhotocraftApp, params: &serde_json::Value) -> Result<serde_json::Value, String> {
    // Warp and the video-layer prompt preflight the same channel the box will capture.
    if params.is_null()
        && let Some(f) = crate::move_ui::floating_channel(app)
    {
        return Ok(json!({"target": f.parts.target_param()}));
    }
    let implicit = params.get("target").is_none_or(serde_json::Value::is_null);
    let mut params = photocraft_engine::channel_transform::params(&app.session, params).map_err(|e| e.to_string())?;
    if implicit && params.get("layer").is_none() && params["target"] == "pixels" && crate::canvas::paint_target(app) == "mask" {
        params["target"] = json!("mask");
    }
    photocraft_engine::channel_transform::transform_target(&app.session, params).map_err(|e| e.to_string())
}

/// [`begin`] for Edit > Transform > Scale: the Background among several selected layers, or linked to one, is refused
/// with the "Could not transform ..." alert, as the reference does (#28316, #28317). Another locked layer keeps Free
/// Transform's text.
pub fn begin_scaling(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Scaling)
}

/// [`begin_scaling`] for Edit > Transform > Rotate, which was not measured with a link to the Background: it still
/// opens the box over the selected layer.
pub fn begin_rotating(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Rotating)
}

/// [`begin`] for Edit > Transform > Skew, Distort and Perspective: a locked layer among several selected
/// ones is refused with the "Could not transform ..." alert, as the reference does.
pub fn begin_distorting(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Distorting)
}

pub(crate) fn begin_from_controls(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_with(app, ctx, Entry::Controls)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    Command,
    /// The menu's Scale: [`Entry::Command`] with its own alert for the Background among several layers.
    Scaling,
    /// The menu's Rotate: [`Entry::Scaling`] that ignores a link to the Background.
    Rotating,
    /// The box Warp starts from: [`Entry::Command`] that ignores a link to the Background.
    Warp,
    /// The menu's Skew, Distort and Perspective: [`Entry::Command`] with its own locked-layer alert.
    Distorting,
    Controls,
    Frame,
}

/// Shows the locked-layer alert `message` with its error icon, and returns the message as the refusal.
pub(crate) fn refuse_locked(app: &mut PhotocraftApp, message: &'static str) -> String {
    let alert = craft::ui::dialog::Alert::new(tl!("PhotoCraft"), tl!(message)).tone(craft::theme::variant::Tone::Bad, tl!("Error"));
    crate::dialogs::alerts::show(app, alert);
    message.into()
}

/// The alert for a linked layer (#28317), once the caller has ruled out isolated channels.
fn linked_refusal(app: &PhotocraftApp, entry: Entry) -> Option<&'static str> {
    use photocraft_engine::transform_cmds as tc;
    let st = app.session.active()?;
    let targets = tc::selection_targets(st);
    match entry {
        Entry::Command => tc::linked_layer_locked(&st.doc, &targets).then_some(LINKED_LOCKED),
        Entry::Scaling => tc::linked_background(&st.doc, &targets).map(|_| TRANSFORM_LINKED_LOCKED),
        _ => None,
    }
}

/// A lock on a layer in the box or a linked layer refuses the transform. The Background
/// among several refuses the same way, rather than being left out (#11101).
fn lock_refusal(app: &PhotocraftApp, entry: Entry) -> Option<&'static str> {
    use photocraft_engine::transform_cmds as tc;
    let st = app.session.active()?;
    if let Some(message) = linked_refusal(app, entry) {
        return Some(message);
    }
    let ids = tc::box_targets(&st.doc, &tc::selection_targets(st));
    let background = tc::background_among(&st.doc, &ids).is_some();
    if !background && !ids.iter().any(|id| tc::locked_for_transform(&st.doc, *id)) {
        return None;
    }
    let several = st.active_layer.is_some_and(|id| ids != [id]);
    Some(match entry {
        Entry::Distorting if several => crate::canvas::CONTROLS_LOCKED,
        Entry::Scaling | Entry::Rotating if background => crate::canvas::CONTROLS_LOCKED,
        _ => LOCKED,
    })
}

/// Whether Edit > Free Transform or Transform > Scale (`command`) would refuse the selected layers for a linked one:
/// asked before the video layer prompt, whose answer converts the layer.
pub(crate) fn refuses_linked(app: &PhotocraftApp, command: &str) -> bool {
    let entry = match command {
        "edit.freeTransform" => Entry::Command,
        "edit.transform.scale" => Entry::Scaling,
        _ => return false,
    };
    resolved_params(app, &serde_json::Value::Null).is_ok_and(|params| params["target"] == "pixels") && linked_refusal(app, entry).is_some()
}

fn begin_with(app: &mut PhotocraftApp, ctx: &egui::Context, entry: Entry) -> Result<(), String> {
    let path = match entry {
        // A press on the layer's own handles: the path selected in the Paths panel doesn't take it (#29673).
        Entry::Controls | Entry::Frame => crate::vector_ui::tool_free_transform_path(app),
        _ => crate::vector_ui::free_transform_path(app),
    };
    begin_on(app, ctx, entry, path, json!({}))
}

/// [`begin`] for a layer just made to be transformed (a copy, a placed file): the box is that layer's, not the one of
/// the targeted path (#29673).
fn begin_made(app: &mut PhotocraftApp, ctx: &egui::Context, params: serde_json::Value) -> Result<(), String> {
    begin_on(app, ctx, Entry::Command, None, params)
}

fn check_lone_visibility(
    app: &PhotocraftApp,
    st: &photocraft_engine::DocState,
    params: &serde_json::Value,
    bounds: photocraft_geom::Rect,
) -> Result<(), String> {
    let grey_fallback = super::grey_mask_preview(st, &params["target"]) && photocraft_engine::channel_transform::validate_area(bounds).is_ok();
    if !grey_fallback && !photocraft_engine::channel_transform::visible(&app.session, params).map_err(|e| e.to_string())? {
        return Err(photocraft_engine::channel_transform::HIDDEN.into());
    }
    Ok(())
}

/// Refusing a preview must not publish the pending Move or add a history step.
/// Only a channel preview includes the translated selection. For a layer or
/// mask, compute the selection as it will be when the floating piece drops.
fn check_floating_preview(
    app: &PhotocraftApp,
    st: &photocraft_engine::DocState,
    f: &photocraft_engine::float_cmds::Floating,
    params: &serde_json::Value,
) -> Result<(), String> {
    let cached = crate::move_ui::floating_channel(app).and_then(|_| crate::move_ui::projected_float(app, f, f.offset));
    let moved;
    let projected = if let Some(doc) = cached {
        doc
    } else {
        moved = photocraft_engine::float_cmds::dropped(st, (0, 0)).ok_or("Could not place the floating selection")?;
        &moved
    };
    if let Some(bounds) = photocraft_engine::channel_transform::source_bounds(projected, st.active_layer, params).map_err(|e| e.to_string())? {
        if bounds.is_empty() {
            return Err("Could not transform: nothing is selected".into());
        }
        check_lone_visibility(app, st, params, bounds)?;
        crate::channel_transform_preview::preview_scales(projected, crate::proxy::reduced_previews(app), false)?;
    }
    Ok(())
}

/// Opens the box over `path` (`path.transform`'s params and the path they name), or without one over the layer, mask or
/// channel.
fn begin_on(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    entry: Entry,
    path: Option<(serde_json::Value, photocraft_doc::vector::Path)>,
    params: serde_json::Value,
) -> Result<(), String> {
    if app.transform_preparing.is_some() {
        return Err("Free Transform is still preparing the layer".into());
    }
    if app.session.active().is_some_and(|st| st.channel_transform.is_some()) {
        return Err(photocraft_engine::channel_transform::LOCKED.into());
    }
    if app.session.active_job().is_some() {
        return Err("Wait for the document operation to finish before starting a transform".into());
    }
    // A pending channel owns the selection and the controls framing it. Capture
    // its receiver before dropping it, even when the Channels panel differs.
    let mut params = params;
    if entry != Entry::Frame
        && params.get("layer").is_none()
        && params.get("target").is_none()
        && let Some(f) = crate::move_ui::floating_channel(app)
    {
        params["target"] = f.parts.target_param();
        if !photocraft_engine::channel_transform::visible(&app.session, &params).map_err(|e| e.to_string())? {
            return Err(photocraft_engine::channel_transform::HIDDEN.into());
        }
        if crate::move_ui::channel_piece_bounds(app, f).is_none_or(|b| b.is_empty()) {
            return Err("Could not transform: nothing is selected".into());
        }
    } else if let Some((params, path)) = path {
        return begin_path(app, params, path);
    }
    // Refused before the box opens rather than when it is committed (#2585), and before a floating selection drops,
    // which would add a History step.
    let params = resolved_params(app, &params)?;
    if params["target"] == "pixels" {
        if let Some(message) = lock_refusal(app, entry) {
            return Err(refuse_locked(app, message));
        }
    } else if let Some(st) = app.session.active()
        && let Err(error) = photocraft_engine::channel_transform::check_locks(&st.doc, st.active_layer, &params)
    {
        // Only a linked mask uses the layer lock alert. Independent channels report their
        // own refusal without opening a layer dialog over the contextual task bar.
        if params["target"] == "mask" && st.active_layer.and_then(|id| st.doc.layer(id)).and_then(|l| l.mask.as_ref()).is_some_and(|m| m.linked) {
            return Err(refuse_locked(app, LOCKED));
        }
        return Err(error.to_string());
    }
    if let Some(st) = app.session.active()
        && let Some(f) = photocraft_engine::float_cmds::floating(st)
    {
        if params["target"] != "pixels" {
            check_floating_preview(app, st, f, &params)?;
        }
        app.run("select.drop", json!({}))?;
    }
    let target = params["target"].clone();
    let st = app.session.active().ok_or("no document")?;
    let (mut doc, document_path) = (st.doc.clone(), st.link_path().map(str::to_string));
    let lone = photocraft_engine::channel_transform::source_bounds(&doc, st.active_layer, &params).map_err(|e| e.to_string())?;
    if let Some(bounds) = lone {
        check_lone_visibility(app, st, &params, bounds)?;
        return begin_lone(app, ctx, bounds, target, entry);
    }
    let id = st.active_layer.ok_or("no active layer")?;
    // Several layers selected: one box moves them all, as in Photoshop (#6501).
    let targets = photocraft_engine::transform_cmds::selection_targets(st);
    // The selection takes its linked layers along, as `edit.transform` does: in Photoshop the box
    // over one linked layer frames and moves the whole link group (#11217), but not a linked
    // Background (`box_targets`). Unlinked, unchanged.
    let targets = photocraft_engine::transform_cmds::box_targets(&doc, &targets);
    if targets != [id] {
        return begin_several(app, ctx, doc, id, targets, entry);
    }
    let mut layer = doc.layer(id).ok_or("no layer")?;
    let frame_only = targets_frame_clip(app, layer);
    if matches!(layer.content, LayerContent::Adjustment(_)) && layer.mask.is_none() {
        return Err("Adjustment layers have nothing to transform".into());
    }
    let authorize = super::preview_authorization(app);
    // The Frame tool needs a box during the press. Reuse its cached pixels so that an offset
    // filter leaving a small result cannot make the press re-render the entire source inline.
    // A group previews the smart objects in it without their filters too.
    let fit_unfiltered_pixels = entry != Entry::Frame && !frame_only && shows_smart_filters(layer);
    // With a selection the box is the selection's (#5297).
    let mut ink = photocraft_engine::transform_cmds::content_frame(&doc, layer);
    // An overset paragraph has a box but paints nothing: its box still moves.
    let mut overset = ink.is_empty() && crate::type_transform::paragraph_frame_without_ink(layer).is_some();
    if ink.is_empty() && !fit_unfiltered_pixels && !overset {
        // A Solid Color or Pattern fill layer has no pixels of its own, so with nothing selected
        // its box comes from the mask: none for a reveal-all mask, which the reference answers
        // with an alert rather than nothing visible (#19711).
        let solid_or_pattern = matches!(layer.content, LayerContent::Fill(photocraft_doc::Fill::Solid(_) | photocraft_doc::Fill::Pattern { .. }));
        if solid_or_pattern && doc.selection.is_none() {
            crate::dialogs::alerts::alert(app, tl!("Could not use Free Transform because the layer has no bounds to transform."));
            return Err("Could not use Free Transform because the layer has no bounds to transform.".into());
        }
        return Err("Could not transform: the layer is empty".into());
    }
    let session = app.ui.alloc_id();
    if !frame_only {
        warn_smart_filters(app, ctx, &doc, &[id], session, id, entry == Entry::Frame);
    }
    crate::type_tool::commit(app);
    // Naming a newly typed paragraph replaces the document. Its box and preview must use the committed layer.
    if overset
        && let Some(st) = app.session.active()
        && st.doc.id == doc.id
        && !Arc::ptr_eq(&st.doc, &doc)
    {
        doc = st.doc.clone();
        layer = doc.layer(id).ok_or("no layer")?;
        ink = photocraft_engine::transform_cmds::content_frame(&doc, layer);
        overset = ink.is_empty() && crate::type_transform::paragraph_frame_without_ink(layer).is_some();
        if ink.is_empty() && !overset {
            return Err("Could not transform: the layer is empty".into());
        }
    }
    // Use the same Free Transform frame as the multi-layer and rect-less engine routes.
    // The ordinary ink check above still handles empty layers and the independent preview path.
    let canvas = if entry == Entry::Controls { video_canvas_frame(app) } else { None };
    let b = canvas.unwrap_or_else(|| photocraft_engine::transform_cmds::transform_frame_of(&doc, &[id]));
    // A paragraph's letters can draw outside its text box (descenders, accents): the preview image
    // covers the box joined with them (`prepare_layer`), and the box's transform carries that area.
    let texture = b.union(&ink);
    if overset {
        if b.is_empty() {
            return Err("Could not transform: the layer is empty".into());
        }
        let Some(revision) = app.session.active().filter(|st| Arc::ptr_eq(&st.doc, &doc) && st.active_layer == Some(id)).map(|st| st.revision) else {
            return Err("Free Transform: the document changed while it was preparing".into());
        };
        let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
        app.ui.transform = Some(FreeTransform {
            warp_opening: None,
            session: open_session(app, rect, type_allow(true), !photocraft_engine::warp_cmds::linked_to_others(&doc, &[id])),
            id: session,
            layer: id.0,
            layers: Vec::new(),
            selection: false,
            target: None,
            path: None,
            made: None,
            content_aware: None,
            placed: None,
            free_transform_warp: false,
            drag: None,
            pointed: None,
            canvas_focus_pending: true,
        });
        let selected = selected_now(app);
        Prepared::paragraph_frame(doc).install(app, session, revision, selected);
        return Ok(());
    }
    // A smart object's box frames its own bounds, so it reopens on the object as placed. Its
    // pixels move whole, so no selection lifts any.
    let placed = if frame_only {
        None
    } else if fit_unfiltered_pixels {
        photocraft_engine::smart_cmds::with_source_context(document_path.as_deref(), authorize, || placed_of(&doc, layer, b))
    } else {
        placed_of(&doc, layer, b)
    };
    let allow = type_allow(photocraft_engine::transform_cmds::holds_type(layer));
    // Linked layers get a box over several, so a link left here is one to the Background (#28320).
    let warp_ok = !frame_only && !matches!(layer.content, LayerContent::Group(_)) && !photocraft_engine::warp_cmds::linked_to_others(&doc, &[id]);
    let mut moving_area = texture.size().area();
    // A filter can leave a tiny cached result over a large source. Use the placed source's
    // footprint when known. Otherwise let the worker discover it.
    if fit_unfiltered_pixels {
        let unfiltered_area = placed.as_ref().map_or(PREPARE_IN_BACKGROUND_PX, |(_, quad, _)| {
            let first = (quad[0][0], quad[0][1]);
            let bounds = quad.iter().fold(Rect::from_points(first, first), |r, &[x, y]| r.union_pt((x, y)));
            ((bounds.x1.ceil() - bounds.x0.floor()) * (bounds.y1.ceil() - bounds.y0.floor())) as u64
        });
        moving_area = moving_area.max(unfiltered_area);
    }
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session_box = match &placed {
        Some((source, quad, _)) => placed_session(app, *source, *quad, allow, warp_ok),
        None => open_session(app, rect, allow, warp_ok),
    };
    // An embedded smart object's box has the placement menu, Place and Cancel on top (#16732). A
    // linked one and the Frame tool's frame keep the mode menu: not measured.
    let embedded = !frame_only && matches!(&layer.content, LayerContent::Smart(sm) if matches!(sm.source, photocraft_doc::SmartSource::Embedded { .. }));
    let transform = FreeTransform {
        warp_opening: None,
        session: session_box.placement_menu(embedded),
        id: session,
        layer: id.0,
        layers: Vec::new(),
        selection: false,
        target: frame_only.then(|| json!({"frame": id.0})),
        path: None,
        made: None,
        content_aware: None,
        placed: placed.map(|(_, _, p)| p),
        free_transform_warp: false,
        drag: None,
        pointed: None,
        canvas_focus_pending: true,
    };
    let max_side = texture_limit(app, ctx);
    let source = doc.clone();
    // Under View › Show Active Layer Only (#9705) the layers covering the moving one are the ones the canvas draws.
    let covers = app.session.active().map_or_else(|| doc.clone(), |st| covers_of(st, &doc));
    let view = app.session.active().and_then(view_of);
    // Commands keep the size threshold and progress window. Background Frame handles use the
    // pending path so covering bounds are prepared after the box opens.
    // Frame and Controls do not need a size estimate before opening their session. In particular,
    // Frame's covering bounds can require scanning uncached raster content.
    let (plan, big) = match entry {
        Entry::Command | Entry::Scaling | Entry::Rotating | Entry::Warp | Entry::Distorting => {
            let plan = AbovePlan::new(&covers, id).in_view(view);
            let clipping_area = super::clip::ClipPreview::area(&doc, id);
            let big = plan.area().saturating_add(moving_area).saturating_add(clipping_area) >= PREPARE_IN_BACKGROUND_PX;
            (Some(plan), big)
        }
        Entry::Controls | Entry::Frame => (None, false),
    };
    let fill = photocraft_engine::transform_cmds::Vacated::of(&doc, id, app.session.tools.background);
    let prepare = move |canceled: &dyn Fn() -> bool| {
        let plan = plan.unwrap_or_else(|| AbovePlan::new(&covers, id).in_view(view));
        let mode = if frame_only {
            LayerPreview::Frame
        } else if fit_unfiltered_pixels {
            LayerPreview::Unfiltered
        } else {
            LayerPreview::Cached(fill)
        };
        photocraft_engine::smart_cmds::with_source_context(document_path.as_deref(), authorize, || {
            prepare_layer(&source, id, b, max_side, mode, plan, canceled).map(|prepared| prepared.with_authorization(authorize).with_view(view))
        })
    };
    // A small rectangular Frame at the top of the root stack has a bounded source frame and no
    // covering or clipping work. Its preview can be ready on press without measuring composites.
    let small_uncovered_frame = entry == Entry::Frame
        && frame_only
        && doc.layers.last().is_some_and(|top| top.id == id)
        && !layer.clipped
        && layer.frame.as_deref().is_some_and(photocraft_engine::frame_cmds::is_rectangle)
        && moving_area < PREPARE_IN_BACKGROUND_PX;
    // Keep large or uncertain Frame work pending so covering bounds are computed after the box opens.
    if entry == Entry::Frame && app.background_jobs && !small_uncovered_frame {
        return open_pending_preview(app, ctx, transform, doc, prepare);
    }
    if entry == Entry::Controls || !big || !app.background_jobs {
        return open_preview(app, ctx, entry, transform, doc, prepare);
    }
    prepare_command(app, doc, transform, prepare)
}

/// A command can wait for the worker before opening its box. Handles already in a gesture
/// use the pending preview instead, so they never wait for a composite on the UI thread.
fn prepare_command(
    app: &mut PhotocraftApp,
    doc: Arc<Document>,
    mut transform: FreeTransform,
    prepare: impl FnOnce(&dyn Fn() -> bool) -> Result<Prepared, String> + Send + 'static,
) -> Result<(), String> {
    let id = LayerId(transform.layer);
    let session = transform.id;
    let doc_id = doc.id;
    let selected = selected_now(app);
    let finish = move |app: &mut PhotocraftApp, prepared: Prepared| -> Result<(), String> {
        let Some(revision) = app.session.active().filter(|st| Arc::ptr_eq(&st.doc, &doc) && st.active_layer == Some(id)).map(|st| st.revision) else {
            return Err("Free Transform: the document changed while it was preparing".into());
        };
        if selected_now(app) != selected {
            return Err("Free Transform: the layer selection changed while it was preparing".into());
        }
        if let Some(frame) = prepared.several_frame() {
            let typed = transform.layers.iter().any(|&id| doc.layer(LayerId(id)).is_some_and(photocraft_engine::transform_cmds::holds_type));
            transform.session = open_session(app, [frame.x0 as f64, frame.y0 as f64, frame.x1 as f64, frame.y1 as f64], type_allow(typed), false);
        }
        app.ui.transform = Some(transform);
        prepared.install(app, session, revision, selected);
        Ok(())
    };
    let out = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = out.clone();
    let started = app
        .session
        .start_job(
            "edit.freeTransform",
            json!({}),
            tl!("Preparing Free Transform"),
            true,
            move |job| {
                job.progress(0.0, "Reading the layer");
                let prepared = prepare(&|| job.cancelled());
                job.check()?;
                let prepared = prepared.map_err(photocraft_engine::EngineError::Other)?;
                if let Ok(mut s) = slot.lock() {
                    *s = Some(prepared);
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .map_err(|e| e.to_string())?;
    match started {
        photocraft_engine::jobs::Started::Job(job) => {
            app.transform_preparing = Some(super::Preparing { job, out, finish: Box::new(finish), session, layer: (doc_id, id), made: None, warp: false });
            Ok(())
        }
        // Ran inline after all (a session without workers).
        photocraft_engine::jobs::Started::Done(_) => {
            let prepared = out.lock().ok().and_then(|mut o| o.take()).ok_or("Free Transform: nothing was prepared")?;
            finish(app, prepared)
        }
    }
}

/// The whole canvas, the box Move › Show Transform Controls draws on a lone blank-made video layer whose current frame
/// has pixels, as measured in the reference application (#27189). [`begin_from_controls`] opens its session on the same
/// frame, so the grip a drag took stays under the pointer. Not measured, so the content's box stays: an empty frame,
/// several or linked layers, a selection, and loaded footage, whose own size the layer does not keep.
pub(crate) fn video_canvas_frame(app: &PhotocraftApp) -> Option<photocraft_geom::Rect> {
    // The layer's own controls: the path selected in the Paths panel doesn't take them (#29673).
    let (_, _, id) = video_layer(app).filter(|_| crate::vector_ui::tool_free_transform_path(app).is_none())?;
    let st = app.session.active()?;
    let layer = st.doc.layer(id)?;
    let blank = layer.video.as_ref().is_some_and(|video| video.source == photocraft_doc::VideoSource::Blank);
    let whole = blank && st.doc.selection.is_none() && photocraft_engine::float_cmds::floating(st).is_none();
    (whole && !photocraft_engine::transform_cmds::content_frame(&st.doc, layer).is_empty()).then(|| st.doc.bounds())
}

/// A single video layer whose content the Edit transform command would put in the box.
pub(crate) fn video_layer_to_convert(app: &PhotocraftApp) -> Option<(DocId, u64, LayerId)> {
    video_layer(app).filter(|_| crate::vector_ui::free_transform_path(app).is_none())
}

/// The lone video layer a transform box would open on; the caller checks whether a path takes the box instead.
fn video_layer(app: &PhotocraftApp) -> Option<(DocId, u64, LayerId)> {
    if app.ui.transform.is_some() || app.transform_preparing.is_some() {
        return None;
    }
    let state = app.session.active()?;
    let layer = state.active_layer?;
    if state.doc.layer(layer)?.video.is_none()
        || photocraft_engine::transform_cmds::locked_for_transform(&state.doc, layer)
        || resolved_params(app, &serde_json::Value::Null).ok()?["target"] != "pixels"
    {
        return None;
    }
    let targets = photocraft_engine::transform_cmds::selection_targets(state);
    (photocraft_engine::transform_cmds::box_targets(&state.doc, &targets) == [layer]).then_some((state.doc.id, state.revision, layer))
}

/// A layer box whose moving and covering pixels add up to this many prepares in the background
/// (16 MP: about a 4096 × 4096 layer, a few tenths of a second to read and composite).
const PREPARE_IN_BACKGROUND_PX: u64 = 16 << 20;

pub(super) fn texture_limit(app: &PhotocraftApp, ctx: &egui::Context) -> usize {
    ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()))
}

/// The preparing job of a large layer's box ended: open the box, or drop it (canceled, failed).
/// `true` when the event was that job's.
pub(crate) fn on_prepared(app: &mut PhotocraftApp, e: &photocraft_engine::jobs::JobEvent) -> bool {
    if app.transform_preparing.as_ref().is_none_or(|p| p.job != e.id) {
        return false;
    }
    let Some(p) = app.transform_preparing.take() else { return true };
    let (made, (document, layer)) = (p.made, p.layer);
    let prepared = if matches!(e.outcome, photocraft_engine::jobs::JobOutcome::Done(_)) { p.out.lock().ok().and_then(|mut o| o.take()) } else { None };
    let opened = match prepared.map(|prepared| (p.finish)(app, prepared)) {
        Some(Ok(())) => true,
        Some(Err(err)) => {
            crate::notices::error(app, err);
            false
        }
        None => false,
    };
    if !opened {
        app.ui.frame_tool.auto_transform = false;
    }
    // As `mark_made` would have done at once, had the box opened inline.
    if let Some(made) = made {
        if opened && let Some(t) = app.ui.transform.as_mut() {
            t.made = Some(made);
        } else {
            take_back_made(app, document, layer, made == MadeLayer::Copy);
        }
    }
    if opened && p.warp {
        let ctx = app.ctx().clone();
        if let Err(error) = open_in_warp(app, &ctx) {
            app.ui.status = error;
        }
    }
    true
}

/// Mark the box `begin` opened, or the one it is still preparing, as made for `made`.
fn mark_made(app: &mut PhotocraftApp, made: MadeLayer) {
    // Cancel takes back the creation step. No layer edit may get ahead of it.
    if let Some(guard) = app.session.active_mut().and_then(|st| st.channel_transform.as_mut()) {
        guard.live_mask = false;
    }
    if let Some(t) = app.ui.transform.as_mut() {
        t.made = Some(made);
    } else if let Some(p) = app.transform_preparing.as_mut() {
        p.made = Some(made);
    }
}

/// Does a box over the layers `ids` move a visible smart object with smart filters that render, itself
/// or in a group among them?
fn rendered_filters_among(doc: &Document, ids: &[LayerId]) -> bool {
    ids.iter().any(|&id| doc.layer(id).is_some_and(|l| l.visible && shows_smart_filters(l)))
}

/// The box Free Transform opens over the layers `ids`, which the Move tool's controls show too.
/// Several frame them whole, not the part inside the selection (#25373); one left (a group selected
/// with its child) keeps its own frame. Empty when the selection holds none of their pixels, unless
/// a smart object's filters render: its pixels can be more than its frame shows.
pub(crate) fn several_box(doc: &Document, ids: &[LayerId]) -> photocraft_geom::Rect {
    use photocraft_engine::transform_cmds as tc;
    let own = tc::transform_frame_of(doc, ids);
    if ids.len() < 2 || (own.is_empty() && !rendered_filters_among(doc, ids)) { own } else { tc::whole_frame_of(doc, ids) }
}

/// Free Transform of the selected layers `ids` together (#6501): the box frames them all, and the
/// preview moves their composite, drawn over the layers they cover. `active` stays the session's
/// `layer`, so picking another layer still applies the box. The selected pixels of each pixel
/// layer move when there is a selection; type, shapes, smart objects and groups move whole.
fn begin_several(app: &mut PhotocraftApp, ctx: &egui::Context, doc: Arc<Document>, active: LayerId, ids: Vec<LayerId>, entry: Entry) -> Result<(), String> {
    let b = several_box(&doc, &ids);
    let path = app.session.active().and_then(|state| state.link_path().map(str::to_string));
    let authorize = super::preview_authorization(app);
    let filtered = rendered_filters_among(&doc, &ids);
    if ids.is_empty() {
        return Err("no layer".into());
    }
    if b.is_empty() && !filtered {
        return Err("Could not transform: the layers are empty".into());
    }
    let session = app.ui.alloc_id();
    warn_smart_filters(app, ctx, &doc, &ids, session, active, false);
    crate::type_tool::commit(app);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let typed = ids.iter().any(|id| doc.layer(*id).is_some_and(photocraft_engine::transform_cmds::holds_type));
    // One box over several layers doesn't warp (#6501).
    let transform = FreeTransform {
        warp_opening: None,
        session: open_session(app, rect, type_allow(typed), false),
        id: session,
        layer: active.0,
        layers: ids.iter().map(|id| id.0).collect(),
        selection: false,
        target: None,
        path: None,
        made: None,
        content_aware: None,
        placed: None,
        free_transform_warp: false,
        drag: None,
        pointed: None,
        canvas_focus_pending: true,
    };
    let max_side = texture_limit(app, ctx);
    let source = doc.clone();
    let covers = app.session.active().map_or_else(|| doc.clone(), |st| covers_of(st, &doc));
    let view = app.session.active().and_then(view_of);
    let prepare = move |canceled: &dyn Fn() -> bool| {
        photocraft_engine::smart_cmds::with_source_context(path.as_deref(), authorize, || {
            prepare_several(&source, &covers, ids, b, session, max_side, canceled).map(|prepared| prepared.with_authorization(authorize).with_view(view))
        })
    };
    // Filtered pixels can cover far less than the source, even no pixels at all. Every source
    // renders unfiltered (`Several::shown`), so a Frame press waits for the worker too rather than
    // compositing them on the UI thread; its box then needs an explicit commit (`begin_from_frame`).
    // Handles keep their pending preview, unless there is no frame to open the box on yet.
    if filtered && (entry != Entry::Controls || b.is_empty()) && app.background_jobs {
        return prepare_command(app, doc, transform, prepare);
    }
    if b.is_empty() {
        let prepared = prepare(&|| false)?;
        let frame = prepared.several_frame().ok_or("Could not transform: the layers are empty")?;
        let mut transform = transform;
        transform.session = open_session(app, [frame.x0 as f64, frame.y0 as f64, frame.x1 as f64, frame.y1 as f64], type_allow(typed), false);
        return open_preview(app, ctx, entry, transform, doc, move |_| Ok(prepared));
    }
    open_preview(app, ctx, entry, transform, doc, prepare)
}

/// The moving texture's texel at document point `p` as the box opened (full resolution), and
/// where the texture's corners are drawn now: what a test of a box over several layers sees.
#[cfg(test)]
pub(crate) fn moving_texel(app: &PhotocraftApp, p: [i32; 2]) -> (Option<Color32>, [[f64; 2]; 4]) {
    let (Some(t), Some(pv)) = (&app.ui.transform, &app.transform_preview) else { return (None, [[0.0; 2]; 4]) };
    let a = t.rect_array();
    let r = pv.several.as_ref().map(|sv| sv.rect).or(pv.texture_rect).unwrap_or(photocraft_geom::Rect::new(a[0] as i32, a[1] as i32, a[2] as i32, a[3] as i32));
    let texel = pv.textures.level_image(0).and_then(|(image, _)| {
        let (x, y) = (usize::try_from(p[0] - r.x0).ok()?, usize::try_from(p[1] - r.y0).ok()?);
        (x < image.size[0] && y < image.size[1]).then(|| image.pixels[y * image.size[0] + x])
    });
    (texel, texture_quad(t, pv).map(|p| [p.x, p.y]))
}

/// The Layers panel's selection, sorted, as a layer's box records it when it opens (#11101).
pub(super) fn selected_now(app: &PhotocraftApp) -> Option<Vec<LayerId>> {
    let mut ids = app.session.active()?.selected_layers().to_vec();
    ids.sort_unstable();
    Some(ids)
}

/// The layers the box moves: every layer of a several-layer session (#6501), else its one layer.
pub(crate) fn moving_layers(t: &FreeTransform) -> Vec<LayerId> {
    if t.layers.is_empty() { vec![LayerId(t.layer)] } else { t.layers.iter().copied().map(LayerId).collect() }
}

/// Is any of the layers the box moves of this kind?
pub(super) fn moves_kind(app: &PhotocraftApp, t: &FreeTransform, kind: fn(&LayerContent) -> bool) -> bool {
    app.session.active().is_some_and(|st| moving_layers(t).iter().any(|id| st.doc.layer(*id).is_some_and(|l| kind(&l.content))))
}

/// Does the box move a group as one layer (not its mask, a path or a selection outline)?
pub(super) fn moves_group(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    t.layers.is_empty() && !t.selection && t.target.is_none() && t.path.is_none() && moves_kind(app, t, |c| matches!(c, LayerContent::Group(_)))
}

/// Why Warp refuses with several layers selected.
pub const WARP_ONE_LAYER: &str = "Warp works on one layer at a time: select a single layer";

/// Why Warp refuses on a group (#16731).
pub const WARP_GROUP: &str = "Warp doesn't work on a group";

const WARP_FRAME: &str = "A frame supports affine transforms; select its image to warp it";

fn targets_frame_clip(app: &PhotocraftApp, layer: &photocraft_doc::Layer) -> bool {
    app.ui.tool == crate::state::Tool::Frame && layer.frame.is_some() && crate::frame_tool::target(app, layer) == crate::frame_tool::Target::Frame
}

/// Does the box move one layer that is linked to the Background? The box leaves the Background out, so it has no
/// `layers`, but the layer doesn't warp (#28320).
fn moves_linked_layer(app: &PhotocraftApp, t: &FreeTransform) -> bool {
    !t.selection
        && t.target.is_none()
        && t.path.is_none()
        && app.session.active().is_some_and(|st| photocraft_engine::warp_cmds::linked_to_others(&st.doc, &[LayerId(t.layer)]))
}

/// Why the open box can't warp.
pub(super) fn warp_refusal(app: &PhotocraftApp) -> Option<&'static str> {
    let t = app.ui.transform.as_ref()?;
    if crate::frame_tool::frame_transform(t) {
        Some(WARP_FRAME)
    } else if !t.layers.is_empty() || moves_linked_layer(app, t) {
        Some(WARP_ONE_LAYER)
    } else {
        moves_group(app, t).then_some(WARP_GROUP)
    }
}

/// Reject unsupported boxes before a deferred command can report success. Lone masks or
/// channels take precedence over the layer selection in [`begin_on`], and so does a path,
/// for which this is not asked.
fn opening_warp_refusal(app: &PhotocraftApp) -> Option<&'static str> {
    let st = app.session.active()?;
    let id = st.active_layer?;
    let layer = st.doc.layer(id)?;
    let params = resolved_params(app, &serde_json::Value::Null).ok()?;
    if photocraft_engine::channel_transform::source_bounds(&st.doc, Some(id), &params).ok()?.is_some() {
        return None;
    }
    let targets = photocraft_engine::transform_cmds::selection_targets(st);
    if targets != [id] || photocraft_engine::warp_cmds::linked_to_others(&st.doc, &targets) {
        return Some(WARP_ONE_LAYER);
    }
    if targets_frame_clip(app, layer) { Some(WARP_FRAME) } else { matches!(layer.content, LayerContent::Group(_)).then_some(WARP_GROUP) }
}

/// A pending channel owns the selection even when the panel shows the composite.
pub(super) fn unsupported_copy_target(app: &PhotocraftApp) -> bool {
    if let Some(f) = crate::move_ui::floating_channel(app) {
        use photocraft_engine::{channel_transform::channel_move::MoveTarget, float_cmds::FloatingParts};
        // Layer via Copy cannot duplicate a saved channel or Quick Mask. It
        // would lift unrelated pixels and clear the channel's selection.
        return !matches!(f.parts.as_ref(), FloatingParts::Channel {target: MoveTarget::Color(_, colors),..} if colors.len() == 1);
    }
    crate::canvas::multiple_color_target(app)
}

/// Free Transform on a copy (⌥⌘T, no menu item): duplicates the active layer (with a selection,
/// its selected pixels, as Layer via Copy) and transforms the copy (#352).
pub fn begin_copy(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    if unsupported_copy_target(app) {
        return Err("Free Transform a Copy requires the composite or one colour channel".into());
    }
    let params = resolved_params(app, &serde_json::Value::Null)?;
    let floating_colour = crate::move_ui::floating_channel(app).is_some();
    if !photocraft_engine::channel_transform::visible(&app.session, &params).map_err(|e| e.to_string())? {
        return Err(photocraft_engine::channel_transform::HIDDEN.into());
    }
    let viewed = app.session.active().and_then(photocraft_engine::mask_view_cmds::current);
    let selected = app.session.active().is_some_and(|d| d.doc.selection.is_some());
    // Composite pixels without a selection frame their link group without making a copy
    // (#11217). A captured colour, channel or mask remains an isolated target and still copies.
    let linked = !selected
        && params["target"] == "pixels"
        && app.session.active().is_some_and(|st| {
            let targets = photocraft_engine::transform_cmds::selection_targets(st);
            photocraft_engine::transform_cmds::box_targets(&st.doc, &targets) != targets
                || photocraft_engine::transform_cmds::linked_background(&st.doc, &targets).is_some()
        });
    if linked {
        return begin_made(app, ctx, params);
    }
    // An overlay shown after a colour lift is only a view of the host.
    let copy_mask_host = !floating_colour && (viewed.is_some() || params["target"] == "mask");
    if copy_mask_host {
        // A selected mask copies its host unchanged, then transforms only the copied mask.
        // Pixel Layer via Copy would crop/rasterize the host and lose the captured target.
        crate::move_ui::duplicate_for_geometry(app, false)?;
    } else {
        let copy_params = if selected { json!({"pixels": true}) } else { json!({"inPlace": true}) };
        app.run(if selected { "layer.new.layerViaCopy" } else { "layer.duplicate" }, copy_params)?;
    }
    let made = app.session.active().and_then(|st| st.active_layer.map(|layer| (st.doc.id, layer)));
    if let Err(e) = begin_made(app, ctx, params) {
        if let Some((document, layer)) = made {
            take_back_made(app, document, layer, true);
        }
        return Err(e);
    }
    mark_made(app, MadeLayer::Copy);
    Ok(())
}

/// Free Transform on the layer a file dropped on the canvas just placed, like the reference app's
/// Place: Esc takes the place back, ↩ makes the place and the transform one step named as the place is.
/// With Preferences ▸ General ▸ Skip Transform when Placing on, the place stands as it is.
pub fn begin_placed(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    if app.session.prefs().general.skip_transform_when_placing {
        return Ok(());
    }
    let layer = app.session.active().and_then(|st| st.active_layer).ok_or("no active layer")?;
    begin_made(app, ctx, json!({"layer":layer.0}))?;
    mark_made(app, MadeLayer::Place);
    Ok(())
}

/// Edit › Content-Aware Scale (#3096): a scale-only box over `region` of the active pixel layer
/// (the selection's bounds, else the layer's content), cleared under the box as the command
/// clears it. OK runs `edit.contentAwareScale` (cas_transform.rs) instead of `edit.transform`.
/// The box's right-click menu is the Free Transform list with every entry greyed
/// ([`cas_transform::context_menu`](crate::cas_transform::context_menu), #16733).
pub(crate) fn begin_content_aware(
    app: &mut PhotocraftApp,
    ctx: &egui::Context,
    region: photocraft_geom::Rect,
    live: crate::cas_transform::Live,
) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let (doc, revision) = (st.doc.clone(), st.revision);
    let id = st.active_layer.ok_or("no active layer")?;
    let layer = doc.layer(id).ok_or("no layer")?;
    let surf = layer.surface().ok_or("Content-Aware Scale needs a pixel layer")?;
    if region.is_empty() {
        return Err("Could not scale: the layer is empty".into());
    }
    crate::type_tool::commit(app);
    let rect = [region.x0 as f64, region.y0 as f64, region.x1 as f64, region.y1 as f64];
    let session = app.ui.alloc_id();
    // The last session's Amount, Protect channel and skin tones (#30921); the link is on at every start (#30922).
    let channels: Vec<String> = doc.channels.iter().map(|c| c.name.clone()).collect();
    let options = crate::state::ContentAwareOptions::remembered(&app.ui.tool_options, &channels);
    // The command vacates the area before writing the result, as Delete does: transparent, or on
    // the Background the background colour (a layer without transparency otherwise keeps it).
    let background = doc.is_background(id).then_some(app.session.tools.background);
    let mut pd = (*doc).clone();
    if let Some(s) = pd.layer_mut(id).and_then(|l| l.surface_mut()).filter(|s| background.is_some() || s.format().alpha) {
        let fmt = s.format();
        let mut fill = vec![0.0; fmt.channels()];
        if let Some([r, g, b, _]) = background {
            let mut enc = [0.0f32; 8];
            let n = photocraft_raster::from_rgba_into(&fmt, [r, g, b, 1.0], &mut enc);
            if let (Some(dst), Some(src)) = (fill.get_mut(..n), enc.get(..n)) {
                dst.copy_from_slice(src);
            }
        }
        s.fill_rect(region, &fill);
        s.prune();
    }
    let max_side = ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
    let above = Above::new(&app.session.active().map_or_else(|| doc.clone(), |st| covers_of(st, &doc)), id, max_side);
    above.hide_in(&mut pd.layers);
    let pixels = super::preview::read_surface(surf, region, max_side, photocraft_compose::cmyk_space(&doc).as_ref());
    let textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), pixels);
    app.transform_preview = Some(OpenPreview {
        opacity: layer.opacity * layer.fill_opacity,
        above: Some(above),
        follow: Some(Follow { revision, hidden: Vec::new(), selected: None, view: app.session.active().and_then(view_of) }),
        content_aware: Some(live),
        ..OpenPreview::new(session, Arc::new(pd), textures, app.ui.tool)
    });
    // Content-Aware Scale only scales: no rotating, skewing, distorting or warping.
    app.ui.transform = Some(FreeTransform {
        warp_opening: None,
        session: open_session(app, rect, BoxAllow::new(false, false, false), false),
        id: session,
        layer: id.0,
        layers: Vec::new(),
        selection: false,
        target: None,
        path: None,
        made: None,
        content_aware: Some(options),
        placed: None,
        free_transform_warp: false,
        drag: None,
        pointed: None,
        canvas_focus_pending: true,
    });
    Ok(())
}

/// Undoes the layer a cancelled or failed session made (⌥⌘T's copy, a placed file), leaving
/// nothing to redo.
pub(super) fn take_back_made(app: &mut PhotocraftApp, document: DocId, layer: LayerId, restore_mask_view: bool) {
    // Tabs can move or close while transforming. Only undo the creation in its own document,
    // and only while it is still the latest step (it may already have been undone).
    let Some(index) = app.session.documents().iter().position(|st| {
        st.doc.id == document
            && st.doc.layer(layer).is_some()
            && st
                .history
                .recorded_before()
                .or_else(|| st.history.past_len().checked_sub(1).and_then(|i| st.history.state(i)))
                .is_some_and(|before| before.layer(layer).is_none())
    }) else {
        return;
    };
    let active = app.session.active_index();
    let viewed = app
        .session
        .documents()
        .get(index)
        .filter(|_| restore_mask_view)
        .and_then(|st| photocraft_engine::mask_view_cmds::current(st))
        .filter(|v| v.layer == layer);
    let used = app.session.use_order();
    app.session.set_active(index);
    // Exactly, also in non-linear history (where an undo would land on a later state).
    app.session.rollback();
    if let Some(viewed) = viewed
        && app.session.active().is_some_and(|st| {
            st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| photocraft_engine::mask_view_cmds::viewed_mask(l, viewed.filter).is_some())
        })
    {
        let mode = match viewed.mode {
            photocraft_engine::mask_view_cmds::MaskViewMode::Gray => "gray",
            photocraft_engine::mask_view_cmds::MaskViewMode::Overlay => "overlay",
        };
        if let Err(e) = app.session.execute("view.layerMask", json!({"mask": if viewed.filter { "filter" } else { "layer" }, "mode": mode})) {
            app.ui.status = e.to_string();
            app.ui.status_error = true;
        }
    }
    if let Some(active) = active {
        app.session.set_active(active);
    }
    app.session.restore_use_order(used);
    app.sync_views();
}

/// After the transform: the step that made the layer and the transform become one history step,
/// the transform's for a copy and the place's own name for a placed file (Place Embedded Smart
/// Object, Place Linked Smart Object or Place Image, whichever the place made).
pub(super) fn fold_made(app: &mut PhotocraftApp, document: DocId, layer: LayerId, made: MadeLayer) {
    // A background commit lands in its own document, which need not be the active one by then.
    let Some(index) = app.session.documents().iter().position(|st| st.doc.id == document) else { return };
    let active = app.session.active_index();
    let used = app.session.use_order();
    app.session.set_active(index);
    // Only when the step before the transform made the layer: a step taken while the box was
    // open (New Layer, which also ends the box, #5667) stays its own, as does the made layer's.
    if let Some(st) = app.session.active_mut()
        && st.history.past_len().checked_sub(2).and_then(|i| st.history.state(i)).is_some_and(|before| before.layer(layer).is_none())
    {
        st.history.purge_last();
        // Named as the place itself names what it made (a linked or embedded smart object, or a
        // pixel layer): the box doesn't change which of them the layer is.
        if made == MadeLayer::Place
            && let Some(l) = st.doc.layer(layer)
        {
            use photocraft_doc::{LayerContent, SmartSource};
            let linked = matches!(&l.content, LayerContent::Smart(so) if matches!(so.source, SmartSource::Linked { .. }));
            let label = photocraft_engine::file_cmds::place_label(linked, matches!(l.content, LayerContent::Smart(_)));
            st.history.set_current_label(label);
        }
    }
    if let Some(active) = active {
        app.session.set_active(active);
    }
    app.session.restore_use_order(used);
}

/// Free Transform of native colour components, a raster mask, alpha channel or Quick Mask:
/// capture its samples once and render the current channel visibility over that immutable source.
fn begin_lone(app: &mut PhotocraftApp, ctx: &egui::Context, b: photocraft_geom::Rect, target: serde_json::Value, entry: Entry) -> Result<(), String> {
    if b.is_empty() {
        return Err("Could not transform: nothing is selected".into());
    }
    crate::type_tool::commit(app);
    // Type Mask may remove its working layer and create a selection. Capture that committed state.
    let st = app.session.active().ok_or("no document")?;
    let doc = st.doc.clone();
    let active = st.active_layer;
    let generation = photocraft_raster::spill::read_error_generation();
    let b = photocraft_engine::channel_transform::source_bounds(&doc, active, &json!({"target":target}))
        .map_err(|e| e.to_string())?
        .ok_or("no isolated transform target")?;
    if b.is_empty() {
        return Err("Could not transform: nothing is selected".into());
    }
    let layer = active.map_or(0, |l| l.0);
    let channel = crate::channel_transform_preview::Preview::capture(&doc, active, app.session.tools.background, crate::proxy::reduced_previews(app), false)?;
    photocraft_engine::channel_transform::check_capture(&doc, generation).map_err(|e| e.to_string())?;
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session = app.ui.alloc_id();
    let transform = FreeTransform {
        warp_opening: None,
        session: configured(app, TransformSession::new(frame_of(rect)), BoxAllow::default(), true, Some(&target)),
        id: session,
        layer,
        layers: Vec::new(),
        selection: false,
        target: Some(target.clone()),
        path: None,
        made: None,
        content_aware: None,
        placed: None,
        free_transform_warp: false,
        drag: None,
        pointed: None,
        canvas_focus_pending: true,
    };
    // The full-resolution live compositor lifts a dense mask patch before drawing.
    // Large bounds can still use the reduced isolated preview.
    let raster_mask = active
        .filter(|&id| target == "mask" && super::preview::previews_live(&doc, id) && photocraft_engine::channel_transform::validate_area(b).is_ok())
        .and_then(|id| doc.layer(id)?.mask.as_ref().map(|mask| (id, mask.surface.clone())));
    let live_mask = raster_mask.is_some();
    if let Some((id, surface)) = raster_mask {
        let max_side = texture_limit(app, ctx);
        let source = doc.clone();
        let mask_target = target.clone();
        let prepare = move |canceled: &dyn Fn() -> bool| prepare_lone(&source, &surface, &mask_target, id, b, max_side, canceled);
        open_preview(app, ctx, entry, transform, doc, prepare)?;
        if let Some(preview) = app.transform_preview.as_mut() {
            preview.channel = Some(Box::new(channel));
        }
    } else {
        let textures = PreviewTextures::new(
            &mut app.texture_serials,
            format!("transform-{session}"),
            PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0; 2]),
        );
        app.transform_preview = Some(OpenPreview { channel: Some(Box::new(channel)), opacity: 0.0, ..OpenPreview::new(session, doc, textures, app.ui.tool) });
        app.ui.transform = Some(transform);
    }
    if let Some(st) = app.session.active_mut() {
        st.channel_transform = Some(photocraft_engine::channel_transform::Guard { layer: active, target, live_mask });
    }
    Ok(())
}

/// Edit › Free Transform Path: the box frames the path's anchors and handles and draws the
/// path through it; OK commits one `path.transform` step.
///
/// Free Transform Points (#13209): the params can name anchors, in which case the box frames those
/// anchors and OK transforms only them.
fn begin_path(app: &mut PhotocraftApp, params: serde_json::Value, path: photocraft_doc::vector::Path) -> Result<(), String> {
    let (x0, y0, x1, y1) =
        crate::vector_ui::free_transform_point_bounds(&params, &path).or_else(|| path.control_bounds()).ok_or("the path has no points to transform")?;
    open_path_box(app, params, path, [x0, y0, x1, y1], true)
}

/// Free Transform Path on a path the caller chose (`params` names it for `path.transform`), as the
/// image task bar's Free Transform icon does whatever the tool (#19686).
pub(crate) fn begin_path_target(app: &mut PhotocraftApp, params: serde_json::Value, path: photocraft_doc::vector::Path) -> Result<(), String> {
    if app.transform_preparing.is_some() {
        return Err("Free Transform is still preparing the layer".into());
    }
    begin_path(app, params, path)
}

/// Transform Symmetry (#17381): the Free Transform box over the painting symmetry, framing and
/// drawing [`box_path`](photocraft_engine::symmetry_cmds::box_path) (a straight symmetry's axes, or
/// a path symmetry's source path); OK commits one `paint.transformSymmetry` step. A straight
/// symmetry can't warp, so its box has no Warp.
pub fn begin_symmetry(app: &mut PhotocraftApp) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let straight = st.symmetry.as_ref().and_then(|s| s.preset()).is_some();
    let path = photocraft_engine::symmetry_cmds::box_path(&app.session).ok_or("no painting symmetry on the canvas to transform")?;
    let (x0, y0, x1, y1) = path.control_bounds().ok_or("no painting symmetry on the canvas to transform")?;
    open_path_box(app, json!({ "symmetry": true }), path, [x0, y0, x1, y1], !straight)
}

/// The Free Transform box over `bounds` drawing `path` through it, for Free Transform Path (`params`
/// is `path.transform`'s target) or Transform Symmetry (`{"symmetry": true}`).
///
/// The box is at least one unit wide and high, so a straight horizontal or vertical path still gets
/// a box to turn: a side thinner than one unit opens on the whole pixels around the line. A line on
/// a whole pixel stays on the box's left or top edge, so the pixel-grid rounding of a pointer drag
/// (which rounds every corner of an upright box) keeps it on a whole pixel with every handle; a line
/// on a fraction (a centred axis on an odd-sized document) stays inside a box whose corners are
/// already whole, so that rounding moves it only by whole pixels. The reference point opens at the
/// middle of `bounds`, on the line, so a flip or a turn about it leaves the path on its line (#27075).
fn open_path_box(
    app: &mut PhotocraftApp,
    params: serde_json::Value,
    path: photocraft_doc::vector::Path,
    bounds: [f64; 4],
    warp_ok: bool,
) -> Result<(), String> {
    let [x0, y0, x1, y1] = bounds;
    let [bx0, bx1] = whole_pixel_span(x0, x1);
    let [by0, by1] = whole_pixel_span(y0, y1);
    let rect = [bx0, by0, bx1, by1];
    let mut start = BoxState::from_rect(frame_of(rect));
    start.pivot = Point::new((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    // First: committing typed text replaces the document the preview is drawn from.
    crate::type_tool::commit(app);
    let st = app.session.active().ok_or("no document")?;
    let doc = st.doc.clone();
    let layer = st.active_layer.or_else(|| doc.layers.first().map(|l| l.id)).ok_or("no layer")?;
    let session = app.ui.alloc_id();
    let textures = PreviewTextures::new(
        &mut app.texture_serials,
        format!("transform-{session}"),
        PreviewPixels::new(egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]), [1.0, 1.0]),
    );
    app.transform_preview = Some(OpenPreview {
        path: Some(path),
        path_points: crate::vector_ui::free_transform_point_anchors(&params),
        ..OpenPreview::new(session, doc, textures, app.ui.tool)
    });
    app.ui.transform = Some(FreeTransform {
        warp_opening: None,
        session: started_on(app, &open_session(app, rect, BoxAllow::default(), warp_ok), start),
        id: session,
        layer: layer.0,
        layers: Vec::new(),
        selection: false,
        target: None,
        path: Some(params),
        made: None,
        content_aware: None,
        placed: None,
        free_transform_warp: false,
        drag: None,
        pointed: None,
        canvas_focus_pending: false,
    });
    Ok(())
}

/// The span `lo..hi` of a box side: as it is when at least one unit long, else the whole pixels
/// around it, one unit long at least (`lo` is on the span's start, so a line on a whole pixel stays
/// on the near edge).
fn whole_pixel_span(lo: f64, hi: f64) -> [f64; 2] {
    if hi - lo >= 1.0 {
        return [lo, hi];
    }
    let start = lo.floor();
    [start, hi.ceil().max(start + 1.0)]
}

/// `session` starting on the box `start` instead of its frame's corners, with the same content rules and settings.
fn started_on(app: &PhotocraftApp, session: &TransformSession<SessionWarp>, start: BoxState) -> TransformSession<SessionWarp> {
    let mut stored = settings(app);
    // What the session opened with, which is not always the stored choice (#17881).
    stored.interpolation = Some(session.interpolation());
    TransformSession::with_state(session.rect(), start)
        .allow(session.allows())
        .settings(&stored, session.interpolation())
        .nudge_pause(crate::nudge_bundle::pause(app))
        .paired_quarter_turn_readout()
}

/// The affine map taking `rect`'s corners to `quad`'s; `None` when the box was distorted out of a
/// parallelogram (Distort, Perspective): the path then goes as a `quad`.
pub(super) fn rect_to_quad_affine(r: [f64; 4], q: [[f64; 2]; 4]) -> Option<photocraft_geom::Affine> {
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let tol = 1e-3 * (1.0 + w.max(h));
    if (q[0][0] + q[2][0] - q[1][0] - q[3][0]).abs() > tol || (q[0][1] + q[2][1] - q[1][1] - q[3][1]).abs() > tol {
        return None;
    }
    let (a, b) = ((q[1][0] - q[0][0]) / w, (q[1][1] - q[0][1]) / w);
    let (c, d) = ((q[3][0] - q[0][0]) / h, (q[3][1] - q[0][1]) / h);
    let m = [a, b, c, d, q[0][0] - a * r[0] - c * r[1], q[0][1] - b * r[0] - d * r[1]];
    m.iter().all(|v| v.is_finite()).then_some(photocraft_geom::Affine { m })
}

/// Start Select › Transform Selection: the same box over the selection's bounds, previewing the
/// selection (its marching ants follow the box, the picture under it is left alone); commits `select.transformSelection`.
pub fn begin_selection(app: &mut PhotocraftApp, _ctx: &egui::Context) -> Result<(), String> {
    let st = app.session.active().ok_or("no document")?;
    let doc = st.doc.clone();
    let sel = doc.selection.clone().ok_or("no selection")?;
    let b = sel.content_bounds();
    if b.is_empty() {
        return Err("no selection".into());
    }
    let layer = st.active_layer.or_else(|| doc.layers.first().map(|l| l.id)).ok_or("no layer")?;
    crate::type_tool::commit(app);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let session = app.ui.alloc_id();
    // The picture under the box keeps its colours: the preview texture is one transparent texel, and the
    // selection's own outline (the marching ants) follows the box through `selection_map`.
    let (tw, th) = (1, 1);
    let px = vec![Color32::TRANSPARENT; tw * th];
    let uv = [1.0, 1.0];
    let textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), PreviewPixels::new(egui::ColorImage::new([tw, th], px), uv));
    let mut pd = (*doc).clone();
    pd.selection = None;
    app.transform_preview = Some(OpenPreview::new(session, Arc::new(pd), textures, app.ui.tool));
    app.ui.transform = Some(FreeTransform {
        warp_opening: None,
        session: open_session(app, rect, BoxAllow::default(), true),
        id: session,
        layer: layer.0,
        layers: Vec::new(),
        selection: true,
        target: None,
        path: None,
        made: None,
        content_aware: None,
        placed: None,
        free_transform_warp: false,
        drag: None,
        pointed: None,
        canvas_focus_pending: false,
    });
    Ok(())
}

/// Reports `warp` to the open session: it enters the Warp phase as one undo step with the box. The session reads
/// `now` only for a box nudge, so the app's latest frame time is the one clock. `flat` is its grid with no edits
/// (`None`: the flat grid where the box holds it).
fn report_warp(app: &mut PhotocraftApp, warp: SessionWarp, flat: Option<BezierMesh>) {
    let now = app.nudge_bundle.now;
    if let Some(t) = app.ui.transform.as_mut() {
        let flat = flat.unwrap_or_else(|| t.carried_grid(warp.warp.bounds));
        let warp = warp.entered_from(t.changed_quad()).flat_at(flat);

        let capture_opening = t.warp_opening.is_none() && t.untouched() && t.made.is_none() && t.path.is_none() && !t.selection && t.target.is_none();
        t.session.apply(TransformEdit::Warp(warp), now);
        if capture_opening {
            t.capture_warp_opening();
        }
    }
}

/// A smart object's stored warp as the session edits it. One flat in the document opens untouched, and has something
/// for a later flat warp to remove only when it is not flat over the source too.
fn stored_session_warp(doc: &Document, layer: &photocraft_doc::Layer) -> Option<SessionWarp> {
    let LayerContent::Smart(sm) = &layer.content else { return None };
    let flat_over_source = sm.warp.as_ref().is_none_or(Warp::is_identity);
    let warp = SessionWarp::new(photocraft_engine::warp_cmds::smart_warp_to_edit(doc, layer)?, false).stored();
    if !warp.warp.is_identity() {
        return Some(warp.replacing_stored());
    }
    let flat_over_stored = (!flat_over_source).then(|| warp.warp.clone());
    Some(SessionWarp { flat_over_stored, ..warp })
}

/// Start (or switch an active Free Transform into) Warp mode.
pub fn begin_warp(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    let path = crate::vector_ui::free_transform_path(app);
    begin_warp_on(app, ctx, path)
}

/// [`begin_warp`] for Layer › Smart Objects › Warp, which warps the layer also while a path is targeted
/// (#29673).
pub(crate) fn begin_layer_warp(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    begin_warp_on(app, ctx, None)
}

fn begin_warp_on(app: &mut PhotocraftApp, ctx: &egui::Context, path: Option<(serde_json::Value, photocraft_doc::vector::Path)>) -> Result<(), String> {
    if app.ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()) {
        return Err(CAS_ONLY_SCALES.into());
    }
    let refusal = if app.ui.transform.is_some() {
        warp_refusal(app)
    } else if path.is_none() {
        opening_warp_refusal(app)
    } else {
        None
    };
    if let Some(why) = refusal {
        return Err(tl!(why).into());
    }
    if app.ui.transform.is_none() {
        begin_on(app, ctx, Entry::Warp, path, json!({}))?;
        if let Some(preparing) = app.transform_preparing.as_mut() {
            preparing.warp = true;
            return Ok(());
        }
        if let Some(why) = warp_refusal(app) {
            cancel(app);
            return Err(tl!(why).into());
        }
        return open_in_warp(app, ctx);
    }
    enter_warp_from_menu(app, ctx)
}

/// Warp mode on the box the Warp command itself opened: Undo stays in it (#29243).
fn open_in_warp(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    let entered = enter_warp_from_menu(app, ctx);
    let warping = app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some());
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.opened_in_warp = warping;
    }
    // The opening is its own undo step at once, not with whatever edit comes before the next pass: Undo of that edit
    // must not reach the box, which `undo_leaves_opening_warp` refuses.
    let now = app.nudge_bundle.now;
    if warping && let Some(t) = app.ui.transform.as_mut() {
        t.session.settle(now, false);
    }
    entered
}

fn enter_warp_from_menu(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    let entered = enter_warp(app, ctx);
    // Edit › Transform › Warp commits as "Warp", also when it switches an open box into Warp mode.
    if let Some(t) = app.ui.transform.as_mut() {
        t.free_transform_warp = false;
    }
    entered
}

/// Switch to Warp mode: a smart object's existing warp (when the box is untouched), else a
/// custom mesh following the current box (so a transform made first carries over; a smart object's
/// box over its source gives the mesh what it did in document space). Editable type
/// gets its own Warp Text style instead ([`enter_type_warp`]). This answers
/// `TransformRequest::NeedWarp` of the session's `WarpRequested`.
pub fn enter_warp(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    let Some(t) = app.ui.transform.as_ref() else { return Ok(()) };
    // Native samples and paths use the same shared Warp phase. Frames, several whole layers
    // (#6501) and Content-Aware Scale keep their affine box.
    if !t.session.allows().warp || t.session.warp().is_some() {
        return Ok(());
    }
    // Back from a box mode with the warp held (#12493): go on with it as the box has moved it.
    let (quad, placed) = (t.quad_array(), t.placed.is_some());
    if let Some(pv) = app.transform_preview.as_mut()
        && let Some(held) = pv.held.take()
    {
        // A degenerate box carries the warp nowhere: Warp mode stays off and the warp stays held.
        let Some(warp) = held.carried(quad) else {
            pv.held = Some(held);
            app.ui.status = DEGENERATE_BOX.into();
            app.ui.status_error = true;
            return Ok(());
        };
        let flat = held.carried_flat(quad);
        pv.resumed.push((warp.clone(), held));
        // Warp's texels for an unlinked mask come back with it ([`hold_warp`]).
        swap_mode_texels(pv);
        // Over a smart object's source the session takes the warp's frame again, as when this warp was made.
        let over_source = placed || super::draw::texture_area(pv).is_some();
        let warp = SessionWarp::new(warp, false);
        report_warp(app, if over_source { warp.stored() } else { warp }, flat);
        return Ok(());
    }
    let Some(t) = app.ui.transform.as_ref() else { return Ok(()) };
    let (layer, untouched) = (t.layer, t.untouched() && !t.selection && t.path.is_none());
    if t.target.is_none() && warps_type(app) {
        return enter_type_warp(app, ctx);
    }
    // Only an untouched box edits the stored warp.
    let whole_layer = t.target.is_none() && !t.selection && t.path.is_none();
    let stored = app.session.active().filter(|_| whole_layer && untouched);
    let authorize = app.transform_preview.as_ref().and_then(|pv| pv.source_authorize).or_else(|| super::preview_authorization(app));
    let existing = stored.and_then(|d| {
        let layer = d.doc.layer(LayerId(layer))?;
        // A linked source is found from the document's folder, as the commit finds it.
        photocraft_engine::smart_cmds::with_source_context(d.path.as_deref(), authorize, || stored_session_warp(&d.doc, layer))
    });
    let stored_flat = existing.as_ref().and_then(|w| {
        let layer = app.session.active()?.doc.layer(LayerId(layer))?;
        photocraft_engine::warp_cmds::smart_flat_to_edit(layer, &w.warp)
    });
    // A controls gesture opens the box before its pixels arrive. Installing the
    // unfiltered texture may change its frame, which the mesh must use even after a move.
    // So may a video layer's, whose pixels can reach past the canvas its box frames (#27189).
    let video = app.session.active().and_then(|d| d.doc.layer(LayerId(layer))).is_some_and(|l| l.video.is_some());
    if whole_layer && (video || existing.is_some() || moves_kind(app, t, |c| matches!(c, LayerContent::Smart(sm) if has_rendered_smart_filters(sm)))) {
        finish_preview(app, ctx, true);
    }
    // Back into Warp mode after leaving it: the texels it showed are kept, unless an edit could not read them again.
    if untouched
        && let Some(w) = &existing
        && app.transform_preview.as_ref().is_some_and(|pv| pv.other_texels.as_ref().is_some_and(|o| o.stored_warp && !o.stale))
    {
        if let Some(pv) = app.transform_preview.as_mut() {
            swap_mode_texels(pv);
        }
        report_warp(app, w.clone(), stored_flat);
        return Ok(());
    }
    // The stored warp is edited only when the source can be previewed without it: the texels
    // the box opened with have the warp in them, and the mesh would warp them again.
    if untouched
        && let Some(w) = existing
        && preview_without_smart_warp(app, ctx, w.warp.bounds)
    {
        report_warp(app, w, stored_flat);
        return Ok(());
    }
    let Some(t) = app.ui.transform.as_ref() else { return Ok(()) };
    // A smart object's box is over its source, Warp over document space: its mesh goes from the preview
    // texture's rect to where the box carried that rect, and the session takes the rect as its frame
    // (as for a stored warp), which Undo and leaving Warp give back.
    let texture_frame = t.placed.map(|p| p.frame).or_else(|| super::draw::texture_area(app.transform_preview.as_ref()?));
    let (rect, quad, over_source) = match texture_frame {
        None => (t.rect_array(), t.quad_array(), false),
        Some(frame) => {
            let Some(moved) = frame_in_box(t, frame) else {
                app.ui.status = DEGENERATE_BOX.into();
                app.ui.status_error = true;
                return Ok(());
            };
            ([frame.x0, frame.y0, frame.x1, frame.y1], moved, true)
        }
    };
    let h = Homography::rect_to_quad(rect, quad).unwrap_or(Homography::IDENTITY);
    let mesh = BezierMesh::identity(rect, 1, 1).map_points(|p| {
        let (x, y) = h.apply(p[0], p[1]);
        [x, y]
    });
    keep_placed_masks_in_warp(app, ctx);
    let warp = SessionWarp::new(Warp::custom(mesh, rect), false);
    report_warp(app, if over_source { warp.stored() } else { warp }, None);
    // The warp toggle of an untouched Free Transform box: the commit is a Free Transform step
    // (#17579). Edit › Transform › Warp clears it again ([`begin_warp`]).
    if let Some(t) = app.ui.transform.as_mut() {
        t.free_transform_warp = untouched;
    }
    Ok(())
}

/// Where the open box takes the corners of `frame`, the document rect its preview texture covers; `None` for a
/// degenerate box.
fn frame_in_box(t: &FreeTransform, frame: Rect) -> Option<[[f64; 2]; 4]> {
    let corners = BoxState::from_rect(frame).quad;
    // An untouched box is exactly those corners, not those through a map that only rounds to them.
    let moved = if t.untouched() {
        corners
    } else if t.placed.is_some() {
        let map = t.doc_map()?;
        corners.map(|c| map.apply(c))
    } else {
        let map = t.session.homography()?;
        corners.map(|c| map.apply(c))
    };
    Some(moved.map(|c| [c.x, c.y]))
}

/// The unlinked masks of flattened layer `id` and the masks of the groups around it, which the box's texels leave to
/// its composite and an ordinary Warp's texels carry ([`keep_placed_masks_in_warp`]). A pixel layer's stay in place in
/// both. The groups' stay out where the layer needs its place in the stack: Warp's texels then go back into the live
/// document ([`super::in_place`]), whose groups have them.
pub(super) fn warp_masks(doc: &Document, id: LayerId) -> Vec<crate::transform_fx::PlacedMask> {
    use crate::transform_fx::PlacedMask;
    let Some(layer) = doc.layer(id).filter(|l| !matches!(l.content, LayerContent::Raster(_))) else { return Vec::new() };
    let mut masks: Vec<_> = PlacedMask::all(layer, doc.bounds()).into_iter().collect();
    if !super::in_place::needed(doc, id) {
        masks.extend(PlacedMask::around(doc, id));
    }
    masks
}

/// The box's moving texels of a flattened layer (group, shape, smart object) leave its unlinked
/// masks and those of the groups around it to the box's composite, which Warp mode doesn't draw:
/// the mesh shows the texels alone.
/// Warp mode then shows the box's texels with the masks applied where they are, so they move with
/// the pixels as before the box applied them in place. The box's texels are kept for leaving Warp
/// ([`OtherTexels`]). Nothing is read again: the texels are the ones the box prepared (with its
/// file policy, over its frame), and the masks are the document's as Warp is entered, so texels
/// made on an earlier entry are dropped and made again.
fn keep_placed_masks_in_warp(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let flattened = |doc: &Document, l: &photocraft_doc::Layer| {
        !matches!(l.content, LayerContent::Raster(_)) && (crate::transform_fx::has_placed_mask(l) || crate::transform_fx::in_masked_group(doc, l.id))
    };
    // Texels still on their way would arrive without the masks: take them first.
    let masked_layer = |t: &FreeTransform| app.session.active().is_some_and(|st| st.doc.layer(LayerId(t.layer)).is_some_and(|l| flattened(&st.doc, l)));
    if app.ui.transform.as_ref().is_some_and(masked_layer) {
        finish_preview(app, ctx, true);
    }
    // This is an ordinary Warp: a stored warp is edited without coming here ([`enter_warp`]). The texels kept from
    // editing one earlier are stale, also for a layer with no mask to keep: leaving would take them for its own.
    if let Some(pv) = app.transform_preview.as_mut()
        && pv.other_texels.as_ref().is_some_and(|o| o.stored_warp)
    {
        pv.other_texels = None;
    }
    let (Some(t), Some(pv), Some(st)) = (app.ui.transform.as_ref(), app.transform_preview.as_ref(), app.session.active()) else { return };
    if t.selection || t.target.is_some() || t.path.is_some() || pv.styled.is_none() || pv.several.is_some() || !pv.ready() {
        return;
    }
    let (id, session) = (LayerId(t.layer), t.id);
    // A pair left from an earlier entry is stale: the session is back on the box's texels, and the masks may have changed.
    let stale = pv.other_texels.is_some();
    // The area the box's texels cover, as the mesh takes it ([`enter_warp`]): a placed smart
    // object's frame, an unfiltered source's, else the box's.
    let area = pv
        .texture_rect
        .or_else(|| {
            t.placed
                .map(|p| p.frame)
                .or(pv.texture_frame)
                .map(|f| photocraft_geom::Rect::new(f.x0.floor() as i32, f.y0.floor() as i32, f.x1.ceil() as i32, f.y1.ceil() as i32))
        })
        .unwrap_or_else(|| photocraft_engine::transform_cmds::transform_frame_of(&st.doc, &[id]));
    // The mask is built over the document, as the box's composite builds it: a feather blurs
    // in what lies outside the texels' area too.
    let masks = warp_masks(&st.doc, id);
    let Some(pv) = app.transform_preview.as_mut() else { return };
    if stale {
        pv.other_texels = None;
    }
    if masks.is_empty() {
        return;
    }
    let Some((image, uv)) = pv.textures.level_image(0) else { return };
    let mut image = (*image).clone();
    for mask in &masks {
        mask.clip_image(&mut image, uv, area);
    }
    let masked = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}-masked"), PreviewPixels::new(image, uv));
    let texture_rect = pv.texture_rect.take();
    pv.other_texels = Some(OtherTexels { texture: std::mem::replace(&mut pv.textures, masked), texture_rect, stored_warp: false, stale: false });
}

/// Whether the active layer is warped: a Warp box is open on it, or it is a smart object with a
/// stored warp, which Edit › Transform › Warp then opens for editing (its menu item is checked).
pub fn warps_active_layer(app: &PhotocraftApp) -> bool {
    if app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_some()) {
        return true;
    }
    let Some(st) = app.session.active() else { return false };
    st.active_layer
        .and_then(|id| st.doc.layer(id))
        .is_some_and(|l| matches!(&l.content, LayerContent::Smart(sm) if sm.warp.as_ref().is_some_and(|w| !w.is_identity())))
}

/// The preview texels for editing a smart object's stored warp: its source placed without the
/// warp, over the warp box `r`, so the box's mesh warps it once. The texels read when the box
/// opened are the layer's render, which already has the warp: warping that again drew the
/// picture well inside the grid (#9798). Those texels are kept as the other mode's
/// ([`OtherTexels`]), for leaving Warp mode. False when the source can't be re-rendered (a
/// missing linked file): the texels keep the warp, so the caller must not adopt it.
fn preview_without_smart_warp(app: &mut PhotocraftApp, ctx: &egui::Context, r: [f64; 4]) -> bool {
    let (Some(t), Some(st)) = (app.ui.transform.as_ref(), app.session.active()) else { return false };
    let (id, session, view) = (LayerId(t.layer), t.id, view_of(st));
    let doc = st.doc.clone();
    let authorize = super::source_authorization(app);
    let Some(plain) = without_smart_warp(&doc, id, st.link_path(), authorize) else { return false };
    let b = photocraft_geom::Rect::new(r[0].round() as i32, r[1].round() as i32, r[2].round() as i32, r[3].round() as i32);
    if b.is_empty() {
        return false;
    }
    let max_side = ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
    let Some(pv) = app.transform_preview.as_mut() else { return false };
    let bare = pv.styled.is_some() && bare_texels(&plain, id, pv.clip.as_ref());
    let (image, uv) = warp_preview_image(&drawn_in(&plain, view), id, b, max_side, bare);
    let unwarped = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}-unwarped"), PreviewPixels::new(image, uv));
    pv.other_texels = Some(OtherTexels { texture: std::mem::replace(&mut pv.textures, unwarped), texture_rect: None, stored_warp: true, stale: false });
    true
}

/// `doc` with smart object `id` showing its source without its stored warp, as Warp mode edits it
/// ([`preview_without_smart_warp`]); `None` when the source can't be rendered again (a missing
/// linked file).
pub(super) fn without_smart_warp(
    doc: &Document,
    id: LayerId,
    path: Option<&str>,
    authorize: Option<crate::services::AutomationAuthorizeFn>,
) -> Option<Document> {
    let Some(LayerContent::Smart(sm)) = doc.layer(id).map(|l| &l.content) else { return None };
    let mut flat = sm.clone();
    flat.warp = None;
    let unfiltered = has_rendered_smart_filters(&flat);
    let rendered = photocraft_engine::smart_cmds::with_source_context(path, authorize, || {
        if unfiltered { photocraft_engine::smart_cmds::render_below_filter(doc, &flat, 0) } else { photocraft_engine::smart_cmds::render(doc, &flat) }
    });
    let Ok(Some(surface)) = rendered else { return None };
    flat.cache = Some(surface);
    if unfiltered {
        flat.filters_enabled = false;
        flat.filter_mask = None;
    }
    let mut plain = doc.clone();
    if let Some(l) = plain.layer_mut(id) {
        l.content = LayerContent::Smart(flat);
    }
    Some(plain)
}

/// `doc` with editable type `id` set without its Warp Text, as Warp mode shows it ([`enter_type_warp`]).
pub(super) fn without_type_warp(doc: &Document, id: LayerId) -> Document {
    let mut plain = doc.clone();
    if let Some(LayerContent::Text(tt)) = plain.layer_mut(id).map(|l| &mut l.content)
        && tt.warp.is_some()
    {
        tt.warp = None;
        photocraft_engine::type_cmds::refresh(doc, tt);
    }
    plain
}

/// The open transform moves an editable type layer as a whole (not a lone mask, channel, path or
/// the selection). Its Warp is Warp Text: only the styles, and the type stays editable (#3004).
pub fn warps_type(app: &PhotocraftApp) -> bool {
    let Some(t) = &app.ui.transform else { return false };
    if t.selection || t.target.is_some() || t.path.is_some() {
        return false;
    }
    app.session.active().and_then(|st| st.doc.layer(LayerId(t.layer))).is_some_and(|l| matches!(l.content, LayerContent::Text(_)))
}

/// Warp on editable type, as in Photoshop: no rasterizing, no mesh to drag, just the warp styles
/// of the options bar (Warp Text's). A box scaled or rotated first is applied first (that keeps
/// type editable). The preview shows the type without its current Warp Text, under that style.
fn enter_type_warp(app: &mut PhotocraftApp, ctx: &egui::Context) -> Result<(), String> {
    if app.ui.transform.as_ref().is_some_and(|t| !t.untouched()) {
        commit(app);
        if app.ui.transform.is_some() {
            // The box stays as it was: the commit was refused (the status says why), or it runs in the background
            // and has not answered yet.
            return Err(if committing(app).is_some() { STILL_APPLYING.into() } else { app.ui.status.clone() });
        }
        // The same type layer again, not the path selected in the Paths panel (#29673).
        if let Err(e) = begin_on(app, ctx, Entry::Warp, None, json!({})) {
            app.ui.status = e.clone();
            return Err(e);
        }
    } else {
        // An untouched box reuses its preview. An edited one applies and opens a new box.
        finish_preview(app, ctx, true);
    }
    let (Some(t), Some(st)) = (app.ui.transform.as_ref(), app.session.active()) else { return Ok(()) };
    let (id, session, view) = (LayerId(t.layer), t.id, view_of(st));
    let doc = st.doc.clone();
    let Some(LayerContent::Text(text)) = doc.layer(id).map(|l| &l.content) else { return Ok(()) };
    let current = text.warp.clone();
    let mut plain = without_type_warp(&doc, id);
    // The committed Warp Text bends the text crate's `warp_box` (one line of point type: its text box, else
    // the laid-out lines' bounds), not a paragraph's text box or the ink: the mesh and its texels cover the
    // same box, so the preview keeps the shape the commit gives, and a Cylinder's handles sit on the text box
    // as in the reference (#28577). The box `begin` framed stays the session's outside Warp.
    let Some(ink) = plain.layer(id).map(|l| photocraft_engine::transform_cmds::transform_bounds(&plain, l)).filter(|b| !b.is_empty()) else {
        // Overset text paints nothing: the box is the paragraph frame, which has no type to warp.
        app.ui.status = "Could not warp: the text has no visible type to warp".into();
        return Err(app.ui.status.clone());
    };
    let b = photocraft_engine::warp_cmds::type_warp_box(&doc, text).map_or(ink, |b| b.doc);
    let rect = [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64];
    let cylinder = photocraft_engine::warp_cmds::type_cylinder_doc_space(&doc, text);
    if cylinder.is_none() && current.as_ref().is_some_and(photocraft_text::warp::is_cylinder) {
        // One Warp can't show (from a PSD: vertical, distorted, damaged). Opened as Arc 0, Enter would drop it.
        app.ui.status = "Could not warp: this type has a cylinder that can't be edited. Type > Warp Text can replace it".into();
        return Err(app.ui.status.clone());
    }
    // Texels read over another area (a paragraph's box, letters outside it) are read again over `b`,
    // and kept as the box mode's texels for leaving Warp ([`OtherTexels`]).
    let reframed = photocraft_engine::transform_cmds::transform_frame_of(&plain, &[id]) != b;
    // Warp mode shows no composite to clip the texels with an unlinked mask or a group's: they carry it.
    let masked = plain.layer(id).is_some_and(crate::transform_fx::has_placed_mask) || crate::transform_fx::in_masked_group(&plain, id);
    if (current.is_some() || reframed || masked || app.transform_preview.as_ref().is_some_and(|pv| pv.texture_rect.is_some()))
        && let Some(pv) = app.transform_preview.as_mut()
    {
        let max_side = ctx.input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
        // Read as the session's texels were: without the style when the box draws it itself.
        let bare = pv.styled.is_some() && bare_texels(&plain, id, pv.clip.as_ref());
        // The type is read in full, also when it or its groups are hidden: the opacity hides the preview.
        super::clip::show_with_ancestors(&mut plain, id);
        let (image, uv) = warp_preview_image(&drawn_in(&plain, view), id, b, max_side, bare);
        let warped = PreviewTextures::new(&mut app.texture_serials, format!("transform-{session}"), PreviewPixels::new(image, uv));
        let wide = std::mem::replace(&mut pv.textures, warped);
        let texture_rect = pv.texture_rect.take();
        // Texels kept from an earlier entry go: these replace them when the box's are to be kept.
        pv.other_texels =
            (texture_rect.is_some() || reframed || masked).then_some(OtherTexels { texture: wide, texture_rect, stored_warp: false, stale: false });
    } else if let Some(pv) = app.transform_preview.as_mut() {
        // Warp mode shows the box's texels as they are: texels kept from an earlier entry (made
        // for a mask that is off now, say) must not come back on leaving it.
        pv.other_texels = None;
    }
    // Unwarped type opens as Arc at Bend 0, H 0, V 0, as the reference does (#12499).
    let unwarped = Warp { style: WarpStyle::Arc, ..Warp::none(rect) };
    let warp = current.as_ref().and_then(|w| WarpStyle::parse(&w.style).filter(|s| s.is_preset()).map(|s| (w, s))).map_or(unwarped, |(w, style)| Warp {
        style,
        bend: f64::from(w.value),
        h_distort: f64::from(w.horizontal_distortion),
        v_distort: f64::from(w.vertical_distortion),
        vertical: !w.horizontal,
        ..Warp::none(rect)
    });
    let warp = cylinder.unwrap_or(warp);
    // A paragraph's box is not the warp's bounds: the session takes them as its frame while in Warp
    // and gives the box back on leaving it, as for a smart object's stored warp.
    let warp = SessionWarp::new(warp, true);
    report_warp(app, if reframed { warp.stored() } else { warp }, None);
    Ok(())
}

/// Edit › Transform's box modes (Free Transform, Scale, Rotate, Skew, Distort, Perspective) picked in Warp mode, from
/// the Edit menu or Warp's right-click menu (#12493): Warp mode ends and the box comes back with the warp held
/// ([`super::HeldWarp`]), as the reference application does. The warp then moves with the box, Warp mode goes on with
/// it and the commit applies both. A warp still flat in its box is no warp: only the box comes back.
/// Warp Text and a smart object's stored warp have no hold yet: they keep Warp mode (`false`). Texels Warp made for an
/// unlinked mask ([`keep_placed_masks_in_warp`]) swap with the box's; the held warp is drawn with them, since it shows
/// no composite to apply the mask.
pub fn hold_warp(app: &mut PhotocraftApp) -> bool {
    let now = app.nudge_bundle.now;
    // A stored warp is edited over texels without it, which the box can't show the warp with.
    let edits_stored = app.transform_preview.as_ref().is_none_or(|pv| pv.other_texels.as_ref().is_some_and(|o| o.stored_warp));
    let texture_frame = app.transform_preview.as_ref().and_then(super::draw::texture_area);
    let Some(t) = app.ui.transform.as_mut() else { return false };
    let Some((warp, flat_grid)) = t.session.warp().filter(|w| !w.on_type && !edits_stored).map(|w| (w.applied(), w.flat_grid())) else { return false };
    t.session.apply(TransformEdit::LeaveWarp, now);
    let start = t.quad_array();
    let flat = match t.placed.map(|p| p.frame).or(texture_frame) {
        None => super::warp::flat_in_box(&warp, t.rect_array(), start),
        // A mesh over the preview texture's rect is flat where the box took that rect ([`enter_warp`]).
        Some(frame) => frame_in_box(t, frame).is_some_and(|moved| super::warp::flat_in_box(&warp, [frame.x0, frame.y0, frame.x1, frame.y1], moved)),
    };
    if let Some(pv) = app.transform_preview.as_mut() {
        swap_mode_texels(pv);
        pv.split = None;
        pv.held = (!flat).then_some(super::HeldWarp { warp, flat: flat_grid, start });
    }
    true
}

/// Applies one edit to the open session. An edit that leaves Warp (the options bar's toggle)
/// keeps the warp with the box ([`leave_warp`]).
pub(super) fn apply_edit(app: &mut PhotocraftApp, edit: TransformEdit<SessionWarp>, now: f64) -> Option<TransformRequest<SessionWarp>> {
    let t = app.ui.transform.as_mut()?;
    if matches!(edit, TransformEdit::LeaveWarp) {
        leave_warp(app);
        return None;
    }
    t.session.apply(edit, now)
}

/// Brings the box's texels back when the session was in Warp (`had_warp`) and is not any more, as
/// [`leave_warp`] does: Warp's texels carry the unlinked masks (the box's composite applies them in
/// place) and a stored warp's show the source without it. The box's menu leaves Warp through the
/// session alone.
pub(super) fn swap_texels_if_warp_left(app: &mut PhotocraftApp, had_warp: bool) {
    if had_warp
        && app.ui.transform.as_ref().is_some_and(|t| t.session.warp().is_none())
        && let Some(pv) = app.transform_preview.as_mut()
    {
        swap_mode_texels(pv);
    }
}

/// Leaves Warp mode for the box, as the options bar's toggle does. The warp stays with the box ([`hold_warp`]) and the
/// commit applies both as one Free Transform step. Warp Text and a smart object's stored warp have no hold: their
/// edits are dropped.
pub fn leave_warp(app: &mut PhotocraftApp) {
    if hold_warp(app) {
        let held = app.transform_preview.as_ref().is_some_and(|pv| pv.held.is_some());
        if let Some(t) = app.ui.transform.as_mut().filter(|_| held) {
            t.free_transform_warp = true;
        }
        return;
    }
    let now = app.nudge_bundle.now;
    if let Some(t) = app.ui.transform.as_mut()
        && t.session.warp().is_some()
    {
        t.session.apply(TransformEdit::LeaveWarp, now);
        // A stored warp's edit showed the source without it: the box shows the render with it.
        if let Some(pv) = app.transform_preview.as_mut() {
            swap_mode_texels(pv);
        }
    }
    if let Some(pv) = app.transform_preview.as_mut() {
        pv.split = None;
    }
}

#[cfg(test)]
#[path = "place_history_names_tests.rs"]
mod place_history_names_tests;

#[cfg(test)]
#[path = "warp_toggle_tests.rs"]
mod warp_toggle_tests;

#[cfg(test)]
#[path = "warp_smart_style_tests.rs"]
mod warp_smart_style_tests;

#[cfg(test)]
#[path = "several_layers_frame_ignores_selection_tests.rs"]
mod several_layers_frame_ignores_selection_tests;

#[cfg(test)]
#[path = "warp_reset_stored_tests.rs"]
mod warp_reset_stored_tests;

#[cfg(test)]
#[test]
fn cancelled_frame_preparation_does_not_suppress_the_next_move_notice() {
    use crate::dialogs::alerts::{AlertOnce, prompt_tagged};
    use photocraft_engine::jobs::{JobEvent, JobId, JobOutcome};

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let state = app.session.active().unwrap();
    let (document, layer) = (state.doc.id, state.active_layer.unwrap());
    let preparing = |job| super::Preparing {
        job,
        out: Arc::new(std::sync::Mutex::new(None)),
        finish: Box::new(|_, _| panic!("a cancelled preparation cannot open a transform")),
        session: 1,
        layer: (document, layer),
        made: None,
        warp: false,
    };

    let job = JobId(1);
    app.transform_preparing = Some(preparing(job));
    app.ui.frame_tool.auto_transform = true;
    let mut event = JobEvent {
        id: JobId(2),
        command: "edit.freeTransform".into(),
        label: String::new(),
        document: Some(document),
        outcome: JobOutcome::Cancelled,
        error: None,
    };
    assert!(!on_prepared(&mut app, &event));
    assert!(app.ui.frame_tool.auto_transform, "another job must not end the Frame drag");

    event.id = job;
    assert!(on_prepared(&mut app, &event));
    assert!(app.transform_preparing.is_none());
    assert!(app.ui.transform.is_none());

    // A later Move drag held this warning while its own transform was preparing.
    app.ui.tool = crate::state::Tool::Move;
    app.transform_preparing = Some(preparing(JobId(3)));
    app.held_notice = Some(HeldNotice { message: SMART_FILTERS_ONE, session: 1, doc: document, layer });
    let ctx = app.ctx().clone();
    show_held_notice(&mut app, &ctx);
    assert!(prompt_tagged::<AlertOnce>(&app).is_some(), "the Move warning opens on release");
}

#[cfg(test)]
#[path = "type_ctrl_corner_tests.rs"]
mod type_ctrl_corner_tests;

#[cfg(test)]
#[path = "warp_hidden_layer_commit_tests.rs"]
mod warp_hidden_layer_commit_tests;
