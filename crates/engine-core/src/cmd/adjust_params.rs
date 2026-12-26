use photocraft_doc::{BlendMode, LabelColor};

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
pub(super) fn destructive_adjust(s: &mut Session, label: &str, adj: Adjustment, p: &Value) -> Result<Value> {
    if let Some(colors) = crate::color_channels::target(s, p)? {
        let id = layer_param(s, p)?;
        return s.edit(label, |doc, _| {
            let bounds = doc.bounds();
            let selection = doc.selection.clone();
            let surf = paint_surface(doc, id, p)?;
            let extent = bounds.union(&surf.content_bounds());
            crate::color_channels::adjust(surf, colors, &adj, selection.as_ref(), extent)?;
            Ok(Value::Null)
        });
    }

    if is_mask_target(p) {
        // The targeted layer mask (#780): ⌘I inverts it, as in Photoshop.
        let id = layer_param(s, p)?;
        return s.edit(label, |doc, _| {
            check_all_unlocked(doc, id)?;
            let sel = doc.selection.clone();
            pixels::adjust_mask(paint_surface(doc, id, p)?, &adj, sel.as_ref()).map_err(EngineError::Other)?;
            Ok(Value::Null)
        });
    }
    if crate::channel_cmds::is_channel_target(p) {
        // Alpha channel / Quick Mask target: the adjustment runs on the grayscale channel as on
        // a layer mask, its unstored black included, so ⌘I in Quick Mask inverts it all (#6095).
        return s.edit(label, |doc, _| {
            let sel = doc.selection.clone();
            if let Some(surf) = crate::channel_cmds::channel_surface_for_filter(doc, None, p)? {
                pixels::adjust_mask(surf, &adj, sel.as_ref()).map_err(EngineError::Other)?;
            }
            Ok(Value::Null)
        });
    }
    let id = layer_param(s, p)?;
    let preset = s.preview_legacy_contrast_pivot;
    // At zero contrast the pivot has no effect. Use the same curve as the layer preview
    // (including fractional brightness) without scanning the full layer on OK or replay.
    let needs_pivot = matches!(adj, Adjustment::BrightnessContrast { legacy: true, contrast, .. } if contrast != 0.0);
    let ctx = (needs_pivot && preset.is_none()).then(|| s.inline_edit_ctx());
    s.edit(label, |doc, _| {
        let sel = doc.selection.clone();
        let mode = doc.mode;
        let surf = paint_surface(doc, id, p)?;
        // Legacy Brightness/Contrast scales contrast about the mean luma of the pixels it
        // changes (#14346). A preview on a downscaled proxy gives the pivot measured on the
        // full-size pixels instead (`legacy_contrast_pivot_at_full_size`).
        let pivot = if !needs_pivot || !pixels::pivots_at_mean_luma(surf, &adj, mode) {
            None
        } else if let Some(ctx) = ctx {
            let pivot = pixels::mean_luma_pivot(surf, sel.as_ref(), &|| ctx.cancelled());
            if ctx.cancelled() {
                return Err(EngineError::Cancelled);
            }
            pivot
        } else {
            preset.flatten()
        };
        pixels::adjust_surface_pivoted(surf, &adj, sel.as_ref(), mode, pivot).map_err(EngineError::Other)?;
        Ok(())
    })?;
    Ok(Value::Null)
}

/// The pivot (0..1) destructive legacy Brightness/Contrast with `p` scales contrast about on the
/// active document (#14346), as [`destructive_adjust`] measures it on the full-size pixels: `None`
/// where it keeps the fixed pivot (a colour channel, a layer or filter mask, an alpha channel or
/// Quick Mask, a Smart Object, not Use Legacy, a depth or mode other than 8-bit RGB, no pixel that counts).
///
/// It depends on the pixels, the layer, the target and the selection, never on the Brightness and
/// Contrast values, so a live preview measures it once for them and runs the command on its
/// downscaled proxy with it ([`Session::set_preview_legacy_contrast_pivot`]): a proxy's
/// box-averaged pixels would move the mean.
pub(crate) fn legacy_contrast_pivot_at_full_size(s: &Session, p: &Value) -> Option<f32> {
    if crate::color_channels::target(s, p).ok()?.is_some() || is_mask_target(p) || crate::channel_cmds::is_channel_target(p) {
        return None;
    }
    let id = layer_param(s, p).ok()?;
    let doc = &s.active()?.doc;
    let LayerContent::Raster(surf) = &doc.layer(id)?.content else { return None };
    let legacy = p.get("legacy").and_then(Value::as_bool) == Some(true);
    let adj = Adjustment::BrightnessContrast { brightness: 0.0, contrast: 0.0, legacy };
    pixels::legacy_contrast_pivot(surf, &adj, doc.selection.as_ref(), doc.mode)
}

impl Session {
    /// Give destructive legacy Brightness/Contrast `pivot`, what
    /// [`crate::adjust_cmds::legacy_contrast_pivot_at_full_size`] measured on the full-size
    /// document, instead of measuring the pixels this session holds. For a live preview's scratch
    /// session, whose document is a downscaled proxy. It applies only where the command pivots at
    /// the mean luma (legacy Brightness/Contrast on an 8-bit RGB layer); `None` measures again.
    pub fn set_preview_legacy_contrast_pivot(&mut self, pivot: Option<Option<f32>>) {
        self.preview_legacy_contrast_pivot = pivot;
    }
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
