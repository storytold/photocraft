use super::{Document, EngineError, LayerContent, LayerId, Result, Session, Value};

pub fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub(super) fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

pub(super) fn has_layer(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    d.active_layer.filter(|id| d.doc.layer(*id).is_some()).map(|_| ()).ok_or_else(|| "no active layer".into())
}

pub(crate) fn layer_style_allowed(s: &Session) -> std::result::Result<(), String> {
    layer_style_allowed_with(s, &Value::Null)
}

pub(crate) fn layer_style_allowed_with(s: &Session, params: &Value) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let id = super::layer_param(s, params).map_err(|err| err.to_string())?;
    if st.doc.layer(id).is_none() {
        return Err(EngineError::UnknownLayer { id, known: super::layer_listing(&st.doc) }.to_string());
    }
    check_layer_style_target(&st.doc, id).map_err(|err| err.to_string())
}

pub(crate) fn check_layer_style_target(doc: &Document, id: LayerId) -> Result<()> {
    if doc.is_background(id) {
        return Err(EngineError::Other("the Background layer cannot have a layer style".into()));
    }
    Ok(())
}

pub(super) fn has_pixel_layer(s: &Session) -> std::result::Result<(), String> {
    if let Some(why) = crate::ink_background_refusal(s) {
        return Err(why.into());
    }
    let l = crate::active_layer_of(s)?;
    if matches!(l.content, LayerContent::Raster(_)) {
        Ok(())
    } else {
        Err(format!("active layer is {} {} layer, not a pixel layer", l.content.article(), l.content.kind_name()))
    }
}

/// A pixel layer, or a targeted alpha channel / Quick Mask (adjustments and fills apply to it).
pub fn has_pixel_or_channel(s: &Session) -> std::result::Result<(), String> {
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    has_pixel_layer(s)
}

/// Why Edit › Fill, Fill Path or Stroke Path (`id`) with `p` (its target filled in) can't run while
/// several layers are selected (#29335): each paints the pixels of one layer, so the others would
/// silently stay as they are. A call that names its `"layer"` paints that one whatever else is
/// selected, and a targeted mask, alpha channel or Quick Mask is one surface; those stay available.
pub(crate) fn fill_several_layers_refusal(s: &Session, id: &str, p: &Value) -> Option<&'static str> {
    let why = match id {
        "edit.fill" | "path.fill" => "several layers selected; select one layer to fill it",
        "path.stroke" => "several layers selected; select one layer to stroke the path",
        _ => return None,
    };
    if crate::distort_cmds::names_layer(p) || crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return None;
    }
    (s.active()?.selected_layers().len() > 1).then_some(why)
}

/// Why Edit › Cut or Clear (`id`) with `p` (its target filled in) can't run while nothing is selected
/// (#29608): on the layer's own pixels it would empty the whole layer, so the reference application
/// greys both. A targeted layer or filter mask or a channel was not measured and keeps running
/// without a selection, and so does Clear in Quick Mask. `"wholeLayer": true` lets a call
/// without a selection take the whole layer; a selection still limits it. The shell sends it while a
/// path is selected in the Paths panel or a vector mask is targeted, where both entries stay live.
pub(crate) fn needs_selection_refusal(s: &Session, id: &str, p: &Value) -> Option<&'static str> {
    use crate::channel_cmds::{ChannelTarget, Target, target_of};
    if !matches!(id, "edit.cut" | "edit.clear") || p.get("wholeLayer").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let st = s.active()?;
    let view = &st.channel_view;
    // A target the call names counts before the panel's. Neither command edits a targeted vector mask: they take the
    // layer's pixels. In Multichannel the composite is the first ink plus `all_inks`.
    let composite = p.get("target").is_some()
        || matches!(view.target, ChannelTarget::Composite | ChannelTarget::VectorMask)
        || view.all_inks && st.doc.mode == photocraft_color::ColorMode::Multichannel;
    let pixels = composite && target_of(p) == Target::Pixels && matches!(crate::color_channels::target(s, p), Ok(None));
    (pixels && st.doc.selection.is_none()).then_some("nothing is selected")
}

/// Whether Edit › Cut or Clear (`id`) called with `p` lacks a selection it needs, which `"wholeLayer": true` replaces.
/// The command's own check (a pixel layer, say) is not part of the answer.
pub fn needs_selection(s: &Session, id: &str, p: &Value) -> bool {
    needs_selection_refusal(s, id, &crate::channel_cmds::inject_target(s, id, p.clone())).is_some()
}

/// Surface a paint command writes to: the layer's pixels, its mask with `"target":"mask"`, or a
/// smart object's filter mask with `"target":"filterMask"`.
pub fn paint_surface<'a>(doc: &'a mut Document, id: LayerId, p: &Value) -> Result<&'a mut photocraft_raster::Surface> {
    if is_mask_target(p) {
        check_all_unlocked(doc, id)?;
    } else {
        check_pixels_unlocked(doc, id)?;
    }
    if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::FilterMask {
        return crate::smart_cmds::filter_mask_surface(doc, id);
    }
    if !is_mask_target(p) {
        return editable_pixels(doc, id);
    }
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    l.mask.as_mut().map(|m| &mut m.surface).ok_or_else(|| EngineError::Other("layer has no mask".into()))
}

/// Matting ignores locks on the target itself. Ancestor locks and generated variations
/// still protect their pixels, just as they do for painting.
pub(crate) fn matting_surface(doc: &mut Document, id: LayerId) -> Result<&mut photocraft_raster::Surface> {
    let path = doc.path_of(id).ok_or(EngineError::NoLayer(id))?;
    if let Some((_, parent)) = path.split_last() {
        let inherited = doc.locks_at(parent);
        if inherited.all || inherited.pixels {
            check_pixels_unlocked(doc, id)?;
        }
    }
    editable_pixels(doc, id)
}

fn editable_pixels(doc: &mut Document, id: LayerId) -> Result<&mut photocraft_raster::Surface> {
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    if l.generative.is_some() {
        // Its pixels are one of its variations: painted, they would no longer be (#17243).
        Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()))
    } else {
        l.surface_mut().ok_or_else(|| EngineError::Other("not a pixel layer".into()))
    }
}

/// The refusal of an edit to a layer that has no lock of its own but sits in a group or artboard
/// with Lock all: the group is locked, so the layer is not named (#20890).
pub const GROUP_LOCKED: &str = "Could not complete your request because its group is locked";

/// The refusal of an edit to the layer `id` that `refuses` (given a set of locks): the layer's own
/// locks name the layer; a Lock all inherited from a group names the group. Other inherited locks
/// keep the layer's message.
fn locked_refusal(doc: &Document, id: LayerId, refuses: impl Fn(photocraft_doc::Locks) -> bool) -> Result<()> {
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let locks = doc.effective_locks(id);
    if !refuses(locks) {
        return Ok(());
    }
    if !refuses(l.locks) && locks.all {
        return Err(EngineError::Other(GROUP_LOCKED.into()));
    }
    Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)))
}

/// Refuse a layer with Lock All, its own or a group's; Lock Image Pixels alone passes.
pub fn check_all_unlocked(doc: &Document, id: LayerId) -> Result<()> {
    locked_refusal(doc, id, |locks| locks.all)
}

/// Refuse a layer whose pixels are locked (directly or through a group), with Photoshop's message.
pub fn check_pixels_unlocked(doc: &Document, id: LayerId) -> Result<()> {
    locked_refusal(doc, id, |locks| locks.pixels || locks.all)
}

/// The params target a grayscale mask of the layer: its layer mask (`"mask"`) or, on a smart
/// object, its filter mask (`"filterMask"`).
pub fn is_mask_target(p: &Value) -> bool {
    matches!(p.get("target").and_then(Value::as_str), Some("mask" | "filterMask"))
}

pub(super) fn can_undo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.history.can_undo()).map(|_| ()).ok_or_else(|| "nothing to undo".into())
}

pub(super) fn can_redo(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.history.can_redo()).map(|_| ()).ok_or_else(|| "nothing to redo".into())
}

pub(super) fn has_selection(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.doc.selection.is_some()).map(|_| ()).ok_or_else(|| "no selection".into())
}

/// Only the individual effects and Blending Options refuse Background receivers.
pub(crate) fn layer_style_rejects_background(id: &str) -> bool {
    matches!(
        id,
        "layer.layerStyle.blendingOptions"
            | "layer.layerStyle.bevelEmboss"
            | "layer.layerStyle.stroke"
            | "layer.layerStyle.innerShadow"
            | "layer.layerStyle.innerGlow"
            | "layer.layerStyle.satin"
            | "layer.layerStyle.colorOverlay"
            | "layer.layerStyle.gradientOverlay"
            | "layer.layerStyle.patternOverlay"
            | "layer.layerStyle.outerGlow"
            | "layer.layerStyle.dropShadow"
    )
}

/// This refusal must precede committing a pending floating selection. Other preconditions
/// keep their normal position after the floating selection has dropped.
pub(crate) fn layer_style_background_refusal(s: &Session, id: &str, params: &Value) -> Option<String> {
    if !layer_style_rejects_background(id) {
        return None;
    }
    let st = s.active()?;
    let target = super::layer_param(s, params).ok()?;
    check_layer_style_target(&st.doc, target).err().map(|err| err.to_string())
}
