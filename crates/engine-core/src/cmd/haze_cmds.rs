//! Filter › Clear Haze: clears haze, fog and thin smoke from the active pixel layer.
//!
//! It is RAW Develop's Dehaze (the dark channel prior of He, Sun and Tang) on its own, with
//! `amount` as its strength, so this adds no second haze algorithm. On a smart object it records a
//! smart filter whose stored params re-render it ([`apply_to_surface`]).

use photocraft_algo::camera_raw::{CameraRaw, DevelopInputs};
use photocraft_doc::Layer;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::lens_cmds;
use crate::{EngineError, Result, Session};

pub const CLEAR_HAZE: &str = "filter.clearHaze";

const LABEL: &str = "Clear Haze";

/// The RAW Develop settings for `p`: Dehaze at `amount`, everything else neutral. Stored smart
/// filters come back here without the command's range check, so `amount` is clamped.
fn settings(p: &Value) -> Result<CameraRaw> {
    let amount = p.get("amount").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(70.0).clamp(0.0, 100.0);
    let mut raw = json!({ "dehaze": amount });
    // The document's transfer curve, so the develop decodes the values as RAW Develop would.
    if let Some(gamma) = p.get("encodingGamma") {
        raw["encodingGamma"] = gamma.clone();
    }
    lens_cmds::raw_params(CLEAR_HAZE, &raw)
}

/// Refuses an `area` too large to develop, which RAW Develop's code returns unfiltered. Settings that
/// change nothing need no buffer, so any size passes with them.
fn check_size(cr: &CameraRaw, area: Rect) -> Result<()> {
    if cr.is_identity() || lens_cmds::raw_pixels(area).is_some() {
        return Ok(());
    }
    Err(EngineError::BadParams {
        cmd: CLEAR_HAZE.into(),
        msg: format!("the image is too large for Clear Haze ({}×{} px; max {} megapixels)", area.width(), area.height(), lens_cmds::MAX_RAW_PIXELS / 1_000_000),
    })
}

/// Re-renders a stored Clear Haze smart filter; `None` for other ids. Like a pixel layer, the object
/// is filtered outside the canvas too.
pub fn apply_to_surface(id: &str, params: &Value, surf: &Surface, canvas: Rect) -> Result<Option<Surface>> {
    if id != CLEAR_HAZE {
        return Ok(None);
    }
    let cr = settings(params)?;
    let area = canvas.union(&surf.content_bounds());
    check_size(&cr, area)?;
    Ok(Some(lens_cmds::camera_raw_surface(surf, area, &cr, &DevelopInputs::default())))
}

fn clear_haze(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    // The stored params carry the document's transfer curve, so a smart filter keeps it.
    let mut stored = json!({ "amount": p.get("amount").cloned().unwrap_or(json!(70)) });
    let gamma = lens_cmds::encoding_gamma(&d.doc);
    if gamma > 0.0 {
        stored["encodingGamma"] = json!((f64::from(gamma) * 1e4).round() / 1e4);
    }
    if let Some(layer) = p.get("layer") {
        stored["layer"] = layer.clone();
    }
    let cr = settings(&stored)?;
    // The develop works on the canvas plus the layer's content in one buffer.
    let id = crate::commands::layer_param(s, p)?;
    let area = d.doc.layer(id).and_then(Layer::surface).map_or(d.doc.bounds(), |sf| d.doc.bounds().union(&sf.content_bounds()));
    check_size(&cr, area)?;
    lens_cmds::run_filter(
        s,
        CLEAR_HAZE,
        LABEL,
        p,
        stored,
        false,
        false,
        move |surf, canvas| lens_cmds::camera_raw_surface(surf, canvas.union(&surf.content_bounds()), &cr, &DevelopInputs::default()),
        move |id, ms| json!({ "layer": id.0, "ms": ms }),
    )
}

/// A pixel layer or smart object in an RGB or Grayscale document, the modes RAW Develop takes.
fn enabled(s: &Session) -> std::result::Result<(), String> {
    // The mode first: rasterizing a type layer would not help in a document the filter can't edit.
    lens_cmds::raw_mode(s)?;
    crate::filters::has_filterable_layer(s)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CLEAR_HAZE,
        label: "Clear Haze…",
        menu: &["Filter"],
        shortcut: None,
        params: r##"{"amount":0..100=70,"layer":id?}"##,
        enabled,
        run: clear_haze,
        journal: true,
    }]
}

#[cfg(test)]
#[path = "haze_cmds_tests.rs"]
mod tests;
