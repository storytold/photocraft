//! Filter › Lens Correction, Filter › Adaptive Wide Angle, Filter › Camera Raw Filter and
//! File › Automate › Lens Correction (the batch twin).
//!
//! Lens Correction and Adaptive Wide Angle process the whole pixel layer. RAW Develop and targeted
//! colour channels respect the selection. On a smart object the filters record a smart filter whose params are fully resolved (EXIF-derived values are
//! written into them), so re-rendering is deterministic. Algorithms: [`photocraft_algo::lens`],
//! [`photocraft_algo::wideangle`], [`photocraft_algo::camera_raw`].

use photocraft_algo::camera_raw::{self, CameraRaw};
use photocraft_algo::exif;
use photocraft_algo::lens::{self, EdgeMode, LensCorrection};
use photocraft_algo::transform::Interp;
use photocraft_algo::wideangle::{self, WideAngle};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, SmartFilter};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::photo_cmds::Stopwatch;
use crate::{EngineError, Result, Session};

pub const LENS: &str = "filter.lensCorrection";
pub const WIDE: &str = "filter.adaptiveWideAngle";
pub const RAW: &str = "filter.cameraRaw";
/// Set on a [`RAW`] call that is part of opening a raw file: Last Filter skips it (#27219). It
/// stays with the journal entry, also when the filter lands later as a background job.
pub const OPEN_DEVELOP: &str = "_openDevelop";
pub const LENS_BATCH: &str = "file.automate.lensCorrection";

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn num(p: &Value, k: &str, d: f64) -> f64 {
    p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(d)
}

fn flag(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}

// ---------- params ----------

/// The largest Lens Correction Scale (percent) a user sets.
const MAX_USER_SCALE: f64 = 150.0;

/// Private Smart Filter key: a Scale Auto Scale resolved past what a user sets. The filter's
/// re-renders and edits take a Scale up to it.
pub const RESOLVED_SCALE: &str = "_resolvedScale";

/// The largest Scale Lens Correction takes, given the [`RESOLVED_SCALE`] its params record.
pub fn scale_limit(resolved: Option<&Value>) -> f64 {
    resolved.and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(MAX_USER_SCALE).clamp(MAX_USER_SCALE, lens::MAX_SCALE)
}

/// Lens Correction settings from params; `exif` resolves `"profile":"auto"`. `mode` is the colour
/// mode of the pixels to correct (Auto Scale depends on it).
pub fn lens_params(cmd: &str, p: &Value, frame: Rect, mode: ColorMode, info: Option<&exif::CameraInfo>) -> Result<LensCorrection> {
    lens_params_with_profile(cmd, p, frame, mode, info, None)
}

fn lens_params_with_profile(
    cmd: &str,
    p: &Value,
    frame: Rect,
    mode: ColorMode,
    info: Option<&exif::CameraInfo>,
    resolved: Option<&lens::LensProfile>,
) -> Result<LensCorrection> {
    let mut lc = LensCorrection {
        correct_distortion: flag(p, "correctDistortion", true),
        correct_vignette: flag(p, "correctVignette", true),
        correct_ca: flag(p, "correctCA", true),
        distortion: num(p, "distortion", 0.0).clamp(-100.0, 100.0),
        red_cyan: num(p, "redCyan", 0.0).clamp(-100.0, 100.0),
        green_magenta: num(p, "greenMagenta", 0.0).clamp(-100.0, 100.0),
        blue_yellow: num(p, "blueYellow", 0.0).clamp(-100.0, 100.0),
        vignette_amount: num(p, "vignetteAmount", 0.0).clamp(-100.0, 100.0),
        vignette_midpoint: num(p, "vignetteMidpoint", 50.0).clamp(0.0, 100.0),
        vertical: num(p, "vertical", 0.0).clamp(-100.0, 100.0),
        horizontal: num(p, "horizontal", 0.0).clamp(-100.0, 100.0),
        angle: num(p, "angle", 0.0),
        scale: num(p, "scale", 100.0).clamp(50.0, scale_limit(p.get(RESOLVED_SCALE))),
        ..Default::default()
    };
    lc.edge = match p.get("edge").and_then(Value::as_str).unwrap_or("transparency") {
        "transparency" => EdgeMode::Transparency,
        "edgeExtension" | "extension" => EdgeMode::Extension,
        "black" => EdgeMode::Color([0.0, 0.0, 0.0, 1.0]),
        "white" => EdgeMode::Color([1.0, 1.0, 1.0, 1.0]),
        "background" | "color" => EdgeMode::Color(crate::commands::color_param(cmd, p, "edgeColor", [0.0, 0.0, 0.0, 1.0])?),
        other => return Err(bad(cmd, format!("unknown edge `{other}` (transparency|edgeExtension|black|white|color)"))),
    };
    lc.profile = match resolved {
        Some(profile) => Some(profile.clone()),
        None => lens_profile(cmd, p, info)?,
    };
    if let Some(Value::Array(line)) = p.get("straighten") {
        let pt = |v: &Value| -> Option<[f64; 2]> { Some([v.get(0)?.as_f64()?, v.get(1)?.as_f64()?]) };
        let (Some(a), Some(b)) = (line.first().and_then(pt), line.get(1).and_then(pt)) else {
            return Err(bad(cmd, "`straighten` is [[x0,y0],[x1,y1]]"));
        };
        lc.angle += lens::straighten_angle(a, b);
    }
    if flag(p, "autoScale", false) {
        lc.scale = lens::auto_scale(&lc, frame, mode);
    }
    Ok(lc)
}

/// Resolve a user profile once. Smart filters store the parsed calibration, so replay never
/// depends on a profile file still existing or having the same contents.
fn lens_profile(cmd: &str, p: &Value, info: Option<&exif::CameraInfo>) -> Result<Option<lens::LensProfile>> {
    // Underscore keys are private saved-filter data, admitted by the engine bookkeeping contract.
    if let Some(value) = p.get("_lcpProfile") {
        if value.get("name").and_then(Value::as_str).is_some_and(|name| name.len() > photocraft_algo::lcp::MAX_BYTES) {
            return Err(bad(cmd, "lens profile name is too large"));
        }
        let profile: photocraft_algo::lcp::Profile =
            serde::Deserialize::deserialize(value).map_err(|e| bad(cmd, format!("invalid resolved lens profile: {e}")))?;
        profile.validate().map_err(|e| bad(cmd, e))?;
        return Ok(Some(lens::LensProfile { name: profile.name.clone(), lcp: Some(profile), ..Default::default() }));
    }
    if p.get("matchBestProfile").and_then(Value::as_bool) == Some(true) {
        return Ok(profile_focal(cmd, &json!({"profile": "auto"}), info)?.map(lens::generic_profile));
    }
    if let Some(value) = p.get("matchBestProfile")
        && !value.is_boolean()
    {
        return Err(bad(cmd, "matchBestProfile must be a boolean"));
    }
    let path = p.get("profilePath").map(|v| v.as_str().ok_or_else(|| bad(cmd, "profilePath must be a string"))).transpose()?;
    let xml = p.get("profileXml").filter(|v| !v.is_null()).map(|v| v.as_str().ok_or_else(|| bad(cmd, "profileXml must be a string"))).transpose()?;
    let bytes = if let Some(xml) = xml {
        if xml.len() > photocraft_algo::lcp::MAX_BYTES {
            return Err(bad(cmd, "lens profile is too large"));
        }
        Some(xml.as_bytes().to_vec())
    } else if let Some(path) = path.filter(|path| !path.is_empty()) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Some(
                crate::allocation::read_file_within(path, photocraft_algo::lcp::MAX_BYTES as u64)
                    .map_err(|e| bad(cmd, format!("cannot read lens profile: {e}")))?,
            )
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            return Err(bad(cmd, "profile paths are unavailable on the web; supply profileXml"));
        }
    } else {
        None
    };
    if let Some(bytes) = bytes {
        let profile = photocraft_algo::lcp::parse(&bytes).map_err(|e| bad(cmd, e))?;
        return Ok(Some(lens::LensProfile { name: profile.name.clone(), lcp: Some(profile), ..Default::default() }));
    }
    if p.get("matchBestProfile").and_then(Value::as_bool) == Some(false) {
        return Err(bad(cmd, "choose an LCP profile file"));
    }
    Ok(profile_focal(cmd, p, info)?.map(lens::generic_profile))
}

/// Merge a Smart Filter edit before rendering, resolving only a changed profile source. Authorize
/// the merged request before any path read, then retain the new calibration for deterministic replay.
pub(crate) fn edited_lens_params(s: &Session, previous: &Value, patch: &Value, replace: bool) -> Result<Value> {
    // Replacement starts empty, but mode comparisons still need the real previous selectors.
    let mut params = if replace { json!({}) } else { previous.clone() };
    match (&mut params, patch) {
        (Value::Object(old), Value::Object(new)) => old.extend(new.clone()),
        (slot, value) => *slot = value.clone(),
    }
    // Only Auto Scale raises the Scale limit: an edit keeps the filter's record of it, whatever the caller sends.
    if let Value::Object(map) = &mut params {
        match previous.get(RESOLVED_SCALE) {
            Some(resolved) => map.insert(RESOLVED_SCALE.into(), resolved.clone()),
            None => map.remove(RESOLVED_SCALE),
        };
    }
    // A Scale an edit gives ends at what a user sets; only Auto Scale goes past it (#30697).
    let scale = |params: &Value| params.get("scale").and_then(Value::as_f64);
    if let Some(typed) = scale(patch)
        && scale(previous) != Some(typed)
    {
        params["scale"] = json!(typed.min(MAX_USER_SCALE));
    }
    let new_source = ["profilePath", "profileXml"].iter().any(|key| patch.get(*key).is_some());
    let new_mode = [("matchBestProfile", json!(false)), ("profile", json!("none"))]
        .iter()
        .any(|(key, default)| patch.get(*key).is_some_and(|value| patch.get("_lcpProfile").is_none() || previous.get(*key).unwrap_or(default) != value));
    if new_source || new_mode {
        if let Value::Object(map) = &mut params {
            map.remove("_lcpProfile");
            if patch.get("profilePath").is_some() && patch.get("profileXml").is_none() {
                map.remove("profileXml");
            }
        }
        if let Some(gate) = s.authorize {
            gate(LENS, &params)?;
        }
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let info = camera_info(doc);
        let lc = lens_params(LENS, &params, doc.bounds(), doc.pixel_format().mode, info.as_ref())?;
        let focal = if lc.profile.as_ref().is_some_and(|profile| profile.lcp.is_some()) { None } else { profile_focal(LENS, &params, info.as_ref())? };
        params = resolved_lens_params(&params, &lc, focal);
    }
    Ok(params)
}

/// Only actual LCP calibrations are shared across a batch; generic auto selection needs each
/// scratch document's own EXIF, even when empty/null manual-source fields are present.
fn batch_lcp_profile(params: &Value) -> Result<Option<lens::LensProfile>> {
    if params.get("matchBestProfile").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    Ok(lens_profile(LENS_BATCH, params, None)?.filter(|profile| profile.lcp.is_some()))
}

/// The 35 mm-equivalent focal length of the generic profile the params ask for (`None`: no profile).
fn profile_focal(cmd: &str, p: &Value, info: Option<&exif::CameraInfo>) -> Result<Option<f64>> {
    let focal = num(p, "focalLength", 0.0);
    let kind =
        if p.get("matchBestProfile").and_then(Value::as_bool) == Some(true) { "auto" } else { p.get("profile").and_then(Value::as_str).unwrap_or("none") };
    Ok(match kind {
        "none" | "" => None,
        "generic" => Some(if focal > 0.0 { focal } else { 50.0 }),
        "auto" => info.and_then(|i| i.focal_length_35mm.or(i.focal_length)).or((focal > 0.0).then_some(focal)),
        other => return Err(bad(cmd, format!("unknown profile `{other}` (none|auto|generic)"))),
    })
}

/// Writes the resolved profile (its exact focal length, not the rounded one in its name) /
/// angle / scale back into the params (for smart filters).
fn resolved_lens_params(p: &Value, lc: &LensCorrection, focal: Option<f64>) -> Value {
    let mut q = p.clone();
    if let Value::Object(m) = &mut q {
        m.remove("profilePath");
        m.remove("profileXml");
        m.remove("matchBestProfile");
        if let Some(profile) = lc.profile.as_ref().and_then(|profile| profile.lcp.as_ref()) {
            m.insert("_lcpProfile".into(), json!(profile));
        }
        m.remove("straighten");
        m.remove("autoScale");
        m.remove("layer");
        m.insert("angle".into(), json!(lc.angle));
        m.insert("scale".into(), json!(lc.scale));
        if lc.scale > MAX_USER_SCALE {
            m.insert(RESOLVED_SCALE.into(), json!(lc.scale));
        } else {
            m.remove(RESOLVED_SCALE);
        }
        match lc.profile.as_ref().and(focal) {
            Some(f) => {
                m.insert("profile".into(), json!("generic"));
                m.insert("focalLength".into(), json!(f));
            }
            None => {
                m.insert("profile".into(), json!("none"));
            }
        }
    }
    q
}

/// Adaptive Wide Angle settings; a zero focal length is taken from EXIF when present.
pub fn wide_params(cmd: &str, p: &Value, info: Option<&exif::CameraInfo>) -> Result<WideAngle> {
    let mut wa: WideAngle = serde_json::from_value(p.clone())
        .map_err(|e| bad(cmd, format!("bad params: {e} (constraints: [{{\"a\":[x,y],\"b\":[x,y],\"orientation\":\"free|horizontal|vertical\"}}])")))?;
    if wa.constraints.iter().any(|c| c.a.iter().chain(&c.b).any(|v| !v.is_finite())) {
        return Err(bad(cmd, "constraint points must be finite"));
    }
    wa.scale = wa.scale.clamp(50.0, 150.0);
    wa.crop_factor = wa.crop_factor.clamp(0.1, 10.0);
    if wa.focal_length <= 0.0
        && let Some(i) = info
    {
        if let Some(f) = i.focal_length {
            wa.focal_length = f;
            if let Some(f35) = i.focal_length_35mm {
                wa.crop_factor = (f35 / f).clamp(0.1, 10.0);
            }
        } else if let Some(f35) = i.focal_length_35mm {
            wa.focal_length = f35;
            wa.crop_factor = 1.0;
        }
    }
    Ok(wa)
}

/// Camera Raw settings (ACR names in camelCase).
pub fn raw_params(cmd: &str, p: &Value) -> Result<CameraRaw> {
    let mut q = p.clone();
    if let Value::Object(m) = &mut q {
        m.remove("layer");
    }
    let mut cr: CameraRaw = serde_json::from_value(q).map_err(|e| bad(cmd, format!("bad params: {e}")))?;
    // The noise stages turn these straight into a guided-filter radius and a
    // blur sigma, so an out-of-range value means unbounded work. Clamp to the
    // documented 0..100 (part of #707).
    cr.noise_luminance = cr.noise_luminance.clamp(0.0, 100.0);
    cr.noise_luminance_detail = cr.noise_luminance_detail.clamp(0.0, 100.0);
    cr.noise_color = cr.noise_color.clamp(0.0, 100.0);
    cr.noise_color_detail = cr.noise_color_detail.clamp(0.0, 100.0);
    // The legacy detail stage uses this value to set the bounds of a clamp.
    cr.sharpen_detail = cr.sharpen_detail.clamp(0.0, 100.0);
    // `exposure` becomes `2^exposure`, which overflows f32 to infinity from 128 up (and then
    // writes inf/NaN into 32-bit layers). Clamp to the documented -5..5.
    cr.exposure = cr.exposure.clamp(-5.0, 5.0);
    Ok(cr)
}

// ---------- pixels ----------

/// Largest area Camera Raw develops in one pass. The pipeline holds the whole region as RGBA
/// f32 plus the source and result planes (≥ 48 bytes per pixel), so beyond this a document
/// is refused with an error rather than attempted (#962).
pub const MAX_RAW_PIXELS: u64 = 400_000_000;

/// Maximum pixel count one Camera Raw pass can address when a single buffer is bounded by
/// `max_alloc` bytes (`isize::MAX` on the target platform).
fn max_raw_pixels_for_alloc(max_alloc: usize) -> u64 {
    MAX_RAW_PIXELS.min((max_alloc / std::mem::size_of::<[f32; 4]>()) as u64)
}

fn max_raw_pixels() -> u64 {
    max_raw_pixels_for_alloc(isize::MAX as usize)
}

fn raw_pixels_within(area: Rect, max_alloc: usize) -> Option<usize> {
    let n = u64::from(area.width()).checked_mul(u64::from(area.height()))?;
    (n <= max_raw_pixels_for_alloc(max_alloc)).then(|| usize::try_from(n).ok()).flatten()
}

/// The number of pixels in `area` if Camera Raw can develop it in one pass on this platform.
fn raw_pixels(area: Rect) -> Option<usize> {
    raw_pixels_within(area, isize::MAX as usize)
}

fn raw_too_large(area: Rect) -> EngineError {
    bad(RAW, format!("the image is too large for RAW Develop ({}×{} px; max {} megapixels)", area.width(), area.height(), max_raw_pixels() / 1_000_000))
}

fn rgba_region(surf: &Surface, area: Rect, len: usize) -> Vec<[f32; 4]> {
    let mut v = vec![[0.0f32; 4]; len];
    surf.read_rgba_into(area, &mut v);
    v
}

/// Camera Raw on a surface over `area` (RGB / Gray via RGBA, at the surface's depth).
///
/// An area above [`MAX_RAW_PIXELS`] is returned unchanged: the command rejects it with an
/// error first, and this keeps the preview and Smart Filter paths from overflowing.
pub fn camera_raw_surface(surf: &Surface, area: Rect, p: &CameraRaw, inputs: &camera_raw::DevelopInputs) -> Surface {
    camera_raw_surface_until(surf, area, p, inputs, &|| false).unwrap_or_else(|| surf.clone())
}

/// [`camera_raw_surface`], asking `stop` between the develop's stages: `None` when it ended early (a preview whose
/// settings are no longer wanted).
pub fn camera_raw_surface_until(surf: &Surface, area: Rect, p: &CameraRaw, inputs: &camera_raw::DevelopInputs, stop: &dyn Fn() -> bool) -> Option<Surface> {
    let area = area.intersect(&surf.content_bounds().union(&area));
    if area.is_empty() || p.is_identity() {
        return Some(surf.clone());
    }
    let Some(len) = raw_pixels(area) else { return Some(surf.clone()) };
    let fmt = surf.format();
    let n = fmt.channels();
    let Some(sample_len) = len.checked_mul(n).filter(|samples| samples.checked_mul(std::mem::size_of::<f32>()).is_some_and(|b| b <= isize::MAX as usize))
    else {
        return Some(surf.clone());
    };
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut px = rgba_region(surf, area, len);
    if !camera_raw::develop_until(&mut px, w, h, p, inputs, fmt.sample == SampleType::F32, stop) {
        return None;
    }
    let orig = surf.read_region(area);
    let mut data = vec![0.0f32; sample_len];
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
    Some(out)
}

/// What [`camera_raw_region_until`] made.
pub enum RegionDevelop {
    /// The surface with the part developed.
    Done(Surface),
    /// `stop` ended it.
    Stopped,
    /// The part can't be developed on its own (the settings need the frame's measurements and none were given, or
    /// the part lies outside the frame); the caller develops the whole frame.
    Unsupported,
}

/// `part` of `frame` as the develop's region of that frame; `None` when it is empty or leaves the frame.
fn develop_region(frame: Rect, part: Rect) -> Option<camera_raw::DevelopRegion> {
    if part.is_empty() || !frame.contains_rect(&part) {
        return None;
    }
    let at = |v: i32, from: i32| usize::try_from(i64::from(v) - i64::from(from)).ok();
    Some(camera_raw::DevelopRegion {
        frame_size: [frame.width() as usize, frame.height() as usize],
        origin: [at(part.x0, frame.x0)?, at(part.y0, frame.y0)?],
        size: [part.width() as usize, part.height() as usize],
    })
}

/// The develop's output and input regions for `part` of `frame`, and the input as document pixels: `None` when the part
/// can't be developed on its own (see [`camera_raw_region_until`]).
fn region_read(
    frame: Rect,
    part: Rect,
    p: &CameraRaw,
    inputs: &camera_raw::DevelopInputs,
    prepared: Option<&camera_raw::PreparedRegion>,
) -> Option<(camera_raw::DevelopRegion, camera_raw::DevelopRegion, Rect)> {
    let output = develop_region(frame, part)?;
    let input = match prepared {
        Some(prepared) => prepared.required_input(output),
        None if camera_raw::region_needs_frame(p) => None,
        None => camera_raw::region_input(output, p, inputs),
    }?;
    // The region's offsets are within the frame, so they fit its i32 corners.
    let read = Rect::new(
        frame.x0 + input.origin[0] as i32,
        frame.y0 + input.origin[1] as i32,
        frame.x0 + (input.origin[0] + input.size[0]) as i32,
        frame.y0 + (input.origin[1] + input.size[1]) as i32,
    );
    read.contains_rect(&part).then_some((output, input, read))
}

/// The pixels [`camera_raw_region_until`] reads to develop `part` of `frame`: the part and the reach of the filters
/// around it. `None` when the part can't be developed on its own and the caller develops the whole frame.
pub fn camera_raw_region_read(
    frame: Rect,
    part: Rect,
    p: &CameraRaw,
    inputs: &camera_raw::DevelopInputs,
    prepared: Option<&camera_raw::PreparedRegion>,
) -> Option<Rect> {
    region_read(frame, part, p, inputs, prepared).map(|(_, _, read)| read)
}

/// The measurements of `frame` of `surf` that parts of it developed with `p` need ([`camera_raw_region_until`]), as
/// the whole develop of `frame` takes them: `None` when the settings need none, the frame is too large, or `stop`
/// ended it.
pub fn camera_raw_prepare_until(
    surf: &Surface,
    frame: Rect,
    p: &CameraRaw,
    inputs: &camera_raw::DevelopInputs,
    stop: &dyn Fn() -> bool,
) -> Option<camera_raw::PreparedRegion> {
    if !camera_raw::region_needs_frame(p) || frame.is_empty() {
        return None;
    }
    let len = raw_pixels(frame)?;
    let px = rgba_region(surf, frame, len);
    camera_raw::prepare_region_until(&px, [frame.width() as usize, frame.height() as usize], p, inputs, stop)
}

/// [`camera_raw_surface_until`] of `frame`, but only `part` of it is developed and written, with the whole develop's
/// pixels there. It reads `part` and the reach of the filters around it; `prepared` holds the frame's measurements
/// the settings need ([`camera_raw_prepare_until`], made with the same `surf`, `frame`, `p` and `inputs`).
pub fn camera_raw_region_until(
    surf: &Surface,
    frame: Rect,
    part: Rect,
    p: &CameraRaw,
    inputs: &camera_raw::DevelopInputs,
    prepared: Option<&camera_raw::PreparedRegion>,
    stop: &dyn Fn() -> bool,
) -> RegionDevelop {
    if p.is_identity() {
        return RegionDevelop::Done(surf.clone());
    }
    let Some((output, input, read)) = region_read(frame, part, p, inputs, prepared) else { return RegionDevelop::Unsupported };
    let Some(len) = raw_pixels(read) else { return RegionDevelop::Unsupported };
    let fmt = surf.format();
    let float = fmt.sample == SampleType::F32;
    let mut px = rgba_region(surf, read, len);
    let developed = match prepared {
        Some(prepared) => prepared.develop_until(&mut px, input, output, float, stop),
        None => camera_raw::develop_region_until(&mut px, input, output, p, inputs, float, stop),
    };
    if !developed {
        return if stop() { RegionDevelop::Stopped } else { RegionDevelop::Unsupported };
    }
    let n = fmt.channels();
    let (w, read_w) = (part.width() as usize, read.width() as usize);
    let (dx, dy) = ((part.x0 - read.x0) as usize, (part.y0 - read.y0) as usize);
    let orig = surf.read_region(part);
    let mut data = vec![0.0f32; w * part.height() as usize * n];
    for (i, o) in data.chunks_exact_mut(n).enumerate() {
        let (x, y) = (i % w, i / w);
        let Some(q) = px.get((dy + y) * read_w + dx + x) else { return RegionDevelop::Unsupported };
        from_rgba_into(&fmt, *q, o);
        if fmt.alpha {
            // Alpha is untouched.
            o[n - 1] = orig[i * n + n - 1];
        }
    }
    let mut out = surf.clone();
    out.write_region(part, &data);
    out.prune();
    RegionDevelop::Done(out)
}

/// Blends `old` and `new` over `area` by `sel`'s coverage, writing the blended pixels onto `out`.
fn blend_selection_area(old: &Surface, new: &Surface, sel: &Surface, area: Rect, mut out: Surface) -> Surface {
    if area.is_empty() {
        return out;
    }
    let fmt = new.format();
    let n = fmt.channels();
    let (o, w) = (old.read_region(area), new.read_region(area));
    let aw = area.width() as usize;
    let mut r = vec![0.0f32; o.len()];
    for (i, ((op, np), rp)) in o.chunks_exact(n).zip(w.chunks_exact(n)).zip(r.chunks_exact_mut(n)).enumerate() {
        let k = sel.sample_channel(area.x0 + (i % aw) as i32, area.y0 + (i / aw) as i32, 0).clamp(0.0, 1.0);
        if !fmt.alpha {
            for c in 0..n {
                rp[c] = op[c] + (np[c] - op[c]) * k;
            }
            continue;
        }
        let a = n - 1;
        let oa = op[a] + (np[a] - op[a]) * k;
        rp[a] = oa;
        for c in 0..a {
            let pm = op[c] * op[a] + (np[c] * np[a] - op[c] * op[a]) * k;
            rp[c] = if oa > 0.0 { pm / oa } else { 0.0 };
        }
    }
    out.write_region(area, &r);
    out.prune();
    out
}

/// Mixes `new` over `old` by the selection's coverage across the union of their content bounds.
fn mix_by_selection(old: &Surface, new: &Surface, sel: &Surface) -> Surface {
    let area = old.content_bounds().union(&new.content_bounds());
    let fmt = new.format();
    let old = if old.format() == fmt { old.clone() } else { old.convert(fmt) };
    blend_selection_area(&old, new, sel, area, new.clone())
}

/// Mixes `new` over `old` by the selection's coverage strictly inside `area`, preserving all
/// tiles of `old` outside `area` untouched without allocating dense buffers over them.
fn mix_by_selection_in(old: &Surface, new: &Surface, sel: &Surface, area: Rect) -> Surface {
    let fmt = new.format();
    let old = if old.format() == fmt { old.clone() } else { old.convert(fmt) };
    let out = old.clone();
    blend_selection_area(&old, new, sel, area, out)
}

/// Smart-filter hook: re-applies a stored filter of this module (`None` for other ids).
pub fn apply_to_surface(id: &str, params: &Value, surf: &Surface, canvas: Rect) -> Option<Surface> {
    match id {
        LENS => Some(lens::correct(surf, canvas, &lens_params(id, params, canvas, surf.format().mode, None).ok()?)),
        WIDE => Some(wideangle::apply(surf, canvas, &wide_params(id, params, None).ok()?, Interp::Bicubic)),
        RAW => Some(camera_raw_surface(surf, canvas, &raw_params(id, params).ok()?, &camera_raw::DevelopInputs::default())),
        _ => None,
    }
}

// ---------- commands ----------

fn target(s: &Session, p: &Value) -> Result<LayerId> {
    crate::commands::layer_param(s, p)
}

fn camera_info(doc: &Document) -> Option<exif::CameraInfo> {
    doc.metadata.exif.as_ref().map(|e| exif::read(e))
}

fn filterable(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    match &d.doc.layer(id).ok_or("no active layer")?.content {
        LayerContent::Raster(_) => Ok(()),
        LayerContent::Smart(sm) if sm.cache.is_some() => Ok(()),
        other => Err(format!("filters need a pixel layer (active layer is {} {} layer)", other.article(), other.kind_name())),
    }
}

/// Lens Correction and Adaptive Wide Angle: a filterable layer, and not a targeted mask or channel,
/// where Photoshop greys them out (#10457).
fn lens_enabled(s: &Session) -> std::result::Result<(), String> {
    filterable(s)?;
    if crate::channel_cmds::filters_target_a_channel(s) {
        return Err("not available while a mask or channel is targeted".into());
    }
    Ok(())
}

/// Adaptive Wide Angle is also off in 32-bit RGB (#27519). 32-bit Grayscale was not measured and keeps it.
fn wide_angle_enabled(s: &Session) -> std::result::Result<(), String> {
    // First the depth: `lens_enabled`'s reason on a type layer makes the menu offer to rasterize the layer, here for nothing.
    wide_angle_depth(s)?;
    lens_enabled(s)
}

/// The document-depth part of [`wide_angle_enabled`], which a refusal that comes before it can give first.
pub(crate) fn wide_angle_depth(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| d.doc.mode == ColorMode::Rgb && d.doc.depth == SampleType::F32) {
        return Err("not available in 32-bit documents".into());
    }
    Ok(())
}

/// Lens Correction is also off in 32-bit RGB, CMYK, Lab and Multichannel (#30206). 32-bit Grayscale and Duotone
/// were not measured and keep it. Adaptive Wide Angle has its own check.
fn lens_correction_enabled(s: &Session) -> std::result::Result<(), String> {
    // First the mode: `lens_enabled`'s reason on a type layer makes the menu offer to rasterize the layer, here for nothing.
    lens_correction_mode(s)?;
    lens_enabled(s)
}

/// The document-mode and depth part of [`lens_correction_enabled`], which a refusal that comes before it can give first.
pub(crate) fn lens_correction_mode(s: &Session) -> std::result::Result<(), String> {
    if let Some(d) = s.active() {
        match (d.doc.mode, d.doc.depth) {
            (ColorMode::Rgb, SampleType::F32) => return Err("not available in 32-bit documents".into()),
            (ColorMode::Cmyk, _) => return Err("not available in CMYK mode".into()),
            (ColorMode::Lab, _) => return Err("not available in Lab mode".into()),
            (ColorMode::Multichannel, _) => return Err("not available in Multichannel mode".into()),
            _ => {}
        }
    }
    Ok(())
}

fn raw_enabled(s: &Session) -> std::result::Result<(), String> {
    // The mode comes first: a Type layer's reason offers to rasterize it, in a document whose mode
    // the filter would refuse afterwards.
    raw_mode(s)?;
    // A targeted alpha channel or Quick Mask is filtered instead of the layer (#10457).
    if !crate::channel_cmds::edits_channel(s) {
        filterable(s)?;
    }
    Ok(())
}

/// RAW Develop Filter needs an RGB or Grayscale document, on a layer or a mask.
pub(crate) fn raw_mode(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    raw_mode_of(d.doc.mode)
}

/// [`raw_mode`] for a document in `mode`: also what a RAW Develop layer's edit needs.
pub(crate) fn raw_mode_of(mode: ColorMode) -> std::result::Result<(), String> {
    match mode {
        ColorMode::Rgb | ColorMode::Grayscale => Ok(()),
        m => Err(format!("RAW Develop Filter needs an RGB or Grayscale document (this one is {m:?})")),
    }
}

/// What [`run_filter`]'s edit refuses, in its order: a missing layer, a pixel or full lock, a
/// layer that is neither pixels nor a smart object.
fn check_target(doc: &Document, id: LayerId, label: &str) -> Result<()> {
    let locks = doc.effective_locks(id);
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if locks.all || locks.pixels {
        return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
    }
    match l.content {
        LayerContent::Smart(_) | LayerContent::Raster(_) => Ok(()),
        _ => Err(EngineError::Other(format!("{label} needs a pixel layer"))),
    }
}

/// The selection's non-empty bounding rectangle, or `None` when no selection limits the picture
/// (absent, empty, implicit nonzero default, or out-of-range tiles).
fn selection_bounds(selection: Option<&Surface>) -> Option<Rect> {
    let sel = selection?;
    // `content_bounds` describes differences from the default pixel, not implicit selected pixels.
    if sel.default_pixel().first().is_some_and(|v| *v != 0.0) {
        return None;
    }
    // `content_bounds` orders raw tile coordinates by their differences; guard against overflow.
    let valid = (i32::MIN / photocraft_geom::TILE_SIZE)..=(i32::MAX / photocraft_geom::TILE_SIZE);
    if sel.tiles().any(|(tile, _)| !valid.contains(&tile.tx) || !valid.contains(&tile.ty)) {
        return None;
    }
    let bounds = sel.content_bounds();
    (!bounds.is_empty()).then_some(bounds)
}

/// Whether `p` targets a channel, layer mask or Quick Mask instead of layer pixels for RAW Develop.
fn is_channel_target(p: &Value) -> bool {
    !matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Pixels | crate::channel_cmds::Target::FilterMask)
}

/// Whether RAW Develop Filter on `doc`'s `layer` with command params `p` adds a Smart Filter
/// rather than developing pixels in place through the selection.
fn is_smart_raw_target(doc: &Document, layer: LayerId, p: &Value) -> bool {
    !is_channel_target(p) && doc.layer(layer).is_some_and(|l| matches!(l.content, LayerContent::Smart(_)))
}

/// The picture area RAW Develop Filter develops: the selection's bounding rectangle when a
/// selection limits the filter, else the canvas union the surface's content bounds (#28758).
pub fn camera_raw_area(canvas: Rect, surf: &Surface, selection: Option<&Surface>) -> Rect {
    selection_bounds(selection).unwrap_or_else(|| canvas.union(&surf.content_bounds()))
}

/// The picture area RAW Develop Filter develops on `doc`'s `layer` for `surf` and `target`
/// (`"pixels"`, `"mask"`, `{"channel": …}`, …): the selection's bounding rectangle when a
/// selection limits a pixel layer or targeted channel, else the canvas union `surf`'s content
/// bounds (including on a Smart Object, where the whole picture counts and the selection becomes
/// the smart filter's mask) (#28758).
pub fn camera_raw_filter_area(doc: &Document, layer: LayerId, surf: &Surface, target: &Value) -> Rect {
    let params = json!({"target": target});
    let selection = (!is_smart_raw_target(doc, layer, &params)).then_some(doc.selection.as_ref()).flatten();
    camera_raw_area(doc.bounds(), surf, selection)
}

/// The develop area checked before [`camera_raw_cmd`] starts its job (and used for its
/// working-memory reservation).
fn camera_raw_cmd_area(doc: &Document, layer: LayerId, p: &Value) -> Rect {
    let selection = (!is_smart_raw_target(doc, layer, p)).then_some(doc.selection.as_ref()).flatten();
    selection_bounds(selection).unwrap_or_else(|| {
        let surf =
            if is_channel_target(p) { crate::channel_cmds::read_target_surface(doc, Some(layer), p).ok() } else { doc.layer(layer).and_then(Layer::surface) };
        surf.map_or(doc.bounds(), |sf| doc.bounds().union(&sf.content_bounds()))
    })
}

/// Working-memory bytes to reserve for one RAW Develop run on `doc`, rejecting develop areas or
/// full-canvas channel materialisation buffers whose single-buffer byte length exceeds `max_alloc`
/// (`isize::MAX` on the target platform) before constructing any buffer.
pub(crate) fn raw_working_bytes_with_limit(doc: &Document, layer: LayerId, p: &Value, channel: bool, identity: bool, max_alloc: usize) -> Result<u64> {
    let mem_err = || EngineError::Other("not enough working memory for this operation; reduce its region or use a streaming format".into());
    // A targeted layer mask, alpha channel or Quick Mask runs `channel_surface_for_filter`,
    // which materialises the full canvas into a dense f32 buffer and writes its tiles.
    let (channel_bytes, target_fmt) = if channel {
        if let Ok(surf) = crate::channel_cmds::read_target_surface(doc, Some(layer), p) {
            let fmt = surf.format();
            let canvas_px = doc.size.area();
            let channels = fmt.channels();
            let buf_bytes = usize::try_from(canvas_px)
                .ok()
                .and_then(|px| px.checked_mul(channels))
                .and_then(|samples| samples.checked_mul(std::mem::size_of::<f32>()))
                .filter(|&bytes| bytes <= max_alloc)
                .ok_or_else(mem_err)?;
            let tile_bytes = canvas_px.checked_mul(fmt.bytes_per_pixel() as u64).ok_or_else(mem_err)?;
            ((buf_bytes as u64).checked_add(tile_bytes).ok_or_else(mem_err)?, Some(fmt))
        } else {
            (0, None)
        }
    } else {
        (0, doc.layer(layer).and_then(Layer::surface).map(Surface::format))
    };
    let smart_target = is_smart_raw_target(doc, layer, p);
    // An identity RAW run on a pixel layer or targeted channel skips both develop and selection
    // blending, so only channel materialisation (if any) needs a reservation. A Smart Object still
    // re-renders its filter stack in `add_smart_filter_in` without running the develop buffer, so
    // keep the pre-PR canvas reservation (`doc.size.area() * 64`) and skip the develop-area size
    // check so large off-canvas cached content is not falsely refused.
    if identity {
        return Ok(if smart_target { doc.size.area().saturating_mul(64) } else { channel_bytes });
    }
    let area = camera_raw_cmd_area(doc, layer, p);
    let Some(len) = raw_pixels_within(area, max_alloc) else {
        return Err(raw_too_large(area));
    };
    let fmt = target_fmt.unwrap_or_else(|| doc.pixel_format());
    let has_selection = !smart_target && doc.selection.is_some();
    // 64 bytes/px covers the RGBA f32 buffer, develop intermediates, and output tiles. When a
    // selection blends the developed rectangle back onto the surface, `blend_selection_area` holds
    // `o`, `w`, and `r` (3 × channels × f32) alongside both the developed tiles and the
    // copy-on-write output tiles (2 × bytes_per_pixel) — 80 bytes/px for RGBA f32.
    let blend_bytes_per_px =
        if has_selection { (fmt.channels() as u64) * 3 * (std::mem::size_of::<f32>() as u64) + (fmt.bytes_per_pixel() as u64) * 2 } else { 0 };
    let bytes_per_px = 64u64.max(blend_bytes_per_px);
    let develop_bytes = (len as u64).checked_mul(bytes_per_px).ok_or_else(|| raw_too_large(area))?;
    // `write_region` allocates or copies every intersected tile in full, not just the pixels of
    // `area`: the developed surface holds one such set of tiles and, when a selection blends, the
    // blended output another. The per-pixel figures above count only the area's own pixels, so add
    // the rest of those tiles (a 1×65536 strip touches 256 whole tiles).
    let tile_copies = if has_selection { 2 } else { 1 };
    let tile_overage_bytes = tile_covered_pixels(area)
        .and_then(|px| px.checked_sub(len as u64))
        .and_then(|extra_px| extra_px.checked_mul(fmt.bytes_per_pixel() as u64))
        .and_then(|bytes| bytes.checked_mul(tile_copies))
        .ok_or_else(|| raw_too_large(area))?;
    develop_bytes.checked_add(tile_overage_bytes).and_then(|bytes| bytes.checked_add(channel_bytes)).ok_or_else(|| raw_too_large(area))
}

/// Pixels of the whole tiles `area` intersects (0 for an empty `area`).
fn tile_covered_pixels(area: Rect) -> Option<u64> {
    if area.is_empty() {
        return Some(0);
    }
    let t = i64::from(photocraft_geom::TILE_SIZE);
    let span = |lo: i32, hi: i32| (i64::from(hi) - 1).div_euclid(t) - i64::from(lo).div_euclid(t) + 1;
    let tiles = u64::try_from(span(area.x0, area.x1)).ok()?.checked_mul(u64::try_from(span(area.y0, area.y1)).ok()?)?;
    tiles.checked_mul((t * t) as u64)
}

/// [`raw_working_bytes_with_limit`] with the current platform's `isize::MAX` single-allocation limit.
pub(crate) fn raw_working_bytes(doc: &Document, layer: LayerId, p: &Value, channel: bool, identity: bool) -> Result<u64> {
    raw_working_bytes_with_limit(doc, layer, p, channel, identity, isize::MAX as usize)
}

#[derive(Clone, Copy)]
enum FilterPolicy {
    /// Lens Correction and Adaptive Wide Angle: whole-layer filters reserved by canvas size and
    /// blended across content bounds when colour channels restrict them.
    Canvas,
    /// RAW Develop Filter: reserved by the actual develop area (plus any channel materialisation)
    /// and blended strictly within the developed rectangle.
    Raw { identity: bool },
}

/// Runs `f` on the target layer (pixel layer edited in place inside the selection, or across the
/// whole layer under [`FilterPolicy::Canvas`]; smart object gets a smart filter with `stored`
/// params). A background job when started with `Session::start` (#210): `f` runs on a worker
/// against a copy of the document, with progress, and can be cancelled; its result applies as one
/// undo step. `finish` makes the command's result from the target and the milliseconds the filter
/// itself took (on the worker for a job).
#[allow(clippy::too_many_arguments)]
fn run_filter(
    s: &mut Session,
    cmd: &str,
    label: &str,
    p: &Value,
    stored: Value,
    float_bg: bool,
    policy: FilterPolicy,
    f: impl FnOnce(&Surface, Rect, Option<&Surface>) -> Surface + Send + 'static,
    finish: impl FnOnce(LayerId, f64) -> Value + Send + 'static,
) -> Result<Value> {
    s.active().ok_or(EngineError::NoDocument)?;
    let id = target(s, p)?;
    let colors = crate::color_channels::target(s, p)?.is_some();
    let mut stored = stored;
    if let Value::Object(m) = &mut stored {
        m.remove("layer");
    }
    // A targeted layer mask, alpha channel or Quick Mask is filtered instead of the layer, as
    // Photoshop's Camera Raw Filter does (#10457; Lens Correction and Adaptive Wide Angle are
    // disabled then). A smart object's filter mask isn't filtered: Camera Raw adds a smart
    // filter there, as from the menu (`follows_filter_mask`).
    let channel = is_channel_target(&stored);
    // Refused from `start`, not from the job; the edit checks again, since the document can
    // change before the job runs.
    if !channel {
        check_target(&s.active().ok_or(EngineError::NoDocument)?.doc, id, label)?;
    }
    // What Fade needs to know about this run when it commits, which a job does later (`edit_menu_cmds::after_command`). Kept
    // per document, after the refusals above: a run of another document, or a refused one, leaves this document's alone.
    if matches!(cmd, LENS | WIDE)
        && let Some(doc) = s.active().map(|st| st.doc.id)
    {
        let hints = &mut s.edit_state.whole_layer_hints;
        hints.retain(|(d, _)| *d != doc);
        hints.push((doc, !colors));
    }
    let (cmd, name) = (cmd.to_string(), label.to_string());
    crate::jobs::edit_job(
        s,
        label,
        move |doc, _, ctx| {
            ctx.check()?;
            // Reserved where the filter runs: waiting for memory held by other jobs must not
            // block the UI thread.
            let working_bytes = match policy {
                FilterPolicy::Canvas => doc.size.area().saturating_mul(64),
                FilterPolicy::Raw { identity } => raw_working_bytes(doc, id, &stored, channel, identity)?,
            };
            let _working = photocraft_raster::memory::try_reserve_operation(working_bytes).map_err(EngineError::Other)?;
            let t0 = Stopwatch::start();
            let canvas = doc.bounds();
            let selection = doc.selection.clone();
            if channel {
                let Some(surf) = crate::channel_cmds::channel_surface_for_filter(doc, Some(id), &stored)? else { return Ok(t0.ms()) };
                // The algorithms take no cancel yet: a cancelled job's result is discarded here.
                let out = ctx.stage(0.0, 1.0, &name, |_| f(surf, canvas, selection.as_ref()));
                ctx.check()?;
                *surf = match (&selection, policy) {
                    (Some(_), FilterPolicy::Raw { identity: true }) => out,
                    (Some(sel), FilterPolicy::Raw { identity: false }) => {
                        let area = camera_raw_area(canvas, surf, Some(sel));
                        mix_by_selection_in(surf, &out, sel, area)
                    }
                    (Some(sel), FilterPolicy::Canvas) => mix_by_selection(surf, &out, sel),
                    (None, _) => out,
                };
                return Ok(t0.ms());
            }
            let locks = doc.effective_locks(id);
            let background = doc.is_background(id);
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            // A pixel or full lock refuses the smart filter too, as it does for other filters.
            if locks.all || locks.pixels {
                return Err(EngineError::Other(format!("layer \"{}\" is locked", l.name)));
            }
            if let LayerContent::Smart(_) = l.content {
                let sf = SmartFilter { command: cmd, params: stored, blend: photocraft_color::BlendMode::Normal, opacity: 1.0, visible: true };
                crate::smart_cmds::add_smart_filter_in(doc, id, sf, selection.as_ref(), ctx)?;
                return Ok(t0.ms());
            }
            // Lens Correction, with every edge (#30704), and Adaptive Wide Angle turn the Background into a normal
            // layer, as Photoshop does.
            if float_bg && background && !colors {
                l.locks.position = false;
                l.locks.transparency = false;
                l.name = "Layer 0".into();
            }
            let LayerContent::Raster(surf) = &mut l.content else {
                return Err(EngineError::Other(format!("{name} needs a pixel layer")));
            };
            // The algorithms take no cancel yet: a cancelled job's result is discarded here.
            let out = ctx.stage(0.0, 1.0, &name, |_| f(surf, canvas, selection.as_ref()));
            ctx.check()?;
            // A set of colour channels with a selection was not measured, so there the selection still counts (#27516).
            let whole_layer = matches!(policy, FilterPolicy::Canvas);
            *surf = match (selection.as_ref().filter(|_| !whole_layer || colors), policy) {
                (Some(_), FilterPolicy::Raw { identity: true }) => out,
                (Some(sel), FilterPolicy::Raw { identity: false }) => {
                    let area = camera_raw_area(canvas, surf, Some(sel));
                    mix_by_selection_in(surf, &out, sel, area)
                }
                (Some(sel), FilterPolicy::Canvas) => mix_by_selection(surf, &out, sel),
                (None, _) => out,
            };
            Ok(t0.ms())
        },
        move |ms| finish(id, ms),
    )
}

fn lens_correction(s: &mut Session, p: &Value) -> Result<Value> {
    lens_correction_with_profile(s, p, None)
}

fn lens_correction_with_profile(s: &mut Session, p: &Value, resolved: Option<&lens::LensProfile>) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let frame = st.doc.bounds();
    let mode = st.doc.pixel_format().mode;
    let info = camera_info(&st.doc);
    let lc = lens_params_with_profile(LENS, p, frame, mode, info.as_ref(), resolved)?;
    let focal = if lc.profile.as_ref().is_some_and(|profile| profile.lcp.is_some()) { None } else { profile_focal(LENS, p, info.as_ref())? };
    let stored = resolved_lens_params(p, &lc, focal);
    let (profile, angle, scale) = (lc.profile.as_ref().map(|p| p.name.clone()), lc.angle, lc.scale);
    run_filter(
        s,
        LENS,
        "Lens Correction",
        p,
        stored.clone(),
        true,
        FilterPolicy::Canvas,
        move |surf, canvas, _| lens::correct(surf, canvas, &lc),
        move |id, ms| json!({"layer": id.0, "profile": profile, "angle": angle, "scale": scale, "params": stored, "ms": ms}),
    )
}

fn adaptive_wide_angle(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let frame = st.doc.bounds();
    let info = camera_info(&st.doc);
    let wa = wide_params(WIDE, p, info.as_ref())?;
    let t0 = Stopwatch::start();
    let mesh = wideangle::solve(&wa, frame);
    // The mesh is solved here (it is small); `ms` counts it with the warp.
    let solve_ms = t0.ms();
    let cam = wideangle::Camera::new(&wa, frame);
    let mut stored = serde_json::to_value(&wa).unwrap_or(Value::Null);
    if let Some(l) = p.get("layer") {
        stored["layer"] = l.clone();
    }
    let interp = Interp::parse(p.get("interpolation").and_then(Value::as_str).unwrap_or("bicubic"));
    let model = match cam.model {
        wideangle::WideModel::Fisheye => "fisheye",
        wideangle::WideModel::Perspective => "perspective",
        wideangle::WideModel::FullSpherical => "fullSpherical",
        // The framework's lens model is `non_exhaustive`: a model it adds later reads as `auto`.
        _ => "auto",
    };
    let (focal, constraints, curves, residual) = (cam.f, wa.constraints.len(), mesh.curves.clone(), mesh.residual);
    let given = stored.clone();
    if let Some(m) = stored.as_object_mut() {
        m.remove("layer");
    }
    run_filter(
        s,
        WIDE,
        "Adaptive Wide Angle",
        p,
        given,
        true,
        FilterPolicy::Canvas,
        move |surf, canvas, _| {
            let tris = mesh.triangles();
            if canvas == frame {
                photocraft_algo::warp::warp_triangles(surf, canvas, &mesh.verts, &tris, interp)
            } else {
                wideangle::apply(surf, canvas, &wa, interp)
            }
        },
        move |id, ms| {
            json!({
                "layer": id.0,
                "model": model,
                "focalPx": focal,
                "constraints": constraints,
                "curves": curves,
                "residual": residual,
                "params": stored,
                "ms": solve_ms + ms,
            })
        },
    )
}

/// The transfer curve Camera Raw decodes `doc`'s values with ([`CameraRaw::encoding_gamma`]):
/// ProPhoto's gamma 1.8 (raws open in it), Adobe RGB's 563/256, 1 for linear sRGB, else 0 for
/// the sRGB curve.
pub fn encoding_gamma(doc: &Document) -> f32 {
    use craft_cms::Builtin;
    let profile = crate::color_cmds::document_profile(doc);
    [(Builtin::ProPhotoCompat, 1.8), (Builtin::AdobeRgbCompat, 563.0 / 256.0), (Builtin::LinearSrgb, 1.0)]
        .into_iter()
        .find(|(b, _)| profile.same_colors(b.profile()))
        .map_or(0.0, |(_, g)| g)
}

fn camera_raw_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    // The document's transfer curve goes with the settings, so a Smart Filter keeps it.
    let mut p = p.clone();
    if p.get("encodingGamma").is_none()
        && let Some(g) = s.active().map(|d| encoding_gamma(&d.doc)).filter(|g| *g > 0.0)
        && let Value::Object(m) = &mut p
    {
        m.insert("encodingGamma".into(), json!((f64::from(g) * 1e4).round() / 1e4));
    }
    let p = &p;
    let cr = raw_params(RAW, p)?;
    // New settings are strict; stored Smart Filters re-apply through the lenient `raw_params`.
    cr.validate().map_err(|e| bad(RAW, e))?;
    // The pixel path works on the picture area in one buffer; a legal
    // 65536×65536 canvas is 2^32 pixels, which overflowed the u32 size arithmetic (#962).
    let identity = cr.is_identity();
    if !identity {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        let id = target(s, p)?;
        let area = camera_raw_cmd_area(&d.doc, id, p);
        if raw_pixels(area).is_none() {
            return Err(raw_too_large(area));
        }
    }
    run_filter(
        s,
        RAW,
        "RAW Develop Filter",
        p,
        p.clone(),
        false,
        FilterPolicy::Raw { identity },
        move |surf, canvas, selection| camera_raw_surface(surf, camera_raw_area(canvas, surf, selection), &cr, &camera_raw::DevelopInputs::default()),
        move |id, ms| json!({"layer": id.0, "identity": identity, "ms": ms}),
    )
}

fn lens_batch(s: &mut Session, p: &Value) -> Result<Value> {
    let inputs = crate::file_cmds::batch_inputs(p, LENS_BATCH)?;
    let output = crate::file_cmds::str_param(p, "output", LENS_BATCH)?.to_string();
    let format = p.get("format").and_then(Value::as_str).unwrap_or("same").to_string();
    // The dialog's Folder mode sends the folder's listed images as an array but keeps their open documents (#13979).
    let close_sources = match p.get("closeSources") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(close)) => *close,
        Some(other) => return Err(bad(LENS_BATCH, format!("\"closeSources\" must be true or false, got {other}"))),
    };
    let mut params = p.clone();
    if let Value::Object(m) = &mut params {
        for k in ["input", "files", "output", "format", "quality", "closeSources"] {
            m.remove(k);
        }
        // Batch default: the EXIF-driven profile, as Photoshop's dialog suggests.
        m.entry("profile").or_insert(json!("auto"));
    }
    // Resolve a manual file once for the whole batch, retaining typed calibration data rather
    // than admitting an internal cache representation as public command input.
    let resolved = batch_lcp_profile(&params)?;
    let r = crate::file_cmds::process_files(s, &inputs, &output, &format, crate::file_cmds::SaveOpts::from_params(s, p, LENS_BATCH)?, "", &|scratch| {
        if scratch.active().is_some_and(|d| d.doc.layers.len() > 1) {
            scratch.execute("layer.flattenImage", json!({}))?;
        }
        // Photoshop's batch hands back a Grayscale 8-bit source as RGB 8-bit, whatever the File Type.
        if scratch.active().is_some_and(|d| d.doc.mode == ColorMode::Grayscale && d.doc.depth == SampleType::U8) {
            scratch.execute("image.mode.rgb", json!({}))?;
        }
        if let Some(profile) = resolved.as_ref() {
            // Preserve normal command admission before the typed internal helper. The scratch
            // document is private to this batch, and run_filter supplies its ordinary edit/locks.
            scratch.precheck(LENS, &params)?;
            lens_correction_with_profile(scratch, &params, Some(profile))?;
        } else {
            scratch.execute(LENS, params.clone())?;
        }
        Ok(())
    })?;
    // Photoshop closes a listed source that is open in the app, as file.close does (#13991).
    // Unsaved changes, failed sources and Folder mode were not measured, so those documents stay
    // open (a folder string, or `"closeSources": false`, which the dialog's Folder mode sends with
    // its listed images); so does one a background job is editing, which closing would cancel.
    if close_sources && p.get("input").or_else(|| p.get("files")).is_some_and(Value::is_array) {
        let failed: Vec<&str> = r["errors"].as_array().into_iter().flatten().filter_map(|e| e["file"].as_str()).collect();
        let corrected: Vec<&String> = inputs.iter().filter(|input| !failed.contains(&input.as_str())).collect();
        let sources: Vec<usize> = s
            .documents()
            .iter()
            .enumerate()
            .filter(|(_, d)| !d.is_dirty() && s.job_on(d.doc.id).is_none())
            .filter(|(_, d)| d.path.as_deref().is_some_and(|path| corrected.iter().any(|input| crate::file_cmds::same_file(input, path))))
            .map(|(i, _)| i)
            .collect();
        for i in sources.into_iter().rev() {
            s.close(i);
        }
    }
    Ok(r)
}

const LENS_DOC: &str = r##"{"profile":"none|auto|generic","profilePath":path?,"profileXml":string?,"matchBestProfile":bool?,"focalLength":mm=0,"correctDistortion":bool=true,"correctVignette":bool=true,"correctCA":bool=true,"autoScale":bool=false,"distortion":-100..100=0,"redCyan":-100..100=0,"greenMagenta":-100..100=0,"blueYellow":-100..100=0,"vignetteAmount":-100..100=0,"vignetteMidpoint":0..100=50,"vertical":-100..100=0,"horizontal":-100..100=0,"angle":-360..360=0,"scale":50..150=100,"edge":"transparency|edgeExtension|black|white","straighten":[[x,y],[x,y]]?}"##;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: LENS,
            label: "Lens Correction…",
            menu: &["Filter"],
            shortcut: Some("Cmd+Shift+R"),
            params: LENS_DOC,
            enabled: lens_correction_enabled,
            run: lens_correction,
            journal: true,
        },
        CommandSpec {
            id: WIDE,
            label: "Adaptive Wide Angle…",
            menu: &["Filter"],
            shortcut: Some("Cmd+Alt+Shift+A"),
            params: r##"{"model":"auto|fisheye|perspective|fullSpherical","focalLength":0..200=0,"cropFactor":0.1..10=1,"scale":50..150=100,"constraints":[{"a":[x,y],"b":[x,y],"orientation":"free|horizontal|vertical"}]}"##,
            enabled: wide_angle_enabled,
            run: adaptive_wide_angle,
            journal: true,
        },
        CommandSpec {
            id: RAW,
            label: "RAW Develop Filter…",
            menu: &["Filter"],
            shortcut: Some("Cmd+Shift+A"),
            params: r##"{"temperature":-100..100=0,"tint":-100..100=0,"exposure":-5..5=0,"contrast":-100..100=0,"highlights":-100..100=0,"shadows":-100..100=0,"whites":-100..100=0,"blacks":-100..100=0,"texture":-100..100=0,"clarity":-100..100=0,"dehaze":-100..100=0,"vibrance":-100..100=0,"saturation":-100..100=0,"curveHighlights":-100..100=0,"curveLights":-100..100=0,"curveDarks":-100..100=0,"curveShadows":-100..100=0,"curveSplits":[25,50,75],"pointCurve":[[in,out]],"pointCurveRed":[[in,out]],"pointCurveGreen":[[in,out]],"pointCurveBlue":[[in,out]],"hslHue":[8] -100..100,"hslSat":[8] -100..100,"hslLum":[8] -100..100,"gradeShadows":{"hue":deg,"sat":0..100,"lum":-100..100},"gradeMidtones":{},"gradeHighlights":{},"gradeGlobal":{},"gradeBlending":0..100=50,"gradeBalance":-100..100=0,"shadowTint":-100..100=0,"calibrationHue":[red,green,blue] -100..100,"calibrationSat":[red,green,blue] -100..100 (the Calibration panel: Shadows tint and the primaries' hue and saturation),"sharpenAmount":0..150=0,"sharpenRadius":0.5..3=1,"sharpenDetail":0..100=25,"sharpenMasking":0..100=0,"noiseLuminance":0..100=0,"noiseLuminanceDetail":0..100=50,"noiseColor":0..100=0,"noiseColorDetail":0..100=50,"grainAmount":0..100=0,"grainSize":0..100=25,"grainRoughness":0..100=50,"vignetteAmount":-100..100=0,"vignetteMidpoint":0..100=50,"vignetteRoundness":-100..100=0,"vignetteFeather":0..100=50,"vignetteHighlights":0..100=0,"vignetteStyle":"highlightPriority|colorPriority|paintOverlay","seed":u32=0,"encodingGamma":number? (the transfer curve of the document it was set on; filled in from the active document),"layer":id?}"##,
            enabled: raw_enabled,
            run: camera_raw_cmd,
            journal: true,
        },
        CommandSpec {
            id: LENS_BATCH,
            label: "Lens Correction…",
            menu: &["File", "Automate"],
            shortcut: None,
            params: r##"{"input":folder|[files],"output":folder,"format":"same|jpg|png|tif|psd","quality":0..12?,"closeSources":bool=true (true closes a listed file that is open and unmodified in the app after its correction; false keeps it open as a folder input does), …Filter › Lens Correction params ("profile" defaults to "auto"); a file in a mode or depth that command refuses (32-bit RGB, CMYK, Lab, Multichannel) is reported as an error and not written}"##,
            enabled: crate::file_cmds::native,
            run: lens_batch,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "lens_background_tests.rs"]
mod lens_background_tests;
#[cfg(test)]
#[path = "lens_batch_gray_tests.rs"]
mod lens_batch_gray_tests;
#[cfg(test)]
#[path = "lens_modes_tests.rs"]
mod lens_modes_tests;
#[cfg(test)]
#[path = "wide_angle_depth_tests.rs"]
mod wide_angle_depth_tests;
#[cfg(test)]
mod tests {

    #[test]
    fn raw_develop_filter_keeps_its_automation_id() {
        let command = super::specs().into_iter().find(|command| command.id == "filter.cameraRaw").expect("existing RAW command");
        assert_eq!(command.label, "RAW Develop Filter…");
    }

    use super::*;

    fn session(depth: u32) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 120, "height": 80, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({"name": "grid"})).unwrap();
        s.edit("grid", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            for y in 0..80 {
                for x in 0..120 {
                    let v = if x % 12 < 2 || y % 12 < 2 { 0.9 } else { 0.35 };
                    surf.write_pixel(x, y, &photocraft_raster::from_rgba(&fmt, [v, v * 0.9, v * 0.7, 1.0]));
                }
            }
            Ok(())
        })
        .unwrap();
        s
    }

    fn active_px(s: &Session, x: i32, y: i32) -> [f32; 4] {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
    }

    #[test]
    fn lcp_profiles_apply_and_smart_filters_keep_the_calibration() {
        let xml = r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" ImageXCenter="0.5" ImageYCenter="0.3333333333333333" RadialDistortParam1="0.5"/></CameraProfiles>"#;
        for depth in [8, 16] {
            let mut s = session(depth);
            let before = active_px(&s, 1, 1);
            s.execute(LENS, json!({"profileXml": xml})).unwrap();
            assert_eq!(active_px(&s, 1, 1)[3], 0.0);
            s.undo();
            assert_eq!(active_px(&s, 1, 1), before);
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            let result = s.execute(LENS, json!({"profileXml": xml})).unwrap();
            assert!(result["params"]["_lcpProfile"].is_object());
            s.precheck(LENS, &result["params"]).unwrap();
            let mut malformed = result["params"].clone();
            malformed["_lcpProfile"]["distortion"]["focal"] = json!([0, 1]);
            assert!(lens_params(LENS, &malformed, Rect::new(0, 0, 120, 80), ColorMode::Rgb, None).is_err());
            assert!(result["params"].get("profileXml").is_none());
            let st = s.active().unwrap();
            let src = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
            assert!(apply_to_surface(LENS, &result["params"], src, st.doc.bounds()).is_some());
        }
        let frame = Rect::new(0, 0, 120, 80);
        for p in [
            json!({"profileXml": "<broken>"}),
            json!({"profileXml": 5}),
            json!({"profilePath": false}),
            json!({"matchBestProfile": false}),
            json!({"matchBestProfile": "yes"}),
        ] {
            assert!(lens_params(LENS, &p, frame, ColorMode::Rgb, None).is_err(), "{p}");
        }
        let auto = lens_params(LENS, &json!({"matchBestProfile": true, "profileXml": xml}), frame, ColorMode::Rgb, None).unwrap();
        assert!(auto.profile.is_none(), "no lens metadata leaves the image unchanged");
    }

    #[test]
    fn lcp_smart_filter_source_edits_replace_cached_calibration_but_slider_edits_keep_it() {
        fn stored(s: &Session) -> Value {
            let st = s.active().unwrap();
            let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("smart") };
            sm.smart_filters[0].params.clone()
        }
        let profile = |k| format!(r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="{k}"/></CameraProfiles>"#);
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(LENS, json!({"profileXml": profile(0.2)})).unwrap();
        let first = stored(&s);
        s.execute("layer.smartFilter.setParams", json!({"params": {"angle": 5}})).unwrap();
        assert_eq!(stored(&s)["_lcpProfile"], first["_lcpProfile"]);
        let mut complete = stored(&s);
        complete["angle"] = json!(7);
        s.execute("layer.smartFilter.setParams", json!({"params": complete, "replace": true})).unwrap();
        assert_eq!(stored(&s)["_lcpProfile"], first["_lcpProfile"], "full editor snapshots retain their calibration");
        s.execute("layer.smartFilter.setParams", json!({"params": {"profileXml": profile(-0.3)}})).unwrap();
        let replaced = stored(&s);
        assert_eq!(replaced["_lcpProfile"]["distortion"]["radial"][0], json!(-0.3));
        assert!(replaced.get("profileXml").is_none(), "only the resolved calibration survives replay");
        let st = s.active().unwrap();
        let src = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        assert!(apply_to_surface(LENS, &first, src, st.doc.bounds()) != apply_to_surface(LENS, &replaced, src, st.doc.bounds()));
        assert!(s.execute("layer.smartFilter.setParams", json!({"params": {"profileXml": "<broken>"}})).is_err());
        assert_eq!(stored(&s), replaced, "a bad replacement is atomic");
        s.execute("layer.smartFilter.setParams", json!({"params": {"profile": "none"}})).unwrap();
        assert!(stored(&s).get("_lcpProfile").is_none());
    }

    #[test]
    fn lcp_smart_filter_replacement_snapshots_change_mode_without_merging_removed_fields() {
        fn stored(s: &Session) -> Value {
            let st = s.active().unwrap();
            let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("smart") };
            sm.smart_filters[0].params.clone()
        }
        for automatic in [false, true] {
            let mut s = session(8);
            if automatic {
                s.edit("test camera metadata", |doc, _| {
                    doc.metadata.exif = Some(std::sync::Arc::new(exif::build(&exif::CameraInfo { focal_length_35mm: Some(24.0), ..Default::default() })));
                    Ok(())
                })
                .unwrap();
            }
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            s.execute(
                LENS,
                json!({"profileXml": r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="0.2"/></CameraProfiles>"#, "correctCA": false}),
            )
            .unwrap();
            let previous = stored(&s);
            let mut snapshot = previous.clone();
            snapshot["angle"] = json!(7);
            if !automatic {
                snapshot["matchBestProfile"] = json!(false);
            }
            s.execute("layer.smartFilter.setParams", json!({"replace": true, "params": snapshot})).unwrap();
            assert_eq!(stored(&s)["_lcpProfile"], previous["_lcpProfile"], "unchanged selectors, including an echoed default false, retain calibration");

            let mut snapshot = stored(&s);
            if automatic {
                snapshot["matchBestProfile"] = json!(true);
            } else {
                snapshot["profile"] = json!("generic");
                snapshot.as_object_mut().unwrap().remove("matchBestProfile");
            }
            snapshot["focalLength"] = json!(24);
            snapshot.as_object_mut().unwrap().remove("correctCA");
            s.execute("layer.smartFilter.setParams", json!({"replace": true, "params": snapshot})).unwrap();
            let changed = stored(&s);
            assert!(changed.get("_lcpProfile").is_none(), "a changed mode discards the echoed calibration");
            assert_eq!(changed["profile"], "generic");
            assert_eq!(changed["focalLength"], 24.0);
            assert!(changed.get("correctCA").is_none(), "replacement must not merge removed settings back in");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn lcp_smart_filter_replace_path_is_authorized_and_replays_without_the_file() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        static AUTHORIZED_PATHS: AtomicUsize = AtomicUsize::new(0);
        const DENIED: &str = "test profile path denied before read";
        fn deny_profile_paths(cmd: &str, params: &Value) -> Result<()> {
            if cmd == LENS && params.get("profilePath").is_some() {
                return Err(EngineError::Other(DENIED.into()));
            }
            Ok(())
        }
        fn authorize_profile_paths(cmd: &str, params: &Value) -> Result<()> {
            if cmd == LENS && params.get("profilePath").is_some() {
                AUTHORIZED_PATHS.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        }
        fn stored(s: &Session) -> Value {
            let st = s.active().unwrap();
            let LayerContent::Smart(sm) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("smart") };
            assert_eq!(sm.smart_filters.len(), 1);
            sm.smart_filters[0].params.clone()
        }
        fn pixels(s: &Session) -> Vec<f32> {
            let st = s.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds())
        }

        let profile = |k| format!(r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="{k}"/></CameraProfiles>"#);
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(LENS, json!({"profileXml": profile(0.2)})).unwrap();
        let previous = stored(&s);
        let previous_pixels = pixels(&s);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("replacement.lcp");
        let request = json!({"replace": true, "params": {"profilePath": path}});

        // The file does not exist yet: denial must win over a filesystem error, with no edit.
        s.authorize = Some(deny_profile_paths);
        assert!(s.execute("layer.smartFilter.setParams", request.clone()).unwrap_err().to_string().contains(DENIED));
        assert_eq!(stored(&s), previous);
        assert_eq!(pixels(&s), previous_pixels);

        std::fs::write(&path, profile(-0.3)).unwrap();
        AUTHORIZED_PATHS.store(0, Ordering::Relaxed);
        s.authorize = Some(authorize_profile_paths);
        s.execute("layer.smartFilter.setParams", request).unwrap();
        assert!(AUTHORIZED_PATHS.load(Ordering::Relaxed) > 0, "the replacement authorizes its profile path");
        let resolved = stored(&s);
        assert!(resolved["_lcpProfile"].is_object());
        assert_eq!(resolved["_lcpProfile"]["distortion"]["radial"][0], json!(-0.3));
        assert!(resolved.get("profilePath").is_none());
        assert!(resolved.get("profileXml").is_none());
        let expected = pixels(&s);
        assert_ne!(expected, previous_pixels, "the replacement calibration takes effect");

        // Remove only this test's own profile; all later operations refuse ambient path reads.
        std::fs::remove_file(&path).unwrap();
        assert!(!path.exists());
        s.authorize = Some(deny_profile_paths);
        s.execute("layer.smartFilter.setVisible", json!({"visible": false})).unwrap();
        s.execute("layer.smartFilter.setVisible", json!({"visible": true})).unwrap();
        assert_eq!(stored(&s), resolved);
        assert_eq!(pixels(&s), expected, "re-render uses the retained calibration after file deletion");

        let mut replay = session(8);
        replay.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        replay.authorize = Some(deny_profile_paths);
        replay.execute(LENS, resolved.clone()).unwrap();
        assert_eq!(stored(&replay), resolved);
        assert_eq!(pixels(&replay), expected, "a fresh Smart Filter replays the same portable calibration");
        assert!(!path.exists());
    }

    #[test]
    fn lcp_batch_reuses_only_actual_calibrations_and_keeps_generic_auto_metadata_local() {
        let frame = Rect::new(0, 0, 120, 80);
        for fields in [json!({}), json!({"profilePath": ""}), json!({"profileXml": null}), json!({"profilePath": "", "profileXml": null})] {
            let mut params = json!({"profile": "auto", "focalLength": 50});
            params.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            assert!(batch_lcp_profile(&params).unwrap().is_none(), "generic auto is per input: {params}");
            let mut names = Vec::new();
            for focal in [24.0, 85.0] {
                let info = exif::CameraInfo { focal_length_35mm: Some(focal), ..Default::default() };
                let lc = lens_params(LENS, &params, frame, ColorMode::Rgb, Some(&info)).unwrap();
                assert_eq!(profile_focal(LENS, &params, Some(&info)).unwrap(), Some(focal));
                names.push(lc.profile.unwrap().name);
            }
            assert_ne!(names[0], names[1]);
        }
        let xml = r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="0.2"/></CameraProfiles>"#;
        assert!(batch_lcp_profile(&json!({"profileXml": xml})).unwrap().unwrap().lcp.is_some());
        assert!(batch_lcp_profile(&json!({"profilePath": false})).is_err());
        assert!(batch_lcp_profile(&json!({"profileXml": "<broken>"})).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn lcp_empty_manual_fields_do_not_freeze_auto_profile_across_batch_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let params = json!({"profile": "auto", "focalLength": 50, "profilePath": "", "profileXml": null, "edge": "edgeExtension"});
        let mut inputs = Vec::new();
        let mut expected = Vec::new();
        for focal in [24.0, 85.0] {
            let mut source = session(8);
            source.execute("layer.flattenImage", json!({})).unwrap();
            source
                .edit("test metadata", |doc, _| {
                    doc.metadata.exif = Some(std::sync::Arc::new(exif::build(&exif::CameraInfo { focal_length_35mm: Some(focal), ..Default::default() })));
                    Ok(())
                })
                .unwrap();
            let path = dir.path().join(format!("focal-{focal}.psd"));
            crate::file_cmds::save_doc(&source.active().unwrap().doc, path.to_str().unwrap(), None).unwrap();
            let imported = photocraft_io::import(path.to_str().unwrap(), &std::fs::read(&path).unwrap()).unwrap().document;
            assert_eq!(camera_info(&imported).unwrap().focal_length_35mm, Some(focal));
            source.execute(LENS, params.clone()).unwrap();
            let st = source.active().unwrap();
            expected.push(st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().read_region(st.doc.bounds()));
            inputs.push(path);
        }
        assert_ne!(expected[0], expected[1], "the metadata produces observably distinct corrections");
        let output = dir.path().join("out");
        let mut batch = params;
        batch["files"] = json!(inputs);
        batch["output"] = json!(output);
        let result = session(8).execute(LENS_BATCH, batch).unwrap();
        assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
        for (input, expected) in inputs.iter().zip(expected) {
            let path = output.join(input.file_name().unwrap());
            let doc = photocraft_io::import(path.to_str().unwrap(), &std::fs::read(&path).unwrap()).unwrap().document;
            let actual = doc.layers.iter().find_map(Layer::surface).unwrap().read_region(doc.bounds());
            assert_eq!(actual, expected);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn lcp_profile_paths_work_for_single_and_batch_commands() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.lcp");
        std::fs::write(&path, r#"<CameraProfiles><PerspectiveModel FocalLengthX="1" FocalLengthY="1" RadialDistortParam1="0.5"/></CameraProfiles>"#).unwrap();
        let mut s = session(8);
        s.execute(LENS, json!({"profilePath": path})).unwrap();
        let input = dir.path().join("source.png");
        crate::file_cmds::save_doc(&s.active().unwrap().doc, input.to_str().unwrap(), None).unwrap();
        let output = dir.path().join("out");
        let result = s.execute(LENS_BATCH, json!({"files": [input], "output": output, "profilePath": path})).unwrap();
        assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
        assert!(output.join("source.png").is_file());
        // A batch's typed calibration no longer depends on a file after its first read.
        let params = json!({"profilePath": path});
        let resolved = lens_profile(LENS_BATCH, &params, None).unwrap().unwrap();
        std::fs::write(&path, "<broken>").unwrap();
        let mut scratch = session(8);
        scratch.precheck(LENS, &params).unwrap();
        lens_correction_with_profile(&mut scratch, &params, Some(&resolved)).unwrap();
        assert!(s.execute(LENS_BATCH, json!({"files": [input], "output": output, "profilePath": path})).is_err());
    }

    #[test]
    fn lens_correction_runs_undoes_and_resolves_profiles() {
        for depth in [8, 16] {
            let mut s = session(depth);
            assert!(s.is_enabled(LENS));
            let before = active_px(&s, 1, 40);
            let r = s.execute(LENS, json!({"distortion": 40, "vignetteAmount": -50})).unwrap();
            assert!(r["ms"].as_f64().is_some());
            let after = active_px(&s, 1, 40);
            assert!(after[3] < 0.5, "depth {depth}: middle of the side cleared by transparency edge: {after:?}");
            s.undo();
            assert_eq!(active_px(&s, 1, 40), before);
        }
        // EXIF-driven auto profile.
        let mut s = session(8);
        s.edit("exif", |doc, _| {
            doc.metadata.exif =
                Some(std::sync::Arc::new(exif::build(&exif::CameraInfo { focal_length: Some(16.0), focal_length_35mm: Some(24.0), ..Default::default() })));
            Ok(())
        })
        .unwrap();
        let r = s.execute(LENS, json!({"profile": "auto", "autoScale": true, "edge": "edgeExtension"})).unwrap();
        assert_eq!(r["params"]["profile"], "generic");
        assert_eq!(r["params"]["focalLength"], 24.0);
        assert!(r["scale"].as_f64().unwrap() >= 100.0);
        let r = s.execute(LENS, json!({"straighten": [[0, 0], [100, 5]]})).unwrap();
        assert!((r["angle"].as_f64().unwrap() + 2.862).abs() < 0.01, "{r}");
        assert!(s.execute(LENS, json!({"edge": "rainbow"})).is_err());
        assert!(s.execute(LENS, json!({"profile": "zeiss"})).is_err());
    }

    /// Strong distortion needs more than the 150 % the Scale field goes to.
    #[test]
    fn a_smart_filter_keeps_the_scale_that_auto_scale_found() {
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let r = s.execute(LENS, json!({"distortion": 100, "autoScale": true})).unwrap();
        let found = r["scale"].as_f64().unwrap();
        assert!(found > 150.0, "{r}");
        // Without the white Background under it.
        let uncovered = |s: &Session| {
            let mut doc = photocraft_doc::Document::clone(&s.active().unwrap().doc);
            doc.layers[0].visible = false;
            photocraft_compose::flatten(&doc).into_px().iter().filter(|px| px[3] < 0.99).count()
        };
        assert_eq!(uncovered(&s), 0);

        // An edit of something else keeps it. A scale that is given ends at 150; a new call refuses more.
        let layer = r["layer"].clone();
        let edit = |s: &mut Session, params: Value| s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 0, "params": params})).unwrap();
        edit(&mut s, json!({"vignetteAmount": -10}));
        assert_eq!(uncovered(&s), 0);
        edit(&mut s, json!({"scale": 300}));
        assert!(uncovered(&s) > 0, "150 % leaves the edges uncovered");
        assert!(session(8).execute(LENS, json!({"scale": 200})).is_err());
    }

    #[test]
    fn lens_correction_as_smart_filter() {
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let r = s.execute(LENS, json!({"vignetteAmount": 80, "edge": "edgeExtension"})).unwrap();
        let d = s.active().unwrap();
        let l = d.doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap();
        let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
        assert_eq!(sm.smart_filters.len(), 1);
        assert_eq!(sm.smart_filters[0].command, LENS);
        let corner = active_px(&s, 3, 3);
        assert!(corner[0] > 0.4, "{corner:?}");
    }

    #[test]
    fn lens_smart_filter_keeps_an_auto_scale_past_the_users_limit() {
        // Turned 45 degrees, the document needs far more than the 150% a user can set.
        let p = json!({"angle": 45, "autoScale": true, "edge": "transparency"});
        let mut s = session(8);
        let d = s.active().unwrap();
        let src = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone();
        let frame = d.doc.bounds();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let r = s.execute(LENS, p.clone()).unwrap();
        let scale = r["scale"].as_f64().unwrap();
        assert!(scale > 150.0, "{r}");
        let layer = r["layer"].clone();
        let stored = |s: &Session| {
            let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(LayerId(layer.as_u64().unwrap())).unwrap().content else { panic!("smart") };
            sm.smart_filters[0].params.clone()
        };
        let applied = |params: &Value| lens_params(LENS, params, frame, ColorMode::Rgb, None).unwrap().scale;
        let original = lens::correct(&src, frame, &lens_params(LENS, &p, frame, ColorMode::Rgb, None).unwrap());
        assert!(original == apply_to_surface(LENS, &stored(&s), &src, frame).unwrap(), "re-render differs");

        // An edit of another setting keeps it, and it limits what the edit can ask for.
        s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 0, "params": {"redCyan": 10}})).unwrap();
        assert_eq!(applied(&stored(&s)), scale);
        let raise = json!({"scale": scale, RESOLVED_SCALE: 1999});
        for replace in [false, true] {
            s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 0, "params": raise, "replace": replace})).unwrap();
            assert_eq!(applied(&stored(&s)), scale, "replace: {replace}");
            assert_eq!(stored(&s)[RESOLVED_SCALE], json!(scale), "replace: {replace}");
        }
        // A Scale an edit gives is capped, and the record stays.
        let typed = json!({"scale": 1999, RESOLVED_SCALE: 1999});
        s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 0, "params": typed})).unwrap();
        assert_eq!(applied(&stored(&s)), 150.0);
        assert_eq!(stored(&s)[RESOLVED_SCALE], json!(scale));
        // Without a resolved scale the user's limit holds, for a new command and for an edit.
        assert_eq!(applied(&json!({"scale": 1999})), 150.0);
        assert!(s.execute(LENS, json!({"scale": 1999})).is_err());
        assert!(s.execute(LENS, json!({"scale": scale + 1.0, RESOLVED_SCALE: scale})).is_err());
        assert!(crate::filters::validate_params(LENS, &json!({"scale": 1999})).is_err());
        // The params the command returned are valid when sent again, up to their record.
        assert!(crate::filters::validate_params(LENS, &r["params"]).is_ok(), "{r}");
        assert!(crate::filters::validate_params(LENS, &json!({"scale": scale + 1.0, RESOLVED_SCALE: scale})).is_err());
        assert!(crate::filters::validate_params(LENS, &json!({"scale": 10, RESOLVED_SCALE: scale})).is_err());
        s.execute(LENS, json!({"distortion": 10})).unwrap();
        s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 1, "params": raise})).unwrap();
        let LayerContent::Smart(sm) = &s.active().unwrap().doc.layer(LayerId(layer.as_u64().unwrap())).unwrap().content else { panic!("smart") };
        assert_eq!(applied(&sm.smart_filters[1].params), 150.0);
    }

    #[test]
    fn lens_correction_accepts_the_params_it_returned() {
        let first = session(8).execute(LENS, json!({"angle": 45, "autoScale": true, "edge": "transparency"})).unwrap();
        assert!(first["scale"].as_f64().unwrap() > 150.0, "{first}");
        let again = session(8).execute(LENS, first["params"].clone()).unwrap();
        assert_eq!(again["scale"], first["scale"], "{again}");
    }

    #[test]
    fn lens_smart_filter_keeps_the_exact_focal_length() {
        // A generic profile at a fractional focal length, and the auto profile from EXIF.
        let generic = json!({"profile": "generic", "focalLength": 27.4, "edge": "edgeExtension"});
        let auto = json!({"profile": "auto", "edge": "edgeExtension"});
        for (p, focal) in [(generic, 27.4), (auto, 18.5)] {
            let mut s = session(8);
            s.edit("exif", |doc, _| {
                doc.metadata.exif = Some(std::sync::Arc::new(exif::build(&exif::CameraInfo { focal_length: Some(18.5), ..Default::default() })));
                Ok(())
            })
            .unwrap();
            let d = s.active().unwrap();
            let src = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().clone();
            let (frame, info) = (d.doc.bounds(), camera_info(&d.doc));
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            let r = s.execute(LENS, p.clone()).unwrap();
            assert_eq!(r["params"]["focalLength"], focal, "{r}");
            // Re-rendering from the stored params gives the pixels the command rendered.
            let d = s.active().unwrap();
            let LayerContent::Smart(sm) = &d.doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap().content else { panic!("smart") };
            let original = lens::correct(&src, frame, &lens_params(LENS, &p, frame, ColorMode::Rgb, info.as_ref()).unwrap());
            let rerender = apply_to_surface(LENS, &sm.smart_filters[0].params, &src, frame).unwrap();
            assert!(original == rerender, "re-render differs for {p}");
        }
    }

    #[test]
    fn locked_smart_objects_refuse_lens_filters() {
        // As other filters do: a pixel or full lock (the layer's own or its group's) refuses the
        // smart filter, leaving the layer and the history as they were.
        let filters = [(LENS, json!({"distortion": 10})), (WIDE, json!({"model": "perspective", "scale": 90})), (RAW, json!({"saturation": -100}))];
        for lock in [json!({"all": true}), json!({"pixels": true})] {
            for on_group in [false, true] {
                for (cmd, p) in &filters {
                    let mut s = session(8);
                    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
                    let layer = s.active().unwrap().active_layer.unwrap();
                    if on_group {
                        s.execute("layer.new.groupFromLayers", json!({})).unwrap();
                    }
                    s.execute("layer.lockLayers", lock.clone()).unwrap();
                    s.execute("layer.select", json!({"layer": layer.0})).unwrap();
                    let locks = s.active().unwrap().doc.effective_locks(layer);
                    assert!(locks.all || locks.pixels, "the lock reaches the smart object ({lock}, group: {on_group})");
                    let steps = s.active().unwrap().history.past_len();
                    let r = s.execute(cmd, p.clone());
                    assert!(r.is_err(), "{cmd} edited a smart object locked with {lock} (group: {on_group}): {r:?}");
                    let st = s.active().unwrap();
                    let LayerContent::Smart(sm) = &st.doc.layer(layer).unwrap().content else { panic!("not smart") };
                    assert!(sm.smart_filters.is_empty(), "{cmd} {lock} group: {on_group}");
                    assert_eq!(st.history.past_len(), steps, "{cmd} {lock} group: {on_group}: no history step");
                }
            }
        }
    }

    #[test]
    fn adaptive_wide_angle_straightens() {
        let mut s = session(8);
        let r = s
            .execute(WIDE, json!({"model": "fisheye", "focalLength": 10, "constraints": [{"a": [10, 15], "b": [110, 15], "orientation": "horizontal"}]}))
            .unwrap();
        assert_eq!(r["model"], "fisheye");
        assert!(r["residual"].as_f64().unwrap() < 2.0, "{r}");
        assert!(s.execute(WIDE, json!({"constraints": [{"a": [0, 0]}]})).is_err());
        // Smart filter re-render.
        let mut s = session(16);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(WIDE, json!({"model": "perspective", "scale": 90})).unwrap();
        assert!(active_px(&s, 1, 1)[3] < 0.5);
    }

    #[test]
    fn camera_raw_filter_on_layers_selection_and_smart_objects() {
        for depth in [8, 16, 32] {
            let mut s = session(depth);
            assert!(s.is_enabled(RAW));
            let before = active_px(&s, 60, 40);
            s.execute(RAW, json!({"exposure": 1.0, "vibrance": 30, "clarity": 20})).unwrap();
            let after = active_px(&s, 60, 40);
            assert!(after[1] > before[1] + 0.05, "depth {depth}: {before:?} → {after:?}");
            s.undo();
        }
        // Selection limits it.
        let mut s = session(8);
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 60, "height": 80})).unwrap();
        let inside_before = active_px(&s, 10, 40);
        let outside_before = active_px(&s, 100, 40);
        s.execute(RAW, json!({"exposure": -1.0})).unwrap();
        assert!(active_px(&s, 10, 40)[1] < inside_before[1]);
        assert_eq!(active_px(&s, 100, 40), outside_before);
        assert!(s.execute(RAW, json!({"exposure": "bright"})).is_err());
        let legacy_curve = json!([[0, 0], [60, 40], [60, 200], [255, 255]]);
        assert!(s.execute(RAW, json!({"pointCurve": legacy_curve})).is_err(), "new curves are validated");
        // A curve an older editor saved must still re-apply as a Smart Filter.
        let surf = s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap().clone();
        let stored = apply_to_surface(RAW, &json!({"pointCurve": legacy_curve, "exposure": 1.0}), &surf, Rect::new(0, 0, 120, 80));
        assert!(stored.is_some(), "a stored legacy curve must not drop the whole filter");
        // Smart filter.
        let mut s = session(8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(RAW, json!({"saturation": -100})).unwrap();
        let p = active_px(&s, 60, 40);
        assert!((p[0] - p[2]).abs() < 0.01, "{p:?}");
    }

    #[test]
    fn camera_raw_decodes_light_with_the_documents_curve() {
        // A raw opens in ProPhoto (gamma 1.8): the filter keeps that with its settings, so Whites,
        // Blacks, Shadows and Highlights work on the same light as when it was applied.
        let mut s = session(16);
        s.execute("edit.assignProfile", json!({"profile": "prophoto-compat"})).unwrap();
        assert_eq!(encoding_gamma(&s.active().unwrap().doc), 1.8);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(RAW, json!({"shadows": 40, "whites": -30})).unwrap();
        let d = s.active().unwrap();
        let filters = match &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
            LayerContent::Smart(so) => so.smart_filters.clone(),
            _ => panic!("smart object expected"),
        };
        assert_eq!(filters[0].params["encodingGamma"], json!(1.8));
        // sRGB documents use the sRGB curve, the default, and store nothing.
        let mut s = session(8);
        assert_eq!(encoding_gamma(&s.active().unwrap().doc), 0.0);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute(RAW, json!({"shadows": 40})).unwrap();
        let d = s.active().unwrap();
        if let LayerContent::Smart(so) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
            assert!(so.smart_filters[0].params.get("encodingGamma").is_none());
        }
    }

    #[test]
    fn camera_raw_settings_clamp_sharpen_detail_without_changing_valid_values() {
        for (stored, expected) in [(-1.0, 0.0), (0.0, 0.0), (37.5, 37.5), (100.0, 100.0), (101.0, 100.0)] {
            let params = raw_params(RAW, &json!({"sharpenDetail": stored})).unwrap();
            assert_eq!(params.sharpen_detail, expected);
        }
    }

    #[test]
    fn camera_raw_rejects_an_area_too_large_to_develop() {
        // #962: `area.width() * area.height()` overflowed u32 on a legal 65536×65536 canvas,
        // so `run` panicked and dispatch reported an internal error.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "background": "transparent"})).unwrap();
        s.execute("image.canvasSize", json!({"width": 65536, "height": 65536, "extensionColor": "transparent"})).unwrap();
        let err = s.execute(RAW, json!({"exposure": 1})).unwrap_err();
        assert!(matches!(err, EngineError::BadParams { .. }), "{err}");
        assert!(err.to_string().contains("too large"), "{err}");
        // The surface function itself never overflows either: an oversized area is left alone.
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        let cr = raw_params(RAW, &json!({"exposure": 1})).unwrap();
        let out = camera_raw_surface(surf, Rect::from_xywh(0, 0, 65536, 65536), &cr, &camera_raw::DevelopInputs::default());
        assert_eq!(out.content_bounds(), surf.content_bounds());
        // A normal document still develops.
        let mut s = session(8);
        s.execute(RAW, json!({"exposure": 1})).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn lens_correction_batch_over_files() {
        let dir = std::env::temp_dir().join(format!("pc-lens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let mut s = session(8);
        s.execute("layer.flattenImage", json!({})).unwrap();
        for k in 0..2 {
            let path = dir.join("in").join(format!("shot{k}.png"));
            crate::file_cmds::save_doc(&s.active().unwrap().doc, path.to_str().unwrap(), None).unwrap();
        }
        let r = s
            .execute(
                LENS_BATCH,
                json!({"input": dir.join("in").to_str().unwrap(), "output": dir.join("out").to_str().unwrap(), "vignetteAmount": 60, "edge": "edgeExtension"}),
            )
            .unwrap();
        assert_eq!(r["files"].as_array().unwrap().len(), 2, "{r}");
        assert!(r["errors"].as_array().unwrap().is_empty());
        assert!(dir.join("out").join("shot0.png").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "lens_batch_close_tests.rs"]
mod lens_batch_close_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "lens_batch_overlap_tests.rs"]
mod lens_batch_overlap_tests;
#[cfg(test)]
#[path = "wide_angle_selection_tests.rs"]
mod wide_angle_selection_tests;

#[cfg(test)]
#[path = "lens_selection_tests.rs"]
mod lens_selection_tests;

#[cfg(test)]
#[path = "lens_last_filter_tests.rs"]
mod lens_last_filter_tests;

#[cfg(test)]
#[path = "lens_angle_range_tests.rs"]
mod lens_angle_range_tests;

#[cfg(test)]
#[path = "lens_green_magenta_tests.rs"]
mod lens_green_magenta_tests;
