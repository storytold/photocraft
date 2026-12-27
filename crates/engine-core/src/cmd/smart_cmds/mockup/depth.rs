//! Local monocular inverse depth for surface mockups. The model runs once,
//! when the mockup is created. Dragging only samples the resulting map.

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ort::{session::Session, value::Tensor};
use photocraft_compose::Buffer;

use super::{Result, other};

const MODEL_PATH: &str = "PHOTOCRAFT_MOCKUP_DEPTH_MODEL";
const RUNTIME_PATH: &str = "ORT_DYLIB_PATH";
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

fn load(model: &Path) -> Result<Session> {
    let runtime = std::env::var_os(RUNTIME_PATH).ok_or_else(|| other("The mockup depth model needs the ONNX Runtime DLL."))?;
    ort::init_from(runtime).map_err(|e| other(format!("Could not load ONNX Runtime for the depth model: {e}")))?.commit();
    Session::builder()
        .and_then(|builder| Ok(builder.with_intra_threads(4)?))
        .and_then(|mut builder| builder.commit_from_file(model))
        .map_err(|e| other(format!("Could not open the mockup depth model: {e}")))
}

pub(super) fn estimate(base: &Buffer) -> Result<Option<(usize, usize, Vec<f32>)>> {
    let Some(model) = std::env::var_os(MODEL_PATH) else { return Ok(None) };
    static SESSION: OnceLock<Mutex<Option<Session>>> = OnceLock::new();
    let mut cached = SESSION.get_or_init(|| Mutex::new(None)).lock().unwrap_or_else(|e| e.into_inner());
    if cached.is_none() {
        *cached = Some(load(Path::new(&model))?);
    }
    let session = cached.as_mut().ok_or_else(|| other("The mockup depth model is unavailable."))?;

    let sw = base.rect.width() as usize;
    let sh = base.rect.height() as usize;
    let model_side = |side: usize| ((side * 37 + sw.max(sh) / 2) / sw.max(sh)).clamp(4, 37) * 14;
    let (w, h) = (model_side(sw), model_side(sh));
    let plane = w * h;
    let mut input = vec![0.0; 3 * plane];
    for y in 0..h {
        for x in 0..w {
            let x0 = x * sw / w;
            let y0 = y * sh / h;
            let x1 = ((x + 1) * sw / w).max(x0 + 1).min(sw);
            let y1 = ((y + 1) * sh / h).max(y0 + 1).min(sh);
            let count = ((x1 - x0) * (y1 - y0)) as f32;
            let mut rgb = [0.0; 3];
            for sy in y0..y1 {
                for pixel in &base.px[sy * sw + x0..sy * sw + x1] {
                    let alpha = pixel[3].clamp(0.0, 1.0);
                    for c in 0..3 {
                        rgb[c] += pixel[c].clamp(0.0, 1.0) * alpha + 0.5 * (1.0 - alpha);
                    }
                }
            }
            for c in 0..3 {
                input[c * plane + y * w + x] = (rgb[c] / count - MEAN[c]) / STD[c];
            }
        }
    }

    let tensor = Tensor::from_array(([1, 3, h, w], input)).map_err(|e| other(format!("Could not prepare the depth input: {e}")))?;
    let outputs = session.run(ort::inputs![tensor]).map_err(|e| other(format!("Could not estimate mockup depth: {e}")))?;
    let depth = outputs.get("predicted_depth").ok_or_else(|| other("The depth model did not return predicted_depth."))?;
    let (shape, samples) = depth.try_extract_tensor::<f32>().map_err(|e| other(format!("Could not read the inferred depth: {e}")))?;
    if shape.as_ref() != [1, h as i64, w as i64] || samples.len() != plane || samples.iter().any(|v| !v.is_finite()) {
        return Err(other("The depth model returned an invalid height map."));
    }

    // Percentiles prevent a few bright or transparent-border pixels from
    // flattening the useful range. Larger inverse depth is closer.
    let mut ordered = samples.to_vec();
    ordered.sort_unstable_by(f32::total_cmp);
    let low = ordered[plane / 50];
    let span = ordered[plane - 1 - plane / 50] - low;
    let (dw, dh) = (w.div_ceil(3), h.div_ceil(3));
    let mut height = Vec::with_capacity(dw * dh);
    for y in 0..dh {
        for x in 0..dw {
            let value = samples[(y * 3 + 1).min(h - 1) * w + (x * 3 + 1).min(w - 1)];
            height.push(if span > 1e-5 { ((value - low) / span).clamp(0.0, 1.0) } else { 0.5 });
        }
    }
    let height = photocraft_algo::matting::gaussian_blur(&height, dw, dh, 1.7);
    Ok(Some((dw, dh, height)))
}
