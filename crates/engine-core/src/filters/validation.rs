//! Validate new filter and adjustment invocations against their parameter schema (the
//! command's `params` doc, read by [`crate::param_schema`]), without changing how old
//! smart-filter records decode. The doc supplies bounds and choices (#7597), and Hue/Saturation
//! uses the adjustment's own bounds to select the range for the current mode.

use serde_json::Value;

use crate::{EngineError, Result};

/// Params whose documented range is the dialog's, while commands still accept values outside
/// it and clamp or place them: Lens Flare's centre may sit off the canvas; Camera Raw
/// exposure and Selective Color ink sliders clamp ATN or legacy values to the documented range.
const DIALOG_RANGES: &[(&str, &str)] = &[
    ("filter.render.lensFlare", "centerX"),
    ("filter.render.lensFlare", "centerY"),
    // A scripted Extrude past the dialog's range runs with the closest allowed value (#29820).
    ("filter.stylize.extrude", "size"),
    ("filter.stylize.extrude", "depth"),
    ("filter.cameraRaw", "exposure"),
    ("image.adjustments.selectiveColor", "cyan"),
    ("image.adjustments.selectiveColor", "magenta"),
    ("image.adjustments.selectiveColor", "yellow"),
    ("image.adjustments.selectiveColor", "black"),
    // Script Levels input points past the dialog's range clamp, or cross into a threshold (#25750).
    ("image.adjustments.levels", "inBlack"),
    ("image.adjustments.levels", "inWhite"),
    // A scripted Dust & Scratches past the dialog's range runs with the closest allowed value (#29584).
    ("filter.noise.dustAndScratches", "radius"),
    ("filter.noise.dustAndScratches", "threshold"),
    // Scripted Smart Sharpen (#32085), Smart Blur (#32002), Shape Blur (#31921), Tiles (#32175), Mosaic (#31135),
    // Pointillize (#31660) and Radial Blur (#30151), see `use_closest_allowed`.
    ("filter.sharpen.smartSharpen", "amount"),
    ("filter.sharpen.smartSharpen", "radius"),
    ("filter.sharpen.smartSharpen", "reduceNoise"),
    ("filter.blur.smartBlur", "radius"),
    ("filter.blur.smartBlur", "threshold"),
    ("filter.blur.shapeBlur", "radius"),
    ("filter.stylize.tiles", "count"),
    ("filter.stylize.tiles", "maxOffset"),
    ("filter.pixelate.mosaic", "cellSize"),
    ("filter.pixelate.pointillize", "cellSize"),
    ("filter.blur.radialBlur", "amount"),
    ("filter.blur.radialBlur", "centerX"),
    ("filter.blur.radialBlur", "centerY"),
];

/// Puts the closest allowed value in the place of one past its documented range, before the filter runs, so that the
/// reply and a new smart filter hold the value that was used, and after it for the step of a recorded action. Only for the filters that are named here: a Lens Flare
/// centre, for one, stays off the canvas. Mosaic and the amount of Radial Blur cut a fraction off, Pointillize rounds it.
pub(crate) fn use_closest_allowed(id: &str, params: &mut Value) {
    let runs_with_closest = matches!(
        id,
        "filter.sharpen.smartSharpen"
            | "filter.blur.smartBlur"
            | "filter.blur.shapeBlur"
            | "filter.blur.radialBlur"
            | "filter.pixelate.mosaic"
            | "filter.pixelate.pointillize"
            | "filter.stylize.tiles"
    );
    if !runs_with_closest {
        return;
    }
    let (Some(schema), Some(map)) = (crate::commands::find(id).and_then(crate::param_schema::of), params.as_object_mut()) else { return };
    for (_, key) in DIALOG_RANGES.iter().filter(|(command, _)| *command == id) {
        if let (Some(value), Some((min, max))) = (map.get_mut(*key), schema.param(key).and_then(|param| param.range()))
            && let Some(given) = value.as_f64()
        {
            let whole = match (id, *key) {
                ("filter.pixelate.mosaic", _) | ("filter.blur.radialBlur", "amount") => given.trunc(),
                ("filter.pixelate.pointillize", _) => given.round(),
                _ => given,
            };
            let used = whole.clamp(min, max);
            if used != given {
                *value = Value::from(used);
            }
        }
    }
}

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
            (Some(p), _) if DIALOG_RANGES.contains(&(id, key.as_str())) => (value.is_number() || (value.is_null() && p.optional()), "a number".into()),
            (Some(_), "hue") if id == "image.adjustments.hueSaturation" => {
                let colorize = map.get("colorize").and_then(Value::as_bool) == Some(true);
                let (min, max) = crate::adjust_params::hue_saturation_bounds(colorize);
                let valid = value.as_f64().is_some_and(|hue| (f64::from(min)..=f64::from(max)).contains(&hue));
                (valid, format!("a number in {min}..{max}"))
            }
            (Some(_), "shapeId" | "shapeName") if id == "filter.blur.shapeBlur" => (value.as_str().is_some_and(|s| !s.is_empty()), "a nonempty string".into()),
            (Some(_), "shapePath") if id == "filter.blur.shapeBlur" => {
                (crate::vector_cmds::parse_path(value).is_ok_and(|path| !path.is_empty() && path.control_bounds().is_some()), "a nonempty vector path".into())
            }
            (Some(p), _) => (p.accepts(value), p.expected()),
            // The same selectors `commands::explicit_layer` already reads: an id, a name, or a
            // recorded Action object (`{"name":"Layer 1"}`, `{"background":true}`, index/ordinal).
            (None, "layer") => (
                value.as_u64().is_some()
                    || value.is_string()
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
    }
    Ok(())
}

#[cfg(test)]
mod tests;
