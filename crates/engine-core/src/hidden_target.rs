//! Photoshop refuses to paint on or move a hidden layer (#571): the painting and retouching
//! tools, the Paint Bucket, the Gradient and the Move tool stop with "the target layer is hidden"
//! instead of changing pixels nobody can see. A layer inside a hidden group is hidden too, except to
//! Dodge and Burn without Alt on a pixel layer's pixels (#33248, #33523), and to the Eraser on a group's mask or a
//! smart object's filter mask (#28515). An alpha channel or Quick Mask target has no layer. An Eraser stroke checks an
//! ordinary alpha channel's own visibility instead, and a Brush or Eraser stroke or a Fill that of a spot channel
//! or an ink (#28468).
//!
//! The filters, Fill, Stroke, Cut and Clear are refused too, and greyed in the menus (#10476, #27088).
//! For them only the layer's own eye counts: the reference application still runs them on a layer that
//! only its group hides. A targeted layer mask does not lift the refusal. Copy is not refused: it copies
//! the hidden layer's pixels, and Paste makes a visible layer of them.

use photocraft_doc::{Document, LayerContent, LayerId};
use serde_json::Value;

use crate::Session;
use crate::channel_cmds::{ChannelTarget, Target, target_of};
use crate::doc_state::DocState;

/// Photoshop's alert text.
pub const HIDDEN: &str = "Could not complete your request because the target layer is hidden.";

/// The Art History Brush's own alert text (#12638).
pub const ART_HISTORY_HIDDEN: &str = "Could not use the art history brush because the target layer is hidden.";
/// The History Brush's own alert text (#12850).
pub const HISTORY_BRUSH_HIDDEN: &str = "Could not use the history brush because the target layer is hidden.";
/// The Art History Brush's 16-bit alert. In the cases [`art_history_bits16_first`] names it replaces the
/// hidden, Lock All and group alerts (#18505).
pub const ART_HISTORY_BITS16: &str =
    "Could not use the art history brush because it does not work with 16 bit per channel images (convert image to 8 bit per channel to edit).";

/// The Patch tool's own alert text (#12120).
pub const PATCH_HIDDEN: &str = "Could not use the patch tool because the target layer is hidden.";

/// The Background Eraser's layer alert (#18095).
pub const BACKGROUND_ERASER_HIDDEN: &str = "Could not use the background eraser because the target layer is hidden.";

/// The Brush and Fill cannot edit a spot channel or an ink with its eye turned off (#28468).
pub const BRUSH_CHANNEL_HIDDEN: &str = "Could not use the brush tool because the target channel is hidden.";
pub const FILL_CHANNEL_HIDDEN: &str = "Could not fill because the target channel is hidden.";

/// The Eraser cannot edit an alpha channel (#17707), a spot channel or an ink (#28468) with its eye turned off.
pub const ERASER_ALPHA_HIDDEN: &str = "Could not use the eraser because the target channel is hidden.";

/// The gradient's alerts for a pixel layer's mask it can't draw into (#18637): the layer is hidden, or it has Lock All
/// (its own or a group's). Measured with the Gradient tool in Gradient mode.
pub const GRADIENT_MASK_HIDDEN: &str = "Could not use the gradient tool because the target layer mask is hidden.";
pub const GRADIENT_MASK_LOCKED: &str = "Could not use the gradient tool because the layer is locked.";

/// The Color Replacement tool's alerts for a target it can't recolour (#17782): a pixel layer's
/// mask, an adjustment layer (its mask or its content), a group's mask, an alpha channel or the
/// Quick Mask.
pub const COLOR_REPLACEMENT_MASK: &str = "Could not use the Color Replacement tool because it only works in full color modes.";
pub const COLOR_REPLACEMENT_ADJUSTMENT: &str = "Could not use the Color Replacement tool because the target is an adjustment layer.";
pub const COLOR_REPLACEMENT_GROUP: &str = "Could not use the Color Replacement tool because the target is a group.";
pub const COLOR_REPLACEMENT_ALPHA: &str = "Could not use the Color Replacement tool because it does not work with alpha channels.";
/// Its alert for some but not all colour channels targeted (#17783); one channel alone gets
/// [`COLOR_REPLACEMENT_MASK`].
pub const COLOR_REPLACEMENT_COMPOSITE: &str = "Could not use the Color Replacement tool because the target channels do not cover the composite.";

/// Commands that paint on, or move, the target layer.
const GATED: &[&str] = &[
    "paint.stroke",
    "paint.pencil",
    "paint.mixerBrush",
    "paint.colorReplacement",
    "paint.bucket",
    "paint.outlineFill",
    "paint.gradient",
    "paint.magicEraser",
    "paint.backgroundEraser",
    "paint.cloneStamp",
    "paint.healingBrush",
    "paint.spotHealing",
    "paint.redEye",
    "paint.patch",
    "paint.dodge",
    "paint.burn",
    "paint.sponge",
    "paint.blur",
    "paint.sharpen",
    "paint.smudge",
    "paint.historyBrush",
    "paint.artHistoryBrush",
    "layer.translate",
    "layer.setPosition",
];

/// The Edit menu's pixel commands: refused on a layer whose own eye is off, with a selection or without one
/// (#10476, #27088).
const GATED_EDITS: &[&str] = &[
    "edit.fill",
    "edit.fillForeground",
    "edit.fillBackground",
    "edit.fillForegroundPreserve",
    "edit.fillBackgroundPreserve",
    "edit.fillHistory",
    "edit.stroke",
    "edit.cut",
    "edit.clear",
];

/// The filters that draw on a new layer by themselves when the target is not a pixel layer (`render_cmds::draw`).
const DRAWS_OVER_NON_PIXELS: &[&str] = &["filter.render.flame", "filter.render.tree", "filter.render.pictureFrame"];

/// The filters whose `newLayer` puts their result on a new layer above the target.
const DRAWS_ON_NEW_LAYER: &[&str] = &["filter.render.flame", "filter.render.tree", "filter.render.pictureFrame", "filter.vanishingPoint"];

/// Does command `id` with `params` change the target layer's pixels through a filter. Convert for
/// Smart Filters only wraps the layer, so it is not one, and the Filter Gallery's catalogue query
/// (`{"list": true}`) reads nothing, as the Bitmap-mode check also lets it through. A filter told to
/// draw on a new layer leaves the target alone, like Outline Fill's `newLayer`.
fn is_filter(id: &str, params: &Value) -> bool {
    id.starts_with("filter.")
        && id != "filter.convertForSmartFilters"
        && !(id == "filter.filterGallery" && params.get("list").and_then(Value::as_bool) == Some(true))
        && !(DRAWS_ON_NEW_LAYER.contains(&id) && params.get("newLayer").and_then(Value::as_bool) == Some(true))
}

/// Is command `id` with `params` one of the edits only the layer's own eye refuses.
fn is_edit(id: &str, params: &Value) -> bool {
    GATED_EDITS.contains(&id) || is_filter(id, params)
}

/// The commands that edit the layer whatever is targeted, so a channel target in their params
/// says nothing about what they touch (#10476 review): the render filters paint through
/// `render_cmds::draw`, and Lens Correction, Adaptive Wide Angle and Vanishing Point take a layer's
/// pixels only. Edit › Stroke strokes the layer while a channel is targeted.
const IGNORES_TARGET: &[&str] = &[
    "filter.render.flame",
    "filter.render.tree",
    "filter.render.pictureFrame",
    "filter.lensCorrection",
    "filter.adaptiveWideAngle",
    "filter.vanishingPoint",
    "edit.stroke",
];

/// Does command `id` act on the channel target in its params? Only then does such a target mean
/// no layer is touched, and only then may it lift the refusal. A routed command outside
/// [`IGNORES_TARGET`] (Liquify and the raw filter among them) follows the target; Cut is routed
/// but always clears the layer, which [`acts_on_channel`] handles.
fn uses_channel_target(id: &str) -> bool {
    crate::channel_cmds::routed(id) && !IGNORES_TARGET.contains(&id)
}

/// Does command `id` act on a channel rather than the layer? Cut copies the channel it is given
/// but always clears the layer's own pixels (`edit_cmds`), so no target lets it through; the rest
/// follow the target in their params, the Channels panel's having been filled in already.
fn acts_on_channel(id: &str, params: &Value) -> bool {
    id != "edit.cut" && uses_channel_target(id) && crate::channel_cmds::is_channel_target(params)
}

/// The layer command `id` acts on, resolved the way the command resolves it. Cut reads a
/// `"layer"` param only when it works on colour channels; its composite path takes the active
/// layer, so a visible layer named there must not clear the refusal (#10476 review).
fn layer_of(s: &Session, id: &str, params: &Value) -> Option<LayerId> {
    if id == "edit.cut" && crate::color_channels::clip_colors(s, params).ok().flatten().is_none() {
        return s.active()?.active_layer;
    }
    crate::commands::layer_param(s, params).ok()
}

/// Whether the Art History Brush answers a layer's pixels with its 16-bit alert (`ART_HISTORY_BITS16`) in place
/// of the layer's own alert (#18505). Only the cases measured in the reference application: an RGB, 16-bit document
/// with more than one layer, and a top-level target that is a pixel layer, hidden with no pixel lock, or shown with
/// Lock All, or an empty shown group. Other modes, Smart Object, type and shape layers, nested layers and other
/// lock combinations keep their own alerts (not measured).
pub fn art_history_bits16_first(doc: &Document, id: LayerId) -> bool {
    use photocraft_color::{ColorMode, SampleType};
    let (Some(layer), Some(path)) = (doc.layer(id), doc.path_of(id)) else { return false };
    if doc.depth != SampleType::U16 || doc.mode != ColorMode::Rgb || doc.layer_count() < 2 || path.len() != 1 {
        return false;
    }
    let locks = doc.effective_locks(id);
    match &layer.content {
        LayerContent::Group(g) => g.children.is_empty() && layer.visible,
        LayerContent::Raster(_) if !layer.visible => !(locks.all || locks.pixels || locks.transparency),
        LayerContent::Raster(_) => locks.all,
        _ => false,
    }
}

/// Is the layer shown: it and every group around it visible.
pub(crate) fn shown(doc: &Document, id: LayerId) -> bool {
    doc.path_of(id).is_some_and(|path| (1..=path.len()).all(|n| path.get(..n).and_then(|p| doc.layer_at(p)).is_some_and(|l| l.visible)))
}

/// Whether the Eraser may paint `target` of `layer` whatever the groups around it: a group's mask or a smart object's
/// filter mask, with the layer's own eye on (#28515). Pixels and the masks of other layers were not measured there and
/// stay refused.
fn eraser_ignores_hidden_parents(layer: &photocraft_doc::Layer, target: Target) -> bool {
    layer.visible && matches!((&layer.content, target), (LayerContent::Group(_), Target::Mask) | (LayerContent::Smart(_), Target::FilterMask))
}

/// Whether the current target is one alpha channel, spot channel or ink whose own eye is off.
/// The canvas uses this separately from the general hidden-layer probe, which is shared by painting tools.
pub fn hidden_channel_target(s: &Session) -> bool {
    let Some(st) = s.active() else { return false };
    let ChannelTarget::Alpha(index) = st.channel_view.target else { return false };
    hidden_alpha(st, index) || hidden_spot(st, index)
}

fn hidden_alpha(st: &DocState, index: usize) -> bool {
    st.doc.channels.get(index).is_some_and(|channel| channel.spot.is_none() && !st.channel_view.alpha_shown(index))
}

/// Whether `index` is a spot channel or an ink whose own eye is off. With every ink of a Multichannel
/// document targeted, its first ink stands for all of them, and they are written whatever their eyes say.
fn hidden_spot(st: &DocState, index: usize) -> bool {
    let every_ink = st.channel_view.all_inks && st.doc.mode == photocraft_doc::ColorMode::Multichannel && st.channel_view.target == ChannelTarget::Alpha(index);
    !every_ink && st.doc.channels.get(index).is_some_and(|channel| channel.spot.is_some() && !st.channel_view.alpha_shown(index))
}

/// Whether `params` make a `paint.stroke` or `paint.pencil` an Eraser stroke, not a Brush in Clear mode.
fn erases(params: &Value) -> bool {
    params.get("erase").and_then(Value::as_bool) == Some(true)
        && !params.get("mode").and_then(Value::as_str).is_some_and(|mode| mode.eq_ignore_ascii_case("clear"))
}

/// Why a Brush or Eraser stroke or a Fill must not write the hidden spot channel or ink it targets (#28468), or an
/// Eraser stroke the hidden ordinary alpha channel (#17707). The other tools were not measured there and keep painting.
fn hidden_channel_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    let fill = id == "edit.fill" || crate::channel_cmds::FILL_KEY_IDS.contains(&id);
    // One command over every ink is not a stroke on a single hidden one.
    if s.on_each_ink || !(fill || matches!(id, "paint.stroke" | "paint.pencil")) {
        return None;
    }
    let params = crate::channel_cmds::inject_target(s, id, params.clone());
    let Target::Alpha(index) = target_of(&params) else { return None };
    let st = s.active()?;
    if !hidden_spot(st, index) {
        return (!fill && erases(&params) && hidden_alpha(st, index)).then_some(ERASER_ALPHA_HIDDEN);
    }
    match id {
        _ if fill => Some(FILL_CHANNEL_HIDDEN),
        _ if erases(&params) => Some(ERASER_ALPHA_HIDDEN),
        "paint.stroke" => Some(BRUSH_CHANNEL_HIDDEN),
        _ => None,
    }
}

/// Why command `id` with `params` must not run: a hidden layer, a hidden channel a Brush or Eraser
/// stroke or a Fill targets, or a Color Replacement target it can't recolour ([`color_replacement_target`]).
pub fn refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    if id == "path.stroke" {
        return path_stroke_hidden(s, params);
    }
    if let Some(why) = hidden_channel_refusal(s, id, params) {
        return Some(why);
    }
    let edit = is_edit(id, params);
    if !edit && !GATED.contains(&id) {
        return None;
    }
    let st = s.active()?;
    // An Outline Fill on a new layer paints that layer, above the target, not the hidden target itself.
    if id == "paint.outlineFill" && params.get("newLayer").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let params = crate::channel_cmds::inject_target(s, id, params.clone());
    // The Color Replacement tool's target refusals come first: a hidden layer's mask gets them (#17782),
    // and so do an alpha channel and the Quick Mask, which other commands may paint.
    // Admission returns them, so a refused stroke leaves a floating selection floating, with no History step.
    if id == "paint.colorReplacement"
        && let Some(why) = color_replacement_target(s, &params)
    {
        return Some(why);
    }
    if id == "paint.gradient"
        && let Some(why) = gradient_mask_refusal(s, &params)
    {
        return Some(why);
    }
    let target = target_of(&params);
    let eraser = matches!(id, "paint.stroke" | "paint.pencil") && erases(&params);
    // The painting tools and Move follow a channel target as before; the commands #10476 gates
    // (filters, Fill, Stroke, Cut, Clear) only when they act on the target in their params (#10476 review).
    // An alpha channel's or a spot channel's own eye is `hidden_channel_refusal`'s.
    let on_channel = if edit { acts_on_channel(id, &params) } else { crate::channel_cmds::is_channel_target(&params) };
    if on_channel {
        return None;
    }
    if id == "layer.translate" && matches!(crate::commands::explicit_layer(s, &params), Ok(None)) && st.selected_layers().len() > 1 {
        return None;
    }
    let layer = st.doc.layer(layer_of(s, id, &params)?)?;
    let visible = if edit { layer.visible } else { shown(&st.doc, layer.id) || (eraser && eraser_ignores_hidden_parents(layer, target)) };
    if visible || (DRAWS_OVER_NON_PIXELS.contains(&id) && !matches!(layer.content, LayerContent::Raster(_))) {
        return None;
    }
    // `altSwap`: a stroke of the other tool with ⌥ held, which was not measured.
    let tones = matches!(id, "paint.dodge" | "paint.burn") && params.get("altSwap").and_then(Value::as_bool) != Some(true);
    if tones && tones_in_hidden_group(layer, target) {
        return None;
    }
    // The Art History Brush's text was measured on a layer's pixels and its layer mask (#18337);
    // alpha channels and the Quick Mask keep the shared text (not measured).
    Some(match id {
        "paint.artHistoryBrush" if target == Target::Pixels || (target == Target::Mask && art_history_mask_measured(layer)) => {
            if target == Target::Pixels && art_history_bits16_first(&st.doc, layer.id) { ART_HISTORY_BITS16 } else { ART_HISTORY_HIDDEN }
        }
        // Indexed and Bitmap documents and Erase to History were not measured (#12850): they keep the
        // generic hidden refusal.
        "paint.historyBrush"
            if (target == Target::Pixels || (target == Target::Mask && history_brush_mask_measured(layer)))
                && !matches!(st.doc.mode, photocraft_doc::ColorMode::Indexed | photocraft_doc::ColorMode::Bitmap)
                && params.get("eraseToHistory").and_then(Value::as_bool) != Some(true) =>
        {
            HISTORY_BRUSH_HIDDEN
        }
        "paint.backgroundEraser" if background_eraser_hidden_is_measured(&st.doc, layer, target) => BACKGROUND_ERASER_HIDDEN,
        // Measured on a layer's pixels.
        "paint.patch" if target == Target::Pixels => PATCH_HIDDEN,
        _ => HIDDEN,
    })
}

/// Whether Dodge and Burn work on `target` of `layer` although a group around it is hidden: a pixel layer's pixels, with the
/// layer's own eye on (#33248, #33523). Masks and other layer kinds were not measured and stay refused.
fn tones_in_hidden_group(layer: &photocraft_doc::Layer, target: Target) -> bool {
    let pixel_layer = matches!(layer.content, LayerContent::Raster(_)) && layer.frame.is_none() && layer.video.is_none() && layer.generative.is_none();
    layer.visible && target == Target::Pixels && pixel_layer
}

/// Why Stroke Path with `params` must not run: the pixels of a layer whose own eye is off (#29335), with
/// every tool. Only that was measured. A layer hidden by its group, and a targeted mask, alpha channel
/// or Quick Mask, are not refused here: the tools that run their own command follow [`refusal`] for it
/// (Dodge and Burn work on a layer in a hidden group), and the Brush, Pencil and Eraser paint.
fn path_stroke_hidden(s: &Session, params: &Value) -> Option<&'static str> {
    let params = crate::channel_cmds::inject_target(s, "path.stroke", params.clone());
    if target_of(&params) != Target::Pixels {
        return None;
    }
    let layer = s.active()?.doc.layer(crate::commands::layer_param(s, &params).ok()?)?;
    (!layer.visible).then_some(HIDDEN)
}

/// Whether the Art History Brush's measured mask texts (#18337) apply to `layer`'s raster mask: an enabled mask on a
/// layer that is not a group. A group's mask and a disabled mask keep the shared texts (not measured).
pub fn art_history_mask_measured(layer: &photocraft_doc::Layer) -> bool {
    !layer.is_group() && layer.mask.as_ref().is_some_and(|mask| mask.enabled)
}

/// Whether the History Brush's hidden and locked texts (#28462) apply to `layer`'s raster mask: an enabled mask on a
/// pixel layer. Disabled masks and the masks of other layer kinds keep the shared texts (not measured).
pub fn history_brush_mask_measured(layer: &photocraft_doc::Layer) -> bool {
    matches!(layer.content, photocraft_doc::LayerContent::Raster(_)) && layer.mask.as_ref().is_some_and(|mask| mask.enabled)
}

/// A filter mask and the unmeasured colour modes keep the ordinary hidden-layer error.
fn background_eraser_hidden_is_measured(doc: &Document, layer: &photocraft_doc::Layer, target: Target) -> bool {
    use photocraft_doc::{ColorMode, LayerContent};
    if doc.depth == photocraft_color::SampleType::F32 {
        return false;
    }
    match (&layer.content, target) {
        (LayerContent::Raster(_), Target::Pixels) => true,
        (LayerContent::Raster(_), Target::Mask) => matches!(doc.mode, ColorMode::Rgb | ColorMode::Lab | ColorMode::Grayscale),
        (LayerContent::Adjustment(_) | LayerContent::Group(_), Target::Pixels | Target::Mask) => doc.mode == ColorMode::Rgb,
        _ => false,
    }
}

/// Why `paint.gradient` with `params` (its `target` filled in) can't draw into a pixel layer's mask (#18637): the layer is
/// hidden, else it has Lock All. A hidden or locked adjustment, fill or group layer's mask was not measured and keeps the
/// generic refusals. These texts are Gradient mode's: a Classic call (`"classic": true`) or one without the flag keeps the
/// generic refusals too (#18902).
fn gradient_mask_refusal(s: &Session, params: &Value) -> Option<&'static str> {
    if params.get("classic").and_then(Value::as_bool) != Some(false) || crate::channel_cmds::target_of(params) != crate::channel_cmds::Target::Mask {
        return None;
    }
    let st = s.active()?;
    let id = crate::commands::layer_param(s, params).ok()?;
    let layer = st.doc.layer(id).filter(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)) && l.mask.is_some())?;
    if !shown(&st.doc, layer.id) {
        Some(GRADIENT_MASK_HIDDEN)
    } else if st.doc.effective_locks(layer.id).all {
        Some(GRADIENT_MASK_LOCKED)
    } else {
        None
    }
}

/// Why `paint.colorReplacement` with `params` (its `target` filled in) can't recolour its target
/// (#17782): the tool works on a pixel layer's full colour composite only, not on some of its
/// colour channels (#17783). The target decides
/// before the colour mode, depth, hidden and locked checks. Measured in RGB documents only: other
/// modes, a smart object's filter mask and the masks of type, shape, fill and smart object layers
/// keep the command's generic refusal.
pub fn color_replacement_target(s: &Session, params: &Value) -> Option<&'static str> {
    let st = s.active()?;
    if st.doc.mode != photocraft_doc::ColorMode::Rgb {
        return None;
    }
    let target = target_of(params);
    if matches!(target, Target::Alpha(_) | Target::QuickMask) {
        return Some(COLOR_REPLACEMENT_ALPHA);
    }
    let layer = st.doc.layer(crate::commands::layer_param(s, params).ok()?)?;
    match (&layer.content, target) {
        // An adjustment layer's content is sent as its mask (the canvas's `paint_target`).
        (photocraft_doc::LayerContent::Adjustment(_), Target::Mask | Target::Pixels) => Some(COLOR_REPLACEMENT_ADJUSTMENT),
        (photocraft_doc::LayerContent::Group(_), Target::Mask) => Some(COLOR_REPLACEMENT_GROUP),
        (photocraft_doc::LayerContent::Raster(_), Target::Mask) => Some(COLOR_REPLACEMENT_MASK),
        // Some colour channels of a pixel layer, not all (#17783): one alone is "full color modes",
        // two the composite they don't cover. All of them are the composite and paint.
        (photocraft_doc::LayerContent::Raster(_), Target::Pixels) => {
            let colors = crate::color_channels::target(s, params).ok()??;
            (colors.len() < crate::channel_cmds::color_count(&st.doc)).then_some(if colors.len() == 1 {
                COLOR_REPLACEMENT_MASK
            } else {
                COLOR_REPLACEMENT_COMPOSITE
            })
        }
        _ => None,
    }
}

/// [`refusal`] for menu enablement: the filters, Fill, Stroke, Cut and Clear are greyed on a hidden
/// layer, while the painting tools' commands stay enabled and are refused when they run. A malformed
/// colour target is left to its own error.
pub fn menu_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    if is_edit(id, params) && crate::color_channels::target(s, params).is_ok() { refusal(s, id, params) } else { None }
}

#[cfg(test)]
#[path = "brush_hidden_channel_tests.rs"]
mod brush_hidden_channel_tests;

#[cfg(test)]
#[path = "eraser_hidden_channel_tests.rs"]
mod eraser_hidden_channel_tests;

#[cfg(test)]
#[path = "cmd/layer_multi_cmds/move_hidden_in_selection_tests.rs"]
mod move_hidden_in_selection_tests;
