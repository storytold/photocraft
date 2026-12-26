use photocraft_doc::{BlendMode, Document, LabelColor, LayerId};

use super::enabled::{check_all_unlocked, is_mask_target, paint_surface};
use super::layer_params::{layer_param, mask_new_layer};
use super::{Adjustment, ColorMode, EngineError, Layer, LayerContent, Result, Session, Value, json, pixels};

/// Add an adjustment layer above the active one; it takes the mask `mask_new_layer` builds from `p` (a path, the selection, or the default white mask).
/// Optional opacity is a 0..1 fraction, validated before the creation edit.
/// `kind_label` names the layer and the history state.
pub(super) fn new_adjustment(s: &mut Session, adj: Adjustment, kind_label: &str, p: &Value, cmd: &str) -> Result<Value> {
    let opacity = match p.get("opacity") {
        None => 1.0,
        Some(value) => value
            .as_f64()
            .filter(|o| o.is_finite() && (0.0..=1.0).contains(o))
            .ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: "opacity must be a number in 0..1".into() })? as f32,
    };
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    // Name, blend mode and clipping read like New Layer's (#8384).
    let name = match p.get("name") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad("`name` must be a string".into()))?.to_string()),
    };
    let mode = match p.get("mode") {
        None | Some(Value::Null) => BlendMode::Normal,
        Some(v) => {
            let m = v.as_str().ok_or_else(|| bad("`mode` must be a blend mode name".into()))?;
            crate::commands::parse_blend(m).filter(|b| *b != BlendMode::PassThrough).ok_or_else(|| bad(format!("unknown layer blend mode `{m}`")))?
        }
    };
    let clip = match p.get("clipToPrevious") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("`clipToPrevious` must be true or false".into()))?,
    };
    // The layer's colour tag reads like New Layer's `color`, under its own key because Photo Filter's `color` is the
    // filter's RGB; the New Layer step's result replays headless (#25572).
    let color = match p.get("layerColor") {
        None | Some(Value::Null) => LabelColor::None,
        Some(v) => v.as_str().and_then(LabelColor::from_id).ok_or_else(|| bad(format!("`layerColor` must be a layer color id, not {v}")))?,
    };
    let label = format!("New {kind_label} Layer");
    // Several layers selected is not measured (#28269): it keeps entering a collapsed active group.
    let several = s.active().is_some_and(|st| st.selected_layers().len() > 1);
    let place = if several { crate::layer_place::Place::Adjustment } else { crate::layer_place::Place::Auto };
    let id = s.edit(&label, |doc, active| {
        let mut l = Layer::new(name.clone().unwrap_or_else(|| doc.next_layer_name(kind_label)), LayerContent::Adjustment(adj));
        // The menu omits Amount. A script can set it and let the new layer choose a seed.
        if p.get("amount").is_some_and(|amount| !amount.is_null())
            && let LayerContent::Adjustment(adjustment) = &mut l.content
        {
            crate::adjust_params::assign_grain_seed(adjustment);
        }
        l.opacity = opacity;
        l.blend = mode;
        l.label = color;
        mask_new_layer(doc, &mut l, p, cmd, true)?;
        let id = crate::layer_place::insert_new(doc, *active, l, place);
        crate::clip_group::settle(doc, &[id], &Default::default(), clip);
        *active = Some(id);
        Ok(id)
    })?;
    Ok(json!({ "layer": id.0 }))
}

/// Apply `adj` in place to the targeted layer mask, the targeted alpha channel or Quick Mask, or else the active layer's pixels, as one history step named `label`.
/// A background job from the desktop app; `warnings` go into the result either way. A target that can't be written
/// (a lock, a missing mask or channel, a generative layer) is refused at once, before any job starts.
/// A `color_balance_choice` becomes the shared Color Balance choice once the edit is in history.
pub(super) fn destructive_adjust(
    s: &mut Session,
    label: &str,
    adj: Adjustment,
    p: &Value,
    warnings: Vec<String>,
    color_balance_choice: Option<bool>,
) -> Result<Value> {
    let colors = crate::color_channels::target(s, p)?;
    let mask = is_mask_target(p);
    // An alpha channel and the Quick Mask belong to no layer.
    let channel = colors.is_none() && !mask && crate::channel_cmds::is_channel_target(p);
    let id = if channel { None } else { Some(layer_param(s, p)?) };
    // A refusal from the job would come after OK has closed its dialog and a paused action has gone on: ask for the
    // surface first. A channel is only looked up, not made explicit over the canvas: that stays in the job. A layer's
    // surface is asked for on a copy that shares the pixel tiles.
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    match id {
        Some(id) => {
            let mut trial = (**doc).clone();
            paint_surface(&mut trial, id, p)?;
        }
        None => {
            crate::channel_cmds::read_target_surface(doc, None, p)?;
        }
    }
    let p = p.clone();
    let edit = move |doc: &mut Document, _: &mut Option<LayerId>, _: &crate::jobs::JobCtx| {
        let sel = doc.selection.clone();
        let Some(id) = id else {
            // Alpha channel / Quick Mask target: the adjustment runs on the grayscale channel as on
            // a layer mask, its unstored black included, so ⌘I in Quick Mask inverts it all (#6095).
            if let Some(surf) = crate::channel_cmds::channel_surface_for_filter(doc, None, &p)? {
                pixels::adjust_mask(surf, &adj, sel.as_ref()).map_err(EngineError::Other)?;
            }
            return Ok(());
        };
        if let Some(colors) = colors {
            let bounds = doc.bounds();
            let surf = paint_surface(doc, id, &p)?;
            let extent = bounds.union(&surf.content_bounds());
            crate::color_channels::adjust(surf, colors, &adj, sel.as_ref(), extent)?;
        } else if mask {
            // The targeted layer mask (#780): ⌘I inverts it, as in Photoshop.
            check_all_unlocked(doc, id)?;
            pixels::adjust_mask(paint_surface(doc, id, &p)?, &adj, sel.as_ref()).map_err(EngineError::Other)?;
        } else {
            let mode = doc.mode;
            pixels::adjust_surface(paint_surface(doc, id, &p)?, &adj, sel.as_ref(), mode).map_err(EngineError::Other)?;
        }
        Ok(())
    };
    crate::jobs::edit_job_then(s, label, edit, move |s, ()| {
        if let Some(choice) = color_balance_choice {
            s.edit_state.color_balance_preserve_luminosity = Some(choice);
        }
        Ok(crate::adjust_params::with_warnings(Value::Null, warnings))
    })
}

/// Lenient adjustment from params for previews: bad params fall back to the kind's defaults.
/// Commands use the checked [`crate::adjust_params::from_params`].
pub fn adjustment_from_params(kind: &str, p: &Value) -> Adjustment {
    crate::adjust_params::from_params(kind, p, None, ColorMode::Rgb)
        .or_else(|_| crate::adjust_params::default_for(kind, ColorMode::Rgb))
        .unwrap_or(Adjustment::Invert)
}

pub(super) fn doc_mode(s: &Session) -> ColorMode {
    s.active().map_or(ColorMode::Rgb, |d| d.doc.mode)
}

/// The colour mode a destructive adjustment parses its tone space in: a targeted layer mask,
/// saved channel or Quick Mask holds gray levels whatever the document's mode, so Curves and
/// Levels stay in the neutral space instead of Lab (where the composite is ignored) or CMYK
/// (where the curve runs on the inks) (#5335).
pub(super) fn adjust_mode(s: &Session, p: &Value) -> ColorMode {
    if crate::channel_cmds::gray_target(p).is_some() { ColorMode::Grayscale } else { doc_mode(s) }
}

/// Commands generated from a table share one `run` fn; the kind is recovered from the id (for a
/// new filter layer, its filter's id without `filter.`).
pub(crate) fn inject_kind(id: &str, params: Value) -> Value {
    let kind = id
        .strip_prefix("layer.newAdjustmentLayer.")
        .or_else(|| id.strip_prefix("image.adjustments."))
        .or_else(|| id.strip_prefix(crate::filter_layer::NEW_PREFIX));
    match (kind, params) {
        (Some(k), Value::Object(mut m)) => {
            m.insert("__kind".into(), Value::String(k.into()));
            Value::Object(m)
        }
        (Some(k), _) => json!({ "__kind": k }),
        (None, p) => p,
    }
}

pub fn adjustment_kind(a: &Adjustment) -> &'static str {
    match a {
        Adjustment::BrightnessContrast { .. } => "brightnessContrast",
        Adjustment::Light { .. } => "light",
        Adjustment::Levels { .. } => "levels",
        Adjustment::Curves { .. } => "curves",
        Adjustment::Exposure { .. } => "exposure",
        Adjustment::Vibrance { .. } => "vibrance",
        Adjustment::HueSaturation { .. } => "hueSaturation",
        Adjustment::ColorBalance { .. } => "colorBalance",
        Adjustment::BlackWhite { .. } => "blackWhite",
        Adjustment::PhotoFilter { .. } => "photoFilter",
        Adjustment::ChannelMixer { .. } => "channelMixer",
        Adjustment::Posterize { .. } => "posterize",
        Adjustment::Threshold { .. } => "threshold",
        Adjustment::GradientMap { .. } => "gradientMap",
        Adjustment::SelectiveColor { .. } => "selectiveColor",
        Adjustment::ColorLookup { .. } => "colorLookup",
        Adjustment::ClarityDehaze { .. } => "clarityDehaze",
        Adjustment::Grain { .. } => "grain",
        Adjustment::RawDevelop { .. } => "rawDevelop",
        Adjustment::Unsupported { .. } => "unsupported",
        _ => "invert",
    }
}

#[cfg(test)]
#[path = "new_adjustment_layer_closed_group_tests.rs"]
mod closed_group_tests;
