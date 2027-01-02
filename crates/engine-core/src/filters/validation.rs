//! Validate new filter and adjustment invocations against their parameter schema (the
//! command's `params` doc, read by [`crate::param_schema`]), without changing how old
//! smart-filter records decode. The doc supplies bounds and choices (#7597), and Hue/Saturation
//! uses the adjustment's own bounds to select the range for the current mode.

use serde_json::Value;

use crate::{EngineError, Result};

/// Params whose documented range is the dialog's, while commands still accept values outside
/// it and clamp or place them: Lens Flare's centre may sit off the canvas; an Add Noise amount
/// runs as the closest allowed one, which the reply holds (#27299); Camera Raw
/// exposure and Selective Color ink sliders clamp ATN or legacy values to the documented range.
/// A recorded or scripted Box Blur radius runs as the closest allowed one, which the reply holds (#27242).
const DIALOG_RANGES: &[(&str, &str)] = &[
    ("filter.blur.boxBlur", "radius"),
    // Motion Blur scripts clamp angles and round distances before rendering and recording (#31164).
    ("filter.blur.motionBlur", "angle"),
    ("filter.blur.motionBlur", "distance"),
    ("filter.render.lensFlare", "centerX"),
    ("filter.render.lensFlare", "centerY"),
    ("filter.noise.addNoise", "amount"),
    // A scripted Extrude past the dialog's range runs with the closest allowed value (#29820).
    ("filter.stylize.extrude", "size"),
    ("filter.stylize.extrude", "depth"),
    // Scripted Unsharp Mask runs at the nearest dialog limit (#32368).
    ("filter.sharpen.unsharpMask", "amount"),
    ("filter.sharpen.unsharpMask", "radius"),
    ("filter.sharpen.unsharpMask", "threshold"),
    ("filter.cameraRaw", "exposure"),
    // Scripted High Pass uses the closest allowed radius (#30327).
    ("filter.other.highPass", "radius"),
    ("image.adjustments.selectiveColor", "cyan"),
    ("image.adjustments.selectiveColor", "magenta"),
    ("image.adjustments.selectiveColor", "yellow"),
    ("image.adjustments.selectiveColor", "black"),
    // Script Levels input points past the dialog's range clamp, or cross into a threshold (#25750).
    ("image.adjustments.levels", "inBlack"),
    ("image.adjustments.levels", "inWhite"),
    // Script Shadows/Highlights Color and clips keep values past the dialog's ranges, Midtone clamps (#26563).
    ("image.adjustments.shadowsHighlights", "color"),
    ("image.adjustments.shadowsHighlights", "midtone"),
    ("image.adjustments.shadowsHighlights", "blackClip"),
    ("image.adjustments.shadowsHighlights", "whiteClip"),
    // A scripted Color Halftone radius clamps to the dialog's range; the reply says what it used (#27337). An exact
    // half, and any radius outside the range on a smart object, keep the range.
    ("filter.pixelate.colorHalftone", "maxRadius"),
    // A scripted Crystallize takes the closest whole size from 3 to 300 (#27718).
    ("filter.pixelate.crystallize", "cellSize"),
    // A scripted Dust & Scratches past the dialog's range runs with the closest allowed value (#29584).
    ("filter.noise.dustAndScratches", "radius"),
    ("filter.noise.dustAndScratches", "threshold"),
    // Median scripts use the nearest radius the dialog accepts (#30816).
    ("filter.noise.median", "radius"),
    // A scripted Wave past the dialog's range runs with the closest allowed value (#32483).
    ("filter.distort.wave", "generators"),
    ("filter.distort.wave", "wavelengthMin"),
    ("filter.distort.wave", "wavelengthMax"),
    ("filter.distort.wave", "amplitudeMin"),
    ("filter.distort.wave", "amplitudeMax"),
    // A scripted Surface Blur goes past the dialog's range (#32145), see `run_filter` and `validate_stored_params`.
    ("filter.blur.surfaceBlur", "radius"),
    ("filter.blur.surfaceBlur", "threshold"),
    // A scripted Minimum past the dialog's range runs with the closest allowed radius (#30894).
    ("filter.other.minimum", "radius"),
    // A scripted Maximum past the dialog's range runs with the closest allowed value (#30774).
    ("filter.other.maximum", "radius"),
    // A recorded Picture Frame step with margin 0 still plays, clamped to 1 (#31599).
    ("filter.render.pictureFrame", "margin"),
];

/// The commands whose values are checked against their schema: the pixel filters (the gallery
/// filters have their own typed catalogue, checked in `gallery_cmds`) and the adjustments.
fn checked(id: &str) -> bool {
    (id.starts_with("filter.") && !id.starts_with("filter.gallery.") && id != "filter.filterGallery") || id.starts_with("image.adjustments.")
}

/// Runs both at dispatch (before committing a floating selection) and at the shared runner
/// (direct specs/Last Filter). Commands outside [`checked`] are unaffected.
pub(crate) fn validate_params(id: &str, params: &Value) -> Result<()> {
    if !checked(id) {
        return crate::gallery_cmds::validate_params(id, params);
    }
    let bad = |msg| EngineError::BadParams { cmd: id.into(), msg };
    let Some(spec) = crate::commands::find(id) else { return Ok(()) };
    if params.is_null() {
        return Ok(());
    }
    let map = params.as_object().ok_or_else(|| bad("params must be a JSON object".into()))?;
    crate::param_check::check(spec, params)?;
    let Some(schema) = crate::param_schema::of(spec) else { return Ok(()) };
    for (key, value) in map {
        let (valid, expected) = match (schema.param(key), key.as_str()) {
            // Reduce Noise clamps Strength at both ends, but only accepts extra values
            // above the Preserve Details range and below the Reduce Color Noise range (#31758).
            (Some(_), "strength") if id == "filter.noise.reduceNoise" => (value.is_number(), "a number".into()),
            (Some(_), "preserveDetails") if id == "filter.noise.reduceNoise" => (value.as_f64().is_some_and(|v| v >= 0.0), "a nonnegative number".into()),
            (Some(_), "reduceColorNoise") if id == "filter.noise.reduceNoise" => (value.as_f64().is_some_and(|v| v <= 100.0), "a number at most 100".into()),
            (Some(p), _)
                if DIALOG_RANGES.contains(&(id, key.as_str()))
                    // Color Halftone's radius at exactly one half was not measured (#27337).
                    && !(id == "filter.pixelate.colorHalftone" && value.as_f64().is_some_and(crate::filters_ext::is_half)) =>
            {
                (value.is_number() || (value.is_null() && p.optional()), "a number".into())
            }
            (Some(_), "hue") if id == "image.adjustments.hueSaturation" => {
                let colorize = map.get("colorize").and_then(Value::as_bool) == Some(true);
                let (min, max) = crate::adjust_params::hue_saturation_bounds(colorize);
                let valid = value.as_f64().is_some_and(|hue| (f64::from(min)..=f64::from(max)).contains(&hue));
                (valid, format!("a number in {min}..{max}"))
            }
            // Lens Correction returns the Scale Auto Scale resolved past 150 with its `_resolvedScale`
            // record: sent back, that Scale is valid up to the record, as the parser clamps it.
            (Some(_), "scale") if id == crate::lens_cmds::LENS && map.contains_key(crate::lens_cmds::RESOLVED_SCALE) => {
                let max = crate::lens_cmds::scale_limit(map.get(crate::lens_cmds::RESOLVED_SCALE));
                (value.as_f64().is_some_and(|scale| (50.0..=max).contains(&scale)), format!("a number in 50..{max}"))
            }
            (Some(_), "shapeId" | "shapeName") if id == "filter.blur.shapeBlur" => (value.as_str().is_some_and(|s| !s.is_empty()), "a nonempty string".into()),
            (Some(_), "shapePath") if id == "filter.blur.shapeBlur" => {
                (crate::vector_cmds::parse_path(value).is_ok_and(|path| !path.is_empty() && path.control_bounds().is_some()), "a nonempty vector path".into())
            }
            (Some(p), "angle") if id == crate::filters_ext::OIL_PAINT => {
                (p.accepts(value) && value.as_f64().is_some_and(|n| n.fract() == 0.0), "a whole number in -360..360".into())
            }
            // Recorded Flame steps before #30294 named the fifth type `multipleFlamesVariousLength`.
            (Some(p), "flameType") if id == "filter.render.flame" => (p.accepts(value) || value.as_str() == Some("multipleFlamesVariousLength"), p.expected()),
            (Some(p), _) => (p.accepts(value), p.expected()),
            // The same selectors `commands::explicit_layer` already reads: an id, a name, or a
            // recorded Action object (`{"name":"Layer 1"}`, `{"background":true}`, index/ordinal).
            (None, "layer") => (
                value.as_u64().is_some()
                    || value.is_string()
                    // Equalize can target a document channel with no layer. As in
                    // explicit_layer, a null selector means no layer was named.
                    || (id == "image.adjustments.equalize" && value.is_null())
                    || value.as_object().is_some_and(|o| {
                        (o.len() == 1 && (o.get("name").and_then(Value::as_str).is_some() || o.get("background") == Some(&Value::Bool(true))))
                            || o.contains_key("index")
                            || o.contains_key("ordinal")
                            || o.contains_key("psdId")
                    }),
                r#"a layer id, name, {"name":string}, {"background":true}, or an index/ordinal/psdId selector"#.into(),
            ),
            (None, "coalesce") => (value.is_string(), "a string".into()),
            (None, "target") if id.starts_with("filter.") => (
                value.as_str().is_some_and(|s| matches!(s, "pixels" | "mask" | "filterMask" | "quickMask"))
                    || value.as_object().is_some_and(|o| {
                        o.len() == 1
                            && (o.get("channel").and_then(Value::as_u64).is_some()
                                || o.get("color").and_then(Value::as_u64).is_some()
                                || o.get("colors")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty() && a.len() <= 64 && a.iter().all(|v| v.as_u64().is_some())))
                    }),
                "pixels, mask, filterMask, quickMask, {\"channel\":index}, {\"color\":index} or {\"colors\":[indices]}".into(),
            ),
            (None, _) => (true, String::new()),
        };
        if !valid {
            let got = if value.is_array() || value.is_object() { String::new() } else { format!(", not {value}") };
            return Err(bad(format!("`{key}` must be {expected}{got}")));
        }
        if id == crate::lens_cmds::RAW {
            crate::adjust_params::check_raw_develop_parts(id, key, value)?;
        }
    }
    Ok(())
}

/// Surface Blur keeps to its documented ranges where the filter command adds a smart filter or a filter layer is made, so
/// these do not store a value its dialog could not show (#32145). Editing a stored filter with `layer.smartFilter.setParams`
/// merges its values without this check, as it did before.
pub(crate) fn validate_stored_params(id: &str, params: &Value) -> Result<()> {
    let keys = match id {
        "filter.blur.surfaceBlur" => ["radius", "threshold"],
        // The script allowance must not relax the separate filter-layer commands.
        "filter.blur.motionBlur" => ["angle", "distance"],
        _ => return Ok(()),
    };
    let Some(schema) = crate::commands::find(id).and_then(crate::param_schema::of) else { return Ok(()) };
    for key in keys {
        if let (Some(value), Some(param)) = (params.get(key), schema.param(key))
            && !param.accepts(value)
        {
            return Err(EngineError::BadParams { cmd: id.into(), msg: format!("`{key}` must be {}, not {value}", param.expected()) });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
