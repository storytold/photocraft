//! Channels: alpha and spot channels, Select › Save / Load Selection, Quick Mask, channel
//! targeting and visibility (the Channels panel), Image › Apply Image / Calculations, and the
//! Channels panel menu (Split / Merge Channels, Merge Spot Channel).
//!
//! Alpha channels live in [`Document::channels`] (white = selected). Quick Mask is a temporary
//! channel in [`Document::quick_mask`], so entering and leaving it are history steps like in
//! Photoshop. Which channel is targeted and which are visible is view state on
//! [`DocState::channel_view`] (not history), like the active layer.
//!
//! Pixel commands (`paint.*`, `filter.*`, `image.adjustments.*`, `edit.fill`) take
//! `"target": {"channel": i}` or `"target": "quickMask"`; [`Session::execute`] fills that in from the
//! targeted channel when the caller didn't pass a target. Targeting a single colour channel keeps
//! those commands from touching the other colour channels of the layer ([`restrict_to_color`]).

use photocraft_algo::selection::{self as sel, SelectionMode};
use photocraft_color::{BlendMode, Color, ColorMode, PixelFormat, blend::blend_channel};
use photocraft_doc::{AlphaChannel, ColorIndicates, Document, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba, to_rgba};
use serde::Serialize;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{DocState, EngineError, Result, Session};

#[cfg(test)]
mod duplicate_active_tests;
#[cfg(test)]
#[path = "legacy_channel_modes_tests.rs"]
mod legacy_channel_modes_tests;
#[cfg(test)]
mod quick_mask_invert_history_tests;
#[cfg(test)]
mod quick_mask_multichannel_target_tests;
#[cfg(test)]
mod rename_history_name_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod alpha_target_quick_mask_eye_tests;
#[cfg(test)]
mod bitmap_name_tests;
#[cfg(test)]
mod calculations_new_document_tests;
#[cfg(test)]
mod duplicate_new_unsaved_tests;
#[cfg(test)]
mod new_spot_selection_tests;

#[cfg(test)]
mod reorder_history_tests;

#[cfg(test)]
mod toggle_colors_tests;

#[cfg(test)]
mod spot_options_history_tests;

#[cfg(test)]
mod spot_mode_gates_tests;

// ---------------------------------------------------------------------------------------------
// Enabled predicates

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}
fn can_new_channel(s: &Session) -> std::result::Result<(), String> {
    let active = s.active().ok_or("no document open")?;
    if active.doc.mode == ColorMode::Bitmap { Err("not available in Bitmap mode".into()) } else { limit::active_has_room(s) }
}
/// New Spot Channel, unlike New Channel, is not available in 32-bit documents either (#32128).
fn can_new_spot(s: &Session) -> std::result::Result<(), String> {
    can_new_channel(s)?;
    if s.active().is_some_and(|d| d.doc.depth == photocraft_color::SampleType::F32) { Err("not available in 32-bit documents".into()) } else { Ok(()) }
}
/// The key was not measured in Multichannel, whose inks are its image: there is no composite under them to show.
fn can_toggle_colors(s: &Session) -> std::result::Result<(), String> {
    let active = s.active().ok_or("no document open")?;
    if active.doc.mode == ColorMode::Multichannel { Err("not available in Multichannel mode".into()) } else { Ok(()) }
}
fn has_channels(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.active().is_some_and(|d| !d.doc.channels.is_empty()) { Ok(()) } else { Err("the document has no alpha channels".into()) }
}
/// The channels of a Multichannel document are its image, so it keeps one; the Quick Mask does not count (#28412).
const LAST_CHANNEL: &str = "a Multichannel document keeps at least one channel";
fn is_last_channel(doc: &Document) -> bool {
    doc.mode == ColorMode::Multichannel && doc.channels.len() == 1
}
fn refuse_last_channel(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| is_last_channel(&d.doc)) { Err(LAST_CHANNEL.into()) } else { Ok(()) }
}
fn has_deletable_channels(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|st| crate::multichannel_cmds::supports_process_channel_deletion(st.doc.mode)) { Ok(()) } else { has_channels(s) }
}
fn can_delete_channel(s: &Session) -> std::result::Result<(), String> {
    has_deletable_channels(s)?;
    refuse_last_channel(s)
}
/// Merge Spot Channel has a spot channel to merge and colours to print its ink in: Grayscale has none (#32128).
fn has_spot_to_merge(s: &Session) -> std::result::Result<(), String> {
    has_spot(s)?;
    if s.active().is_some_and(|d| d.doc.mode == ColorMode::Grayscale) { Err("not available in Grayscale mode".into()) } else { Ok(()) }
}
fn can_merge_spot(s: &Session) -> std::result::Result<(), String> {
    has_spot_to_merge(s)?;
    refuse_last_channel(s)
}
/// The process channel that a call of Delete Channel names with `{"color": index}`, or the refusal of an index that the
/// document has no such channel for. `None` when the call names none: it is about an alpha channel then.
pub(crate) fn process_channel_to_delete(doc: &Document, params: &Value) -> Option<Result<usize>> {
    let color = params.get("channel")?.as_object().filter(|selector| selector.len() == 1)?.get("color")?;
    let deletable = |index: &usize| crate::multichannel_cmds::supports_process_channel_deletion(doc.mode) && *index < doc.mode.color_channels();
    let index = color.as_u64().and_then(|index| usize::try_from(index).ok()).filter(deletable);
    Some(index.ok_or_else(|| refs::bad("channel.delete", "`channel.color` must be an in-range process-channel index for RGB, CMYK or Lab")))
}
/// What a call of Delete Channel or Merge Spot Channel needs before the command's own checks. The last-channel rule
/// is [`refuse_last_channel_call`], which reads the `channel` the call asks for first, so that a bad one gets its own error.
pub(crate) fn removal_call_enabled(s: &Session, id: &str, params: &Value) -> Option<std::result::Result<(), String>> {
    match id {
        // Only a call that names a process channel does without alpha channels.
        "channel.delete" if s.active().is_some_and(|st| process_channel_to_delete(&st.doc, params).is_some()) => Some(has_deletable_channels(s)),
        "channel.delete" => Some(has_channels(s)),
        "channel.mergeSpot" => Some(has_spot_to_merge(s)),
        _ => None,
    }
}
/// A Merge Channels call that names its `documents` is judged by them, in the command (#32099): the
/// active document need not be one of them, as before. Without them (absent, or not a list, as the command reads them) the
/// precondition is [`can_merge`].
pub(crate) fn merge_call_enabled(s: &Session, id: &str, params: &Value) -> Option<std::result::Result<(), String>> {
    (id == "channel.merge" && params.get("documents").is_some_and(Value::is_array)).then(|| has_doc(s))
}
/// The last-channel refusal of a call of Delete Channel or Merge Spot Channel with params, and the refusal of a process
/// channel that the document does not have. Judged in `Session::admit` so that it comes before a floating selection
/// drops (a refusal inside the command would come after the drop). The call's `channel` is read as the command reads
/// it: one that names no channel of the document keeps its own error.
pub(crate) fn refuse_last_channel_call(s: &Session, id: &str, params: &Value) -> Result<()> {
    if !matches!(id, "channel.delete" | "channel.mergeSpot") {
        return Ok(());
    }
    let Some(st) = s.active() else { return Ok(()) };
    if id == "channel.delete"
        && let Some(process) = process_channel_to_delete(&st.doc, params)
    {
        return process.map(drop);
    }
    if !is_last_channel(&st.doc) {
        return Ok(());
    }
    if params.get("channel").is_some() {
        refs::alpha_index(&st.doc, params, "channel", id)?;
    } else if id == "channel.delete" && !matches!(st.channel_view.target, ChannelTarget::Alpha(_)) {
        // Delete Channel fails on the missing `channel`, not on the last channel. Refuse it here, as the command does,
        // so that the call stops before a floating selection drops for it.
        return Err(refs::bad(id, "missing `channel`"));
    }
    Err(refs::bad(id, LAST_CHANNEL))
}
fn has_selection(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.active().is_some_and(|d| d.doc.selection.is_some()) { Ok(()) } else { Err("no selection".into()) }
}
fn has_spot(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.active().is_some_and(|d| d.doc.channels.iter().any(|c| c.spot.is_some())) { Ok(()) } else { Err("the document has no spot channels".into()) }
}
fn can_split(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    // A single non-Background layer also yields a Transparency document (spot::split).
    let transparency = matches!(d.doc.layers.as_slice(), [layer] if !d.doc.is_background(layer.id));
    if !is_flat(&d.doc) {
        Err(spot::NOT_FLAT.into())
    } else if color_count(&d.doc) + d.doc.channels.len() + usize::from(transparency) < 2 {
        Err("only one channel to split".into())
    } else {
        Ok(())
    }
}
/// Merge Channels needs a document per colour channel: three at least (RGB and Lab; CMYK four).
/// The active document has to be a source itself (#32099).
fn can_merge(s: &Session) -> std::result::Result<(), String> {
    let active = s.active().ok_or("no document open")?;
    if let Some(why) = merge_misfit(&active.doc, &active.doc) {
        return Err(format!("the active document {why}"));
    }
    if mergeable(s).len() >= 3 {
        Ok(())
    } else {
        Err("Merge Channels needs at least three open flat grayscale documents of the same size and bit depth".into())
    }
}

// ---------------------------------------------------------------------------------------------
// Save / Load Selection

fn operation<'a>(p: &'a Value, key: &str) -> &'a str {
    p.get(key).and_then(Value::as_str).unwrap_or("new")
}

// ---------------------------------------------------------------------------------------------
// State as JSON

/// The Channels panel rows and view state of a document (also part of `inspect`).
pub fn channels_json(st: &DocState) -> Value {
    let doc = &st.doc;
    let mode = display_mode(doc);
    let v = &st.channel_view;
    let colors = color_count(doc);
    let composite_visible = v.visible_colors(colors) == colors;
    // A Duotone document's one channel is named after its inks (#30456).
    let duotone = duotone_channel_name(doc);
    json!({
        "composite": duotone.unwrap_or(composite_name(mode)),
        "colors": color_names(mode).iter().enumerate().map(|(k, n)| {
            let n = duotone.unwrap_or(n);
            let visible = if mode == ColorMode::Indexed { composite_visible } else { v.color_visible(k) };
            json!({ "name": n, "visible": visible })
        }).collect::<Vec<_>>(),
        "alpha": doc.channels.iter().enumerate().map(|(i, c)| json!({
            "index": i,
            "name": c.name,
            "visible": v.alpha_shown(i),
            "spot": c.spot.map(|(col, sol)| json!({ "color": col.to_rgb(), "solidity": sol })),
            "color": c.color.to_rgb(),
            "opacity": c.opacity,
            "indicates": c.indicates,
        })).collect::<Vec<_>>(),
        "quickMask": doc.quick_mask.as_ref().map(|q| json!({ "visible": !v.quick_mask_hidden, "active": v.quick_mask_targeted(doc), "color": q.color.to_rgb(), "opacity": q.opacity, "indicates": q.indicates })),
        "target": v.target,
        "selectedColors": v.color_selection(colors).map(|c| c.indices().collect::<Vec<_>>()),
        "jointAlpha": joint_alpha(st),
        "compositeVisible": composite_visible,
        "layerMaskView": crate::mask_view_cmds::view_json(st),
    })
}

fn list(s: &Session) -> Value {
    s.active().map(channels_json).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------------------------
// Registry

macro_rules! spec {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run, journal: true }
    };
}

mod calc;
mod limit;
mod manage;
mod planes;
mod refs;
mod selection;
mod spot;
mod targeting;
mod tone_target;
mod view;

#[cfg(test)]
mod alpha_names_tests;

#[cfg(test)]
mod channel_limit_tests;
#[cfg(test)]
mod duotone_name_tests;
#[cfg(test)]
mod gray_slot_tests;
#[cfg(test)]
mod mode_change_view_tests;
#[cfg(test)]
mod split_names_tests;
#[cfg(test)]
mod undo_channel_target_tests;

#[cfg(test)]
mod duplicate_names_tests;

use calc::{apply_image, calculations};
pub(crate) use limit::{admit_command, admit_mode, admit_profile_mode, ink_count};
use manage::{delete_channel, duplicate_channel, move_channel, new_channel, new_spot, options, rename_channel, set_visible};
pub(crate) use planes::tone;
pub use planes::{
    GraySurface, IsolatedCurveChannel, channel_format, color_count, curve_channel_for_colors, filter_mask_curve_channel, isolated_curve_channel,
    isolated_curve_channel_for, isolated_curve_channel_with_params, layer_mask_curve_channel, next_alpha_name,
};
pub(crate) use refs::reserved_channel_name;
pub(crate) use refs::source_spec;
pub use refs::{Blending, ChanRef, calculations_proxy_faithful, has_native_source_pixels, parse_ref};
pub use selection::BITMAP_QUICK_MASK_REFUSAL;
pub(crate) use selection::MAX_CHANNEL_NAME;
pub(crate) use selection::admit_quick_mask;
pub(crate) use selection::loads_nothing;
use selection::{load_channel, load_selection, quick_mask, save_selection};
use spot::{is_flat, merge, merge_spot, split};
pub use spot::{merge_misfit, mergeable};
pub use targeting::Target;
pub use targeting::color_restriction;
pub use targeting::edits_channel;
pub use targeting::inject_target;
pub use targeting::is_channel_target;
pub(crate) use targeting::keep_slot_numbering;
pub(crate) use targeting::note_slot_numbering;
pub use targeting::numbers_single_row_from_3;
pub use targeting::remove_fills_pixels;
pub use targeting::restrict_to_color;
pub(crate) use targeting::supply_slot_numbering;
pub use targeting::target_composite;
pub use targeting::target_layer_mask;
pub use targeting::target_of;
pub use targeting::target_surface;
pub use targeting::uses_multichannel_shortcuts;
pub use targeting::whole_layers_pass_mask;
pub use targeting::{
    FILL_KEY_IDS, INK_FILTERS, follows_filter_mask, follows_target, follows_vector_mask_target, gray_target, ink_filter_refusal, read_target_surface,
};
pub use targeting::{
    InkTone, ink_grey, invert_region, is_multichannel_ink, is_spot_target, mask_rgb_gray, mask_rgb_gray_deep, multichannel_grey, paints_ink_grey, tone_rgba8,
    turned_over_within,
};
use targeting::{SLOT_KEY, target_cmd, target_slot};
pub use targeting::{can_extend_target, joint_alpha_of_stroke};
pub(crate) use targeting::{
    channel_surface_for_filter, clear_channel, clear_color_channel, cut_color_channel, filter_mask_layer, filters_every_ink, filters_target_a_channel,
    mask_target_enabled, routed, targeted_channel,
};
pub(crate) use targeting::{ink_adjustment, ink_fan_out};
pub use targeting::{ink_tone_filter, is_ink_filter};
pub use tone_target::{ToneTarget, resolve_tone_target};
pub use view::{
    ChannelTarget, ChannelView, QuickMaskOptions, color_names, composite_name, display_mode, duotone_channel_name, joint_alpha, target_layer_mask_on_redo,
};
pub(crate) use view::{
    RedoView, activate_colors_after_delete, drop_missing_mask_target, fix_view, is_lone_ink, join_views, keep_inactive_row_for_undo, keep_step_view,
    keep_view_for_undo, keep_view_for_undo_and_redo, pass_quick_mask_row, restore_view_after_redo, restore_view_after_undo, target_new_mask_over_alpha,
    view_before_step,
};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "select.saveSelection",
            "Save Selection…",
            ["Select"],
            None,
            r##"{"name":str?,"channel":"new"|index|name="new","document":index?,"operation":"new|replace|add|subtract|intersect"="new","color":"#rrggbb"="#ff0000","opacity":0..100=50,"indicates":"masked|selected"="masked"} (color, opacity and indicates apply to a new channel)"##,
            has_selection,
            save_selection
        ),
        spec!(
            "select.loadSelection",
            "Load Selection…",
            ["Select"],
            None,
            r##"{"channel":index|name|"composite"|"red|green|blue|…"|"transparency"|"mask"|"vectorMask"|"quickMask"|"selection"|"targeted" (the Channels panel's target),"layer":id|name|{"name":str}|{"background":true}?,"document":index?,"invert":bool=false,"operation":"new|add|subtract|intersect"="new"} (an RGB composite loads its luminosity converted into the working gray, edit.colorSettings workingGray; partial coverage combines as channels do: add screens, subtract keeps a·(1−b), intersect multiplies; the transparency of a group that isn't an artboard (by id, name or as the active layer) has no pixels to load, so it changes neither the selection nor the history and returns {"selected":bool,"loaded":false,"reason":str} instead of an error: an Action step that loads it plays on, so a later step that needs the selection runs on the one it had; an artboard's transparency loads the whole canvas; the result has noPixelsAbove50Percent: true when the selection is not empty but has no pixel more than half selected; an empty one answers selected: false without it)"##,
            has_doc,
            load_selection
        ),
        spec!("select.editInQuickMaskMode", "Edit in Quick Mask Mode", ["Select"], Some("Q"), r##"{"on":bool?=toggle}"##, has_doc, quick_mask),
        spec!(
            "image.applyImage",
            "Apply Image…",
            ["Image"],
            None,
            r##"{"source":{"document":index?,"layer":id|name|{"name":str}|{"background":true}|"merged"="merged","channel":"composite"|"red|…"|index|"selection"|"transparency"|"mask"="composite","invert":bool=false},"blending":"normal|multiply|screen|overlay|softLight|hardLight|colorDodge|colorBurn|darken|lighten|difference|exclusion|linearBurn|linearDodge|add|subtract|…"="multiply","opacity":0..100=100,"scale":1..2=1,"offset":-255..255=0,"preserveTransparency":bool=false,"mask":{"document","layer","channel","invert"}?,"sourceDocument":index?,"sourceLayer":selector?,"sourceChannel":selector?,"sourceInvert":bool?,"maskDocument":index?,"maskLayer":selector?,"maskChannel":selector?,"maskInvert":bool?} Flat source and mask selectors remain accepted when their nested object is omitted."##,
            has_apply_target,
            apply_image
        ),
        spec!(
            "image.calculations",
            "Calculations…",
            ["Image"],
            None,
            r##"{"source1":{"document","layer","channel","invert"},"source2":{…},"blending":"multiply|…"="multiply","opacity":0..100=100,"scale":1..2=1,"offset":-255..255=0,"mask":{…}?,"result":"newChannel|newDocument|selection"="newChannel","name":str?,"source1Document"?,"source1Layer"?,"source1Channel"?,"source1Invert"?,"source2Document"?,"source2Layer"?,"source2Channel"?,"source2Invert"?,"maskDocument":doc?,"maskLayer"?,"maskChannel"?,"maskInvert"?} (flat form of source1/source2/mask; source channel: {"targeted":true} for one targeted colour/alpha, {"name":text} for a literal alpha name, {"color":text} for a colour component; source and mask layer: {"active":true} for the active layer, {"name":text} for a literal layer name)"##,
            has_doc,
            calculations
        ),
        spec!(
            "channel.new",
            "New Channel…",
            [],
            None,
            r##"{"name":str?,"fill":"black|white|selection"?,"color":"#rrggbb"="#ff0000","opacity":0..100=50,"indicates":"masked|selected"="masked"} (a channel stores the gray it shows: no fill is nothing selected, black under masked and white under selected; selection stores the selection the same way)"##,
            can_new_channel,
            new_channel
        ),
        spec!(
            "channel.newSpot",
            "New Spot Channel…",
            [],
            None,
            r##"{"name":str?,"color":"#rrggbb"="#ff0000","solidity":0..100=0,"fromSelection":bool=true}"##,
            can_new_spot,
            new_spot
        ),
        spec!(
            "channel.duplicate",
            "Duplicate Channel…",
            [],
            None,
            r##"{"channel":index|name|"red|…"|"composite"|"quickMask","name":str?,"document":index|"new"?=active,"invert":bool=false}"##,
            has_doc,
            duplicate_channel
        ),
        spec!(
            "channel.delete",
            "Delete Channel",
            [],
            None,
            r##"{"channel":index|name|{"color":index}?=targeted} (a color index deletes one RGB, CMYK or Lab process channel and converts the document to Multichannel)"##,
            can_delete_channel,
            delete_channel
        ),
        spec!("channel.rename", "Rename Channel", [], None, r##"{"channel":index|name,"name":str}"##, has_channels, rename_channel),
        spec!("channel.move", "Reorder Channel", [], None, r##"{"channel":index|name,"to":index}"##, has_channels, move_channel),
        spec!(
            "channel.target",
            "Target Channel",
            [],
            None,
            r##"{"channel":"composite"|"mask"|"vectorMask"|"quickMask"|"red|green|blue|…"|index|name|{"color":index|name}|{"alpha":index}="composite","colors":[index,…]?,"extend":bool=false} (a color object selects only a native component, never a named alpha channel; colors selects native colour components only; extend toggles one channel, as Shift-click: a colour channel, or, while the Background of an RGB or Lab document is active, one alpha channel together with the composite or colour channels, listed as jointAlpha; all components select the composite)"##,
            has_doc,
            target_cmd
        ),
        spec!(
            "channel.setVisible",
            "Channel Visibility",
            [],
            None,
            r##"{"channel":"composite"|"red|…"|index|name|"quickMask","visible":bool?=toggle}"##,
            has_doc,
            set_visible
        ),
        // View state like the layer mask overlay, so an action doesn't record it.
        CommandSpec {
            id: "channel.toggleColors",
            label: "Toggle Color Channels",
            menu: &[],
            shortcut: None,
            params: r##"{} (shows every colour channel; hides them all when they are all shown together with an alpha channel, the Quick Mask or a layer mask, so only that stays; the active channel stays active; the key left of 1 with every tool but the Brush and the Pencil; view state, not an undo step)"##,
            enabled: can_toggle_colors,
            run: manage::toggle_colors,
            journal: false,
        },
        spec!(
            "channel.options",
            "Channel Options…",
            [],
            None,
            r##"{"channel":index|name|"quickMask"|"mask"?=targeted,"name":str?,"indicates":"masked|selected|spot"?,"color":"#rrggbb"?,"opacity":0..100?,"solidity":0..100?,"spotOnly":bool=false} (without `channel`, the targeted alpha or spot channel; spotOnly refuses the call unless that channel is a spot channel, as a loaded Spot Channel Options step does; switching an alpha channel between masked and selected inverts its gray, so it keeps the selection it loads; "mask": Layer Mask Display Options, the rubylith's color and opacity for every layer mask of the active document; each document keeps its own, and the value set last is what a new document starts with (the preference layerMaskOverlay); not an undo step; returns the active document's as layerMaskOverlay)"##,
            has_doc,
            options
        ),
        spec!("channel.mergeSpot", "Merge Spot Channel", [], None, r##"{"channel":index|name?=targeted or first spot}"##, can_merge_spot, merge_spot),
        spec!("channel.split", "Split Channels", [], None, r##"{"closeOriginal":bool=true}"##, can_split, split),
        spec!(
            "channel.merge",
            "Merge Channels…",
            [],
            None,
            r##"{"mode":"rgb|cmyk|lab"="rgb","documents":[index,…]?=open flat grayscale docs of the active size and depth,"name":str?}"##,
            can_merge,
            merge
        ),
        CommandSpec {
            id: "channel.list",
            label: "Channels",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: has_doc,
            run: |s, _| Ok(list(s)),
            journal: false,
        },
        spec!("channel.target.composite", "Target Composite Channel", [], Some("Cmd+2"), "{}", slot_ok::<2>, |s, p| target_slot(s, 2, p)),
        // ⌘\ targets the active layer's mask, as clicking its thumbnail does.
        spec!("channel.target.layerMask", "Target Layer Mask", [], Some("Cmd+\\"), "{}", has_layer_mask, |s, _| target_cmd(
            s,
            &serde_json::json!({"channel": "mask"})
        )),
        // ⌘⌥2 loads the image's luminosity as a selection (⌘-click on the composite channel); it says when nothing ends
        // up more than half selected, which the reference application warns about (#18436).
        spec!("select.loadLuminosity", "Load Luminosity", [], Some("Cmd+Alt+2"), "{}", has_doc, |s, _| load_channel(
            s,
            &serde_json::json!({"channel": "composite"}),
            true
        )),
        spec!("channel.target.slot3", "Target Channel 3", [], Some("Cmd+3"), "{}", slot_ok::<3>, |s, p| target_slot(s, 3, p)),
        spec!("channel.target.slot4", "Target Channel 4", [], Some("Cmd+4"), "{}", slot_ok::<4>, |s, p| target_slot(s, 4, p)),
        spec!("channel.target.slot5", "Target Channel 5", [], Some("Cmd+5"), "{}", slot_ok::<5>, |s, p| target_slot(s, 5, p)),
        spec!("channel.target.slot6", "Target Channel 6", [], Some("Cmd+6"), "{}", slot_ok::<6>, |s, p| target_slot(s, 6, p)),
        spec!("channel.target.slot7", "Target Channel 7", [], Some("Cmd+7"), "{}", slot_ok::<7>, |s, p| target_slot(s, 7, p)),
        spec!("channel.target.slot8", "Target Channel 8", [], Some("Cmd+8"), "{}", slot_ok::<8>, |s, p| target_slot(s, 8, p)),
        spec!("channel.target.slot9", "Target Channel 9", [], Some("Cmd+9"), "{}", slot_ok::<9>, |s, p| target_slot(s, 9, p)),
        // Slots 10 and 11 have no default key: Use Legacy Channel Shortcuts gives them ⌘8 and ⌘9, with ⌥ for the
        // loads (#18436). ⌥⌘ with a digit loads the channel ⌘ with that digit targets (#27554).
        spec!("channel.target.slot10", "Target Channel 10", [], None, "{}", slot_ok::<10>, |s, p| target_slot(s, 10, p)),
        spec!("channel.target.slot11", "Target Channel 11", [], None, "{}", slot_ok::<11>, |s, p| target_slot(s, 11, p)),
        spec!("channel.load.slot3", "Load Channel 3 as Selection", [], Some("Cmd+Alt+3"), "{}", load_ok::<3>, |s, p| load_slot(s, 3, p)),
        spec!("channel.load.slot4", "Load Channel 4 as Selection", [], Some("Cmd+Alt+4"), "{}", load_ok::<4>, |s, p| load_slot(s, 4, p)),
        spec!("channel.load.slot5", "Load Channel 5 as Selection", [], Some("Cmd+Alt+5"), "{}", load_ok::<5>, |s, p| load_slot(s, 5, p)),
        spec!("channel.load.slot6", "Load Channel 6 as Selection", [], Some("Cmd+Alt+6"), "{}", load_ok::<6>, |s, p| load_slot(s, 6, p)),
        spec!("channel.load.slot7", "Load Channel 7 as Selection", [], Some("Cmd+Alt+7"), "{}", load_ok::<7>, |s, p| load_slot(s, 7, p)),
        spec!("channel.load.slot8", "Load Channel 8 as Selection", [], Some("Cmd+Alt+8"), "{}", load_ok::<8>, |s, p| load_slot(s, 8, p)),
        spec!("channel.load.slot9", "Load Channel 9 as Selection", [], Some("Cmd+Alt+9"), "{}", load_ok::<9>, |s, p| load_slot(s, 9, p)),
        spec!("channel.load.slot10", "Load Channel 10 as Selection", [], None, "{}", load_ok::<10>, |s, p| load_slot(s, 10, p)),
        spec!("channel.load.slot11", "Load Channel 11 as Selection", [], None, "{}", load_ok::<11>, |s, p| load_slot(s, 11, p)),
    ]
}

/// Target Layer Mask: the active layer has a mask.
fn has_layer_mask(s: &Session) -> std::result::Result<(), String> {
    let st = s.active().ok_or("no document open")?;
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).ok_or("no active layer")?;
    layer.mask.as_ref().map(|_| ()).ok_or_else(|| "the active layer has no layer mask".to_string())
}

fn slot_ok<const N: usize>(s: &Session) -> std::result::Result<(), String> {
    slot_reached(s, "channel.target.slot", N, SLOT_KEY)
}

/// [`slot_ok`] for the load commands, whose keys have ⌥ as well (#27554).
fn load_ok<const N: usize>(s: &Session) -> std::result::Result<(), String> {
    slot_reached(s, "channel.load.slot", N, if cfg!(target_os = "macos") { "⌥⌘" } else { "Ctrl+Alt+" })
}

/// Whether `slot` is a channel of the active document; the refusal names the key of `command` for it, with the modifiers
/// `keys`.
fn slot_reached(s: &Session, command: &str, slot: usize, keys: &str) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if targeting::slot_target(&d.doc, slot).is_some() {
        return Ok(());
    }
    // Name the key that reached the slot: the default key, or with Use Legacy Channel Shortcuts on in RGB the legacy key
    // (#14325). In an 8-bit CMYK, Lab or Grayscale document with the box on, the shell gives the slot its legacy key or,
    // with a layer mask selected, the default one (#18436); the engine can't tell which, so it names none there. Nor for a
    // command whose keys the user changed.
    let prefs = s.prefs();
    let id = format!("{command}{slot}");
    let changed = prefs.shortcuts.contains_key(&id) || prefs.alternate_shortcuts.contains_key(&id);
    let legacy = prefs.use_legacy_channel_shortcuts;
    let key = match crate::prefs::legacy_channel_layout(d.doc.mode) {
        _ if changed => None,
        Some(layout) if legacy && d.doc.mode == ColorMode::Rgb => crate::prefs::legacy_channel_key(layout, slot),
        Some(_) if legacy && d.doc.depth == photocraft_color::SampleType::U8 => None,
        _ => (slot <= 9).then(|| slot.to_string()),
    };
    Err(match key {
        Some(key) => format!("no channel for {keys}{key}"),
        None => "no channel for that key".to_string(),
    })
}

/// Loads the channel in `slot` ([`targeting::slot_target`]) as a new selection, history "Load Selection", as
/// ⌥⌘-digit does with Use Legacy Channel Shortcuts on (#18436). The composite loads its luminosity.
fn load_slot(s: &mut Session, slot: usize, p: &Value) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let channel = match targeting::played_slot_target(doc, slot, p) {
        // From slot 3 on the composite target is the Quick Mask row in Multichannel, else the one channel of a
        // Grayscale or Indexed document.
        Some(ChannelTarget::Composite) if uses_multichannel_shortcuts(doc) => json!("quickMask"),
        Some(ChannelTarget::Composite) => json!("composite"),
        Some(ChannelTarget::Color(k)) => json!({ "color": k }),
        Some(ChannelTarget::Alpha(i)) => json!(i),
        _ => return Err(EngineError::Other(format!("no channel {slot}"))),
    };
    load_channel(s, &json!({ "channel": channel }), true)
}

fn has_apply_target(s: &Session) -> std::result::Result<(), String> {
    if edits_channel(s) {
        return Ok(());
    }
    let d = s.active().ok_or("no document open")?;
    let l = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    if matches!(l.content, LayerContent::Raster(_)) {
        Ok(())
    } else {
        Err(format!("Apply Image needs a pixel layer (active layer is {} {} layer)", l.content.article(), l.content.kind_name()))
    }
}
