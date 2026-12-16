//! Smart object interpolation (#12802): change the resampling a placed smart object is rendered with, after it was
//! placed. Free Transform records it when a request names one (`edit.transform`'s `interpolation`); this command sets
//! it on its own and re-renders the placement from the source, so the choice can change without a transform.

use photocraft_geom::Interpolation;

use super::filters::{smart, smart_mut};
use super::rendering::refresh_or_fail_in;
use super::{EngineError, Result, Session, Value, bad, json, layer_param, other};

const SET_INTERPOLATION: &str = "layer.smartObjects.setInterpolation";

/// The request's `interpolation`. Only the three samplers a smart object renders with; anything else is refused, not
/// read as Bicubic, so a misspelt name doesn't silently change the object.
fn requested(p: &Value) -> Result<Interpolation> {
    match p.get("interpolation").and_then(Value::as_str) {
        Some("nearest" | "nearestNeighbor") => Ok(Interpolation::Nearest),
        Some("bilinear") => Ok(Interpolation::Bilinear),
        Some("bicubic") => Ok(Interpolation::Bicubic),
        Some(unknown) => Err(bad(SET_INTERPOLATION, format!("unknown interpolation \"{unknown}\"; use \"nearest\", \"bilinear\" or \"bicubic\""))),
        None => Err(bad(SET_INTERPOLATION, "interpolation is required: \"nearest\", \"bilinear\" or \"bicubic\"")),
    }
}

/// The name the command takes and reports for `i`.
fn name(i: Interpolation) -> &'static str {
    match i {
        Interpolation::Nearest => "nearest",
        Interpolation::Bilinear => "bilinear",
        Interpolation::Bicubic => "bicubic",
    }
}

/// `layer.smartObjects.setInterpolation`: stores the sampler and re-renders the object from its source in one undo
/// step. The same sampler again changes nothing and adds no History state. A smart object that can't be re-rendered
/// (contents that can't be read) refuses the step with nothing changed, as Reset Transform does.
pub(super) fn set_interpolation(s: &mut Session, p: &Value) -> Result<Value> {
    let interpolation = requested(p)?;
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let current = smart(doc, id)?.interpolation;
    if layer.locks.all {
        return Err(other(format!("layer \"{}\" is locked", layer.name)));
    }
    let out = json!({"layer": id.0, "interpolation": name(interpolation)});
    if current == Some(interpolation) {
        return Ok(out);
    }
    crate::jobs::edit_job(
        s,
        "Smart Object Interpolation",
        move |doc, _, ctx| {
            smart_mut(doc, id)?.interpolation = Some(interpolation);
            refresh_or_fail_in(doc, id, ctx)
        },
        move |()| out,
    )
}

#[cfg(test)]
#[path = "interpolation_tests.rs"]
mod tests;
