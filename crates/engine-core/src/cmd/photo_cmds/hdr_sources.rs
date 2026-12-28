//! Merge to HDR Pro's sources as the dialogs before the merge see them (#14013): their size, the exposure their EXIF
//! gives, how bright they are and a small preview. Manually Set EV opens when a source has no exposure data, shows the
//! images brightest first and hands its values to the merge through the unchanged `exposures` param.

use super::{bad, load_sources};
use crate::{EngineError, Result, Session};
use photocraft_algo::exif::CameraInfo;
use photocraft_geom::Rect;
use serde_json::json;

const CMD: &str = "file.automate.mergeToHdrPro";
/// The longest side a preview may ask for.
const MAX_PREVIEW_SIDE: usize = 1024;

/// One source of a merge, read before the merge.
#[derive(Clone, Debug, PartialEq)]
pub struct HdrSource {
    /// The file name.
    pub name: String,
    /// Pixel size.
    pub width: usize,
    pub height: usize,
    /// The exposure the file's EXIF gives, as an EV (`log2` of the exposure factor the merge uses); `None` without
    /// exposure data.
    pub exif_ev: Option<f64>,
    /// Mean luminance in 0..1 over the preview's samples: the order Manually Set EV shows the images in.
    pub brightness: f64,
    /// The preview: `preview_width` × `preview_height` RGBA, 8 bits per channel.
    pub preview: Vec<u8>,
    pub preview_width: usize,
    pub preview_height: usize,
}

/// The EV of an exposure time (seconds), f-number and ISO, converted as the merge converts EXIF exposure data
/// (`CameraInfo::exposure_factor`): higher is brighter. `None` for values that give no positive, finite exposure.
pub fn ev_of(exposure_time: f64, f_number: f64, iso: f64) -> Option<f64> {
    if !(exposure_time.is_finite() && f_number.is_finite() && iso.is_finite()) || exposure_time <= 0.0 || f_number <= 0.0 || iso <= 0.0 {
        return None;
    }
    let info = CameraInfo { exposure_time: Some(exposure_time), f_number: Some(f_number), iso: Some(iso), ..CameraInfo::default() };
    info.exposure_factor().filter(|f| f.is_finite() && *f > 0.0).map(f64::log2).filter(|ev| ev.is_finite())
}

/// Whether `p` stores linear values: an RGB matrix profile or a gray profile with identity curves.
fn is_linear(p: &craft_cms::Profile) -> bool {
    use craft_cms::{ColorSpace, Curve};
    match p.color_space {
        ColorSpace::Rgb => p.is_matrix_shaper() && p.trc.as_ref().is_some_and(|t| t.iter().all(Curve::is_identity)),
        ColorSpace::Gray => p.gray_trc.as_ref().is_some_and(Curve::is_identity),
        _ => false,
    }
}

/// Reads the merge's sources `paths` with previews whose longer side is at most `preview_side` (1..=1024). Refuses
/// fewer than two sources and sources of different sizes with the merge's own messages.
pub fn hdr_sources(s: &Session, paths: &[String], preview_side: usize) -> Result<Vec<HdrSource>> {
    if paths.len() < 2 {
        return Err(bad(CMD, "Merge to HDR Pro needs two or more exposures"));
    }
    let side = preview_side.clamp(1, MAX_PREVIEW_SIDE);
    let (srcs, _, icc) = load_sources(s, &json!({ "paths": paths }), CMD, None)?;
    // Linear sources (OpenEXR, Radiance HDR) are shown sRGB-encoded, as the canvas shows them; encoded ones as they are.
    let linear = icc.as_deref().and_then(|bytes| craft_cms::Profile::parse(bytes).ok()).is_some_and(|p| is_linear(&p));
    if srcs.len() < 2 {
        return Err(bad(CMD, "Merge to HDR Pro needs two or more exposures"));
    }
    let (w, h) = (srcs[0].w, srcs[0].h);
    if srcs.iter().any(|src| src.w != w || src.h != h) {
        return Err(EngineError::Other("Images to be merged must be the same size".into()));
    }
    let scale = (side as f64 / w.max(h).max(1) as f64).min(1.0);
    let pw = ((w as f64 * scale).round() as usize).max(1);
    let ph = ((h as f64 * scale).round() as usize).max(1);
    let mut row = vec![[0.0f32; 4]; w];
    let out = srcs
        .into_iter()
        .map(|src| {
            let mut preview = Vec::with_capacity(pw.saturating_mul(ph).saturating_mul(4));
            let mut sum = 0.0f64;
            for py in 0..ph {
                let y = (py * h / ph).min(h.saturating_sub(1)) as i32;
                src.surf.read_rgba_into(Rect::new(0, y, w as i32, y + 1), &mut row);
                for px in 0..pw {
                    let x = (px * w / pw).min(w.saturating_sub(1));
                    let p = row.get(x).copied().unwrap_or_default();
                    let c = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
                    let (r, g, b, a) = (c(p[0]), c(p[1]), c(p[2]), c(p[3]));
                    sum += f64::from(0.2126 * r + 0.7152 * g + 0.0722 * b);
                    let shown = |v: f32| if linear { photocraft_color::convert::linear_to_srgb(v) } else { v };
                    preview.extend([shown(r), shown(g), shown(b), a].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
                }
            }
            let exif_ev = src.exif.exposure_factor().filter(|f| f.is_finite() && *f > 0.0).map(f64::log2);
            HdrSource { name: src.name, width: w, height: h, exif_ev, brightness: sum / (pw * ph) as f64, preview, preview_width: pw, preview_height: ph }
        })
        .collect();
    Ok(out)
}

#[cfg(test)]
#[path = "hdr_sources_tests.rs"]
mod hdr_sources_tests;
