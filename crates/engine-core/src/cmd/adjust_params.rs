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
    let view_before = crate::channel_cmds::view_before_step(s);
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
    crate::channel_cmds::target_new_mask_over_alpha(s, view_before);
    Ok(json!({ "layer": id.0 }))
}

/// Apply `adj` in place to the targeted layer mask, the targeted alpha channel or Quick Mask, or else the active layer's pixels, as one history step named `label`.
/// A background job from the desktop app; `warnings` go into the result either way. A target that can't be written
/// (a lock, a missing mask or channel, a generative layer) is refused at once, before any job starts.
/// `color_balance_choice` is the Preserve Luminosity choice a Color Balance command saves for the next dialog: it is
/// saved when the edit lands, so a cancelled or failed job does not change it.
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
    let preset = s.preview_legacy_contrast_pivot;
    // At zero contrast the pivot has no effect. Use the same curve as the layer preview
    // (including fractional brightness) without scanning the full layer on OK or replay.
    let needs_pivot = matches!(adj, Adjustment::BrightnessContrast { legacy: true, contrast, .. } if contrast != 0.0);
    let edit = move |doc: &mut Document, _: &mut Option<LayerId>, job: &crate::jobs::JobCtx| {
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
            let icc = crate::adjust_cmds::tone_profile(doc).cloned();
            let surf = paint_surface(doc, id, &p)?;
            let extent = bounds.union(&surf.content_bounds());
            crate::color_channels::adjust(surf, colors, &adj, sel.as_ref(), extent, icc.as_ref())?;
        } else if mask {
            // The targeted layer mask (#780): ⌘I inverts it, as in Photoshop.
            check_all_unlocked(doc, id)?;
            pixels::adjust_mask(paint_surface(doc, id, &p)?, &adj, sel.as_ref()).map_err(EngineError::Other)?;
        } else {
            let mode = doc.mode;
            let icc = doc.icc_profile.clone();
            let surf = paint_surface(doc, id, &p)?;
            // Legacy Brightness/Contrast scales contrast about the mean luma of the pixels it
            // changes (#14346). A preview on a downscaled proxy gives the pivot measured on the
            // full-size pixels instead (`legacy_contrast_pivot_at_full_size`).
            let pivot = if !needs_pivot || !pixels::pivots_at_mean_luma(surf, &adj, mode) {
                None
            } else if preset.is_none() {
                let pivot = pixels::mean_luma_pivot(surf, sel.as_ref(), &|| job.cancelled());
                if job.cancelled() {
                    return Err(EngineError::Cancelled);
                }
                pivot
            } else {
                preset.flatten()
            };
            pixels::adjust_surface_pivoted(surf, &adj, sel.as_ref(), mode, icc.as_ref(), pivot).map_err(EngineError::Other)?;
        }
        Ok(())
    };
    crate::jobs::edit_job_then(s, label, edit, move |s, ()| {
        // The shared Color Balance choice follows the edit: a job that is cancelled or fails leaves it alone.
        if let Some(choice) = color_balance_choice {
            s.edit_state.color_balance_preserve_luminosity = Some(choice);
        }
        Ok(crate::adjust_params::with_warnings(Value::Null, warnings))
    })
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
    let id = legacy_contrast_pivot_layer(s, p)?;
    legacy_contrast_pivot_of(&s.active()?.doc, id, p, &|| false)
}

/// The layer whose pixels destructive legacy Brightness/Contrast with `p` measures its pivot on in
/// the active document: `None` for a colour channel, a layer or filter mask, an alpha channel or
/// the Quick Mask, or without a layer. The cheap half of [`legacy_contrast_pivot_at_full_size`], so
/// a caller can check the target here and measure [`legacy_contrast_pivot_of`] elsewhere.
pub(crate) fn legacy_contrast_pivot_layer(s: &Session, p: &Value) -> Option<LayerId> {
    if crate::color_channels::target(s, p).ok()?.is_some() || is_mask_target(p) || crate::channel_cmds::is_channel_target(p) {
        return None;
    }
    layer_param(s, p).ok()
}

/// The pivot of legacy Brightness/Contrast with `p` on raster layer `id` of `doc`, measured as
/// [`legacy_contrast_pivot_at_full_size`] does but stopping early once `cancelled` is true. A
/// cancelled measurement gives `None` like one with no pivot: check your own cancellation after it.
pub(crate) fn legacy_contrast_pivot_of(doc: &Document, id: LayerId, p: &Value, cancelled: &(impl Fn() -> bool + Sync)) -> Option<f32> {
    let LayerContent::Raster(surf) = &doc.layer(id)?.content else { return None };
    let legacy = p.get("legacy").and_then(Value::as_bool) == Some(true);
    let adj = Adjustment::BrightnessContrast { brightness: 0.0, contrast: 0.0, legacy };
    pixels::legacy_contrast_pivot(surf, &adj, doc.selection.as_ref(), doc.mode, cancelled)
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
#[path = "new_adjustment_layer_alpha_target_tests.rs"]
mod alpha_target_tests;
#[cfg(test)]
#[path = "new_adjustment_layer_closed_group_tests.rs"]
mod closed_group_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_geom::Rect;

    #[test]
    fn gray_gamma_22_exposure_command_and_layer_match() {
        let area = Rect::new(0, 0, 3, 1);
        for (depth, sample) in [(8, photocraft_color::SampleType::U8), (16, photocraft_color::SampleType::U16)] {
            for (profile, want) in [("gray-gamma-2.2", 175.4), ("dot-gain-20-compat", 191.0), ("sgray", 191.0), ("none", 191.0)] {
                let adjusted_on = |smart: bool, command: &str, params: Value| {
                    let mut s = crate::session();
                    s.execute("file.new", json!({"width": 3, "height": 1, "mode": "gray", "depth": depth, "background": "white"})).unwrap();
                    s.execute("edit.assignProfile", json!({"profile": profile})).unwrap();
                    s.edit("Gray ramp", |doc, id| {
                        let surface = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
                        surface.write_region(area, &[2.0 / 255.0, 1.0, 128.0 / 255.0, 1.0, 240.0 / 255.0, 1.0]);
                        Ok(())
                    })
                    .unwrap();
                    if smart {
                        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
                    }
                    s.execute(command, params).unwrap();
                    photocraft_compose::render(&s.active().unwrap().doc, area).into_px()
                };
                let adjusted = |command: &str, params: Value| adjusted_on(false, command, params);
                let pixels = adjusted("image.adjustments.exposure", json!({"exposure": 1.0}));
                let smart = adjusted_on(true, "image.adjustments.exposure", json!({"exposure": 1.0}));
                let gray_channel = adjusted("image.adjustments.exposure", json!({"exposure": 1.0, "target": {"color": 0}}));
                let layer = adjusted("layer.newAdjustmentLayer.exposure", json!({"exposure": 1.0}));
                let quantum = 1.0 / photocraft_compose::adjustment_quantum(sample).unwrap();
                for (a, b) in pixels.iter().zip(&layer) {
                    assert!((a[0] - b[0]).abs() < quantum + f32::EPSILON, "{profile} {depth}-bit: command {a:?}, layer {b:?}");
                }
                for (a, b) in pixels.iter().zip(&smart) {
                    assert!((a[0] - b[0]).abs() < quantum + f32::EPSILON, "{profile} {depth}-bit: command {a:?}, smart filter {b:?}");
                }
                assert_eq!(gray_channel, pixels, "{profile} {depth}-bit: targeting the gray component uses the same transfer");
                assert!((pixels[1][0] * 255.0 - want).abs() < 0.6, "{profile} {depth}-bit: {:?}", pixels[1]);
            }
        }
    }

    /// A Duotone document keeps the grayscale image's profile, but none of its Exposures follow it.
    #[test]
    fn duotone_exposure_command_layer_and_smart_filter_match() {
        let area = Rect::new(0, 0, 3, 1);
        let exposed = |smart: bool, command: &str| {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 3, "height": 1, "mode": "gray", "depth": 8, "background": "white"})).unwrap();
            s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
            s.edit("Gray ramp", |doc, id| {
                let surface = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
                surface.write_region(area, &[2.0 / 255.0, 1.0, 128.0 / 255.0, 1.0, 240.0 / 255.0, 1.0]);
                Ok(())
            })
            .unwrap();
            s.execute("image.mode.duotone", json!({"type": "monotone"})).unwrap();
            if smart {
                s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            }
            s.execute(command, json!({"exposure": 1.0})).unwrap();
            photocraft_compose::render(&s.active().unwrap().doc, area).into_px()
        };
        let pixels = exposed(false, "image.adjustments.exposure");
        for (name, other) in [("layer", exposed(false, "layer.newAdjustmentLayer.exposure")), ("smart filter", exposed(true, "image.adjustments.exposure"))] {
            for (a, b) in pixels.iter().zip(&other) {
                assert!((a[0] - b[0]).abs() < 1.5 / 255.0, "command {a:?}, {name} {b:?}");
            }
        }
    }

    /// The rendered stages of a smart object are kept: a Grayscale document's Exposure is not reused once it is Duotone.
    #[test]
    fn a_duotone_smart_filter_does_not_reuse_the_grayscale_result() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 3, "height": 1, "mode": "gray", "depth": 8, "background": "white"})).unwrap();
        s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
        s.edit("Gray", |doc, id| {
            let surface = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
            surface.write_region(Rect::new(0, 0, 3, 1), &[0.5, 1.0, 0.5, 1.0, 0.5, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("image.adjustments.exposure", json!({"exposure": 1.0})).unwrap();
        let st = s.active().unwrap();
        let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("not a Smart Object") };
        let gray = crate::cmd::smart_cmds::render(&st.doc, sm).unwrap().unwrap();
        let mut duotone = (*st.doc).clone();
        duotone.mode = photocraft_color::ColorMode::Duotone;
        let toned = crate::cmd::smart_cmds::render(&duotone, sm).unwrap().unwrap();
        assert!(toned.rgba(1, 0)[0] > gray.rgba(1, 0)[0] + 0.03, "{:?} against {:?}", toned.rgba(1, 0), gray.rgba(1, 0));
    }

    #[test]
    fn exposure_keeps_the_existing_curve_on_lab_channels() {
        check_channel_exposure("lab", |tone| tone);
    }

    #[test]
    fn exposure_keeps_the_existing_curve_on_cmyk_channels() {
        check_channel_exposure("cmyk", |tone| 1.0 - tone);
    }

    fn check_channel_exposure(mode: &str, stored_from_tone: impl Fn(f32) -> f32) {
        // Exposure's 2.2 curve with its linear toe near black (#14635), as in RGB documents:
        // one stop up from this tone still lands on the toe.
        let tone = 2.0_f32 / 255.0;
        let expected = stored_from_tone(tone.powf(2.2) * 2.0 * 93.4);
        for (depth, quantum) in [(8, 255.0), (16, 65535.0)] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 1, "height": 1, "mode": mode, "depth": depth, "background": "white"})).unwrap();
            s.edit("Channel sample", |doc, id| {
                let surface = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
                let mut pixel = surface.pixel(0, 0);
                pixel[0] = stored_from_tone(tone);
                surface.write_pixel(0, 0, &pixel);
                Ok(())
            })
            .unwrap();
            // The command refuses these modes (#14630), so this drives the channel edit it would run.
            s.edit("Exposure on the first channel", |doc, id| {
                let surface = doc.layer_mut(id.unwrap()).unwrap().surface_mut().unwrap();
                let first = crate::color_channels::explicit(&json!({"target": {"color": 0}}), surface.format().mode.color_channels())?.unwrap();
                let exposure = Adjustment::Exposure { exposure: 1.0, offset: 0.0, gamma: 1.0 };
                crate::color_channels::adjust(surface, first, &exposure, None, Rect::new(0, 0, 1, 1), None)
            })
            .unwrap();
            let actual = s.active().unwrap().doc.layers[0].surface().unwrap().sample_channel(0, 0, 0);
            assert!((actual - expected).abs() <= 0.5 / quantum + f32::EPSILON, "{mode} {depth}-bit channel: expected {expected}, got {actual}");
        }
    }
}
