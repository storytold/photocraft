//! `filter.*` commands (Photoshop's Filter menu) backed by `photocraft-algo`.
//!
//! Every command acts on the active pixel layer (or the cached pixels of a
//! smart object, recording a smart filter), respects the selection, and is
//! undoable. `filter.lastFilter` re-runs the most recent filter command.

use photocraft_algo::{
    self as algo, Distribution, FilterParams, PolarMode, Preserve, RadialMethod, RadialQuality, RippleSize, SpherizeMode, UndefinedAreas, WaveType,
};
use photocraft_doc::{Layer, LayerContent, SmartFilter};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub(crate) mod one_step;
mod validation;
pub(crate) use validation::{validate_params, validate_stored_params};

fn f(p: &Value, k: &str, d: f32) -> f32 {
    p.get(k).and_then(Value::as_f64).map_or(d, |v| v as f32)
}
/// Emboss's angle within half a turn: past it, the same direction one turn away. Exactly 360 and -360 are 180, not 0,
/// as the reference application draws them (#29756).
/// Worked in f64: near 360 an f32 rounds a value such as 359.99999 to exactly 360.
fn emboss_angle(angle: f64) -> f32 {
    (match angle.clamp(-360.0, 360.0) {
        a if a.abs() == 360.0 => 180.0,
        a if a > 180.0 => a - 360.0,
        a if a < -180.0 => a + 360.0,
        a => a,
    }) as f32
}
fn i(p: &Value, k: &str, d: i32) -> i32 {
    // Clamped like the neighbouring filter params: an out-of-range value saturates instead of
    // wrapping through `as i32` (`3e9` used to come back as a negative offset).
    p.get(k).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))).map_or(d, |v| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}
fn b(p: &Value, k: &str, d: bool) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(d)
}
fn s<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or(d)
}
fn seed(p: &Value) -> u32 {
    // New calls accept the entire documented u32 range; keep legacy record decoding otherwise.
    p.get("seed").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or_else(|| i(p, "seed", 0) as u32)
}
fn undefined(p: &Value) -> UndefinedAreas {
    match s(p, "undefinedAreas", "wrap") {
        "repeat" => UndefinedAreas::Repeat,
        "transparent" => UndefinedAreas::Transparent,
        _ => UndefinedAreas::Wrap,
    }
}

/// Minimum / Maximum › Preserve (Photoshop's default is Squareness).
fn preserve(p: &Value) -> Preserve {
    if s(p, "preserve", "squareness") == "roundness" { Preserve::Roundness } else { Preserve::Squareness }
}

/// The radius Minimum runs with: up to 500 (#30894), and at least 0.2, or 1 for Squareness, which counts whole pixels (#30889).
fn minimum_radius(p: &Value) -> f64 {
    let smallest = if preserve(p) == Preserve::Squareness { 1.0 } else { 0.2 };
    p.get("radius").and_then(Value::as_f64).unwrap_or(1.0).clamp(smallest, 500.0)
}

/// Puts the radius that Minimum runs with in `params`, the stored settings of a smart filter or a filter layer, in place of one
/// out of range (#30894).
/// Any other filter, and a radius that is not a number, is left as it is.
pub(crate) fn store_run_radius(id: &str, params: &mut Value) {
    if id != "filter.other.minimum" {
        return;
    }
    let used = minimum_radius(params);
    if let Value::Object(m) = params
        && m.get("radius").and_then(Value::as_f64).is_some_and(|asked| asked != used)
    {
        m.insert("radius".into(), json!(used));
    }
}

/// Maximum with Squareness works on whole pixels, so a new radius below 1 is taken as 1 rather than
/// doing nothing (#30774). This is for params about to run or be stored, not for [`params_for`]: a
/// stored record (`old`) that keeps its radius and Squareness renders as it did.
pub(crate) fn floor_new_maximum_radius(id: &str, params: &mut Value, old: Option<&Value>) {
    if id != "filter.other.maximum" || preserve(params) != Preserve::Squareness {
        return;
    }
    let radius = f(params, "radius", 1.0);
    if radius >= 1.0 || old.is_some_and(|old| preserve(old) == Preserve::Squareness && f(old, "radius", 1.0) == radius) {
        return;
    }
    if let Some(value) = params.get_mut("radius") {
        *value = json!(1.0);
    }
}

/// One-step presets (no dialog): the history step they record (their own name, not the generic
/// algorithm's) and the fixed parameters, tuned to match the reference app's fixed-strength filters.
fn preset(id: &str) -> Option<(&'static str, FilterParams)> {
    Some(match id {
        "filter.blur.blur" => ("Blur", FilterParams::Blur { transparency_locked: false }),
        "filter.blur.blurMore" => ("Blur More", FilterParams::BlurMore { transparency_locked: false }),
        "filter.sharpen.sharpen" => ("Sharpen", FilterParams::UnsharpMaskGaussian { amount: 60.0, radius: 0.5, threshold: 0.0 }),
        "filter.sharpen.sharpenMore" => ("Sharpen More", FilterParams::UnsharpMaskGaussian { amount: 150.0, radius: 0.6, threshold: 0.0 }),
        "filter.sharpen.sharpenEdges" => ("Sharpen Edges", FilterParams::UnsharpMaskGaussian { amount: 100.0, radius: 0.8, threshold: 6.0 }),
        "filter.noise.despeckle" => ("Despeckle", FilterParams::SurfaceBlur { radius: 2.0, threshold: 12.0 }),
        _ => return None,
    })
}

/// What Box Blur says on a pixel layer with nothing on it, with or without a selection, as the reference application
/// does (#27243).
pub const BOX_BLUR_EMPTY: &str = "Could not complete the Box Blur command because the selected area is empty.";

/// What Minimum says on a pixel layer that shows nothing, with or without a selection (#30898). Pixels the Eraser
/// cleared keep their colour bytes and count as nothing; paint beside the canvas counts.
pub const MINIMUM_EMPTY: &str = "Could not complete the Minimum command because the selected area is empty.";

/// Offset refuses the same empty targets as Minimum, with its own command name (#31300).
pub const OFFSET_EMPTY: &str = "Could not complete the Offset command because the selected area is empty.";

/// Why Lens Blur refuses an alpha channel as its depth on a Smart Object: a smart filter re-renders from its params
/// alone, without the document's channels, so the depth would be lost (#7400). Applying it and editing a recorded
/// filter's params both refuse it.
pub(crate) const LENS_BLUR_CHANNEL_ON_SMART: &str = "Lens Blur can't read an alpha channel as depth on a Smart Object: rasterize the layer first";

/// Builds the algorithm parameters for a filter command id from JSON params
/// (Photoshop dialog units). Stored smart filters and previews retain their tolerant decoding;
/// new command invocations pass through `validate_params` before any document changes.
pub fn params_for(id: &str, p: &Value) -> Option<FilterParams> {
    plain_params(id, p).or_else(|| crate::filters_ext::params_for(id, p))
}

/// Whether `id` is one of the plain filters of [`specs`], whose precondition is
/// [`has_filterable_layer`].
pub(crate) fn is_plain_filter(id: &str) -> bool {
    plain_params(id, &Value::Null).is_some()
}

/// [`params_for`] for the plain filters of [`specs`].
fn plain_params(id: &str, p: &Value) -> Option<FilterParams> {
    if let Some((_, fp)) = preset(id) {
        return Some(fp);
    }
    Some(match id {
        "filter.blur.average" => FilterParams::Average,
        "filter.blur.gaussianBlur" => FilterParams::GaussianBlur { radius: f(p, "radius", 1.0).clamp(0.1, 1000.0) },
        "filter.blur.boxBlur" => FilterParams::BoxBlur { radius: f(p, "radius", 1.0).clamp(1.0, 2000.0) },
        "filter.blur.motionBlur" => {
            FilterParams::MotionBlur { angle: f(p, "angle", 0.0).clamp(-360.0, 360.0), distance: f(p, "distance", 10.0).clamp(1.0, 2000.0) }
        }
        "filter.blur.radialBlur" => FilterParams::RadialBlur {
            amount: f(p, "amount", 10.0).clamp(1.0, 100.0),
            method: if s(p, "method", "spin") == "zoom" { RadialMethod::Zoom } else { RadialMethod::Spin },
            quality: match s(p, "quality", "good") {
                "draft" => RadialQuality::Draft,
                "best" => RadialQuality::Best,
                "good" => RadialQuality::Good,
                _ => RadialQuality::Good,
            },
            center_x: f(p, "centerX", 0.5).clamp(0.0, 1.0),
            center_y: f(p, "centerY", 0.5).clamp(0.0, 1.0),
        },
        "filter.blur.surfaceBlur" => {
            FilterParams::SurfaceBlur { radius: f(p, "radius", 5.0).clamp(1.0, 100.0), threshold: f(p, "threshold", 15.0).clamp(2.0, 255.0) }
        }
        "filter.sharpen.unsharpMask" => FilterParams::UnsharpMask {
            amount: f(p, "amount", 50.0).clamp(1.0, 500.0),
            radius: f(p, "radius", 1.0).clamp(0.1, 1000.0),
            threshold: f(p, "threshold", 0.0).clamp(0.0, 255.0),
        },
        "filter.sharpen.smartSharpen" => FilterParams::SmartSharpen {
            amount: f(p, "amount", 100.0).clamp(0.0, 500.0),
            radius: f(p, "radius", 1.0).clamp(0.0, 64.0),
            reduce_noise: f(p, "reduceNoise", 10.0).clamp(0.0, 100.0),
        },
        "filter.other.highPass" => FilterParams::HighPass { radius: f(p, "radius", 10.0).clamp(0.1, 1000.0) },
        "filter.noise.addNoise" => FilterParams::AddNoise {
            amount: f(p, "amount", 12.5).clamp(0.1, 400.0),
            distribution: if s(p, "distribution", "uniform") == "gaussian" { Distribution::Gaussian } else { Distribution::Uniform },
            monochromatic: b(p, "monochromatic", false),
            seed: seed(p),
        },
        "filter.noise.median" => FilterParams::Median { radius: f(p, "radius", 1.0).clamp(1.0, 500.0) },
        "filter.noise.dustAndScratches" => {
            FilterParams::DustAndScratches { radius: f(p, "radius", 1.0).clamp(1.0, 500.0), threshold: f(p, "threshold", 0.0).clamp(0.0, 255.0) }
        }
        "filter.other.minimum" => FilterParams::Minimum { radius: minimum_radius(p) as f32, preserve: preserve(p) },
        "filter.other.maximum" => FilterParams::Maximum { radius: f(p, "radius", 1.0).clamp(0.2, 500.0), preserve: preserve(p) },
        "filter.other.offset" => FilterParams::Offset { horizontal: i(p, "horizontal", 0), vertical: i(p, "vertical", 0), undefined: undefined(p) },
        "filter.pixelate.mosaic" => FilterParams::Mosaic { cell_size: f(p, "cellSize", 10.0).clamp(2.0, 200.0) },
        "filter.stylize.emboss" => FilterParams::Emboss {
            angle: emboss_angle(p.get("angle").and_then(Value::as_f64).unwrap_or(135.0)),
            height: f(p, "height", 3.0).clamp(1.0, 100.0),
            amount: f(p, "amount", 100.0).clamp(1.0, 500.0),
        },
        "filter.stylize.findEdges" => FilterParams::FindEdges,
        "filter.stylize.solarize" => FilterParams::Solarize,
        "filter.distort.twirl" => FilterParams::Twirl { angle: f(p, "angle", 50.0).clamp(-999.0, 999.0) },
        "filter.distort.pinch" => FilterParams::Pinch { amount: f(p, "amount", 50.0).clamp(-100.0, 100.0) },
        "filter.distort.spherize" => FilterParams::Spherize {
            amount: f(p, "amount", 100.0).clamp(-100.0, 100.0),
            mode: match s(p, "mode", "normal") {
                "horizontalOnly" => SpherizeMode::HorizontalOnly,
                "verticalOnly" => SpherizeMode::VerticalOnly,
                _ => SpherizeMode::Normal,
            },
        },
        "filter.distort.wave" => FilterParams::Wave {
            generators: i(p, "generators", 5).clamp(1, 999) as u32,
            wavelength_min: f(p, "wavelengthMin", 10.0).clamp(1.0, 998.0),
            wavelength_max: f(p, "wavelengthMax", 120.0).clamp(2.0, 999.0),
            amplitude_min: f(p, "amplitudeMin", 5.0).clamp(1.0, 998.0),
            amplitude_max: f(p, "amplitudeMax", 35.0).clamp(1.0, 999.0),
            wave_type: match s(p, "type", "sine") {
                "triangle" => WaveType::Triangle,
                "square" => WaveType::Square,
                _ => WaveType::Sine,
            },
            undefined: undefined(p),
            seed: seed(p),
        },
        "filter.distort.ripple" => FilterParams::Ripple {
            amount: f(p, "amount", 100.0).clamp(-999.0, 999.0),
            size: match s(p, "size", "medium") {
                "small" => RippleSize::Small,
                "large" => RippleSize::Large,
                _ => RippleSize::Medium,
            },
        },
        "filter.distort.polarCoordinates" => FilterParams::PolarCoordinates {
            mode: if s(p, "mode", "rectangularToPolar") == "polarToRectangular" { PolarMode::PolarToRectangular } else { PolarMode::RectangularToPolar },
        },
        _ => return None,
    })
}

/// Runs filter command `id` with JSON `params` on `surf` (the pixel function behind every
/// `filter.*` command; smart filters re-run it on re-render). `bounds` frames distortions;
/// `selection` limits the result. Like layer filters, neighbourhood filters repeat the edge pixels
/// `None` for ids that aren't pixel filters. `Err` when the requesting session's authority denies
/// the filter's params (an ambient path the session may not read): the caller must surface the
/// error rather than render unfiltered pixels.
pub fn apply_filter_to_surface(
    id: &str,
    params: &Value,
    surf: &photocraft_raster::Surface,
    bounds: photocraft_geom::Rect,
    selection: Option<&photocraft_raster::Surface>,
    canvas: photocraft_geom::Rect,
) -> Result<Option<photocraft_raster::Surface>> {
    apply_filter_to_surface_in(id, params, surf, bounds, selection, canvas, &crate::jobs::JobCtx::new())
}

/// Render a stored filter with the caller's cancellation context, including custom kernel preparation.
pub(crate) fn apply_filter_to_surface_in(
    id: &str,
    params: &Value,
    surf: &photocraft_raster::Surface,
    bounds: photocraft_geom::Rect,
    selection: Option<&photocraft_raster::Surface>,
    canvas: photocraft_geom::Rect,
    ctx: &crate::jobs::JobCtx,
) -> Result<Option<photocraft_raster::Surface>> {
    ctx.check()?;
    // Replays bypass command dispatch; nested paths must still obey the requesting session's
    // authority, including adjustment LUTs and plug-ins, before any resolver can read them.
    crate::jobs::authorize_render_command(id, params)?;
    // The stack owns progress across filters; the operations below only inherit cancellation.
    let cancelled = || ctx.cancelled();
    let ctl = photocraft_raster::Interrupt::cancel_only(&cancelled);
    // Liquify / Puppet Warp / Perspective Warp smart filters (distort_cmds), interrupted mid-warp
    // by the job's Cancel (#210).
    if let Some(out) = crate::distort_cmds::apply_to_surface_with(id, params, surf, canvas, &ctl) {
        return out.map(Some);
    }
    // Lens Correction / Adaptive Wide Angle / Camera Raw smart filters (lens_cmds).
    if let Some(out) = crate::lens_cmds::apply_to_surface(id, params, surf, canvas) {
        return Ok(Some(out));
    }
    // Image › Adjustments recorded as smart filters (Levels, Curves, Shadows/Highlights… from PSD).
    if let Some(kind) = id.strip_prefix("image.adjustments.") {
        return crate::adjust_cmds::adjust_as_filter(kind, params, surf, None, false, None);
    }
    // Levels saved with Auto (from a PSD): measured again on what the filter gets, with the clip of the Image menu's
    // commands. A channel whose clipped range is empty stays as it is; those commands stretch at least one level.
    if let Some(kind) = auto_levels_kind(id) {
        return auto_levels(kind, surf, bounds, &ctl).map(Some);
    }
    // WebAssembly plug-in smart filters (plugin_cmds).
    if id == crate::plugin_cmds::RUN {
        return crate::plugin_cmds::apply_to_surface(id, params, surf, selection, canvas, ctx);
    }
    let Some(mut fp) = params_for(id, params) else { return Ok(None) };
    // A map that can no longer be read (moved or deleted since) leaves the pixels alone, like an
    // unknown filter; the command itself already refused an unreadable map when it was added.
    match crate::filters_ext::resolve_map_path(&mut fp, params, &ctl) {
        Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
        Err(e) if matches!(fp, FilterParams::CustomShapeBlur { .. }) => return Err(e),
        Err(_) => return Ok(None),
        Ok(()) => {}
    }
    let sel_bounds = selection.map(photocraft_raster::Surface::content_bounds);
    let content = surf.content_bounds();
    let area = pixel_filter_area(surf, &fp, content, bounds, sel_bounds);
    let frame = if id == "filter.distort.displace" && params["__mockupSurface"] == true {
        crate::smart_cmds::mockup::sampling_frame(params, bounds)
    } else {
        distort_frame(id, &fp, bounds, content, sel_bounds.is_some_and(|b| !b.is_empty()))
    };
    let extent = canvas.union(&content);
    // The whole layer is read at once here, so one pixel far off the canvas could ask for any amount.
    let _working = turns_rows(&fp)
        .then(|| photocraft_raster::memory::try_reserve_operation(algo::working_bytes_in(&fp, area, frame, surf.format().channels(), extent)))
        .transpose()
        .map_err(EngineError::Other)?;
    algo::try_apply_in_with(surf, &fp, area, frame, selection, extent, &ctl).map(Some).map_err(filter_error)
}

/// The analysis of an Image menu Auto command a Levels smart filter can hold (#28028).
fn auto_levels_kind(id: &str) -> Option<algo::tone::auto_levels::Kind> {
    use algo::tone::auto_levels::Kind;
    match id {
        "image.autoTone" => Some(Kind::Tone),
        "image.autoContrast" => Some(Kind::Contrast),
        _ => None,
    }
}

/// `surf` with the Levels that `kind` finds for its pixels inside `bounds`.
fn auto_levels(kind: algo::tone::auto_levels::Kind, surf: &Surface, bounds: Rect, ctl: &photocraft_raster::Interrupt<'_>) -> Result<Surface> {
    use algo::tone::auto_levels::{Error, analyze};
    use photocraft_doc::adjust::LevelsChannel;
    let rows = analyze(surf, bounds, kind, ctl).map_err(|e| match e {
        Error::Cancelled => EngineError::Cancelled,
        e => EngineError::Other(e.to_string()),
    })?;
    let per_channel = rows.map(|[in_black, in_white, gamma]| LevelsChannel { in_black, in_white, gamma, ..LevelsChannel::default() });
    let levels =
        photocraft_doc::Adjustment::Levels { master: LevelsChannel::default(), per_channel, space: Default::default(), black: LevelsChannel::default() };
    let mut out = surf.clone();
    crate::pixels::adjust_surface(&mut out, &levels, None, surf.format().mode).map_err(EngineError::Other)?;
    Ok(out)
}

/// Average uses the layer's pixel rectangle inside the canvas or selection. The implicit
/// transparent black beyond it would dilute the mean and write colour into empty padding.
fn pixel_filter_area(surf: &Surface, params: &FilterParams, content: Rect, bounds: Rect, selection: Option<Rect>) -> Rect {
    let bounds = if matches!(params, FilterParams::Average) && surf.format().alpha && surf.default_pixel().iter().all(|&sample| sample == 0.0) {
        bounds.intersect(&content)
    } else if turns_rows(params) && selection.is_none_or(|s| s.is_empty()) {
        bounds.union(&content)
    } else {
        bounds
    };
    algo::output_area(params, content, bounds, selection)
}

/// Preserve checked native diagnostics; legacy kernels retain their working-data failure.
fn filter_error(error: algo::ApplyError) -> EngineError {
    if error.is_cancelled() { EngineError::Cancelled } else { EngineError::Other(error.to_string()) }
}

/// Whether the filter turns whole rows of the layer, its pixels past the canvas included (measured, #32458).
fn turns_rows(params: &FilterParams) -> bool {
    matches!(params, FilterParams::Wind { method: algo::WindMethod::Stagger, .. })
}

/// `surf` with the colours a colour-only edit goes by: as stored, clear pixels' too, all opaque and
/// with the channels it leaves alone at zero. Stagger judges the brightness of these (measured, #32458).
fn stored_colors(
    surf: &photocraft_raster::Surface,
    colors: crate::color_channels::ColorChannels,
    ctx: &crate::jobs::JobCtx,
) -> Result<photocraft_raster::Surface> {
    let format = surf.format();
    let count = surf.channels() - usize::from(format.alpha);
    let fix = |pixel: &mut [f32]| {
        for (i, v) in pixel.iter_mut().enumerate() {
            if i >= count {
                *v = 1.0;
            } else if !colors.contains(i) {
                *v = 0.0;
            }
        }
    };
    let mut default = surf.default_pixel();
    fix(&mut default);
    let mut out = photocraft_raster::Surface::with_default(format, &default);
    for (at, _) in surf.tiles() {
        ctx.check()?;
        let mut region = surf.read_region(at.rect());
        region.chunks_exact_mut(surf.channels()).for_each(fix);
        out.write_region(at.rect(), &region);
    }
    Ok(out)
}

/// The frame of filter `id` on pixels covering `content`: without a selection, Displace frames the
/// canvas and the layer's pixels past it, as Photoshop does: it stretches or tiles its map over
/// them and repeats their edge pixels (#10444). Wind's Stagger turns its rows within the same
/// frame. Anything else keeps `bounds`, the selection's or the canvas. Displace's output area is
/// unchanged.
fn distort_frame(id: &str, params: &FilterParams, bounds: photocraft_geom::Rect, content: photocraft_geom::Rect, selected: bool) -> photocraft_geom::Rect {
    if selected || content.is_empty() || (id != "filter.distort.displace" && !turns_rows(params)) { bounds } else { bounds.union(&content) }
}

pub(crate) fn has_filterable_layer(s: &Session) -> std::result::Result<(), String> {
    // A targeted alpha channel or Quick Mask is filtered instead of the layer (channel_cmds).
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    pixel_layer_filterable(s)
}

/// [`has_filterable_layer`] for a filter on the active layer's pixels, whatever the Channels panel
/// targets: a call that names the layer's pixels while the panel targets a channel is judged on
/// the layer (`channel_cmds::mask_target_enabled`, #17243).
pub(crate) fn pixel_layer_filterable(s: &Session) -> std::result::Result<(), String> {
    if let Some(why) = crate::ink_background_refusal(s) {
        return Err(why.into());
    }
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    let l = d.doc.layer(id).ok_or("no active layer")?;
    match &l.content {
        // A filter would change only the variation showing, and picking another one would lose
        // it: a generative layer is rasterized first, as for painting (#17243).
        LayerContent::Raster(_) if l.generative.is_some() => Err(crate::generative_cmds::PAINT_REFUSAL.into()),
        LayerContent::Raster(_) => Ok(()),
        LayerContent::Smart(sm) if sm.cache.is_some() => Ok(()),
        other => Err(format!("filters need a pixel layer (active layer is {} {} layer)", other.article(), other.kind_name())),
    }
}

/// A filter's `"rasterize"` param (#8490): with `true`, a shape, type, fill or generative layer
/// the filter can't run on is rasterized first (its `layer.rasterize.*` command), then filtered,
/// as the reference application's Rasterize answer does. Both are their own journal entries, so a recorded action
/// replays them as two steps, and their own history steps, except for Last Filter on a type layer: that is one step
/// named after the filter, and a filter that fails or is cancelled brings the type layer back, unless the document was
/// closed or changed meanwhile, or a recorded action took the rasterize step in (#30213). Any other filter refused right after the rasterize step
/// (inline) leaves the layer as it was; one that runs as a background job and then fails or is
/// cancelled keeps the rasterize step, which `edit.undo` takes back. A locked layer is refused
/// before anything is rasterized. A filter the document's mode refuses (Solarize or Difference Clouds in Lab, Sharpen
/// Edges, Reduce Noise or Despeckle on RGB 32-bit pixels, or a Last Filter that repeats one) rasterizes nothing and gives the mode's reason, also for a locked layer.
/// Without the flag, or with `false`, the filter runs as it would, refused on such a layer. `None`
/// when the call has no `rasterize` param.
pub(crate) fn rasterize_then_filter(s: &mut Session, id: &str, params: &Value, background: bool) -> Option<Result<crate::jobs::Started>> {
    if !id.starts_with("filter.") {
        return None;
    }
    let flag = params.get("rasterize")?;
    let Some(rasterize) = flag.as_bool() else {
        return Some(Err(EngineError::BadParams { cmd: id.to_string(), msg: "`rasterize` must be true or false".into() }));
    };
    let mut params = params.clone();
    if let Value::Object(m) = &mut params {
        m.remove("rasterize");
    }
    let repeats = id == "filter.lastFilter";
    // Last Filter decides on the filter it repeats, with the same target: one that runs on the
    // layer's mask needs no rasterized layer.
    let (id, params) = repeat_last_filter(s, id, &params).unwrap_or((id.to_string(), params));
    let id = id.as_str();
    // A call that is wrong whatever the layer fails before anything is rasterized.
    if let Err(e) = crate::registry::spec(id).and_then(|spec| s.validate_params(id, spec, &params)) {
        return Some(Err(e));
    }
    // A read-only catalogue query has nothing to rasterize for.
    let lists = id == "filter.filterGallery" && params.get("list").and_then(Value::as_bool) == Some(true);
    // A Filter Gallery that the document's mode or depth refuses (or a Last Filter that repeats it)
    // rasterizes nothing: the dispatch below gives that reason, also for a locked layer.
    let refused = crate::gallery_cmds::mode_refusal(s, id, &crate::channel_cmds::inject_target(s, id, params.clone())).is_some();
    // Solarize in a Lab document likewise (#30264), whether the call is Solarize or a Last Filter that repeats it; a targeted mask or channel is not refused.
    let refused = refused || s.lab_refuses_solarize(id, &params);
    // And Difference Clouds in a Lab document (#30233), under the same rule.
    let refused = refused || s.lab_refuses_difference_clouds(id, &params);
    // Sharpen Edges, Reduce Noise and Despeckle on the RGB pixels of a 32-bit document likewise.
    let refused = refused || s.rgb_32_bit_refuses_filter(id, &params);
    // Find Edges and Solarize likewise (#30263).
    let refused = refused || s.stylize_32_bit_refuses_filter(id, &params);
    // And the filters of the mode and depth table, such as Tiles on the RGB pixels of a 16-bit or 32-bit document (#32177).
    let refused = refused || s.mode_refuses_filter(id, &params);
    let command = if rasterize && !lists && !refused { rasterize_command(s, &params) } else { None };
    // Whether the filter can run on the target layer as it is: the precondition is checked on the
    // layer the call names, not the active one, as the filter itself resolves it.
    let command = command.filter(|&(_, layer)| !runs_on_layer(s, id, &params, layer));
    let Some((command, layer)) = command else { return Some(s.dispatch(id, params, background)) };
    // The filter would refuse a locked layer after the rasterize step, which a background job can't
    // take back (Last Filter's on a type layer can): refuse it before anything changes.
    if let Some(d) = s.active() {
        let locks = d.doc.effective_locks(layer);
        if (locks.pixels || locks.all)
            && let Some(l) = d.doc.layer(layer)
        {
            return Some(Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name))));
        }
    }
    let checkpoint = s.active.and_then(|index| s.docs.get(index).map(|state| (index, state.clone())));
    let journal = s.journal.len();
    let typed_layer = s.typed_layer;
    // The rasterize step marks a recording automation's (`note_step_origin`); a rollback drops that step.
    let provenance = s.recording.target.and_then(|(_, idx)| crate::actions_cmds::ActionsExt::actions(s).list.action(idx).map(|a| (idx, a.automation)));
    let shared = s.shared_step.clone();
    let one_step = repeats && command == "layer.rasterize.type";
    if one_step && let Some((_, state)) = &checkpoint {
        s.shared_step = Some(one_step::key(state));
    }
    if let Err(e) = s.dispatch(command, json!({ "layer": layer.0 }), false) {
        s.shared_step = shared;
        return Some(Err(e));
    }
    // The rasterizing ends its step (`compound`), so later edits can't join it: the filter does.
    let joined = s.shared_step.clone();
    if one_step && let Some(state) = s.active_mut() {
        state.coalesce = joined;
    }
    let rasterized = s.active().map(|state| state.doc.clone());
    let result = s.dispatch(id, params, background);
    s.shared_step = shared;
    if let (true, Ok(crate::jobs::Started::Job(job)), Some((_, state)), Some(rasterized)) = (one_step, &result, &checkpoint, rasterized) {
        let list_revision = crate::actions_cmds::ActionsExt::actions(s).list.revision();
        let history_state = s.active().map_or(0, |active| active.history.current_id());
        let before = one_step::Unrasterize { before: (**state).clone(), rasterized, history_state, journal, typed_layer, provenance, list_revision };
        s.unrasterize_unless_applied(*job, before);
    }
    if result.is_err()
        && let Some((index, state)) = checkpoint
        && s.docs.get(index).is_some_and(|current| current.doc.id == state.doc.id)
    {
        // In place, so the document keeps its identity (`Tracked::source`) for the UI state keyed by it.
        *s.docs[index] = state.into_inner();
        s.journal.truncate(journal);
        s.typed_layer = typed_layer;
        if let Some((idx, automation)) = provenance {
            let _ = crate::actions_cmds::ActionsExt::actions_mut(s).list.set_automation(idx, automation);
        }
    }
    Some(result)
}

/// Whether the filter's precondition holds with `layer` as the active layer (the active layer is
/// restored), so it can run on that layer without rasterizing it.
fn runs_on_layer(s: &mut Session, id: &str, params: &Value, layer: photocraft_doc::LayerId) -> bool {
    let active = s.active().and_then(|d| d.active_layer);
    if let Some(d) = s.active_mut() {
        d.set_active_layer(Some(layer));
    }
    // The check sees the resolved id: a relative ordinal (`Frwr`, `Bckw`) would otherwise resolve
    // again from the swapped-in active layer and land one layer further.
    let mut resolved = params.clone();
    if let Some(fields) = resolved.as_object_mut() {
        fields.insert("layer".into(), Value::from(layer.0));
    }
    let ok = s.precheck(id, &resolved).is_ok();
    if let Some(d) = s.active_mut() {
        d.set_active_layer(active);
    }
    ok
}

/// The command that rasterizes the layer a filter call targets, when it is a shape, type, fill or
/// generative layer.
fn rasterize_command(s: &Session, params: &Value) -> Option<(&'static str, photocraft_doc::LayerId)> {
    let layer = crate::commands::layer_param(s, params).ok()?;
    let l = s.active()?.doc.layer(layer)?;
    let command = match &l.content {
        LayerContent::Raster(_) if l.generative.is_some() => "layer.rasterize.layer",
        LayerContent::Shape(_) => "layer.rasterize.shape",
        LayerContent::Text(_) => "layer.rasterize.type",
        LayerContent::Fill(_) => "layer.rasterize.fillContent",
        _ => return None,
    };
    Some((command, layer))
}

/// Channel-selective controls describe native samples; their last entry is alpha only on alpha-capable surfaces.
fn edits_transparency(filter: &FilterParams, layer: &Layer) -> bool {
    filter.makes_transparency()
        && (!matches!(
            filter,
            FilterParams::ChannelNoise(_) | FilterParams::Convolution(_) | FilterParams::Percentile(_) | FilterParams::FillHoles { alpha_only: false, .. }
        ) || layer.surface().is_none_or(|surface| surface.format().alpha))
}

/// The command id of Filter > Stylize > Diffuse.
pub const DIFFUSE_ID: &str = "filter.stylize.diffuse";

/// Diffuse's refusal on an empty pixel layer, worded as the reference's (#29484).
pub const DIFFUSE_EMPTY: &str = "Could not complete the Diffuse command because the selected area is empty.";

/// Diffuse with `p` (its target filled in) stops on an empty pixel layer before it edits anything (#29484). Empty is
/// as for Black & White: no pixel with alpha above 0, so a layer the Eraser cleared (it keeps the colour bytes) is
/// empty, while a layer whose default pixel is opaque, or that has no alpha, shows and runs. A mask, an alpha channel, the Quick Mask or colour channels as the target (named
/// in the call or selected in the Channels panel), and a smart object, run as before.
pub(crate) fn diffuse_empty_refusal(s: &Session, p: &Value) -> Result<()> {
    no_visible_pixels_refusal(s, p, DIFFUSE_EMPTY, false)
}

/// Refuses with `message` when the pixel layer `p` targets shows nothing (see [`diffuse_empty_refusal`] for what that
/// counts). With `count_beside_canvas`, paint beside the canvas also counts in a layer that is opaque by default (see
/// [`paint_beside_canvas`]). A tile that cannot be read from scratch storage is that error, not an empty layer.
fn no_visible_pixels_refusal(s: &Session, p: &Value, message: &str, count_beside_canvas: bool) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels || crate::color_channels::target(s, p)?.is_some() {
        return Ok(());
    }
    let id = crate::commands::layer_param(s, p)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let layer = d.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    if let LayerContent::Raster(surface) = &layer.content
        // Without alpha every pixel is covered, also where nothing is stored.
        && surface.format().alpha
        && !crate::adjust_cmds::has_visible_pixels(surface, d.doc.bounds())?
        && !(count_beside_canvas && paint_beside_canvas(surface, d.doc.bounds())?)
    {
        return Err(EngineError::Other(message.into()));
    }
    Ok(())
}

/// The alert for a filter that cannot run on an empty pixel layer.
pub const SELECTED_AREA_EMPTY: &str = "Could not complete the command because the selected area is empty.";

/// The reference application's alert for Motion Blur on a pixel layer with nothing on it (#31166).
pub const MOTION_BLUR_EMPTY: &str = "Could not complete the Motion Blur command because the selected area is empty.";

/// Whether the filter `id` is refused on an empty pixel layer. Other filters still run there: some, like Clouds, fill it.
pub(crate) fn requires_pixels(id: &str) -> bool {
    if id == "filter.filterGallery" || id.starts_with("filter.gallery.") {
        return true;
    }
    matches!(
        id,
        "filter.blur.radialBlur"
            | "filter.blur.smartBlur"
            | "filter.distort.pinch"
            | "filter.distort.ripple"
            | "filter.distort.shear"
            | "filter.distort.spherize"
            | "filter.distort.twirl"
            | "filter.distort.wave"
            | "filter.distort.zigZag"
            | "filter.noise.median"
            | "filter.noise.reduceNoise"
            | "filter.other.hsbHsl"
            | "filter.pixelate.crystallize"
            | "filter.pixelate.facet"
            | "filter.pixelate.fragment"
            | "filter.pixelate.mezzotint"
            | "filter.pixelate.pointillize"
            | "filter.render.differenceClouds"
            | "filter.render.lensFlare"
            | "filter.sharpen.sharpen"
            | "filter.sharpen.sharpenEdges"
            | "filter.sharpen.sharpenMore"
            | "filter.sharpen.unsharpMask"
            | "filter.stylize.findEdges"
            | "filter.stylize.solarize"
            | "filter.stylize.tiles"
            | "filter.stylize.wind"
            | "filter.stylize.extrude"
            | "filter.video.deInterlace"
            | "filter.video.ntscColors"
    )
}

/// Check the resolved pixel target before editing (#27719, #30223, #31760). Masks, channels and
/// an empty selected part of a painted layer still run.
pub(crate) fn empty_layer_refusal(s: &Session, p: &Value) -> Result<()> {
    no_visible_pixels_refusal(s, p, SELECTED_AREA_EMPTY, true)
}

/// Why Motion Blur with `p` must stop before it edits anything (#31166): the same empty pixel layer the filters in
/// [`requires_pixels`] refuse, with the message naming Motion Blur.
pub(crate) fn motion_blur_refusal(s: &Session, p: &Value) -> Result<()> {
    no_visible_pixels_refusal(s, p, MOTION_BLUR_EMPTY, true)
}

/// Whether `s` has a visible pixel beside the canvas that differs from the default pixel (#27719). In a layer that is
/// opaque by default, as some imported backgrounds are, `has_visible_pixels` looks at the canvas alone, because the fill
/// beside it can't be told from paint. Only Minimum and the filters in [`requires_pixels`] ask this: the other commands
/// that share that function stay as they are.
fn paint_beside_canvas(s: &Surface, canvas: Rect) -> Result<bool> {
    let (fmt, default) = (s.format(), s.default_bytes());
    let (alpha, bpp, side) = (fmt.channels() - 1, fmt.bytes_per_pixel(), photocraft_geom::TILE_SIZE as usize);
    for (tc, tile) in s.tiles() {
        let bytes = tile.try_bytes().map_err(photocraft_raster::AllocationError::ScratchRead)?;
        let at = tc.rect();
        let beside = |i: usize| !canvas.contains(at.x0 + (i % side) as i32, at.y0 + (i / side) as i32);
        if bytes.chunks_exact(bpp).enumerate().any(|(i, px)| px != default && beside(i) && photocraft_color::read_sample(px, fmt.sample, alpha) > 0.0) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Filters whose scripted values may pass the dialog's range: what is stored (a smart filter's
/// or a filter layer's settings) is limited to the range the renderer uses, so it reports what ran.
const STORED_AT_LIMITS: &[&str] = &["filter.sharpen.unsharpMask", "filter.noise.dustAndScratches"];

/// Limit the numbers of `params` for filter `id` to its schema's ranges, as [`params_for`] does when
/// it renders. Other filters, non-numbers and in-range values stay as given.
pub(crate) fn clamp_to_limits(id: &str, params: &mut serde_json::Map<String, Value>) {
    if !STORED_AT_LIMITS.contains(&id) {
        return;
    }
    let Some(schema) = crate::commands::find(id).and_then(crate::param_schema::of) else { return };
    for (key, value) in params.iter_mut() {
        if let Some((min, max)) = schema.param(key).and_then(|param| param.range())
            && let Some(n) = value.as_f64()
            && !(min..=max).contains(&n)
        {
            *value = json!(n.clamp(min, max));
        }
    }
}

/// Why a Color Halftone with `p` must stop before it adds a smart filter: what the reference application stores for a
/// radius outside the documented range was not measured, so a smart object still refuses one (#27337).
pub(crate) fn smart_halftone_refusal(s: &Session, id: &str, p: &Value) -> Result<()> {
    if smart_halftone_radius_refusal(id, p).is_ok() {
        return Ok(());
    }
    let layer = crate::commands::layer_param(s, p)?;
    if s.active().and_then(|d| d.doc.layer(layer)).is_some_and(|l| matches!(l.content, LayerContent::Smart(_))) {
        return smart_halftone_radius_refusal(id, p);
    }
    Ok(())
}

/// The radius half of [`smart_halftone_refusal`], for a caller about to turn the layer into a smart object (the type
/// layer prompt's conversion): refuses a Color Halftone on pixels whose `maxRadius` a smart object would refuse, so the
/// layer is not converted for a filter that then fails (#27337).
pub fn smart_halftone_radius_refusal(id: &str, p: &Value) -> Result<()> {
    if id != "filter.pixelate.colorHalftone" || crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels {
        return Ok(());
    }
    match p.get("maxRadius").and_then(Value::as_f64).filter(|r| !(4.0..=127.0).contains(r)) {
        Some(radius) => Err(EngineError::BadParams { cmd: id.into(), msg: format!("`maxRadius` on a smart object must be a number in 4..127, not {radius}") }),
        None => Ok(()),
    }
}

/// The history step of a filter that has another name on a layer's own pixels than elsewhere, as in the reference
/// application (#30460, #31528, #32088, #32198, #30203). On a smart object, a mask or a channel the step keeps the filter's name.
fn step_on_pixels(id: &str) -> Option<&'static str> {
    match id {
        "filter.blurGallery.irisBlur" | "filter.blurGallery.pathBlur" | "filter.blurGallery.spinBlur" | "filter.blurGallery.tiltShift" => Some("Blur Gallery"),
        "filter.filterGallery" => Some("Filter Gallery"),
        _ => None,
    }
}

pub(crate) const BOX_BLUR_ID: &str = "filter.blur.boxBlur";

/// The empty-layer refusal for a concrete filter, also used to roll back a floating selection drop.
pub(crate) fn empty_paint_message(id: &str) -> Option<&'static str> {
    match id {
        "filter.other.minimum" => Some(MINIMUM_EMPTY),
        "filter.other.offset" => Some(OFFSET_EMPTY),
        _ => None,
    }
}

/// Refuses empty-layer targets before dispatch drops a floating selection (#27243, #30898, #31300).
/// Missing layers get the same explanation as when the filter runs without a floating selection.
pub(crate) fn pre_drop_empty_refusal(s: &Session, id: &str, p: &Value) -> Result<()> {
    if (id == BOX_BLUR_ID || empty_paint_message(id).is_some()) && crate::float_cmds::drops_for(s, id) {
        empty_filter_refusal_for(s, id, p).map_err(|error| s.explain_missing_layer(error))?;
    }
    Ok(())
}

pub(crate) fn empty_filter_refusal_for(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id == BOX_BLUR_ID {
        empty_raster_refusal(s, p, BOX_BLUR_EMPTY)
    } else if let Some(message) = empty_paint_message(id) {
        // Paint beside the canvas runs as before, also when the layer is opaque by default (#30898).
        no_visible_pixels_refusal(s, p, message, true)
    } else {
        Ok(())
    }
}

fn empty_raster_refusal(s: &Session, p: &Value, message: &str) -> Result<()> {
    if crate::channel_cmds::target_of(p) != crate::channel_cmds::Target::Pixels || crate::color_channels::target(s, p)?.is_some() {
        return Ok(());
    }
    let layer = crate::commands::layer_param(s, p)?;
    if let Some(LayerContent::Raster(surface)) = s.active().and_then(|d| d.doc.layer(layer)).map(|l| &l.content)
        // A default pixel that is not clear covers the layer without any tile.
        && surface.default_is_clear()
        && surface.content_bounds().is_empty()
    {
        return Err(EngineError::Other(message.into()));
    }
    Ok(())
}

/// The layer a filter with `p` runs on: an alpha channel or the Quick Mask is filtered without one, as every ink is after the
/// layers were deselected (#32178), so there it may be `None`; a layer the call names is still looked up, and every other
/// target needs one.
fn filter_layer(s: &Session, p: &Value) -> Result<Option<photocraft_doc::LayerId>> {
    if matches!(crate::channel_cmds::target_of(p), crate::channel_cmds::Target::Alpha(_) | crate::channel_cmds::Target::QuickMask) {
        Ok(crate::commands::explicit_layer(s, p)?.or_else(|| s.active().and_then(|d| d.active_layer)))
    } else {
        crate::commands::layer_param(s, p).map(Some)
    }
}

pub(crate) fn run_filter(s: &mut Session, id: &str, p: &Value) -> Result<Value> {
    if id == "filter.distort.displace" {
        crate::smart_cmds::mockup::validate_filter_edit(&Value::Null, p, false)?;
    }
    validate_params(id, p)?;
    smart_halftone_refusal(s, id, p)?;
    // Session state some filters read (colours) becomes explicit params; external inputs resolve here.
    let mut prepared = crate::filters_ext::prepare(s, id, p);
    // Clouds with seed 0 draw new clouds on every run; a smart filter records the drawn seed.
    crate::filters_ext::resolve_render_seed(id, &mut prepared);
    if id == "filter.distort.displace" {
        prepared = crate::filters_ext::displace_request(&prepared);
    }
    crate::filters_ext::resolve_shape_path(s, id, &mut prepared)?;
    floor_new_maximum_radius(id, &mut prepared, None);
    // A new Smart Blur without a quality runs with Low, the dialog's default (#31994). Here, not where the filter reads
    // its parameters: a smart filter stored without one keeps rendering as High.
    if id == "filter.blur.smartBlur"
        && let Value::Object(params) = &mut prepared
    {
        params.entry("quality").or_insert_with(|| json!("low"));
    }
    let p = &prepared;
    let mut fp = params_for(id, p).ok_or_else(|| EngineError::Other(format!("unknown filter {id}")))?;
    crate::filters_ext::resolve(s, &mut fp, p)?;
    crate::filters_ext::displace_map_refusal(&fp, p)?;
    let layer = filter_layer(s, p)?;
    if id == "filter.blur.surfaceBlur"
        && let FilterParams::SurfaceBlur { radius, .. } = &mut fp
    {
        // A script goes past the dialog's 100 px, up to 225 as measured, and 0 changes nothing (#32145). Saved smart filters
        // keep the limits in `plain_params`.
        *radius = f(p, "radius", 5.0).clamp(0.0, 225.0);
    }
    // A filter on a generative layer's pixels waits for Rasterize (#17243), on the layer the call
    // names and whatever the Channels panel targets: the precondition judges the active layer, and
    // the filter would change only the variation showing, which picking another one would lose.
    // Its mask, an alpha channel or the Quick Mask are filtered as on any layer.
    if crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
        && s.active().zip(layer).and_then(|(d, id)| d.doc.layer(id)).is_some_and(|l| l.generative.is_some() && matches!(l.content, LayerContent::Raster(_)))
    {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    let colors = crate::color_channels::target(s, p)?;
    let one_channel = colors.is_some_and(|c| c.len() == 1);
    if id == DIFFUSE_ID {
        diffuse_empty_refusal(s, p)?;
    }
    empty_filter_refusal_for(s, id, p)?;
    let mut label = preset(id).map_or(fp.label(), |(name, _)| name).to_string();
    let msg = label.clone();
    let mut params = p.clone();
    if let Value::Object(m) = &mut params {
        m.remove("__kind");
        clamp_to_limits(id, m);
        // Reopening a smart filter drops an out-of-range size and shows the default instead (#27718).
        if let FilterParams::Crystallize { cell_size, .. } = &fp
            && let Some(size) = m.get_mut("cellSize").filter(|v| v.is_number())
        {
            *size = json!(*cell_size as u32);
        }
    }
    // A new smart filter holds the radius that runs, not one out of range (#30894).
    store_run_radius(id, &mut params);
    if requires_pixels(id) {
        empty_layer_refusal(s, p)?;
    }
    if let Some(name) = step_on_pixels(id)
        && colors.is_none()
        && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
        && s.active().zip(layer).and_then(|(d, id)| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)))
    {
        label = name.to_string();
    }
    // Color Halftone on each ink of a Multichannel document in turn screens the ink as ink, and so does a call on the one
    // ink of a document, however its target was reached (#27381).
    let screens_ink = id == COLOR_HALFTONE
        && s.active().is_some_and(|st| {
            crate::channel_cmds::is_multichannel_ink(&st.doc, p) && (s.slot_or_default::<ScreeningInks>().0 || crate::channel_cmds::has_one_ink(&st.doc))
        });
    if id == "filter.blur.motionBlur" {
        motion_blur_refusal(s, p)?;
    }
    // Field Blur on a layer's pixels is a "Blur Gallery" state, as in the reference (#29914); on a mask, a
    // channel or a smart object it keeps its own name. The job (progress and status text) keeps it everywhere.
    let state_name = if id == "filter.blurGallery.fieldBlur"
        && colors.is_none()
        && crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels
        && s.active().zip(layer).and_then(|(d, id)| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)))
    {
        "Blur Gallery"
    } else {
        label.as_str()
    };
    let id = id.to_string();
    let p = p.clone();
    let layer_id = layer.map(|id| id.0);
    // The composite reads full ink as black. A single channel still filters the stored samples (#30266).
    let filter_tone = s.filtering_all_inks && matches!(fp, FilterParams::FindEdges | FilterParams::Solarize);
    // The colour of the moment, also when an action or Last Filter runs the filter again.
    let background = s.tools.background;
    // A background job when started with `Session::start` (#210): the filter runs on a worker,
    // checking for cancellation before every tile.
    crate::jobs::edit_job_named(
        s,
        &label,
        state_name,
        move |doc, _, ctx| {
            ctx.check()?;
            // Custom and Blur More go by the document's colour mode, which a layer's RGB format does not tell.
            let doc_mode = Some(doc.mode);
            let prepare_kernel = |fp: &mut FilterParams| ctx.stage(0.0, 0.1, "Preparing filter", |ctl| crate::filters_ext::resolve_shape_kernel(fp, &p, ctl));
            let filter = |surf: &photocraft_raster::Surface, fp: &FilterParams, area, bounds, sel: Option<&photocraft_raster::Surface>, extent| {
                let _working = photocraft_raster::memory::try_reserve_operation(algo::working_bytes_in(fp, area, bounds, surf.format().channels(), extent))
                    .map_err(EngineError::Other)?;
                // A layer's own pixels: Average takes the mean of a CMYK or Lab layer's own channels (#30049); a Smart Object's
                // render (`apply_filter_to_surface_in`) keeps the mean of the RGB conversion.
                let apply =
                    if ctx.fast_filter_preview() && fp.supports_fast_preview() { algo::try_apply_preview_in_with } else { algo::try_apply_native_in_with };
                ctx.stage(0.1, 1.0, &msg, |ctl| algo::paint::in_document_mode(doc_mode, || apply(surf, fp, area, bounds, sel, extent, ctl)))
                    .map_err(filter_error)
            };
            let selection = doc.selection.clone();
            let sel_bounds = selection.as_ref().map(photocraft_raster::Surface::content_bounds);
            // Distortions centre on the selection when there is one, else the canvas. Clouds and
            // Fibers place and size their pattern by the canvas either way, and Offset moves the
            // whole canvas; the selection masks them. Trace Contour compares pixels with neighbours past the selection.
            let doc_bounds = doc.bounds();
            let bounds = if fp.sizes_by_canvas() { doc_bounds } else { sel_bounds.filter(|b| !b.is_empty()).unwrap_or(doc_bounds) };
            // Stagger turns the rows of a whole layer mask, as wide as its layer (measured, #32458).
            let whole_mask =
                turns_rows(&fp) && sel_bounds.is_none_or(|b| b.is_empty()) && crate::channel_cmds::target_of(&p) == crate::channel_cmds::Target::Mask;
            let masked = layer.and_then(|id| doc.layer(id)).and_then(|l| l.surface()).filter(|_| whole_mask).map(photocraft_raster::Surface::content_bounds);
            // Neighbourhood filters repeat edge pixels at the canvas edge (or past it, where the
            // layer has off-canvas pixels) instead of fading in transparency, as Photoshop does.
            let channel = if filter_tone {
                // InkTone inverts the implicit default too. Keep unvisited tiles sparse.
                Some(crate::channel_cmds::target_surface(doc, layer, &p)?.0)
            } else {
                crate::channel_cmds::channel_surface_for_filter(doc, layer, &p)?
            };
            if let Some(surf) = channel {
                prepare_kernel(&mut fp)?;
                let content = doc_bounds.union(&surf.content_bounds()).union(&masked.unwrap_or(doc_bounds));
                let frame = if whole_mask { content } else { bounds };
                let area = algo::output_area(&fp, content, frame, sel_bounds);
                let extent = algo::separable::edge_extent(doc_bounds, content);
                if filter_tone {
                    let mut tone = crate::channel_cmds::InkTone::lazy(surf)?;
                    let read = if matches!(fp, FilterParams::FindEdges) { area.inflate(1) } else { area };
                    tone.reach_with([read.intersect(&content)], || ctx.check())?;
                    tone.painted = filter(&tone.painted, &fp, area, frame, selection.as_ref(), extent)?;
                    tone.store_with(surf, area, || ctx.check())?;
                } else if screens_ink {
                    // The filter draws its dots in the dark of a grey image: it screens the ink's tone, which goes back as ink.
                    // Tiles are turned over and stored with the job's check, as for Find Edges and Solarize above.
                    let mut tone = crate::channel_cmds::InkTone::lazy(surf)?;
                    // Only what the filter reads for `area`: the area grown by its halo, as the tiled run reads.
                    let read = match fp.halo_for(frame) {
                        algo::Halo::Radius(r) if !area.is_empty() => area.inflate(r).intersect(&content),
                        algo::Halo::Radius(_) => area,
                        algo::Halo::Bounds => content,
                    };
                    tone.reach_with([read], || ctx.check())?;
                    let screened = filter(tone.split().0, &fp, area, frame, selection.as_ref(), extent)?;
                    *tone.split().1 = screened;
                    tone.store_with(surf, area, || ctx.check())?;
                } else {
                    *surf = filter(surf, &fp, area, frame, selection.as_ref(), extent)?;
                }
                return Ok(fp.clone());
            }
            // Every other target is a layer's: `layer` is there for it.
            let layer = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
            // Filters that make pixels transparent (Color to Alpha) turn the Background into a
            // normal layer first, as the erasers do: it can't hold transparency.
            let changes_alpha = doc.layer(layer).is_some_and(|layer| edits_transparency(&fp, layer));
            if changes_alpha {
                crate::extra_cmds::background_to_layer_for_mask(doc, layer);
            }
            let (locks, is_background) = (doc.effective_locks(layer), doc.is_background(layer));
            let l = doc.layer_mut(layer).ok_or(EngineError::NoLayer(layer))?;
            if locks.pixels || locks.all {
                return Err(layer_locked(&l.name));
            }
            // Putting the old alpha back (below) would leave unmixed colours fully opaque.
            if locks.transparency && changes_alpha && matches!(l.content, LayerContent::Raster(_)) {
                return Err(EngineError::Other(format!("Could not complete your request because the transparency of layer \"{}\" is locked", l.name)));
            }
            let mut fp = fp.clone();
            crate::filters_ext::resolve_in_layer(&mut fp, l, bounds);
            let surf = match &mut l.content {
                LayerContent::Raster(surf) => surf,
                LayerContent::Smart(_) => {
                    // A smart filter re-renders from its params alone, without the document's
                    // channels, so Lens Blur's alpha-channel depth would be lost (#7400).
                    if matches!(fp, FilterParams::LensBlur { depth: algo::DepthSource::Channel, .. }) {
                        return Err(EngineError::Other(LENS_BLUR_CHANNEL_ON_SMART.into()));
                    }
                    // A smart filter re-renders from its params alone: a Displace map read from an
                    // open document, which the re-render can't read again, is kept in them, as
                    // Photoshop embeds it (#7423). A `mapPath` stays a path, read next to the
                    // document on each re-render.
                    let params = match &fp {
                        FilterParams::Displace { map: Some(map), .. }
                            if photocraft_io::smart_map::displace_embedded_map(&params).is_none() && crate::filters_ext::map_path(&params).is_none() =>
                        {
                            photocraft_io::smart_map::displace_embed_map(&params, map).ok_or_else(|| {
                                EngineError::Other(
                                    "Displace: the displacement map is too large to keep in a Smart Object's filter: rasterize the layer first".into(),
                                )
                            })?
                        }
                        _ => params.clone(),
                    };
                    // Non-destructive: record the filter and re-render the smart object from its source.
                    // A Blur Gallery filter records the space its pins are fractions of (the object, #13558).
                    // Surface Blur keeps to its dialog's ranges here, whatever called the runner (#32145); dispatch asks the same
                    // beforehand (`admit_stored_params`) so that a floating selection stays.
                    validate_stored_params(&id, &params)?;
                    let params = crate::smart_cmds::with_pin_space(&id, params);
                    let sf = SmartFilter { command: id.clone(), params, blend: photocraft_color::BlendMode::Normal, opacity: 1.0, visible: true };
                    return crate::smart_cmds::add_smart_filter_in(doc, layer, sf, selection.as_ref(), ctx).map(|()| fp);
                }
                _ => return Err(EngineError::Other("not a pixel layer".into())),
            };
            if let FilterParams::Blur { transparency_locked } | FilterParams::BlurMore { transparency_locked } = &mut fp {
                *transparency_locked = locks.transparency;
            }
            prepare_kernel(&mut fp)?;
            // Locked transparency changes only the kernel that runs: the command still reports Median.
            let locked_median = match fp {
                FilterParams::Median { radius } if locks.transparency && surf.format().alpha => Some(FilterParams::MedianLocked { radius }),
                _ => None,
            };
            let kernel = locked_median.as_ref().unwrap_or(&fp);
            // Stagger under locked transparency is a colour-only edit of every channel (measured, #32458).
            let colors = if colors.is_none() && locks.transparency && surf.format().alpha && turns_rows(&fp) {
                let count = surf.channels() - 1;
                Some(crate::color_channels::ColorChannels::from_indices(0..count, count)?)
            } else {
                colors
            };
            if let Some(colors) = colors {
                if changes_alpha {
                    return Err(EngineError::Other("this filter requires composite channels".into()));
                }
                // A grayscale plane cannot distinguish an opaque black border from its zero
                // default. Keep the native surface's extent when finding the filter support.
                let content = surf.content_bounds();
                let extent = doc_bounds.union(&content);
                let opaque_default = !surf.format().alpha || surf.default_pixel().last().is_some_and(|alpha| *alpha > 0.0);
                let support = if opaque_default { extent } else { content };
                let mut area = pixel_filter_area(surf, &fp, support, bounds, sel_bounds).intersect(&extent);
                // Colour-only writes cannot create opacity, so generators need not materialize
                // invisible samples across empty parts of a transparent layer.
                if !opaque_default && fp.renders_from_nothing() {
                    area = area.intersect(&content);
                }
                // Keep the full native input context: filters can read transparency as a depth
                // or texture map, and colour-valued settings belong to the source colour model.
                let before = surf.clone();
                // Displace frames the layer's pixels past the canvas here too, as on all channels.
                let frame = distort_frame(&id, &fp, bounds, content, sel_bounds.is_some_and(|b| !b.is_empty()));
                let apart = opacity_apart(&fp, surf).then_some(selection.as_ref()).flatten();
                let within = selection.as_ref().filter(|_| apart.is_none());
                // Monochromatic noise in Lab goes into L alone. Without L among the targets it goes into
                // the targeted a or b, as in a mode that has no lightness channel (#27284). Trace Contour
                // traces the lightness of all channels (#32264), but each channel of a partial target itself.
                let format = surf.format();
                let lab = format.mode == photocraft_color::ColorMode::Lab;
                let plain_channels = lab
                    && match &fp {
                        FilterParams::AddNoise { monochromatic: true, .. } => !colors.contains(0),
                        FilterParams::TraceContour { .. } => colors.len() < format.mode.color_channels(),
                        _ => false,
                    };
                let kept = alpha_kept_in(&fp, surf);
                with_alpha_kept(kept, || -> Result<()> {
                    if plain_channels {
                        let planes = filter(&with_mode(surf, photocraft_color::ColorMode::Rgb), &fp, area, frame, within, extent)?;
                        *surf = with_mode(&planes, photocraft_color::ColorMode::Lab);
                    } else if turns_rows(&fp) {
                        let stored = stored_colors(surf, colors, ctx)?;
                        // Lab goes by L; without L among the targets, by the targeted a or b.
                        *surf = if lab && !colors.contains(0) {
                            let turned = filter(&with_mode(&stored, photocraft_color::ColorMode::Rgb), &fp, area, frame, within, extent)?;
                            with_mode(&turned, photocraft_color::ColorMode::Lab)
                        } else {
                            filter(&stored, &fp, area, frame, within, extent)?
                        };
                    } else {
                        let run = || filter(surf, kernel, area, frame, within, extent);
                        // High Pass on a or b alone in 16-bit Lab was not measured: it keeps its 0.5 middle (#30324).
                        *surf = if one_channel { algo::with_one_channel(run) } else { run() }?;
                    }
                    Ok(())
                })?;
                crate::color_channels::restrict_surface_in(&before, surf, colors, extent)?;
                if apart.is_some() {
                    keep_alpha_through(&before, surf, apart, &|| ctx.cancelled())?;
                }
                return Ok(fp);
            }
            let content = surf.content_bounds();
            let area = pixel_filter_area(surf, &fp, content, bounds, sel_bounds);
            let frame = distort_frame(&id, &fp, bounds, content, sel_bounds.is_some_and(|b| !b.is_empty()));
            // A lock of the transparency does not keep a layer from the clear pixels Offset leaves (#31292).
            let uncovered = uncovered_by_offset(&fp, frame);
            let before = (locks.transparency && (uncovered.is_empty() || is_background)).then(|| surf.clone());
            let mixes = selection.is_some() || background[3] < 1.0;
            let old = (is_background && mixes && !uncovered.is_empty()).then(|| surf.clone());
            // `filter` admits `working_bytes` with this same frame. Displace reads the area grown
            // by its map's reach, past the canvas into the frame, and is priced for that; a layer
            // pixel far off the canvas widens the frame but not what it reads. Stagger does read the
            // whole widened frame, and is priced for it.
            let apart = (before.is_some() && opacity_apart(&fp, surf)).then_some(selection.as_ref()).flatten();
            let kept = before.is_some() && alpha_kept_in(&fp, surf);
            *surf = with_alpha_kept(kept, || {
                filter(surf, kernel, area, frame, selection.as_ref().filter(|_| apart.is_none()), algo::separable::edge_extent(doc_bounds, content))
            })?;
            if let Some(before) = &before {
                keep_alpha_through(before, surf, apart, &|| ctx.cancelled())?;
            }
            if is_background {
                // A Background can't hold clear pixels: they take the background colour (#31290), mixed with the old pixels
                // where the selection is soft or the colour is translucent. A selection can go past the canvas, where the
                // filter changes nothing.
                let extent = algo::separable::edge_extent(doc_bounds, content);
                for area in uncovered.into_iter().map(|area| area.intersect(&extent)).flat_map(tiles_of) {
                    ctx.check()?;
                    if let Some(old) = &old {
                        surf.try_write_region(area, &old.try_read_region(area)?)?;
                    }
                    crate::pixels::try_fill_surface(surf, area, background, selection.as_ref(), true)?;
                }
            }
            Ok(fp)
        },
        move |_, fp| {
            // The Sharpen presets use the Gaussian kernel and report Unsharp Mask in command replies.
            let fp = match fp {
                FilterParams::UnsharpMaskGaussian { amount, radius, threshold } => FilterParams::UnsharpMask { amount, radius, threshold },
                other => other,
            };
            Ok(json!({ "layer": layer_id, "filter": serde_json::to_value(&fp).unwrap_or(Value::Null) }))
        },
    )
}

/// The parts of `frame` that Offset moves no pixel onto and leaves clear: a column at one side, and what is left of a row
/// at the top or bottom. None for the other kinds of undefined areas and for other filters.
fn uncovered_by_offset(filter: &FilterParams, frame: Rect) -> Vec<Rect> {
    let FilterParams::Offset { horizontal, vertical, undefined: UndefinedAreas::Transparent } = *filter else { return Vec::new() };
    let split = |by: i32, (start, end): (i32, i32)| {
        let by = by.clamp(start.saturating_sub(end), end.saturating_sub(start));
        if by < 0 { ((end + by, end), (start, end + by)) } else { ((start, start + by), (start + by, end)) }
    };
    let (column, rest) = split(horizontal, (frame.x0, frame.x1));
    let (row, _) = split(vertical, (frame.y0, frame.y1));
    let areas = [Rect::new(column.0, frame.y0, column.1, frame.y1), Rect::new(rest.0, row.0, rest.1, row.1)];
    areas.into_iter().filter(|area| !area.is_empty()).collect()
}

/// `area` cut at the borders of the tiles, so that a cancelled job can stop between two of them and none needs much memory.
fn tiles_of(area: Rect) -> impl Iterator<Item = Rect> {
    use photocraft_geom::TILE_SIZE;
    let cuts = |start: i32, end: i32| {
        (start.div_euclid(TILE_SIZE)..=(end - 1).div_euclid(TILE_SIZE)).map(move |i| (start.max(i * TILE_SIZE), end.min((i + 1) * TILE_SIZE)))
    };
    cuts(area.y0, area.y1).flat_map(move |(y0, y1)| cuts(area.x0, area.x1).map(move |(x0, x1)| Rect::new(x0, y0, x1, y1)))
}

/// The samples of `surf` as they are, under another colour mode with as many channels. Nothing is
/// converted and the tiles are shared.
fn with_mode(surf: &photocraft_raster::Surface, mode: photocraft_color::ColorMode) -> photocraft_raster::Surface {
    let format = photocraft_color::PixelFormat { mode, ..surf.format() };
    let mut out = photocraft_raster::Surface::with_default(format, &surf.default_pixel());
    out.put_tiles(surf.tiles().map(|(at, tile)| (*at, tile.clone())));
    out
}

/// Lock transparency: put the layer's alpha back after a filter, in the tiles it changed.
///
/// The tiles are independent, so they are fixed in parallel, each in a scratch surface of its
/// own, and `cancelled` is asked before each one: on a 24 MP layer (a Background, whose
/// transparency is locked) a serial pass took about 400 ms that a cancelled job had to sit out
/// (#6205). `Err(Cancelled)` leaves `new` holding all its tiles, some of them not yet fixed.
pub(crate) fn keep_alpha(old: &photocraft_raster::Surface, new: &mut photocraft_raster::Surface, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<()> {
    keep_alpha_through(old, new, None, cancelled)
}

/// [`keep_alpha`] after a filter that ran without the `selection`: this mixes its colours with the old ones by the coverage.
fn keep_alpha_through(old: &Surface, new: &mut Surface, selection: Option<&Surface>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<()> {
    use photocraft_raster::Surface;
    use rayon::prelude::*;
    if old.format() != new.format() || !new.format().alpha {
        return Ok(());
    }
    let mut coords: Vec<_> = new.tiles().filter(|(c, t)| old.tile(**c).is_none_or(|o| !std::sync::Arc::ptr_eq(o, t))).map(|(c, _)| *c).collect();
    coords.extend(old.tiles().filter(|(c, _)| new.tile(**c).is_none()).map(|(c, _)| *c));
    let (fmt, n) = (new.format(), new.channels());
    let default = new.default_pixel();
    // Each changed tile alone in a surface (a tile `new` lacks is taken as its default pixel, as
    // `write_region` would create it).
    let mut tiles: Vec<(photocraft_geom::Rect, Surface)> = coords
        .iter()
        .map(|c| {
            let mut s = Surface::with_default(fmt, &default);
            s.put_tiles(new.take_tiles(c.rect()));
            (c.rect(), s)
        })
        .collect();
    let fixed = tiles
        .par_iter_mut()
        .map(|(r, s)| {
            if cancelled() {
                return false;
            }
            let o = old.read_region(*r);
            let mut v = s.read_region(*r);
            for (pn, po) in v.chunks_exact_mut(n).zip(o.chunks_exact(n)) {
                if let (Some(a), Some(b)) = (pn.last_mut(), po.last()) {
                    *a = *b;
                }
            }
            if let Some(selection) = selection {
                let (mask, channels) = (selection.read_region(*r), selection.channels().max(1));
                for ((pn, po), k) in v.chunks_exact_mut(n).zip(o.chunks_exact(n)).zip(mask.iter().step_by(channels)) {
                    // What is the same before and after, the opacity and other channels, keeps its bits.
                    let k = k.clamp(0.0, 1.0);
                    for (new, old) in pn.iter_mut().zip(po) {
                        if k <= 0.0 || *new == *old {
                            *new = *old;
                        } else if k < 1.0 {
                            *new = old * (1.0 - k) + *new * k;
                        }
                    }
                }
            }
            s.write_region(*r, &v);
            photocraft_raster::scratch::give(o);
            photocraft_raster::scratch::give(v);
            true
        })
        .reduce(|| true, |a, b| a && b);
    for (_, s) in tiles {
        new.put_tiles(s.tiles().map(|(c, t)| (*c, t.clone())));
    }
    if !fixed {
        return Err(EngineError::Cancelled);
    }
    new.prune();
    Ok(())
}

/// Whether the old opacity has to be back before a soft selection mixes the colours. Maximum makes an edge transparent, and
/// a colour counts as much as its opacity in the mix, so the locked edge would keep its old colour (#30771).
fn opacity_apart(filter: &FilterParams, surface: &Surface) -> bool {
    matches!(filter, FilterParams::Minimum { .. } | FilterParams::Maximum { .. }) && surface.format().alpha
}

/// Whether the filter runs inside [`algo::with_alpha_kept`]. Smart Sharpen changes the opacity of an edge too (#32082), and
/// its colours overshoot the surface's range: the filter puts the old opacity back itself before the selection mixes them in
/// floating point, where [`opacity_apart`] would mix after the surface has clipped them.
fn alpha_kept_in(filter: &FilterParams, surface: &Surface) -> bool {
    matches!(filter, FilterParams::SmartSharpen { .. }) && surface.format().alpha
}

/// Runs `f`, inside [`algo::with_alpha_kept`] when `kept`.
fn with_alpha_kept<R>(kept: bool, f: impl FnOnce() -> R) -> R {
    if kept { algo::with_alpha_kept(f) } else { f() }
}

macro_rules! filter_cmd {
    ($id:literal, $label:literal, [$($m:literal),*], $params:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            menu: &[$($m),*],
            shortcut: None,
            params: $params,
            enabled: has_filterable_layer,
            run: |s, p| run_filter(s, $id, p),
            journal: true,
        }
    };
}

/// A smart object stores the values of its filters, so there Surface Blur keeps to its dialog's ranges (#32145). Asked before a
/// floating selection drops, so that a refused filter changes nothing.
pub(crate) fn admit_stored_params(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != "filter.blur.surfaceBlur" {
        return Ok(());
    }
    let p = crate::channel_cmds::inject_target(s, id, p.clone());
    let smart = || {
        let layer = crate::commands::layer_param(s, &p).ok()?;
        s.active()?.doc.layer(layer).filter(|l| matches!(l.content, LayerContent::Smart(_)))
    };
    if crate::channel_cmds::target_of(&p) == crate::channel_cmds::Target::Pixels && smart().is_some() { validate_stored_params(id, &p) } else { Ok(()) }
}

fn layer_locked(name: &str) -> EngineError {
    EngineError::Other(format!("Could not complete your request because the layer \"{name}\" is locked"))
}

/// Refuses, before a floating selection drops, a Surface Blur whose target [`run_filter`] would refuse (#32145): a missing
/// or unfit layer, a locked one, or a mask or channel that can't be written. The precondition judges the active layer, not
/// the one the call names, and reads no lock. Dropping first would add a Move step, which discards the redo states, for a
/// filter that changes nothing.
pub(crate) fn admit_surface_blur_target(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != "filter.blur.surfaceBlur" || !crate::float_cmds::drops_for(s, id) {
        return Ok(());
    }
    let p = crate::channel_cmds::inject_target(s, id, p.clone());
    let layer = filter_layer(s, &p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if crate::channel_cmds::target_of(&p) != crate::channel_cmds::Target::Pixels {
        // The runner's own lookup of the mask or channel, on a copy.
        return crate::channel_cmds::target_surface(&mut photocraft_doc::Document::clone(doc), layer, &p).map(|_| ());
    }
    let layer = layer.ok_or_else(|| EngineError::Other("no active layer".into()))?;
    let l = doc.layer(layer).ok_or(EngineError::NoLayer(layer))?;
    if l.generative.is_some() && matches!(l.content, LayerContent::Raster(_)) {
        return Err(EngineError::Other(crate::generative_cmds::PAINT_REFUSAL.into()));
    }
    let locks = doc.effective_locks(layer);
    if locks.pixels || locks.all {
        return Err(layer_locked(&l.name));
    }
    if !matches!(l.content, LayerContent::Raster(_) | LayerContent::Smart(_)) {
        return Err(EngineError::Other("not a pixel layer".into()));
    }
    Ok(())
}

/// The filter command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        filter_cmd!("filter.blur.gaussianBlur", "Gaussian Blur…", ["Filter", "Blur"], r##"{"radius":0.1..1000=1}"##),
        filter_cmd!("filter.blur.average", "Average", ["Filter", "Blur"], "{}"),
        filter_cmd!("filter.blur.blur", "Blur", ["Filter", "Blur"], "{}"),
        filter_cmd!("filter.blur.blurMore", "Blur More", ["Filter", "Blur"], "{}"),
        filter_cmd!("filter.sharpen.sharpen", "Sharpen", ["Filter", "Sharpen"], "{}"),
        filter_cmd!("filter.sharpen.sharpenMore", "Sharpen More", ["Filter", "Sharpen"], "{}"),
        filter_cmd!("filter.sharpen.sharpenEdges", "Sharpen Edges", ["Filter", "Sharpen"], "{}"),
        filter_cmd!("filter.noise.despeckle", "Despeckle", ["Filter", "Noise"], "{}"),
        filter_cmd!("filter.blur.boxBlur", "Box Blur…", ["Filter", "Blur"], r##"{"radius":1..2000=1}"##),
        filter_cmd!("filter.blur.motionBlur", "Motion Blur…", ["Filter", "Blur"], r##"{"angle":-360..360=0,"distance":1..2000=10}"##),
        filter_cmd!(
            "filter.blur.radialBlur",
            "Radial Blur…",
            ["Filter", "Blur"],
            r##"{"amount":1..100=10,"method":"spin|zoom","quality":"draft|good|best"="good","centerX":0..1=0.5,"centerY":0..1=0.5}"##
        ),
        filter_cmd!("filter.blur.surfaceBlur", "Surface Blur…", ["Filter", "Blur"], r##"{"radius":1..100=5,"threshold":2..255=15}"##),
        filter_cmd!(
            "filter.sharpen.unsharpMask",
            "Unsharp Mask…",
            ["Filter", "Sharpen"],
            r##"{"amount":1..500=50,"radius":0.1..1000=1,"threshold":0..255=0}"##
        ),
        filter_cmd!(
            "filter.sharpen.smartSharpen",
            "Smart Sharpen…",
            ["Filter", "Sharpen"],
            r##"{"amount":0..500=100,"radius":0..64=1,"reduceNoise":0..100=10}"##
        ),
        filter_cmd!(
            "filter.noise.addNoise",
            "Add Noise…",
            ["Filter", "Noise"],
            r##"{"amount":0.1..400=12.5,"distribution":"uniform|gaussian","monochromatic":bool,"seed":u32=0}"##
        ),
        filter_cmd!("filter.noise.median", "Median…", ["Filter", "Noise"], r##"{"radius":1..500=1}"##),
        filter_cmd!("filter.noise.dustAndScratches", "Dust & Scratches…", ["Filter", "Noise"], r##"{"radius":1..500=1,"threshold":0..255=0}"##),
        filter_cmd!("filter.pixelate.mosaic", "Mosaic…", ["Filter", "Pixelate"], r##"{"cellSize":2..200=10}"##),
        filter_cmd!("filter.stylize.emboss", "Emboss…", ["Filter", "Stylize"], r##"{"angle":-360..360=135,"height":1..100=3,"amount":1..500=100}"##),
        filter_cmd!("filter.stylize.findEdges", "Find Edges", ["Filter", "Stylize"], "{}"),
        filter_cmd!("filter.stylize.solarize", "Solarize", ["Filter", "Stylize"], "{}"),
        filter_cmd!("filter.distort.twirl", "Twirl…", ["Filter", "Distort"], r##"{"angle":-999..999=50}"##),
        filter_cmd!("filter.distort.pinch", "Pinch…", ["Filter", "Distort"], r##"{"amount":-100..100=50}"##),
        filter_cmd!("filter.distort.spherize", "Spherize…", ["Filter", "Distort"], r##"{"amount":-100..100=100,"mode":"normal|horizontalOnly|verticalOnly"}"##),
        filter_cmd!(
            "filter.distort.wave",
            "Wave…",
            ["Filter", "Distort"],
            r##"{"generators":1..999=5,"wavelengthMin":1..998=10,"wavelengthMax":2..999=120,"amplitudeMin":1..998=5,"amplitudeMax":1..999=35,"type":"sine|triangle|square","undefinedAreas":"wrap|repeat","seed":u32=0}"##
        ),
        filter_cmd!("filter.distort.ripple", "Ripple…", ["Filter", "Distort"], r##"{"amount":-999..999=100,"size":"small|medium|large"}"##),
        filter_cmd!("filter.distort.polarCoordinates", "Polar Coordinates…", ["Filter", "Distort"], r##"{"mode":"rectangularToPolar|polarToRectangular"}"##),
        filter_cmd!("filter.other.highPass", "High Pass…", ["Filter", "Other"], r##"{"radius":0.1..1000=10}"##),
        filter_cmd!("filter.other.minimum", "Minimum…", ["Filter", "Other"], r##"{"radius":0.2..500=1,"preserve":"squareness|roundness"}"##),
        filter_cmd!("filter.other.maximum", "Maximum…", ["Filter", "Other"], r##"{"radius":0.2..500=1,"preserve":"squareness|roundness"}"##),
        filter_cmd!(
            "filter.other.offset",
            "Offset…",
            ["Filter", "Other"],
            r##"{"horizontal":px=0,"vertical":px=0,"undefinedAreas":"wrap|repeat|transparent"}"##
        ),
        CommandSpec {
            id: "filter.lastFilter",
            label: "Last Filter",
            menu: &["Filter"],
            shortcut: Some("Cmd+Alt+F"),
            params: "{}",
            enabled: |s| {
                let last = last_filter(s);
                if let Some((id, _)) = last.as_ref().filter(|(id, _)| id == crate::lens_cmds::LENS) {
                    let lens = crate::commands::find(id).ok_or("unknown saved filter")?;
                    return (lens.enabled)(s);
                }
                // RAW Develop refuses more document modes than the other filters do. The mode comes first:
                // a Type layer's reason offers to rasterize it, for a filter that would then refuse.
                if last.as_ref().is_some_and(|(id, _)| id == crate::lens_cmds::RAW) {
                    crate::lens_cmds::raw_mode(s)?;
                }
                // On every ink of a Multichannel document it runs where the filter it repeats does (#27246).
                if !last.as_ref().is_some_and(|(id, p)| crate::channel_cmds::filters_every_ink(s, id, p)) {
                    has_filterable_layer(s)?;
                }
                last.map(drop).ok_or_else(|| "no filter applied yet".into())
            },
            run: |s, p| {
                let (id, params) = repeat_last_filter(s, "filter.lastFilter", p).ok_or_else(|| EngineError::Other("no filter applied yet".into()))?;
                let spec = crate::commands::find(&id).ok_or_else(|| EngineError::Other("unknown saved filter".into()))?;
                crate::param_check::check(spec, &params)?;
                if id == crate::lens_cmds::LENS {
                    (spec.enabled)(s).map_err(|why| EngineError::Disabled(id.clone(), why))?;
                    if crate::channel_cmds::target_of(&params) != crate::channel_cmds::Target::Pixels {
                        return Err(EngineError::Disabled(id, "not available while a mask or channel is targeted".into()));
                    }
                    return (spec.run)(s, &params);
                }
                run_filter(s, &id, &params)
            },
            journal: true,
        },
    ]
}

/// Color Halftone's command, whose values a call may leave out ([`supply_last_halftone_values`]).
pub(crate) const COLOR_HALFTONE: &str = "filter.pixelate.colorHalftone";

/// The values Color Halftone keeps between runs: Max. Radius and the four screen angles.
const HALFTONE_VALUES: [&str; 5] = ["maxRadius", "channel1", "channel2", "channel3", "channel4"];

/// What Color Halftone uses for a value nobody gave and no earlier run left: radius 8, angles 108, 162, 90 and 45
/// (the defaults the filter is built with in `filters_ext`).
const HALFTONE_DEFAULTS: [f64; 5] = [8.0, 108.0, 162.0, 90.0, 45.0];

/// The values of the session's last successful Color Halftone run, whether a scripted call, a step of a played action
/// or a droplet made it; none before the first run. The session keeps them here, not in the journal, which a played
/// action's step leaves out (`actions.play` stands for the steps it ran).
#[derive(Default)]
pub(crate) struct LastHalftoneValues(Option<serde_json::Map<String, Value>>);

/// `params` of a Color Halftone call with the values it leaves out taken from the session's last Color Halftone run
/// (`last`), as the reference application's scripted run takes them; before any run they are the defaults (radius 8,
/// angles 108, 162, 90 and 45), written into `params` so the first run's journal entry is complete and Last Filter
/// repeats that run, not one made later. A filter run in between doesn't change them (#27341).
pub(crate) fn supply_last_halftone_values(last: &LastHalftoneValues, params: &mut Value) {
    let Some(last) = &last.0 else { return supply_halftone_defaults(params) };
    if params.is_null() {
        *params = json!({});
    }
    let Some(object) = params.as_object_mut() else { return };
    for key in HALFTONE_VALUES {
        if !object.contains_key(key)
            && let Some(value) = last.get(key)
        {
            object.insert(key.to_owned(), value.clone());
        }
    }
}

/// `params` of a saved Color Halftone step with the values it leaves out set to the defaults, which is what such a step
/// plays with whatever the session ran last (an older step, or one a Record Again keeps as it was given).
pub(crate) fn supply_halftone_defaults(params: &mut Value) {
    if params.is_null() {
        *params = json!({});
    }
    let Some(object) = params.as_object_mut() else { return };
    for (key, default) in HALFTONE_VALUES.into_iter().zip(HALFTONE_DEFAULTS) {
        if !object.contains_key(key) {
            object.insert(key.to_owned(), json!(default));
        }
    }
}

/// Keep the values a Color Halftone run used as the session's last ones: `params` as the run had them, a value it
/// left out (a played step's) as the default it used. A value that isn't a number is read as the filter reads it,
/// as the default.
pub(crate) fn remember_halftone_values(s: &mut Session, params: &Value) {
    let mut used = serde_json::Map::new();
    for (key, default) in HALFTONE_VALUES.into_iter().zip(HALFTONE_DEFAULTS) {
        let value = params.get(key).filter(|v| v.is_number()).cloned().unwrap_or_else(|| json!(default));
        used.insert(key.to_owned(), value);
    }
    s.slot_or_default_mut::<LastHalftoneValues>().0 = Some(used);
}

/// Set while Color Halftone runs on each ink of a Multichannel document in turn (#27381): an ink stores the amount of
/// ink, and the dots the filter draws on it are then ink, as they are the dark of a channel in RGB. With two inks or
/// more, one targeted or named ink keeps being screened as a grey image; the one ink of a document is screened as ink
/// whatever targets it (`has_one_ink`).
#[derive(Default)]
pub(crate) struct ScreeningInks(pub(crate) bool);

/// `params` of Color Halftone for the ink at `position` among the inks it runs on (#27381). Each ink is a one-channel
/// image, which the filter screens at the angle of Channel 1, so that ink gets the angle entered for its own channel:
/// Channel 1 for the first ink, Channel 2 for the second, Channel 3 for the third and Channel 4 for the fourth and any
/// later one. An angle the params leave out is that channel's default.
pub(crate) fn halftone_for_ink(params: &mut Value, position: usize) {
    let channel = position.min(3) + 1;
    let (Some(key), Some(default)) = (HALFTONE_VALUES.get(channel), HALFTONE_DEFAULTS.get(channel)) else { return };
    let angle = params.get(*key).cloned().unwrap_or_else(|| json!(default));
    if let Some(object) = params.as_object_mut() {
        object.insert("channel1".into(), angle);
    }
}

/// What the session remembers of its Color Halftone runs, kept before a run on every ink so that a failure on a later
/// ink can put it back (#27381): the inks before it ran with their own angle as Channel 1.
pub(crate) struct HalftoneMemory(Option<serde_json::Map<String, Value>>, Option<LastRun>);

impl HalftoneMemory {
    pub(crate) fn of(s: &Session) -> Self {
        Self(s.slot_or_default::<LastHalftoneValues>().0.clone(), s.last_runs.get(COLOR_HALFTONE).cloned())
    }

    pub(crate) fn restore(self, s: &mut Session) {
        s.slot_or_default_mut::<LastHalftoneValues>().0 = self.0;
        match self.1 {
            Some(run) => s.last_runs.insert(COLOR_HALFTONE.to_owned(), run),
            None => s.last_runs.remove(COLOR_HALFTONE),
        };
    }
}

/// After Color Halftone ran on every ink (#27381): the session's last values, the journal entry from `mark` on (Last
/// Filter, a recorded action) and the reply `last` hold the four angles of `params`, as entered, not those the last
/// ink ran with.
pub(crate) fn keep_entered_halftone_values(s: &mut Session, params: &Value, mark: usize, last: &mut Value) {
    let angles: Vec<(&str, Value)> = HALFTONE_VALUES
        .iter()
        .zip(HALFTONE_DEFAULTS)
        .skip(1)
        .map(|(key, default)| (*key, params.get(*key).cloned().unwrap_or_else(|| json!(default))))
        .collect();
    let mut remembered = s.slot_or_default::<LastHalftoneValues>().0.clone().unwrap_or_default();
    let run = s.last_runs.entry(COLOR_HALFTONE.to_owned()).or_default();
    for (key, angle) in &angles {
        remembered.insert((*key).to_owned(), angle.clone());
        run.values.insert((*key).to_owned(), angle.clone());
    }
    s.slot_or_default_mut::<LastHalftoneValues>().0 = Some(remembered);
    if s.journal.len() > mark
        && let Some((id, entry)) = s.journal.last_mut()
        && id == COLOR_HALFTONE
        && let Some(object) = entry.as_object_mut()
    {
        for (key, angle) in &angles {
            object.insert((*key).to_owned(), angle.clone());
        }
    }
    // The reply lists the angles as the filter read them, as it does after a run on one image.
    if let Some(reply) = last.get_mut("filter").and_then(|f| f.get_mut("angles")) {
        let read = HALFTONE_DEFAULTS.iter().skip(1).zip(&angles).map(|(default, (_, angle))| json!(angle.as_f64().unwrap_or(*default) as f32));
        *reply = Value::Array(read.collect());
    }
}

/// Make Work Path's tolerance (#29307): the last explicit in-range value a run of it committed, not yet taken by the
/// app ([`Session::take_work_path_tolerance`]). Kept apart from the journal, as [`LastRun`] is: a Conditional replaces
/// the journal entries of the steps it played by its own, so a step inside one is seen only here.
#[derive(Default)]
pub(crate) struct WorkPathTolerance(Option<f64>);

/// Keeps the tolerance a successful Make Work Path run passed, in the order the runs finish. A run that left it out
/// or passed one outside the command's range (the command clamps it) leaves the value as it was.
pub(crate) fn note_work_path_run(s: &mut Session, id: &str, p: &Value) {
    if id != WORK_PATH_ID {
        return;
    }
    if let Some(tolerance) = p.get("tolerance").and_then(Value::as_f64).filter(|t| (0.5..=10.0).contains(t)) {
        s.slot_or_default_mut::<WorkPathTolerance>().0 = Some(tolerance);
    }
}

/// The value [`restore_work_path_tolerance`] puts back.
pub(crate) fn peek_work_path_tolerance(s: &Session) -> Option<f64> {
    s.slot_or_default::<WorkPathTolerance>().0
}

/// Puts the value back that a command which failed found, dropping what its steps noted.
pub(crate) fn restore_work_path_tolerance(s: &mut Session, before: Option<f64>) {
    s.slot_or_default_mut::<WorkPathTolerance>().0 = before;
}

/// The command [`note_work_path_run`] follows.
pub(crate) const WORK_PATH_ID: &str = "select.toWorkPath";

impl Session {
    /// The tolerance Make Work Path last ran with, once: the app's dialog and Paths button follow it (#29307). It
    /// includes a run inside an action or a Conditional, which leaves no journal entry of its own.
    pub fn take_work_path_tolerance(&mut self) -> Option<f64> {
        self.slot_or_default_mut::<WorkPathTolerance>().0.take()
    }
}

/// The most recent filter command in the session journal, retargeted at the active layer: dialogs
/// such as the Filter Gallery record the layer they ran on, and Last Filter applies to the
/// current layer, as in Photoshop (#1270).
pub fn last_filter(s: &Session) -> Option<(String, Value)> {
    // RAW Develop has no `FilterParams`; Last Filter runs its own command (see `repeat_last_filter`).
    let repeats = |id: &str, p: &Value| {
        if id == crate::lens_cmds::LENS {
            return true;
        }
        if id == crate::lens_cmds::RAW {
            return p.get(crate::lens_cmds::OPEN_DEVELOP).is_none();
        }
        params_for(id, &Value::Null).is_some() && id.starts_with("filter.")
    };
    let (id, mut params) = s.journal.iter().rev().find(|(id, p)| repeats(id, p)).cloned()?;
    // Whoever ran it last: these repeat what the user chose (#30820).
    if let Some(confirmed) = s.last_runs.get(&id).and_then(|run| run.confirmed.clone()) {
        params = confirmed.1;
    }
    without_target(&mut params);
    Some((id, params))
}

/// Takes out what a filter ran on, which is no setting of it.
fn without_target(params: &mut Value) {
    if let Value::Object(m) = params {
        m.remove("layer");
        m.remove("target");
    }
}

/// The filters Last Filter repeats with the values last confirmed in their dialog, also after a script or an action ran them
/// with others (#30820, measured).
const REPEATS_DIALOG: [&str; 2] = ["filter.noise.median", "filter.stylize.emboss"];

/// What a filter last ran with (#27720). Kept apart from the journal: a Conditional replaces the runs of its steps there
/// by its own entry, and a Batch that goes on after a pause leaves none.
#[derive(Clone, Default)]
pub(crate) struct LastRun {
    values: serde_json::Map<String, Value>,
    /// Not taken by the app yet ([`Session::take_filter_run`]).
    new: bool,
    /// What its dialog was last confirmed with, and the number of that OK ([`note_confirmed`]).
    confirmed: Option<(u64, Value)>,
}

/// The dialog OK being run, for the filters of [`REPEATS_DIALOG`] ([`Session::begin_dialog_run`]).
#[derive(Clone, Default)]
pub(crate) struct DialogRun {
    /// The filter, until its run starts, which takes the number along.
    waiting: Option<(String, u64)>,
    /// How many there were.
    count: u64,
}

/// The number of the OK that runs filter `id` now, if one does. Only the first run counts.
pub(crate) fn take_dialog_run(s: &mut Session, id: &str) -> Option<u64> {
    s.dialog_run.waiting.take_if(|(waiting, _)| waiting == id).map(|(_, number)| number)
}

/// Filter `id` ran with `params` from the OK `number` of its dialog. An earlier OK whose job ends later replaces nothing.
pub(crate) fn note_confirmed(s: &mut Session, id: &str, params: &Value, number: u64) {
    let run = s.last_runs.entry(id.to_owned()).or_default();
    if run.confirmed.as_ref().is_none_or(|(last, _)| *last < number) {
        let mut params = params.clone();
        without_target(&mut params);
        run.confirmed = Some((number, params));
    }
}

/// Keeps the values command `id` ran with if it is a filter. A value the run did not have stays as it was.
pub(crate) fn note_run(s: &mut Session, id: &str, p: &Value) {
    if !id.starts_with("filter.") {
        return;
    }
    let run = s.last_runs.entry(id.to_owned()).or_default();
    run.new = true;
    for (key, value) in p.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
        run.values.insert(key.clone(), value.clone());
    }
}

/// The `key` value of the last run of filter `id` in this session that had one (#27720).
pub(crate) fn last_param(s: &Session, id: &str, key: &str) -> Option<Value> {
    s.last_runs.get(id)?.values.get(key).cloned()
}

impl Session {
    /// The next run of filter `id` is the OK of its dialog, whatever command it is part of: Last Filter repeats its values
    /// from the moment it succeeds, also when it goes on as a job. [`Self::end_dialog_run`] follows it.
    pub fn begin_dialog_run(&mut self, id: &str) {
        if REPEATS_DIALOG.contains(&id) {
            self.dialog_run.count += 1;
            self.dialog_run.waiting = Some((id.to_owned(), self.dialog_run.count));
        }
    }

    /// The dialog's OK ran, or was refused before its filter did.
    pub fn end_dialog_run(&mut self) {
        self.dialog_run.waiting = None;
    }

    /// The values filter `id` last ran with, once for each run: a dialog that follows the runs asks after it (#27720).
    pub fn take_filter_run(&mut self, id: &str) -> Option<Value> {
        let run = self.last_runs.get_mut(id)?;
        std::mem::take(&mut run.new).then(|| Value::Object(run.values.clone()))
    }
}

/// The `redirect` hook: Last Filter runs as the filter it repeats, journaled, recorded in an
/// action, faded and run as a job like that filter, so a recorded step replays the same filter
/// anywhere (#3089), as Transform Again records its transform (#1440). The `target` and `layer` it
/// was called with carry over. With no filter yet it runs itself and fails its precondition.
pub(crate) fn repeat_last_filter(s: &Session, id: &str, params: &Value) -> Option<(String, Value)> {
    if id != "filter.lastFilter" {
        return None;
    }
    let (filter, mut p) = last_filter(s).filter(|(f, _)| f != id)?;
    for key in ["target", "layer"] {
        if let Some(value) = params.get(key) {
            if p.is_null() {
                p = json!({});
            }
            if let Some(object) = p.as_object_mut() {
                object.insert(key.into(), value.clone());
            }
        }
    }
    Some((filter, p))
}

#[cfg(test)]
#[path = "crystallize_empty_layer_tests.rs"]
mod crystallize_empty_layer_tests;
#[cfg(test)]
mod emboss_angle_range_tests;
#[cfg(test)]
#[path = "shear_empty_layer_tests.rs"]
mod shear_empty_layer_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "filters_last_raw_develop_tests.rs"]
mod last_raw_develop_tests;
