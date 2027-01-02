//! Smart object interpolation (#12802): change the resampling a placed smart object is rendered with, after it was
//! placed. Without this explicit choice the object is drawn with General › Image Interpolation whenever it is drawn anew
//! (transformed, moved, its contents saved; #28338); with it, the choice wins. The command re-renders the placement from
//! the source, so it can change without a transform.

use photocraft_geom::Interpolation;

use super::filters::{smart, smart_mut};
use super::rendering::{refresh_or_fail_in, unapplied_filters};
use super::{EngineError, Result, Session, Value, bad, json, layer_param, other};
use crate::commands::check_all_unlocked;

const SET_INTERPOLATION: &str = "layer.smartObjects.setInterpolation";

/// The request's `interpolation`. Only the three samplers a smart object renders with; anything else is refused, not
/// read as Bicubic, so a misspelt name doesn't silently change the object.
fn requested(p: &Value) -> Result<Interpolation> {
    match p.get("interpolation") {
        Some(Value::String(name)) => match name.as_str() {
            "nearest" | "nearestNeighbor" => Ok(Interpolation::Nearest),
            "bilinear" => Ok(Interpolation::Bilinear),
            "bicubic" => Ok(Interpolation::Bicubic),
            unknown => Err(bad(SET_INTERPOLATION, format!("unknown interpolation \"{unknown}\"; use \"nearest\", \"bilinear\" or \"bicubic\""))),
        },
        Some(Value::Null) | None => Err(bad(SET_INTERPOLATION, "interpolation is required: \"nearest\", \"bilinear\" or \"bicubic\"")),
        Some(_) => Err(bad(SET_INTERPOLATION, "interpolation must be a string: \"nearest\", \"bilinear\" or \"bicubic\"")),
    }
}

/// The name the command takes and reports for `i`.
fn name(i: Interpolation) -> &'static str {
    match i {
        Interpolation::Nearest => "nearest",
        Interpolation::Bilinear => "bilinear",
        Interpolation::Bicubic | Interpolation::BicubicSmoother | Interpolation::BicubicSharper | Interpolation::BicubicAutomatic => "bicubic",
    }
}

/// `layer.smartObjects.setInterpolation`: stores the sampler and re-renders the object from its source in one undo
/// step. The same sampler again changes nothing and adds no History state. A smart object that can't be re-rendered
/// (contents that can't be read) refuses the step with nothing changed, as Reset Transform does.
pub(super) fn set_interpolation(s: &mut Session, p: &Value) -> Result<Value> {
    let interpolation = requested(p)?;
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let sm = smart(doc, id)?;
    let current = sm.interpolation;
    check_all_unlocked(doc, id)?;
    let out = json!({"layer": id.0, "interpolation": name(interpolation)});
    if current == Some(interpolation) {
        return Ok(out);
    }
    // Checked before the edit: a visible filter PhotoCraft doesn't have would be left out of the re-render, so the
    // step would replace the cache with pixels that lack its effect, as Reset Transform refuses.
    if let Some(filter) = unapplied_filters(sm).first() {
        return Err(other(format!("the {filter} smart filter is not supported, so the smart object can't be re-rendered with another interpolation")));
    }
    crate::jobs::edit_job(
        s,
        "Smart Object Interpolation",
        move |doc, _, ctx| {
            let mut l = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
            crate::transform_cmds::follow_redraw(doc, &mut l, interpolation)?;
            *doc.layer_mut(id).ok_or(EngineError::NoLayer(id))? = l;
            smart_mut(doc, id)?.interpolation = Some(interpolation);
            refresh_or_fail_in(doc, id, ctx)
        },
        move |()| out,
    )
}

#[cfg(test)]
#[path = "interpolation_tests.rs"]
mod tests;
