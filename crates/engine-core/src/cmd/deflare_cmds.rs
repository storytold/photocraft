//! Filter › Reduce Lens Flare: fades lens ghosts and streaks inside the selection on the active
//! pixel layer ([`photocraft_algo::deflare`]). The selection says where the flare is, so the
//! filter needs one, and it can't run as a smart filter: a stored smart filter re-renders from
//! its params alone, without the selection.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use photocraft_algo::deflare;
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::LayerContent;
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::lens_cmds;
use crate::{EngineError, Result, Session};

pub const REDUCE_LENS_FLARE: &str = "filter.reduceLensFlare";

const LABEL: &str = "Reduce Lens Flare";

/// What the filter did, shared between the worker that runs it and the command's result.
const UNKNOWN: u8 = 0;
const UNCHANGED: u8 = 1;
const CHANGED: u8 = 2;

/// `amount` as a 0..=1 strength.
fn strength(p: &Value) -> f32 {
    p.get("amount").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(100.0).clamp(0.0, 100.0) as f32 / 100.0
}

fn diagonal(canvas: Rect) -> f32 {
    (canvas.width() as f32).hypot(canvas.height() as f32)
}

/// What the filter reads for a selection with these `bounds`: them and the background around them.
fn read_area(bounds: Rect, canvas: Rect) -> Rect {
    bounds.inflate(deflare::reach(diagonal(canvas))).intersect(&canvas)
}

/// The bytes a run that reads `area` allocates at most: its pixels, the coverage and
/// [`deflare::reduce`]'s planes come to 27 values a pixel, the blurs and the coarser levels of the
/// fill to less than 5 more.
fn working_bytes(area: Rect) -> u64 {
    (area.width() as u64 * area.height() as u64).saturating_mul(32 * size_of::<f32>() as u64)
}

/// Reduce Lens Flare on `surf` inside `sel`, within `canvas` (RGB / Gray via RGBA, at the
/// surface's depth), and whether it changed anything. `curve` is the document's transfer curve
/// ([`lens_cmds::encoding_gamma`]). Only the selection's bounds and the background around them are
/// read.
fn deflare_surface(surf: &Surface, sel: &Surface, canvas: Rect, amount: f32, curve: f32) -> (Surface, bool) {
    let bounds = sel.content_bounds().intersect(&canvas);
    if bounds.is_empty() {
        return (surf.clone(), false);
    }
    let diag = diagonal(canvas);
    let area = read_area(bounds, canvas);
    let Some(len) = lens_cmds::raw_pixels(area) else { return (surf.clone(), false) };
    let fmt = surf.format();
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut px = vec![[0.0f32; 4]; len];
    surf.read_rgba_into(area, &mut px);
    let coverage: Vec<f32> = (0..len).map(|i| sel.sample_channel(area.x0 + (i % w) as i32, area.y0 + (i / w) as i32, 0)).collect();
    // 32-bit values are linear light, whatever the document's profile.
    let gamma = if fmt.sample == SampleType::F32 { 1.0 } else { curve };
    if !deflare::reduce(&mut px, &coverage, w, h, diag, amount, gamma) || amount == 0.0 {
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
    // Compared as stored, so a difference too small for the document's depth is no change.
    if out.read_region(area) == orig {
        return (surf.clone(), false);
    }
    out.prune();
    (out, true)
}

fn reduce_lens_flare(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let refuse = |msg: &str| EngineError::BadParams { cmd: REDUCE_LENS_FLARE.into(), msg: msg.into() };
    let sel = d
        .doc
        .selection
        .clone()
        .filter(|sel| !sel.content_bounds().is_empty())
        .ok_or_else(|| refuse("select the flare first: Reduce Lens Flare works inside the selection"))?;
    let bounds = sel.content_bounds().intersect(&d.doc.bounds());
    let area = read_area(bounds, d.doc.bounds());
    if lens_cmds::raw_pixels(area).is_none() {
        return Err(refuse(&format!(
            "the selection is too large for Reduce Lens Flare ({}×{} px; max {} megapixels)",
            bounds.width(),
            bounds.height(),
            lens_cmds::MAX_RAW_PIXELS / 1_000_000
        )));
    }
    let mut stored = json!({ "amount": p.get("amount").cloned().unwrap_or(json!(100)) });
    if let Some(layer) = p.get("layer") {
        stored["layer"] = layer.clone();
    }
    let amount = strength(&stored);
    let curve = lens_cmds::encoding_gamma(&d.doc);
    let state = Arc::new(AtomicU8::new(UNKNOWN));
    let seen = Arc::clone(&state);
    lens_cmds::run_filter(
        s,
        REDUCE_LENS_FLARE,
        LABEL,
        p,
        stored,
        false,
        false,
        working_bytes(area),
        move |surf, canvas| {
            let (out, changed) = deflare_surface(surf, &sel, canvas, amount, curve);
            seen.store(if changed { CHANGED } else { UNCHANGED }, Ordering::Relaxed);
            out
        },
        // A selection with no opaque pixels around it leaves nothing to tell the flare from the
        // background, and the layer is unchanged: the result says so.
        move |id, ms| match state.load(Ordering::Relaxed) {
            UNCHANGED => json!({ "layer": id.0, "changed": false, "ms": ms }),
            CHANGED => json!({ "layer": id.0, "changed": true, "ms": ms }),
            _ => json!({ "layer": id.0, "ms": ms }),
        },
    )
}

/// A selection, and a pixel layer in an RGB or Grayscale document. A layer the command names is
/// the active one while this runs, so a named smart object is refused here too.
fn enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    // Before the layer: a type layer is not worth rasterizing while nothing is selected.
    if d.doc.selection.is_none() {
        return Err("select the flare first: Reduce Lens Flare works inside the selection".into());
    }
    // And before it too: rasterizing would not help in a document the filter can't edit.
    if !matches!(d.doc.mode, ColorMode::Rgb | ColorMode::Grayscale) {
        return Err(format!("Reduce Lens Flare needs an RGB or Grayscale document (this one is {:?})", d.doc.mode));
    }
    match d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Smart(_)) => {
            Err("Reduce Lens Flare needs a pixel layer: it can't be kept as a smart filter, so rasterize the smart object first".into())
        }
        // Its own wording, so the menu offers to rasterize a type layer but not to convert it.
        Some(other) if !matches!(other, LayerContent::Raster(_)) => {
            Err(format!("Reduce Lens Flare needs a pixel layer (active layer is {} {} layer)", other.article(), other.kind_name()))
        }
        _ => crate::filters::has_filterable_layer(s),
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: REDUCE_LENS_FLARE,
        label: "Reduce Lens Flare…",
        menu: &["Filter"],
        shortcut: None,
        params: r##"{"amount":0..100=100,"layer":id?}"##,
        enabled,
        run: reduce_lens_flare,
        journal: true,
    }]
}

#[cfg(test)]
#[path = "deflare_cmds_tests.rs"]
mod tests;
