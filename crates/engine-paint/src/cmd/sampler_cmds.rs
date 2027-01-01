//! Color Sampler points (#1046): numbered colour readings pinned to canvas pixels and listed in
//! the Info panel, so a fixed position can be compared instead of chasing the live pointer.
//!
//! Points are per-document view state ([`crate::DocState::color_samplers`]): they belong to their
//! document and are discarded when it closes. Placing, moving and removing them records a
//! pixel-neutral History step. Each
//! point reads one composite pixel (no averaging); its RGB and CMYK values match the Info panel's
//! pointer readout (RGB 0–255 and colour-managed CMYK percentages, as in the Color Picker), and
//! its own readout is in the mode and range set for it (the `readout` module, #11735).

use craft_cms::convert::CmykConverter;
use photocraft_doc::Document;
use serde_json::{Value, json};

use photocraft_engine_core::sampler_readout::{SamplerMode, SamplerRange, SamplerReadout};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

mod readout;

/// Photoshop's Color Sampler limit: at most 10 points per document.
pub const MAX_SAMPLERS: usize = 10;

/// The refusal `view.colorSamplers.add` gives at [`MAX_SAMPLERS`], so a caller can tell it from
/// other failures.
pub fn limit_message() -> String {
    format!("Color Sampler limit reached: at most {MAX_SAMPLERS} points per document")
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

/// Colour-managed CMYK, in percent, as the Info panel shows it: the same conversion the Color
/// Picker uses (`photocraft_color::convert::rgb_to_cmyk`: the CMYK profile active on this thread,
/// else the built-in coated CMYK), so both panels agree (#8101). 32-bit samples can lie outside
/// 0..1, so each channel is clamped first (NaN reads as 0), like the RGB readout.
pub fn device_cmyk(r: f32, g: f32, b: f32) -> [i32; 4] {
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    photocraft_color::convert::rgb_to_cmyk([unit(r), unit(g), unit(b)]).map(|v| (unit(v) * 100.0).round() as i32)
}

/// The same working-CMYK conversion as the Color Picker. Native CMYK samples bypass it.
pub fn working_cmyk(s: &Session) -> CmykConverter {
    use crate::color_cmds::ColorExt;
    CmykConverter::new(s.color().working(photocraft_doc::ColorMode::Cmyk)).ok().unwrap_or_else(|| CmykConverter::coated().clone())
}

/// Only RGB readouts use this converter. Resolving a custom working ICC reads and parses its
/// file even when its transforms are cached, so native CMYK and the other unchanged modes must
/// skip the factory entirely. Keep the factory deferred until the document mode is known.
fn working_for_rgb(s: &Session, converter: impl FnOnce(&Session) -> CmykConverter) -> Option<CmykConverter> {
    (s.active()?.doc.mode == photocraft_doc::ColorMode::Rgb).then(|| converter(s))
}

/// CMYK percentages in an explicitly selected working space, with the readout's channel clamps.
pub fn device_cmyk_in(converter: &CmykConverter, rgb: [f32; 3]) -> [i32; 4] {
    let unit = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    converter.from_srgb(rgb.map(unit)).map(|v| (unit(v) * 100.0).round() as i32)
}

/// The Info-panel values for a sample point at document pixel `pos`: composite RGB 0–255 and
/// colour-managed CMYK percentages (the document's CMYK profile when it has one), averaged over
/// the `size` × `size` box of document pixels centred on it (#11732: the Sample Size the Color
/// Sampler shares with the Eyedropper; 1 is Point Sample). The box is in document pixels, so the
/// zoom never changes it. Bitmap and Multichannel documents were not measured, so they keep the
/// Point Sample reading at every size.
pub fn readout(doc: &Document, pos: [f64; 2], size: u32) -> ([i32; 3], [i32; 4]) {
    let sample = sample(doc, pos, size, None);
    (sample.rgb(), sample.cmyk)
}

/// How points are read: the Sample Size and the spaces of the session's Color Settings.
struct Reader {
    size: u32,
    /// The working CMYK, for an RGB document.
    working: Option<CmykConverter>,
    /// What the composite RGB is described by; only there when a point reads Lab.
    profile: Option<std::sync::Arc<craft_cms::Profile>>,
}

impl Reader {
    fn new(s: &Session, size: u32, readouts: &[SamplerReadout]) -> Self {
        use crate::color_cmds::ColorExt;
        let profile = s.active().filter(|_| readouts.iter().any(|r| r.mode == SamplerMode::Lab)).map(|st| {
            // An automation session may not read a working space that is a file: it gets the built-in one.
            if s.authorize.is_some() && s.color().untagged_reads_file(&st.doc) {
                crate::color_cmds::composite_profile(&st.doc)
            } else {
                s.color().composite_profile(&st.doc)
            }
        });
        Self { size, working: working_for_rgb(s, working_cmyk), profile }
    }
}

/// The colour under a point, from which its readouts are made.
struct Sample {
    /// Straight-alpha composite RGB.
    rgba: [f32; 4],
    /// Percent.
    cmyk: [i32; 4],
}

impl Sample {
    fn rgb(&self) -> [i32; 3] {
        [0, 1, 2].map(|i| (self.rgba[i].clamp(0.0, 1.0) * 255.0).round() as i32)
    }

    /// The composite RGB before it is rounded to levels. JSON has no infinity or NaN: an infinite channel reads as the
    /// largest finite value of its sign, NaN as 0.
    fn composite(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| if self.rgba[i].is_nan() { 0.0 } else { self.rgba[i].clamp(f32::MIN, f32::MAX) })
    }
}

fn sample(doc: &Document, pos: [f64; 2], size: u32, working: Option<&CmykConverter>) -> Sample {
    use crate::sample_cmds::{SampleLayers, sample_cmyk_at, sample_color};
    use photocraft_color::ColorMode;

    let size = if matches!(doc.mode, ColorMode::Bitmap | ColorMode::Multichannel) { 1 } else { size };

    let rgba = sample_color(doc, None, pos[0], pos[1], size, SampleLayers::All);

    let cmyk = if doc.mode == ColorMode::Cmyk {
        sample_cmyk_at(doc, None, pos[0], pos[1], size, None, SampleLayers::All)
            .map(|inks| inks.map(|v| (v.clamp(0.0, 1.0) * 100.0).round() as i32))
            .unwrap_or_else(|| {
                photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || device_cmyk(rgba[0], rgba[1], rgba[2]))
            })
    } else if let Some(working) = working.filter(|_| doc.mode == ColorMode::Rgb) {
        device_cmyk_in(working, [rgba[0], rgba[1], rgba[2]])
    } else {
        photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || device_cmyk(rgba[0], rgba[1], rgba[2]))
    };

    Sample { rgba, cmyk }
}

/// One point as the list command reports it, in its own `readout`.
fn point_json(doc: &Document, index: usize, pos: [f64; 2], reader: &Reader, readout: SamplerReadout) -> Value {
    let sample = sample(doc, pos, reader.size, reader.working.as_ref());
    json!({
        "index": index,
        "number": index + 1,
        "position": [pos[0], pos[1]],
        "rgb": sample.rgb(),
        "composite": sample.composite(),
        "cmyk": sample.cmyk,
        "mode": readout.mode,
        "range": readout.range.bits(),
        "readout": readout::reading(doc, pos, &sample, reader, readout),
    })
}

fn coord(cmd: &str, p: &Value, key: &str) -> Result<f64> {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, format!("`{key}` must be a finite number (document pixels)")))
}

/// The centre of the pixel a point at document coordinate `(x, y)` sits on, if it is inside the
/// canvas: the click's fractional position snaps to the middle of the pixel it lands on, so a
/// click anywhere in pixel 199,149 stores 199.5,149.5, as in Photoshop (#11725). The readout
/// floors it back to that pixel.
fn pixel(doc: &Document, x: f64, y: f64) -> Option<[f64; 2]> {
    let (px, py) = (x.floor(), y.floor());
    if px < f64::from(i32::MIN) || px > f64::from(i32::MAX) || py < f64::from(i32::MIN) || py > f64::from(i32::MAX) {
        return None;
    }
    doc.bounds().contains(px as i32, py as i32).then_some([px + 0.5, py + 0.5])
}

fn index_param(cmd: &str, p: &Value) -> Result<usize> {
    p.get("index").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad(cmd, "pass `index` (0-based)"))
}

/// Validate the edit against a copy of the point list before touching History, so failed
/// commands leave the points, Undo and Redo intact. `dropped` is the sampler the edit takes out.
fn change(s: &mut Session, label: &str, dropped: Option<usize>, f: impl FnOnce(&Document, &mut Vec<[f64; 2]>) -> Result<Value>) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let mut points = st.color_samplers.clone();
    let result = f(&st.doc, &mut points)?;
    s.edit_color_samplers(label, points, dropped)?;
    Ok(result)
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.add";
    let x = coord(CMD, p, "x")?;
    let y = coord(CMD, p, "y")?;
    let size = crate::sample_cmds::size_param(CMD, p)?;
    let reader = Reader::new(s, size, &[]);
    change(s, "New Color Sampler", None, |doc, points| {
        let pos = pixel(doc, x, y).ok_or_else(|| EngineError::Other("the sample point is outside the canvas".into()))?;
        if points.len() >= MAX_SAMPLERS {
            return Err(EngineError::Other(limit_message()));
        }
        let i = points.len();
        points.push(pos);
        Ok(json!({"index": i, "count": points.len(), "point": point_json(doc, i, pos, &reader, SamplerReadout::default())}))
    })
}

fn move_point(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.move";
    let i = index_param(CMD, p)?;
    let x = coord(CMD, p, "x")?;
    let y = coord(CMD, p, "y")?;
    let size = crate::sample_cmds::size_param(CMD, p)?;
    let readout = s.active().map(|st| st.sampler_readout(i)).unwrap_or_default();
    let reader = Reader::new(s, size, &[readout]);
    change(s, "Drag Color Sampler", None, |doc, points| {
        let n = points.len();
        let point = points.get_mut(i).ok_or_else(|| bad(CMD, format!("no sample point {i} (the document has {n})")))?;
        let pos = pixel(doc, x, y).ok_or_else(|| EngineError::Other("the sample point is outside the canvas".into()))?;
        *point = pos;
        Ok(json!({"index": i, "point": point_json(doc, i, pos, &reader, readout)}))
    })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.delete";
    let i = index_param(CMD, p)?;
    change(s, "Delete Color Sampler", Some(i), |_, points| {
        let n = points.len();
        if i >= n {
            return Err(bad(CMD, format!("no sample point {i} (the document has {n})")));
        }
        points.remove(i);
        Ok(json!({"deleted": 1, "remaining": points.len()}))
    })
}

fn clear(s: &mut Session, _p: &Value) -> Result<Value> {
    if s.active().ok_or(EngineError::NoDocument)?.color_samplers.is_empty() {
        return Ok(json!({"deleted": 0, "remaining": 0}));
    }
    change(s, "Delete Color Sampler", None, |_, points| {
        let n = points.len();
        points.clear();
        Ok(json!({"deleted": n, "remaining": 0}))
    })
}

fn set_readout(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "view.colorSamplers.setReadout";
    let i = index_param(CMD, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let n = st.color_samplers.len();
    if i >= n {
        return Err(bad(CMD, format!("no sample point {i} (the document has {n})")));
    }
    let mut readout = st.sampler_readout(i);
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let (mode, range) = (given("mode"), given("range"));
    if mode.is_none() && range.is_none() {
        return Err(bad(CMD, "pass `mode`, `range` or both"));
    }
    if let Some(mode) = mode {
        readout.mode = serde_json::from_value::<SamplerMode>(mode.clone()).map_err(|_| bad(CMD, format!("unknown `mode` {mode}")))?;
    }
    if let Some(range) = range {
        readout.range = range.as_u64().and_then(SamplerRange::from_bits).ok_or_else(|| bad(CMD, "`range` must be 8, 16 or 32"))?;
    }
    s.set_sampler_readout(i, readout)?;
    Ok(json!({"index": i, "mode": readout.mode, "range": readout.range.bits()}))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let size = crate::sample_cmds::size_param("view.colorSamplers.list", p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    readouts(s, &st.color_samplers, size)
}

/// `view.colorSamplers.list`'s answer for `points` instead of the document's own: what the Info
/// panel shows while a drag carries a point that is not placed yet.
pub fn readouts(s: &Session, points: &[[f64; 2]], size: u32) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let modes: Vec<_> = (0..points.len()).map(|i| st.sampler_readout(i)).collect();
    let reader = Reader::new(s, size, &modes);
    let samplers: Vec<_> = points.iter().zip(modes).enumerate().map(|(i, (p, readout))| point_json(&st.doc, i, *p, &reader, readout)).collect();
    Ok(json!({"max": MAX_SAMPLERS, "size": size, "samplers": samplers}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "view.colorSamplers.add",
            label: "Add Color Sampler",
            menu: &[],
            shortcut: None,
            params: r##"{"x":f64,"y":f64,"size":1|3|5|11|31|51|101|"point"=1 (the Sample Size the readout averages over, in document pixels)} → the new point {index, number, position, rgb, composite, cmyk, mode, range, readout}; errors at the 10-point limit or off the canvas"##,
            enabled: has_doc,
            run: add,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.move",
            label: "Move Color Sampler",
            menu: &[],
            shortcut: None,
            params: r##"{"index":n,"x":f64,"y":f64,"size":1|3|5|11|31|51|101|"point"=1}"##,
            enabled: has_doc,
            run: move_point,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.delete",
            label: "Delete Color Sampler",
            menu: &[],
            shortcut: None,
            params: r##"{"index":n}"##,
            enabled: has_doc,
            run: delete,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.clear",
            label: "Clear Color Samplers",
            menu: &[],
            shortcut: None,
            params: "{}",
            enabled: has_doc,
            run: clear,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.list",
            label: "Color Samplers",
            menu: &[],
            shortcut: None,
            params: r##"{"size":1|3|5|11|31|51|101|"point"=1 (Sample Size: each readout is the size × size average of document pixels around the point)} → {max, size, samplers:[{index, number, position, rgb (levels 0–255), composite (the unrounded composite RGB; an infinite channel reads as the largest finite value of its sign, NaN as 0), cmyk, mode, range, readout:{space, values}}]}; `readout` is the colour in the mode and range set for that sampler, as the Info panel shows it: percent and degrees as whole numbers, two hex digits as text for Web Color"##,
            enabled: has_doc,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "view.colorSamplers.setReadout",
            label: "Color Sampler Readout",
            menu: &[],
            shortcut: None,
            params: r##"{"index":n,"mode":"actual|proof|gray|rgb|web|hsb|hsl|cmyk|lab|totalInk"?,"range":8|16|32?} → {index, mode, range}; how that sampler reads in the Info panel (a new one: actual, 8); 16 is 0-32768 and 32 is 0.0-1.0 (above 1 for the brighter values of a 32-bit document), both for RGB and Grayscale values only; no History step"##,
            enabled: has_doc,
            run: set_readout,
            journal: false,
        },
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pixel_centre_tests;

#[cfg(test)]
mod sample_size_tests;

#[cfg(test)]
mod non_rgb_converter_tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod readout_mode_tests;
