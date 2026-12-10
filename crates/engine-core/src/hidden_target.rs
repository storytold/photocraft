//! Photoshop refuses to paint on or move a hidden layer (#571): the painting and retouching
//! tools, the Paint Bucket, the Gradient and the Move tool stop with "the target layer is hidden"
//! instead of changing pixels nobody can see. Filters are refused too (Photoshop greys the Filter
//! menu out), and so is Fill, with a selection or without one, and Cut and Clear while there is a
//! selection (#10476). Copy is not: Photoshop copies a hidden layer's pixels, and Paste makes a
//! visible layer of them. A layer inside a hidden group is hidden too. An alpha channel or Quick Mask target has no layer, so it is never refused.

use photocraft_doc::{Document, LayerId};
use serde_json::Value;

use crate::Session;

/// Photoshop's alert text.
pub const HIDDEN: &str = "Could not complete your request because the target layer is hidden.";

/// The Art History Brush's own alert text (#12638).
pub const ART_HISTORY_HIDDEN: &str = "Could not use the art history brush because the target layer is hidden.";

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

/// Commands that paint on, fill or move the target layer.
const GATED: &[&str] = &[
    "paint.stroke",
    "paint.pencil",
    "paint.mixerBrush",
    "paint.colorReplacement",
    "paint.bucket",
    "paint.gradient",
    "paint.magicEraser",
    "paint.backgroundEraser",
    "paint.cloneStamp",
    "paint.healingBrush",
    "paint.spotHealing",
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
    "edit.fill",
    "edit.fillForeground",
    "edit.fillBackground",
    "edit.fillForegroundPreserve",
    "edit.fillBackgroundPreserve",
    "edit.fillHistory",
];

/// Commands refused on a hidden layer only while there is a selection (#10476).
const GATED_WITH_SELECTION: &[&str] = &["edit.cut", "edit.clear"];

/// Does command `id` with `params` change the target layer's pixels through a filter. Convert for
/// Smart Filters only wraps the layer, so it is not one, and the Filter Gallery's catalogue query
/// (`{"list": true}`) reads nothing, as the Bitmap-mode check also lets it through.
fn is_filter(id: &str, params: &Value) -> bool {
    id.starts_with("filter.")
        && id != "filter.convertForSmartFilters"
        && !(id == "filter.filterGallery" && params.get("list").and_then(Value::as_bool) == Some(true))
}

/// Is command `id` with `params` refused on a hidden layer, given whether the document has a selection.
fn gated(id: &str, params: &Value, has_selection: bool) -> bool {
    GATED.contains(&id) || is_filter(id, params) || (has_selection && GATED_WITH_SELECTION.contains(&id))
}

/// The filters that edit the layer whatever is targeted, so a channel target in their params
/// says nothing about what they touch (#10476 review): the render filters paint through
/// `render_cmds::draw`, and Liquify, the lens filters, Camera Raw and Vanishing Point take their
/// layer from `"layer"` or the active one (`lens_cmds::run_filter`, `vp_cmds`). They are the same
/// commands `channel_cmds::follows_filter_mask` excludes, for the same reason; keep the two lists
/// in step.
const IGNORES_TARGET: &[&str] = &[
    "filter.render.flame",
    "filter.render.tree",
    "filter.render.pictureFrame",
    "filter.liquify",
    "filter.lensCorrection",
    "filter.adaptiveWideAngle",
    "filter.cameraRaw",
    "filter.vanishingPoint",
];

/// Does command `id` act on the channel target in its params? Only then does such a target mean
/// no layer is touched, and only then may it lift the refusal. A command that ignores the target
/// (a render filter, Liquify, or anything outside the routed set, like Cut) edits the layer
/// whatever the params say.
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

/// Is the layer shown: it and every group around it visible.
fn shown(doc: &Document, id: LayerId) -> bool {
    doc.path_of(id).is_some_and(|path| (1..=path.len()).all(|n| path.get(..n).and_then(|p| doc.layer_at(p)).is_some_and(|l| l.visible)))
}

/// Why command `id` with `params` must not run: its target layer is hidden, or a Color Replacement
/// target it can't recolour ([`color_replacement_target`]). `None` for other commands, channel
/// targets, and visible layers.
pub fn refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    let st = s.active()?;
    if !gated(id, params, st.doc.selection.is_some()) {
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
    if acts_on_channel(id, &params) {
        return None;
    }
    if id == "layer.translate" && matches!(crate::commands::explicit_layer(s, &params), Ok(None)) && st.selected_layers().len() > 1 {
        return None;
    }
    let layer = layer_of(s, id, &params)?;
    // The Art History Brush's text was measured on a layer's pixels only.
    let pixels = crate::channel_cmds::target_of(&params) == crate::channel_cmds::Target::Pixels;
    let why = if id == "paint.artHistoryBrush" && pixels { ART_HISTORY_HIDDEN } else { HIDDEN };
    (st.doc.layer(layer).is_some() && !shown(&st.doc, layer)).then_some(why)
}

/// Why `paint.colorReplacement` with `params` (its `target` filled in) can't recolour its target
/// (#17782): the tool works on a pixel layer's full colour composite only, not on some of its
/// colour channels (#17783). The target decides
/// before the colour mode, depth, hidden and locked checks. Measured in RGB documents only: other
/// modes, a smart object's filter mask and the masks of type, shape, fill and smart object layers
/// keep the command's generic refusal.
pub fn color_replacement_target(s: &Session, params: &Value) -> Option<&'static str> {
    use crate::channel_cmds::{Target, target_of};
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

/// [`refusal`] for menu enablement: Photoshop greys a filter out on a hidden layer, while the
/// other gated commands stay enabled and are refused when they run.
pub fn menu_refusal(s: &Session, id: &str, params: &Value) -> Option<&'static str> {
    if is_filter(id, params) { refusal(s, id, params) } else { None }
}

#[cfg(test)]
#[path = "cmd/layer_multi_cmds/move_hidden_in_selection_tests.rs"]
mod move_hidden_in_selection_tests;
