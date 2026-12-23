//! Filter › Reduce Glare: removes the veil of scattered light a bright light source lays over the
//! active pixel layer ([`photocraft_algo::glare`]). On a smart object it records a smart filter
//! whose stored params re-render it ([`apply_to_surface`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use photocraft_algo::glare;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::Layer;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::lens_cmds;
use crate::{EngineError, Result, Session};

pub const REDUCE_GLARE: &str = "filter.reduceGlare";

const LABEL: &str = "Reduce Glare";

/// What the filter found, shared between the worker that runs it and the command's result.
const UNKNOWN: u8 = 0;
const NO_SOURCE: u8 = 1;
const FOUND: u8 = 2;

/// `amount` as a 0..=1 strength. Stored smart filters come back here without the command's range
/// check, so it is clamped.
fn strength(p: &Value) -> f32 {
    p.get("amount").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(70.0).clamp(0.0, 100.0) as f32 / 100.0
}

/// Reduce Glare on `surf` over `area` (RGB / Gray via RGBA, at the surface's depth), and whether a
/// light source was found. An area too large to hold in one buffer is returned unchanged: the
/// command refuses it first.
fn glare_surface(surf: &Surface, area: Rect, amount: f32) -> (Surface, bool) {
    let Some(len) = lens_cmds::raw_pixels(area).filter(|_| !area.is_empty()) else { return (surf.clone(), false) };
    let fmt = surf.format();
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut px = vec![[0.0f32; 4]; len];
    surf.read_rgba_into(area, &mut px);
    if !glare::reduce(&mut px, w, h, amount, fmt.sample == SampleType::F32) {
        return (surf.clone(), false);
    }
    let n = fmt.channels();
    let orig = surf.read_region(area);
    let mut data = vec![0.0f32; w * h * n];
    for (i, (q, o)) in px.iter().zip(data.chunks_exact_mut(n)).enumerate() {
        from_rgba_into(&fmt, *q, o);
        if fmt.alpha {
            // Alpha is untouched.
            o[n - 1] = orig[i * n + n - 1];
        }
    }
    let mut out = surf.clone();
    out.write_region(area, &data);
    out.prune();
    (out, true)
}

/// Re-renders a stored Reduce Glare smart filter; `None` for other ids.
pub fn apply_to_surface(id: &str, params: &Value, surf: &Surface, canvas: Rect) -> Option<Surface> {
    (id == REDUCE_GLARE).then(|| glare_surface(surf, canvas, strength(params)).0)
}

fn reduce_glare(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let mut stored = json!({ "amount": p.get("amount").cloned().unwrap_or(json!(70)) });
    if let Some(layer) = p.get("layer") {
        stored["layer"] = layer.clone();
    }
    let amount = strength(&stored);
    // The filter measures the whole layer in one buffer: refuse an area it can't hold.
    let id = crate::commands::layer_param(s, p)?;
    let area = d.doc.layer(id).and_then(Layer::surface).map_or(d.doc.bounds(), |sf| d.doc.bounds().union(&sf.content_bounds()));
    if lens_cmds::raw_pixels(area).is_none() {
        return Err(EngineError::BadParams {
            cmd: REDUCE_GLARE.into(),
            msg: format!(
                "the image is too large for Reduce Glare ({}×{} px; max {} megapixels)",
                area.width(),
                area.height(),
                lens_cmds::MAX_RAW_PIXELS / 1_000_000
            ),
        });
    }
    let found = Arc::new(AtomicU8::new(UNKNOWN));
    let seen = Arc::clone(&found);
    lens_cmds::run_filter(
        s,
        REDUCE_GLARE,
        LABEL,
        p,
        stored,
        false,
        move |surf, canvas| {
            let (out, any) = glare_surface(surf, canvas.union(&surf.content_bounds()), amount);
            seen.store(if any { FOUND } else { NO_SOURCE }, Ordering::Relaxed);
            out
        },
        // Without a bright light source there is no glare to remove and the layer is unchanged:
        // the result says so. A smart object renders later, so it reports nothing either way.
        move |id, ms| match found.load(Ordering::Relaxed) {
            NO_SOURCE => json!({ "layer": id.0, "lightSource": false, "changed": false, "ms": ms }),
            FOUND => json!({ "layer": id.0, "lightSource": true, "changed": amount > 0.0, "ms": ms }),
            _ => json!({ "layer": id.0, "ms": ms }),
        },
    )
}

/// A pixel layer or smart object in an RGB or Grayscale document.
fn enabled(s: &Session) -> std::result::Result<(), String> {
    crate::filters::has_filterable_layer(s)?;
    let d = s.active().ok_or("no document open")?;
    match d.doc.mode {
        ColorMode::Rgb | ColorMode::Grayscale => Ok(()),
        m => Err(format!("Reduce Glare needs an RGB or Grayscale document (this one is {m:?})")),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: REDUCE_GLARE,
        label: "Reduce Glare…",
        menu: &["Filter"],
        shortcut: None,
        params: r##"{"amount":0..100=70,"layer":id?}"##,
        enabled,
        run: reduce_glare,
        journal: true,
    }]
}

#[cfg(test)]
#[path = "glare_cmds_tests.rs"]
mod tests;
