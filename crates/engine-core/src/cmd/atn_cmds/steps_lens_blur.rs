//! Lens Blur (#30728). The depth selector and its optional second key form one setting.

use super::descriptors::{desc, enm, get_enum};
use super::events::pixel_target;
use super::fields::{F, Kind, Mapped, fields_from, fields_to, step};
use super::{D, Descriptor, Value, json};

const COMMAND: &str = "filter.blur.lensBlur";
const SHAPES: &[(&str, &str)] =
    &[("BeS3", "triangle"), ("BeS4", "square"), ("BeS5", "pentagon"), ("BeS6", "hexagon"), ("BeS7", "heptagon"), ("BeS8", "octagon")];
const SETTINGS: &[F] = &[
    F("BkDp", "focalDistance", Kind::ExactLong),
    F("BkDs", "invert", Kind::Bool),
    F("BkIs", "shape", Kind::Enum("BtIs", SHAPES)),
    F("BkIb", "radius", Kind::Dbl),
    F("BkIc", "bladeCurvature", Kind::ExactLong),
    F("BkIr", "rotation", Kind::ExactLong),
    F("BkSb", "brightness", Kind::Dbl),
    F("BkSt", "threshold", Kind::ExactLong),
    F("BkNa", "noise", Kind::ExactLong),
    F("BkNt", "distribution", Kind::Enum("BtNt", &[("BeNu", "uniform"), ("BeNg", "gaussian")])),
    F("BkNm", "monochromatic", Kind::Bool),
];

pub(super) fn from(d: &Descriptor) -> Mapped {
    match params(d) {
        Some(p) => step(COMMAND, p),
        None => Mapped::Unsupported { harmless: false },
    }
}

fn params(d: &Descriptor) -> Option<Value> {
    let mut p = Value::Object(fields_from(d, SETTINGS)?);
    if let Some(source) = get_enum(d, "BkDi") {
        p["depthMap"] = match source.as_str() {
            "BeIn" => json!("none"),
            "BeIt" => match get_enum(d, "BkDc")?.as_str() {
                "BeCt" => json!("transparency"),
                "BeCm" => json!("layerMask"),
                _ => return None,
            },
            "BeIa" => {
                let D::Integer(index) = d.get("BkDc")? else { return None };
                // The command reports a missing index against the document at playback.
                p["depthChannel"] = json!(index);
                json!("channel")
            }
            _ => return None,
        };
    }
    // The shared field reader accepts several numeric types and skips unreadable values.
    // Require every recorded key and type to survive, in any input order, before limiting radius.
    let encoded = to(COMMAND, &p)?;
    if d.items.len() != encoded.items.len() || !encoded.items.iter().all(|item| d.items.contains(item)) {
        return None;
    }
    // Playback refuses a value outside the command's schema, so limit each ranged setting to the
    // bounds the command itself applies. Rotation is left as recorded.
    for (key, max) in [("radius", 100.0), ("bladeCurvature", 100.0), ("brightness", 100.0), ("noise", 100.0), ("focalDistance", 255.0), ("threshold", 255.0)] {
        if let Some(value) = p.get(key) {
            p[key] = if value.is_f64() { json!(value.as_f64()?.clamp(0.0, max)) } else { json!(value.as_i64()?.clamp(0, max as i64)) };
        }
    }
    Some(p)
}

/// Steps the Lens Blur event can't write exactly (a seed, a channel given by name, a fractional
/// rotation, ...) are saved as PhotoCraft's own event, which keeps every setting, not refused.
pub(super) fn refused_stays_native(id: &str) -> bool {
    id == COMMAND
}

pub(super) fn to(_: &str, p: &Value) -> Option<Descriptor> {
    if !pixel_target(p)
        || p.as_object()?.keys().any(|key| !matches!(key.as_str(), "target" | "depthMap" | "depthChannel") && !SETTINGS.iter().any(|field| field.1 == key))
    {
        return None;
    }
    let mut d = desc("null");
    let source = p.get("depthMap");
    if source.is_none_or(|v| v != "channel") && p.get("depthChannel").is_some() {
        return None;
    }
    if let Some(source) = source {
        d = match source.as_str()? {
            "none" => d.with("BkDi", enm("BtDi", "BeIn")),
            "transparency" | "layerMask" => {
                let map = if source == "transparency" { "BeCt" } else { "BeCm" };
                d.with("BkDi", enm("BtDi", "BeIt")).with("BkDc", enm("BtDc", map))
            }
            "channel" => {
                let index = i32::try_from(p.get("depthChannel")?.as_i64()?).ok()?;
                d.with("BkDi", enm("BtDi", "BeIa")).with("BkDc", D::Integer(index))
            }
            _ => return None,
        };
    }
    fields_to(p, SETTINGS, d)
}
