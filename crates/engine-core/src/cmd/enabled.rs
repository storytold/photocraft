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

/// Why Edit › Fill or Stroke Path (`id`) with `p` (its target filled in) can't run while several
/// layers are selected (#29335): each paints the pixels of one layer, so the others would silently
/// stay as they are. A call that names its `"layer"` paints that one whatever else is selected, and
/// a targeted mask, alpha channel or Quick Mask is one surface; those stay available.
pub(crate) fn fill_several_layers_refusal(s: &Session, id: &str, p: &Value) -> Option<&'static str> {
    let why = match id {
        "edit.fill" => "several layers selected; select one layer to fill it",
        "path.stroke" => "several layers selected; select one layer to stroke the path",
        _ => return None,
    };
    edits_one_of_several_layers(s, p).then_some(why)
}

/// Why the filter or filter plug-in `id` with `p` (its target filled in) can't run while several
/// layers are selected (#30202): it would change the active layer only. The same calls stay
/// available as for Fill ([`fill_several_layers_refusal`]). So do Convert for Smart Filters, which
/// takes every selected layer, and with `"newLayer": true` the filters that then write to a layer
/// of their own. A mask, alpha channel or Quick Mask target lifts the refusal for the filters that
/// edit it, but not for Flame, Picture Frame, Tree and Vanishing Point, which ignore the target
/// and draw on the active layer.
///
/// Last Filter is judged on the filter it repeats, with the target that filter then runs with
/// (`repeat_last_filter`, `inject_target`), so the menu and the call agree. A document mode or
/// depth that rules the filter out gives its own reason first; the checks of the layer come after.
pub(crate) fn filter_several_layers_refusal(s: &Session, id: &str, p: &Value) -> Option<String> {
    if let Some((filter, params)) = crate::filters::repeat_last_filter(s, id, p) {
        let params = crate::channel_cmds::inject_target(s, &filter, params);
        return filter_several_layers_refusal(s, &filter, &params);
    }
    let filter = (id.starts_with("filter.") && id != "filter.convertForSmartFilters") || id == crate::plugin_cmds::RUN;
    let takes_new_layer = matches!(id, "filter.render.flame" | "filter.render.pictureFrame" | "filter.render.tree" | "filter.vanishingPoint");
    let new_layer = takes_new_layer && p.get("newLayer").and_then(Value::as_bool) == Some(true);
    // Flame, Picture Frame, Tree and Vanishing Point draw on the layer's pixels whatever target the
    // call carries, so a mask, channel or Quick Mask target lifts nothing for them.
    let writes_layer = if takes_new_layer { writes_active_of_several_layers(s, p) } else { edits_one_of_several_layers(s, p) };
    if !filter || new_layer || !writes_layer {
        return None;
    }
    let mode = match id {
        crate::lens_cmds::RAW => crate::lens_cmds::raw_mode(s),
        crate::lens_cmds::WIDE => crate::lens_cmds::wide_angle_depth(s),
        crate::color_to_alpha_cmds::ID => crate::color_to_alpha_cmds::mode(s),
        _ => Ok(()),
    };
    Some(mode.err().unwrap_or_else(|| "several layers selected; select one layer to filter it".into()))
}

/// Several layers are selected and a call with `p` (its target filled in) edits the pixels of the
/// active one: it names no `"layer"` and targets no mask, alpha channel or Quick Mask.
fn edits_one_of_several_layers(s: &Session, p: &Value) -> bool {
    crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels && writes_active_of_several_layers(s, p)
}

/// Several layers are selected and a call with `p` writes to the active one, whatever target it
/// carries: it names no `"layer"`.
fn writes_active_of_several_layers(s: &Session, p: &Value) -> bool {
    !crate::distort_cmds::names_layer(p) && s.active().is_some_and(|d| d.selected_layers().len() > 1)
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
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    if is_mask_target(p) {
        l.mask.as_mut().map(|m| &mut m.surface).ok_or_else(|| EngineError::Other("layer has no mask".into()))
    } else if l.generative.is_some() {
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
