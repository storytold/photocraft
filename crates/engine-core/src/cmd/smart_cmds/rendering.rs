use super::contents::{follow_rebased_record, rebase_record, restate_keeping_record};
use super::filters::{smart, smart_mut};
use super::source::{
    RasterConversion, SourceImage, buffer_to_surface, cache_get, cache_key, cache_put, convert_svg_source, in_profile, raster_profile, source_bytes,
    source_surface_from_buffer, svg_source_image_in, vector_scale,
};
use super::{
    Affine, Arc, BlendMode, Document, EngineError, Homography, JobCtx, Layer, LayerContent, LayerId, PixelFormat, Rect, Result, Size, SmartFilter, SmartObject,
    SmartSource, Stage, StageKey, Surface, Value, affine_homography, other, placement, stack_cache,
};
use std::collections::VecDeque;
use std::sync::{Mutex, Weak};

/// Layer › Smart Objects › Stack Mode: the source's layers (or, when it holds a single group, the
/// group's layers) combined per pixel with `mode`. Cached like [`super::source_image`], keyed by mode.
pub fn stack_image(file_name: &str, bytes: &[u8], fmt: PixelFormat, mode: photocraft_doc::StackMode) -> Result<SourceImage> {
    stack_image_classified(file_name, bytes, fmt, stack_depth(fmt), mode, None, None)
}

/// The statistics a document of pixel format `fmt` is stacked with.
fn stack_depth(fmt: PixelFormat) -> photocraft_algo::stack::Depth {
    if fmt.sample == photocraft_color::SampleType::F32 { photocraft_algo::stack::Depth::Float } else { photocraft_algo::stack::Depth::Integer }
}

/// Stacks the source rendered in `fmt` with the statistics of `depth`, the document's depth (an
/// SVG renders in float whatever the document's depth is).
fn stack_image_classified(
    file_name: &str,
    bytes: &[u8],
    fmt: PixelFormat,
    depth: photocraft_algo::stack::Depth,
    mode: photocraft_doc::StackMode,
    svg: Option<bool>,
    destination: Option<&craft_cms::Profile>,
) -> Result<SourceImage> {
    use photocraft_algo::stack::Stat;
    let svg = svg.unwrap_or_else(|| photocraft_io::svg::is_svg(bytes));
    let mut key = cache_key(bytes, fmt);
    // Keep the filename in the key because fallback import uses it to choose a format, and the
    // depth because the same render stacks differently at 8/16 bits and at 32, and decode path
    // because the same SVGZ bytes decode either way (`SmartObject::svgz_as_vector`).
    // Use a separate domain from entries that predate the depth and path in the key.
    let depth_tag: &[u8] = match depth {
        photocraft_algo::stack::Depth::Integer => b"integer:",
        photocraft_algo::stack::Depth::Float => b"float:",
    };
    let path: &[u8] = if svg { b"svg" } else { b"import" };
    key.0 = *blake3::hash(&[&key.0[..], b"stack-source-v5:", depth_tag, blake3::hash(file_name.as_bytes()).as_bytes(), mode.id().as_bytes(), path].concat())
        .as_bytes();
    if let Some(profile) = destination {
        key = in_profile(key, profile);
    }
    if let Some(img) = cache_get(&key) {
        return Ok(img);
    }
    let doc = super::decode_source_classified(file_name, bytes, svg)?;
    let layers: &[Layer] = match doc.layers.as_slice() {
        [only] if only.is_group() => only.children().unwrap_or_default(),
        all => all,
    };
    let bounds = doc.bounds();
    // CMYK layers are rendered to sRGB for the stack statistics. Respect the embedded
    // separation here and convert the combined RGB values directly to the destination.
    let cmyk = destination.is_some() && doc.mode == photocraft_color::ColorMode::Cmyk;
    // The combined CMYK statistics are sRGB floats, so that is what the conversion stages.
    let staged = if cmyk { PixelFormat::RGBA32F } else { doc.pixel_format() };
    let visible = u64::try_from(layers.iter().filter(|l| l.visible).count()).unwrap_or(u64::MAX);
    check_stack_frames(visible, doc.size.area(), staged, fmt, svg, crate::transform_cmds::budget())?;
    let frames: Vec<Vec<[f32; 4]>> = layers
        .iter()
        .filter(|l| l.visible)
        .map(|l| {
            let mut one = l.clone();
            one.blend = BlendMode::Normal;
            one.clipped = false;
            let alone = if cmyk { photocraft_compose::render_layer_in(&doc, &one, bounds) } else { crate::adjust_cmds::layer_alone(&doc, &one, bounds) };
            alone.into_px()
        })
        .collect();
    if frames.is_empty() {
        return Err(EngineError::Other("the smart object's contents have no visible layers".into()));
    }
    let stat = match mode {
        photocraft_doc::StackMode::Entropy => Stat::Entropy,
        photocraft_doc::StackMode::Kurtosis => Stat::Kurtosis,
        photocraft_doc::StackMode::Maximum => Stat::Maximum,
        photocraft_doc::StackMode::Mean => Stat::Mean,
        photocraft_doc::StackMode::Median => Stat::Median,
        photocraft_doc::StackMode::Minimum => Stat::Minimum,
        photocraft_doc::StackMode::Range => Stat::Range,
        photocraft_doc::StackMode::Skewness => Stat::Skewness,
        photocraft_doc::StackMode::StandardDeviation => Stat::StandardDeviation,
        photocraft_doc::StackMode::Summation => Stat::Summation,
        photocraft_doc::StackMode::Variance => Stat::Variance,
    };
    let combined = photocraft_algo::stack::try_combine(&frames, stat, depth)
        .map_err(|_| crate::allocation::error(&format!("Stack Mode over {visible} layers"), "the combined frame could not be allocated"))?;
    let buf = photocraft_compose::Buffer { rect: bounds, px: combined };
    // The frames are not needed past the combine: free them before the conversion allocates.
    drop(frames);
    let surface = match destination {
        Some(profile) => {
            let conversion = if cmyk {
                RasterConversion::from_profile(PixelFormat::RGBA32F, craft_cms::Builtin::Srgb.profile(), fmt, profile)?
            } else {
                RasterConversion::new(&doc, fmt, profile)?
            };
            match conversion {
                Some(conversion) => conversion.stack(&buf),
                None => buffer_to_surface(&buf, fmt),
            }
        }
        None => source_surface_from_buffer(&doc, &buf, fmt)?,
    };
    let img = SourceImage { surface: Arc::new(surface), bounds };
    cache_put(key, img.clone());
    Ok(img)
}

/// Refuses, before any frame is rendered, a Stack Mode over `visible` layers of `area` pixels
/// that would not fit in Memory Usage (`budget` bytes) at its peak. Every visible layer gets its
/// own full-canvas float frame, all held until they are combined into one more frame: a compact
/// file of fill layers over a large canvas may declare far more than that before any is rendered.
/// The frames are freed after the combine, but the combined frame stays live while it is
/// converted from the contents' format `src` to the document's `fmt`: a float staging buffer as
/// wide as the wider of the two, the surface in `src` and the one in `fmt` (a CMYK source with
/// alpha stages five samples a pixel, more than a frame). SVG sources keep their import's own
/// 1 GiB cap on top.
pub(super) fn check_stack_frames(visible: u64, area: u64, src: PixelFormat, fmt: PixelFormat, svg: bool, budget: u64) -> Result<()> {
    const FRAME_PX_BYTES: u64 = 16;
    const SVG_LIMIT: u64 = 1 << 30;
    let px = |f: PixelFormat| f.bytes_per_pixel() as u64;
    let staging = 4 * src.channels().max(fmt.channels()) as u64;
    let frames = visible.saturating_add(1).saturating_mul(FRAME_PX_BYTES);
    let converting = FRAME_PX_BYTES + staging + px(src) + px(fmt);
    let bytes = frames.max(converting).saturating_mul(area);
    let purpose = format!("Stack Mode over {visible} layers");
    if bytes > budget {
        return Err(crate::allocation::over_budget(&purpose, bytes, budget));
    }
    // The import's own cap is a fixed 1 GiB, not a setting: Memory Usage cannot lift it.
    if svg && bytes > SVG_LIMIT {
        return Err(crate::allocation::error(
            &purpose,
            &format!("{} MB needed, more than the {} MB an SVG source may take", bytes.div_ceil(1 << 20), SVG_LIMIT >> 20),
        ));
    }
    Ok(())
}

// ---------- rendering ----------

/// Carry the owning document's path and authorization into a UI preview that may read a linked source.
pub fn with_source_context<T>(document: Option<&str>, authorize: Option<fn(&str, &Value) -> Result<()>>, render: impl FnOnce() -> T) -> T {
    let _authorization = crate::jobs::render_authorization_scope(authorize);
    let _document = crate::doc_path::scope(document.map(std::path::Path::new));
    render()
}

/// Mix a filter's result with its input, without stacking the same pixel coverage twice.
pub(super) fn blend_surfaces(base: &Surface, top: &Surface, mode: BlendMode, opacity: f32) -> Result<Surface> {
    if opacity <= 0.0 {
        return Ok(base.clone());
    }
    let fmt = base.format();
    let area = base.content_bounds().union(&top.content_bounds());
    let mut out = base.clone();
    if area.is_empty() {
        return Ok(out);
    }
    let n = fmt.channels();
    // The union of two sparse surfaces: a filter that moved its result far from the input spans
    // the empty space between them. Both inputs and the output are staged over it at once, so
    // the three together are held to the memory budget before any is allocated.
    const PURPOSE: &str = "blending a smart filter";
    let staged = u64::from(area.width()).saturating_mul(u64::from(area.height())).saturating_mul(n as u64 * 4 * 3);
    let budget = crate::transform_cmds::active_budget();
    if staged > budget {
        return Err(crate::allocation::over_budget(PURPOSE, staged, budget));
    }
    let b = crate::allocation::read_region(base, area, PURPOSE)?;
    let t = crate::allocation::read_region(top, area, PURPOSE)?;
    // Alpha-preserving filters edit the same coverage. A non-Normal filter that
    // changes coverage (e.g. blur) must also retain input-only pixels and admit
    // filtered-only pixels, as Photoshop's Smart Filter blend oracles require.
    // Classify the whole result so unchanged pixels do not switch blend rules
    // independently at the edge of a blur.
    let composite_coverage = mode != BlendMode::Normal && fmt.alpha && b.chunks_exact(n).zip(t.chunks_exact(n)).any(|(bp, tp)| bp.last() != tp.last());
    let mut o = crate::allocation::filled(b.len(), 0.0f32, PURPOSE)?;
    for ((bp, tp), op) in b.chunks_exact(n).zip(t.chunks_exact(n)).zip(o.chunks_exact_mut(n)) {
        let b = photocraft_raster::to_rgba(&fmt, bp);
        let t = photocraft_raster::to_rgba(&fmt, tp);
        if composite_coverage {
            let rgba = photocraft_color::blend::composite(mode, b, t, opacity);
            photocraft_raster::from_rgba_into(&fmt, rgba, op);
            continue;
        }
        let cb = [b[0], b[1], b[2]];
        let ct = [t[0], t[1], t[2]];
        let color = if fmt.sample == photocraft_color::SampleType::F32 {
            photocraft_color::blend::blend_rgb_hdr(mode, cb, ct)
        } else {
            photocraft_color::blend::blend_rgb(mode, cb, ct)
        };
        // A filter edits this surface, rather than adding a second source-over layer. Mix
        // premultiplied results so alpha-preserving filters keep coverage at every opacity,
        // while Normal-mode filters that change coverage interpolate it too.
        let a = b[3] + (t[3] - b[3]) * opacity;
        let mut rgba = [0.0, 0.0, 0.0, a];
        if a > 0.0 {
            for c in 0..3 {
                rgba[c] = (cb[c] * b[3] * (1.0 - opacity) + color[c] * t[3] * opacity) / a;
            }
        }
        photocraft_raster::from_rgba_into(&fmt, rgba, op);
    }
    out.write_region(area, &o);
    out.prune();
    Ok(out)
}

/// Runs the smart filter stack on the placed (unfiltered) content. A filter the session's
/// authority denies surfaces its error (the trusted compositor path has no gate installed, so
/// this reads ambiently only when the caller established one and it refuses). It is given no
/// document, so it counts as an RGB one: Custom in 8-bit rounds in whole numbers, as it does not
/// in an Indexed or Multichannel document's [`render`].
pub fn apply_smart_filters(placed: &Surface, sm: &SmartObject, canvas: Rect) -> Result<Surface> {
    apply_smart_filters_in(None, placed, sm, canvas)
}

fn apply_smart_filters_in(doc: Option<&Document>, placed: &Surface, sm: &SmartObject, canvas: Rect) -> Result<Surface> {
    if !sm.filters_enabled || !sm.smart_filters.iter().any(|f| f.visible) {
        return Ok(placed.clone());
    }
    let mut cur = placed.clone();
    // Edge pixels repeat at the canvas ∪ placed-content edge, as for layer filters.
    let extent = canvas.union(&placed.content_bounds());
    for f in sm.smart_filters.iter().filter(|f| f.visible) {
        cur = apply_smart_filter(doc, f, sm, &cur, filter_bounds(f, placed, canvas), extent, &JobCtx::new())?;
    }
    Ok(match sm.filter_mask.as_ref().filter(|m| mask_limits(m)) {
        Some(m) => photocraft_compose::filter_mask::mix(placed, &cur, m),
        None => cur,
    })
}

/// The reference bounds of smart filter `f`. Render filters work within the smart object, as
/// Photoshop's do: Lens Flare's centre is a fraction of the object, and Clouds and Fibers fill it
/// and size their pattern by it. The object is its placed content's bounds (which leaves out
/// fully transparent edges of the source). The Blur Gallery pins and path points of a filter recorded with
/// [`PIN_SPACE`] `object` (new ones are; earlier ones keep the canvas) are fractions of
/// that axis-aligned box (x of its width, y of its height) and the widths and radii fractions of
/// its shorter side, so the shapes follow a move and a resize; blur strength (amounts, Path Blur
/// speed) and orientation angles stay in canvas pixels and degrees. The box keeps no placement
/// transform: after a rotation, flip, skew or perspective the pins stay at their fractions of the
/// new box rather than on the same content. Empty content falls back to the canvas. The other
/// filters use the canvas, as on a layer.
fn filter_bounds(f: &SmartFilter, placed: &Surface, canvas: Rect) -> Rect {
    match placed.content_bounds() {
        b if works_in_object(f) && !b.is_empty() => b,
        _ => canvas,
    }
}

/// The param a recorded Blur Gallery smart filter keeps its pins' coordinate space in. [`PIN_SPACE_OBJECT`]: pins and
/// widths are fractions of the Smart Object's placed content ([`object_bounds`]). Absent (a filter recorded before the
/// pins followed the object, #13558) or anything else: fractions of the canvas, as they were saved.
pub const PIN_SPACE: &str = "pinSpace";
/// The [`PIN_SPACE`] of a filter whose pins are fractions of the Smart Object.
pub const PIN_SPACE_OBJECT: &str = "object";

/// Whether `command` is one of the Blur Gallery filters, whose pins are fractions of a rectangle.
pub fn is_blur_gallery(command: &str) -> bool {
    matches!(
        command,
        "filter.blurGallery.tiltShift"
            | "filter.blurGallery.irisBlur"
            | "filter.blurGallery.fieldBlur"
            | "filter.blurGallery.spinBlur"
            | "filter.blurGallery.pathBlur"
    )
}

/// `params` of a Blur Gallery filter about to be recorded on a Smart Object, with the coordinate space of its pins
/// stated ([`PIN_SPACE_OBJECT`]) unless the caller already chose one. Other filters' params are returned as they are.
pub fn with_pin_space(command: &str, mut params: serde_json::Value) -> serde_json::Value {
    if !is_blur_gallery(command) {
        return params;
    }
    if params.is_null() {
        params = serde_json::json!({});
    }
    if let Some(map) = params.as_object_mut() {
        map.entry(PIN_SPACE).or_insert_with(|| serde_json::json!(PIN_SPACE_OBJECT));
    }
    params
}

/// Whether smart filter `f` resolves its fractions against the object: the render filters always, a Blur Gallery
/// filter only when its record says so ([`PIN_SPACE`]), so a filter saved with canvas fractions keeps them.
fn works_in_object(f: &SmartFilter) -> bool {
    match f.command.as_str() {
        "filter.render.clouds" | "filter.render.differenceClouds" | "filter.render.fibers" | "filter.render.lensFlare" => true,
        c if is_blur_gallery(c) => f.params.get(PIN_SPACE).and_then(serde_json::Value::as_str) == Some(PIN_SPACE_OBJECT),
        _ => false,
    }
}

/// One visible smart filter over `cur`, blended with its blend mode and opacity. `Err` when the
/// requesting session's authority denies the filter's params: callers surface the error instead of
/// rendering (and caching) unfiltered pixels.
fn apply_smart_filter(doc: Option<&Document>, f: &SmartFilter, sm: &SmartObject, cur: &Surface, canvas: Rect, extent: Rect, ctx: &JobCtx) -> Result<Surface> {
    // Equalize bypasses `apply_filter_to_surface_in` (the gate there), so check the command first.
    crate::jobs::authorize_render_command(&f.command, &f.params)?;
    let mut params = crate::distort_cmds::placed_puppet_params(&f.command, &f.params, sm);
    let mockup = f.command == "filter.distort.displace" && f.params["__mockupSurface"] == true;
    if mockup {
        super::mockup::check_render_extent(doc.map_or(canvas, Document::bounds))?;
        let depth = super::mockup::amount(&f.params, "__mockupDepth", 100.0, 200.0);
        for key in ["horizontal", "vertical"] {
            if let Some(scale) = f.params[key].as_f64() {
                params.to_mut()[key] = serde_json::json!(scale * f64::from(depth));
            }
        }
    }
    let rendered = if f.command == "image.adjustments.equalize" {
        ctx.check()?;
        crate::adjust_cmds::adjust_as_filter("equalize", &params, cur, sm.filter_mask.as_ref(), false, None)?
    } else if let Some(out) = adjusted(f, &params, cur, sm.filter_mask.as_ref().is_some_and(mask_limits), doc.and_then(crate::adjust_cmds::tone_profile)) {
        out?
    } else {
        // Custom divides and rounds by the document's colour mode, which the surface's RGB format does not tell.
        photocraft_algo::paint::in_document_mode(doc.map(|d| d.mode), || {
            crate::filters::apply_filter_to_surface_in(&f.command, &params, cur, canvas, None, extent, ctx)
        })?
    };
    let mut out = match rendered {
        // Unknown ids (e.g. Photoshop filters we don't implement) leave the pixels alone.
        Some(out) => out,
        None => cur.clone(),
    };
    if mockup && let Some(doc) = doc {
        super::mockup::shade(doc, &mut out, &f.params, ctx)?;
    }
    if f.blend == BlendMode::Normal && f.opacity >= 1.0 { Ok(out) } else { blend_surfaces(cur, &out, f.blend, f.opacity.clamp(0.0, 1.0)) }
}

/// Only a mask that hides some of the filtered result needs mixing or changes Desaturate's rounding.
/// White includes both the sparse default and tiles painted back to white.
pub(super) fn mask_limits(m: &photocraft_doc::LayerMask) -> bool {
    let surface = &m.surface;
    m.enabled && m.density > 0.0 && (surface.default_pixel().first().is_none_or(|v| *v < 1.0) || (surface.tile_count() > 0 && surface.has_content()))
}

/// An Image › Adjustments command recorded as a smart filter, run on `cur` with the document's profile `icc`, whose tone
/// curve Exposure follows as the command does on a layer (#14633). `masked` is whether the filter mask limits the filter
/// ([`mask_limits`]). `None` for any other filter.
pub(super) fn adjusted(f: &SmartFilter, params: &Value, cur: &Surface, masked: bool, icc: Option<&Arc<Vec<u8>>>) -> Option<Result<Option<Surface>>> {
    let kind = f.command.strip_prefix("image.adjustments.")?;
    Some(crate::jobs::authorize_render_command(&f.command, params).and_then(|()| crate::adjust_cmds::adjust_as_filter(kind, params, cur, None, masked, icc)))
}

fn is_vector_svg(sm: &SmartObject, name: &str, bytes: &[u8]) -> bool {
    photocraft_io::svg::is_svg(bytes) || (sm.svgz_as_vector && bytes.starts_with(&[0x1f, 0x8b]) && photocraft_io::is_svg_input(name, bytes))
}

/// The source placed in document pixels, before any smart filter (uncached test oracle).
#[cfg(test)]
pub(super) fn place(name: &str, bytes: &[u8], doc: &Document, sm: &SmartObject) -> Result<Surface> {
    place_with_svg(name, bytes, doc, sm, is_vector_svg(sm, name, bytes), None, &mut |bytes, scale| svg_source_image_in(bytes, doc, scale))
}

fn raster_source(name: &str, bytes: &[u8], doc: &Document, sm: &SmartObject, is_svg: bool) -> Result<SourceImage> {
    let fmt = doc.pixel_format();
    match sm.stack_mode {
        Some(mode) if is_svg => convert_svg_source(stack_image_classified(name, bytes, PixelFormat::RGBA32F, stack_depth(fmt), mode, Some(true), None)?, doc),
        Some(mode) => stack_image_classified(name, bytes, fmt, stack_depth(fmt), mode, Some(false), Some(&raster_profile(doc))),
        None => super::source::source_image_classified(name, bytes, fmt, false, &raster_profile(doc)),
    }
}

fn place_with_svg(
    name: &str,
    bytes: &[u8],
    doc: &Document,
    sm: &SmartObject,
    is_svg: bool,
    prepared: Option<&SourceImage>,
    svg: &mut impl FnMut(&[u8], f64) -> Result<SourceImage>,
) -> Result<Surface> {
    let fmt = doc.pixel_format();
    // A vector source is rendered at the placement's scale, and the placement is divided by
    // that scale so the rendered pixels land where the source units would.
    if sm.stack_mode.is_none() && sm.warp.is_none() && is_svg {
        let k = vector_scale(sm);
        let img = svg(bytes, k)?;
        return Ok(match &sm.perspective {
            Some(p) => {
                let [h0, h1, h2, h3, h4, h5, h6, h7, h8] = *p;
                let h = Homography([h0 / k, h1 / k, h2, h3 / k, h4 / k, h5, h6 / k, h7 / k, h8]);
                crate::transform_cmds::check_budget(img.bounds, &h, "smart object", fmt)?;
                photocraft_algo::warp::place_source_projective_sampled(&img.surface, img.bounds, &h, None, sm.sampling())?
            }
            None => {
                let [a, b, c, d, e, f] = sm.transform.m;
                let t = Affine { m: [a / k, b / k, c / k, d / k, e, f] };
                crate::transform_cmds::check_budget(img.bounds, &affine_homography(&t), "smart object", fmt)?;
                photocraft_algo::warp::place_source_sampled(&img.surface, img.bounds, &t, None, sm.sampling())?
            }
        });
    }
    let img = match prepared {
        Some(img) => img.clone(),
        None if is_svg && sm.stack_mode.is_none() => svg(bytes, 1.0)?,
        None => raster_source(name, bytes, doc, sm, is_svg)?,
    };
    // The placed stage is unclipped: a large enough placement (an image scaled to fill a huge
    // frame) would otherwise fill memory before any allocation could fail.
    let h = placement(sm);
    crate::transform_cmds::check_budget(img.bounds, &h, "smart object", fmt)?;
    // Through the warp (source space) and the transform in one pass; whole-pixel moves are exact.
    Ok(match &sm.perspective {
        Some(_) => photocraft_algo::warp::place_source_projective_sampled(&img.surface, img.bounds, &h, sm.warp.as_ref(), sm.sampling())?,
        None => photocraft_algo::warp::place_source_sampled(&img.surface, img.bounds, &sm.transform, sm.warp.as_ref(), sm.sampling())?,
    })
}

/// Work the smart-object source caches have done on the calling thread. Each field counts a
/// cache miss, so the difference around an operation states how often the caches let it repeat
/// expensive work: an SVG update renders each source once per scale however many instances share
/// it, and a native vector source is hashed once per allocation however often it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceCacheStatistics {
    /// SVG sources rendered by [`WarningRenderSources`] (renders its memo did not hold).
    pub svg_decodes: usize,
    /// Bytes of native vector sources hashed to verify their preview (digests not remembered
    /// for that source allocation).
    pub native_hash_bytes: usize,
}

thread_local! {
    static STATISTICS: std::cell::Cell<SourceCacheStatistics> = const { std::cell::Cell::new(SourceCacheStatistics { svg_decodes: 0, native_hash_bytes: 0 }) };
}

/// The calling thread's [`SourceCacheStatistics`] so far. Counted per thread, so work on other
/// threads never mixes in.
pub fn source_cache_statistics() -> SourceCacheStatistics {
    STATISTICS.with(std::cell::Cell::get)
}

fn record(update: impl FnOnce(&mut SourceCacheStatistics)) {
    STATISTICS.with(|cell| {
        let mut statistics = cell.get();
        update(&mut statistics);
        cell.set(statistics);
    });
}

/// BLAKE3 digests of native vector sources, remembered per source allocation so explicit
/// refreshes and warp source frames of shared contents hash a (up to 16 MiB) source once.
///
/// Entries hold a [`Weak`](std::sync::Weak), never a strong reference: the source buffer is freed
/// as soon as the document drops it, and only the small `Arc` header stays allocated until the
/// entry is pruned. That header pinning is what makes the address a sound identity: no other
/// `Arc` can be allocated there while the entry exists, and an `Arc` with a live `Weak` cannot be
/// mutated in place (`Arc::get_mut` fails, `Arc::make_mut` moves to a new allocation), so a
/// remembered digest always describes the bytes at that address. At most [`Self::CAPACITY`]
/// entries are kept, least recently used first out, and dead entries are pruned on every lookup.
pub(super) struct NativeDigests {
    pub(super) entries: Vec<(std::sync::Weak<Vec<u8>>, [u8; 32])>,
    capacity: usize,
}

impl NativeDigests {
    const CAPACITY: usize = 32;

    /// An empty cache holding at most `capacity` digests.
    pub(super) const fn new(capacity: usize) -> Self {
        Self { entries: Vec::new(), capacity }
    }

    /// The remembered digest of exactly this allocation, refreshing its recency.
    pub(super) fn get(&mut self, bytes: &Arc<Vec<u8>>) -> Option<[u8; 32]> {
        self.entries.retain(|(weak, _)| weak.strong_count() > 0);
        let index = self.entries.iter().position(|(weak, _)| std::ptr::eq(weak.as_ptr(), Arc::as_ptr(bytes)))?;
        let entry = self.entries.remove(index);
        let digest = entry.1;
        self.entries.push(entry);
        Some(digest)
    }

    /// Remember `digest` (computed from `bytes`), evicting the least recently used entry.
    pub(super) fn insert(&mut self, bytes: &Arc<Vec<u8>>, digest: [u8; 32]) {
        if self.get(bytes).is_some() || self.capacity == 0 {
            return;
        }
        if self.entries.len() >= self.capacity {
            self.entries.remove(0);
        }
        self.entries.push((Arc::downgrade(bytes), digest));
    }
}

static NATIVE_DIGESTS: Mutex<NativeDigests> = Mutex::new(NativeDigests::new(NativeDigests::CAPACITY));

/// The BLAKE3 digest of a native source, hashed only the first time this allocation is seen.
/// The lock is not held while hashing, so other renders never wait on a 16 MiB hash.
fn native_digest(bytes: &Arc<Vec<u8>>) -> [u8; 32] {
    let lock = || NATIVE_DIGESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(digest) = lock().get(bytes) {
        return digest;
    }
    record(|statistics| statistics.native_hash_bytes = statistics.native_hash_bytes.saturating_add(bytes.len()));
    let digest = *blake3::hash(bytes).as_bytes();
    lock().insert(bytes, digest);
    digest
}

/// Preview data is untrusted after reload. Keep it on the bounded SVG path and
/// never reuse it after a source replacement, even if a command retained the field.
pub(super) fn display_source(sm: &SmartObject, bytes: &Arc<Vec<u8>>) -> Arc<Vec<u8>> {
    sm.vector_preview
        .as_ref()
        .filter(|preview| {
            if bytes.len() > 16 * 1024 * 1024 || !photocraft_io::vector_preview::is_native_source(bytes) {
                return false;
            }
            preview.source_hash == native_digest(bytes)
                && !preview.svg.is_empty()
                && preview.svg.len() <= 16 * 1024 * 1024
                && photocraft_io::svg::is_svg(&preview.svg)
        })
        .map_or_else(|| bytes.clone(), |preview| preview.svg.clone())
}

/// The box of a smart object's source in source pixels (what its warp's `us`/`vs` span), or `None`
/// when the source can't be read.
///
/// A plain SVG (or a native source's SVG preview) without Stack Mode is rendered by the bounded
/// whole-drawing path, so its box only needs the canvas bounds: no editable layer caches are
/// built, and a drawing whose layer caches exceed the budget still gets a warp frame. For other
/// sources, including SVGZ, use the same import admission as the existing object's render. A Stack
/// Mode too large to combine in memory still has a box, its contents' canvas: a warp or a fit keeps
/// the source frame, and the render that follows reports the refusal.
pub(crate) fn source_box(doc: &Document, sm: &SmartObject) -> Option<[f64; 4]> {
    let (name, bytes) = source_bytes(&doc.metadata, &sm.source)?;
    display_box(doc, sm, &name, &display_source(sm, &bytes))
}

/// What the render of smart object `sm` samples its source with: the box of the source image it draws, the map that
/// places that image in the document, and the factor the image is rasterised at. A plain vector source is rendered at the
/// placement's scale ([`vector_scale`]) and the map is divided by it (`place_with_svg`), so the box and map differ from
/// [`source_box`] and [`placement`]; any other source is drawn as it is, at 1. `None` when the source can't be read or
/// rendered.
pub(crate) fn drawn_frame(doc: &Document, sm: &SmartObject) -> Option<(Rect, Homography, f64)> {
    let (name, original) = source_bytes(&doc.metadata, &sm.source)?;
    let bytes = display_source(sm, &original);
    if sm.stack_mode.is_none() && sm.warp.is_none() && is_vector_svg(sm, &name, &bytes) {
        let k = vector_scale(sm);
        let image = svg_source_image_in(&bytes, doc, k).ok()?;
        let map = match &sm.perspective {
            Some(p) => {
                let [h0, h1, h2, h3, h4, h5, h6, h7, h8] = *p;
                Homography([h0 / k, h1 / k, h2, h3 / k, h4 / k, h5, h6 / k, h7 / k, h8])
            }
            None => {
                let [a, b, c, d, e, f] = sm.transform.m;
                affine_homography(&Affine { m: [a / k, b / k, c / k, d / k, e, f] })
            }
        };
        return Some((image.bounds, map, k));
    }
    let b = display_box(doc, sm, &name, &bytes)?;
    Some((Rect::new(b[0] as i32, b[1] as i32, b[2] as i32, b[3] as i32), placement(sm), 1.0))
}

/// [`source_box`] of the already read display source `bytes`.
fn display_box(doc: &Document, sm: &SmartObject, name: &str, bytes: &[u8]) -> Option<[f64; 4]> {
    let fmt = doc.pixel_format();
    let r = match sm.stack_mode {
        None if is_vector_svg(sm, name, bytes) => photocraft_io::svg::bounded_canvas_bounds(bytes, 24_000_000).ok()?,
        Some(mode) => {
            let svg = is_vector_svg(sm, name, bytes);
            match stack_image_classified(name, bytes, fmt, stack_depth(fmt), mode, Some(svg), Some(&raster_profile(doc))) {
                Ok(img) => img.bounds,
                Err(e) if crate::allocation::is_memory_refusal(&e) => super::decode_source_classified(name, bytes, svg).ok()?.bounds(),
                Err(_) => return None,
            }
        }
        None => super::source::source_image_classified(name, bytes, fmt, false, &raster_profile(doc)).ok()?.bounds,
    };
    Some([f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)])
}

/// The exact source-pixel box of a native AI/PDF/EPS source's vector preview, without Stack Mode:
/// the frame PhotoCraft writes as the placed size, which can be fractional where
/// [`source_box`]'s display canvas is rounded to whole pixels. `None` without a valid preview.
pub(crate) fn preview_frame_box(doc: &Document, sm: &SmartObject) -> Option<[f64; 4]> {
    if sm.vector_preview.is_none() || sm.stack_mode.is_some() {
        return None;
    }
    let (_, bytes) = source_bytes(&doc.metadata, &sm.source)?;
    preview_box(sm, &bytes)
}

/// [`preview_frame_box`] of the already read source `bytes`.
fn preview_box(sm: &SmartObject, bytes: &Arc<Vec<u8>>) -> Option<[f64; 4]> {
    let preview = sm.vector_preview.as_ref().filter(|_| sm.stack_mode.is_none())?;
    if bytes.len() > 16 * 1024 * 1024 || !photocraft_io::vector_preview::is_native_source(bytes) {
        return None;
    }
    let (w, h) = photocraft_io::vector_preview::frame_metadata(preview, native_digest(bytes))?;
    Some([0.0, 0.0, w, h])
}

/// The size of `sm`'s source as a refresh of a link measures it now (the size [`refresh_link`] stores in `source_size`).
/// `None` when the source can't be read.
pub(super) fn source_frame_size(doc: &Document, sm: &SmartObject) -> Option<Size> {
    let (name, original) = source_bytes(&doc.metadata, &sm.source)?;
    let [x0, y0, x1, y1] = display_box(doc, sm, &name, &display_source(sm, &original))?;
    (x1 > x0 && y1 > y0).then(|| Size::new((x1 - x0) as u32, (y1 - y0) as u32))
}

/// The box of `sm`'s contents, already read as `original`: [`preview_frame_box`], else [`source_box`].
pub(super) fn read_contents_box(doc: &Document, sm: &SmartObject, name: &str, original: &Arc<Vec<u8>>) -> Option<[f64; 4]> {
    preview_box(sm, original).or_else(|| display_box(doc, sm, name, &display_source(sm, original)))
}

/// `sm` with its placement in the pixels of its contents, read as `original` and drawn as `bytes`:
/// a layer from a PSD may be placed by another stored size ([`restate_keeping_record`], #27064).
/// Works from the bytes the render uses, so a linked file isn't read again.
fn restate_for_render(doc: &Document, sm: &mut SmartObject, name: &str, original: &Arc<Vec<u8>>, bytes: &[u8]) {
    restate_keeping_record(sm, |sm| preview_box(sm, original).or_else(|| display_box(doc, sm, name, bytes)));
}

/// Renders a smart object from its source. `Ok(None)` when the source is unavailable (a missing
/// linked file, or a PSD placed layer without embedded data): callers keep the existing cache.
pub fn render(doc: &Document, sm: &SmartObject) -> Result<Option<Surface>> {
    render_in(doc, sm, &JobCtx::new())
}

/// Command-only rendering that retains usable SVG artwork and reports omitted embedded images.
/// Its local source cache never enters the strict process-wide source/filter caches.
pub(crate) fn render_with_warnings(doc: &Document, sm: &SmartObject) -> Result<(Option<Surface>, Vec<String>)> {
    render_with_warnings_using(sm, &mut WarningRenderSources::new(doc))
}

struct WarningSource {
    source: Weak<Vec<u8>>,
    name: [u8; 32],
    scale: u64,
    image: SourceImage,
    warnings: Vec<String>,
    bytes: usize,
}

/// One command's bounded source-space renders. Placement, warp, filters and masks
/// are instance-specific and must never be cached here. Weak identity pins only the
/// allocation header; the borrowed document owns encoded bytes throughout the command.
pub struct WarningRenderSources<'a> {
    document: &'a Document,
    srgb: Option<bool>,
    entries: VecDeque<WarningSource>,
    budget: usize,
    limit: usize,
    bytes: usize,
}

impl<'a> WarningRenderSources<'a> {
    pub fn new(document: &'a Document) -> Self {
        Self { document, srgb: None, entries: VecDeque::new(), budget: if cfg!(target_arch = "wasm32") { 128 << 20 } else { 384 << 20 }, limit: 32, bytes: 0 }
    }

    #[cfg(test)]
    pub(crate) fn with_limits(document: &'a Document, budget: usize, limit: usize) -> Self {
        Self { budget, limit, ..Self::new(document) }
    }

    #[cfg(test)]
    pub(crate) fn profile_initialized(&self) -> bool {
        self.srgb.is_some()
    }

    fn image(&mut self, bytes: &Arc<Vec<u8>>, scale: f64, name: [u8; 32]) -> Result<(SourceImage, Vec<String>)> {
        let doc = self.document;
        // Non-SVG and unavailable sources keep their old fast path without
        // materializing ICC bytes. This immutable document needs the context once.
        let key = scale.to_bits();
        if let Some(index) =
            self.entries.iter().position(|entry| entry.scale == key && entry.name == name && std::ptr::eq(entry.source.as_ptr(), Arc::as_ptr(bytes)))
            && let Some(entry) = self.entries.remove(index)
        {
            let result = (entry.image.clone(), entry.warnings.clone());
            self.entries.push_back(entry);
            return Ok(result);
        }
        // Only the exact sRGB fast path needs this lazy, immutable document context.
        // Pixel format/profile do not belong in each entry's key: the document is borrowed.
        let srgb = *self.srgb.get_or_insert_with(|| {
            doc.mode == photocraft_color::ColorMode::Rgb
                && crate::color_cmds::document_profile(doc).to_bytes().as_ref() == craft_cms::Builtin::Srgb.profile().to_bytes().as_ref()
        });
        record(|statistics| statistics.svg_decodes = statistics.svg_decodes.saturating_add(1));
        let (buf, warnings) = photocraft_io::svg::rasterize_bounded_with_warnings(bytes, scale as f32, 24_000_000)
            .map_err(|e| other(format!("can't render the SVG smart object: {e}")))?;
        // Charge owned native tiles, entry and warning storage, not borrowed encoded bytes.
        // This is a soft memo budget: oversize entries retain the existing uncached path.
        let cost = usize::try_from(photocraft_raster::tile_storage_bytes(buf.rect, &doc.pixel_format()))
            .unwrap_or(usize::MAX)
            .saturating_add(std::mem::size_of::<WarningSource>())
            .saturating_add(warnings.capacity().saturating_mul(std::mem::size_of::<String>()))
            .saturating_add(warnings.iter().fold(0usize, |total, warning| total.saturating_add(warning.capacity())));
        let admitted = self.limit != 0 && cost <= self.budget;
        if admitted {
            while self.entries.len() >= self.limit || self.bytes > self.budget - cost {
                let Some(entry) = self.entries.pop_front() else {
                    // Recover conservatively if accounting ever outlives an empty queue.
                    self.bytes = 0;
                    break;
                };
                self.bytes = self.bytes.saturating_sub(entry.bytes);
            }
        }
        // Preserve the normal renderer's exact built-in sRGB fast path.
        // A full memo is optional. Let the placement proceed uncached if the
        // browser cannot afford retaining these tiles along with prior renders.
        let admitted = admitted && crate::memory_gate::ensure("retain the SVG source for this update", cost as u64).is_ok();
        let image = if srgb {
            SourceImage { surface: Arc::new(super::source::buffer_to_surface(&buf, doc.pixel_format())), bounds: buf.rect }
        } else {
            let source = SourceImage { surface: Arc::new(super::source::buffer_to_surface(&buf, PixelFormat::RGBA32F)), bounds: buf.rect };
            convert_svg_source(source, doc)?
        };
        if admitted && self.entries.try_reserve(1).is_ok() {
            self.bytes += cost; // cost was admitted against budget - bytes above.
            self.entries.push_back(WarningSource {
                source: Arc::downgrade(bytes),
                name,
                scale: key,
                image: image.clone(),
                warnings: warnings.clone(),
                bytes: cost,
            });
        }
        Ok((image, warnings))
    }
}

/// Reuse only warning-aware source pixels during one shared-content update.
pub fn render_with_warnings_using(sm: &SmartObject, sources: &mut WarningRenderSources<'_>) -> Result<(Option<Surface>, Vec<String>)> {
    let doc = sources.document;
    if sm.vector_preview.is_some() || sm.stack_mode.is_some() {
        return render(doc, sm).map(|surface| (surface, Vec::new()));
    }
    let Some((name, bytes)) = source_bytes(&doc.metadata, &sm.source) else { return Ok((None, Vec::new())) };
    if !is_vector_svg(sm, &name, &bytes) {
        // Keep the same source snapshot for fallback, including authorized linked reads.
        return render_in_with_source(doc, sm, &JobCtx::new(), Some((name, bytes)), true).map(|surface| (surface, Vec::new()));
    }
    let name_key = *blake3::hash(name.as_bytes()).as_bytes();
    if !unapplied_filters(sm).is_empty() {
        return Err(other("the smart object has unsupported visible filters"));
    }
    let mut warnings = Vec::new();
    let placed = place_with_svg(&name, &bytes, doc, sm, true, None, &mut |_, scale| {
        let (image, omitted) = sources.image(&bytes, scale, name_key)?;
        warnings.extend(omitted);
        Ok(image)
    })?;
    Ok((Some(apply_smart_filters_in(Some(doc), &placed, sm, doc.bounds())?), warnings))
}

/// [`render`], reporting progress per smart filter to `ctx` and stopping between filters once it
/// is cancelled. Gives the same pixels as [`render`] (and as [`apply_smart_filters`] on the placed
/// source, in an RGB document), but starts from the deepest stage of the stack already rendered (see [`stack_cache`]).
pub(super) fn render_in(doc: &Document, sm: &SmartObject, ctx: &JobCtx) -> Result<Option<Surface>> {
    render_in_with_source(doc, sm, ctx, None, true)
}

/// `blend_mask` is whether the enabled filter mask is composited over the result. The mask still
/// selects the filters' algorithms (Desaturate, Equalize) when it is not.
fn render_in_with_source(
    doc: &Document,
    sm: &SmartObject,
    ctx: &JobCtx,
    snapshot: Option<(String, Arc<Vec<u8>>)>,
    blend_mask: bool,
) -> Result<Option<Surface>> {
    authorize_filters(sm)?;
    let Some((name, original)) = snapshot.or_else(|| source_bytes(&doc.metadata, &sm.source)) else { return Ok(None) };
    let bytes = display_source(sm, &original);
    let is_svg = is_vector_svg(sm, &name, &bytes);
    if sm.psd_raw.is_none() {
        return render_source_with(doc, sm, ctx, &SourceBytes { name: &name, bytes: &bytes, is_svg }, None, blend_mask).map(Some);
    }
    let mut placed = sm.clone();
    restate_for_render(doc, &mut placed, &name, &original, &bytes);
    render_source_with(doc, &placed, ctx, &SourceBytes { name: &name, bytes: &bytes, is_svg }, None, blend_mask).map(Some)
}

fn authorize_filters(sm: &SmartObject) -> Result<()> {
    // A trusted UI render may have populated these stages. Check authority even on a hit.
    for filter in sm.smart_filters.iter().filter(|f| sm.filters_enabled && f.visible) {
        crate::jobs::authorize_render_command(&filter.command, &filter.params)?;
    }
    Ok(())
}

fn render_source(doc: &Document, sm: &SmartObject, ctx: &JobCtx, name: &str, bytes: &[u8], is_svg: bool, prepared: Option<&SourceImage>) -> Result<Surface> {
    render_source_with(doc, sm, ctx, &SourceBytes { name, bytes, is_svg }, prepared, true)
}

/// The source's file name and contents, and whether they are an SVG placed as a vector.
struct SourceBytes<'a> {
    name: &'a str,
    bytes: &'a [u8],
    is_svg: bool,
}

fn render_source_with(
    doc: &Document,
    sm: &SmartObject,
    ctx: &JobCtx,
    source: &SourceBytes,
    prepared: Option<&SourceImage>,
    blend_mask: bool,
) -> Result<Surface> {
    let SourceBytes { name, bytes, is_svg } = *source;
    let (fmt, canvas) = (doc.pixel_format(), doc.bounds());
    // Plain SVG and a compressed SVG placed as a vector use the strict vector path; older compressed
    // SVGs keep their native-size raster placement.
    let mut h = blake3::Hasher::new();
    h.update(b"smart-placement-v3:");
    h.update(&stack_cache::placed_key(bytes, fmt, sm, canvas));
    h.update(blake3::hash(name.as_bytes()).as_bytes());
    h.update(&[u8::from(is_svg)]);
    let profile = if is_svg { crate::color_cmds::document_profile(doc) } else { raster_profile(doc) };
    h.update(&profile.to_bytes());
    // Grayscale and Duotone documents share the pixel format and the profile, but not Exposure's curve.
    h.update(&[u8::from(crate::adjust_cmds::tone_profile(doc).is_some())]);
    let placed_key: StageKey = *h.finalize().as_bytes();
    let placed = || -> Result<Stage> {
        if let Some(stage) = stack_cache::get(&placed_key) {
            return Ok(stage);
        }
        let surface = place_with_svg(name, bytes, doc, sm, is_svg, prepared, &mut |bytes, scale| svg_source_image_in(bytes, doc, scale))?;
        let stage = Stage { extent: canvas.union(&surface.content_bounds()), surface };
        stack_cache::put(placed_key, &stage);
        Ok(stage)
    };
    let filters: Vec<&SmartFilter> = sm.smart_filters.iter().filter(|f| sm.filters_enabled && f.visible).collect();
    if filters.is_empty() {
        return Ok(placed()?.surface);
    }
    // Filters run as the document's mode says (see `apply_smart_filter`), so its stages are keyed by it.
    let rgb_document = doc.mode == photocraft_color::ColorMode::Rgb;
    let keys: Vec<StageKey> = filters
        .iter()
        .scan(placed_key, |key, f| {
            *key = stack_cache::filter_key(key, f, sm.filter_mask.as_ref(), rgb_document);
            Some(*key)
        })
        .collect();
    // Lighting samples another layer at render time. Cache only stages below
    // that dependency so updated base pixels cannot replay stale lighting.
    let cacheable = filters.iter().position(|f| f.params["__mockupSurface"] == true).unwrap_or(filters.len());
    let deepest = keys[..cacheable].iter().enumerate().rev().find_map(|(i, key)| stack_cache::get(key).map(|stage| (i + 1, stage)));
    let (done, mut cur) = match deepest {
        Some(hit) => hit,
        None => (0, placed()?),
    };
    let n = filters.len() as f32;
    // The object's bounds, found once: the placed stage may have been evicted from the cache, and
    // placing it again for every render filter would decode the source each time.
    let mut object_bounds: Option<Rect> = None;
    for (i, (f, key)) in filters.iter().zip(&keys).enumerate().skip(done) {
        ctx.check()?;
        ctx.progress(i as f32 / n, "");
        let bounds = match object_bounds {
            _ if !works_in_object(f) => canvas,
            Some(b) => b,
            None => *object_bounds.insert(filter_bounds(f, &placed()?.surface, canvas)),
        };
        cur = Stage { surface: apply_smart_filter(Some(doc), f, sm, &cur.surface, bounds, cur.extent, ctx)?, extent: cur.extent };
        if i < cacheable {
            stack_cache::put(*key, &cur);
        }
    }
    ctx.progress(1.0, "");
    // Mixing a fully revealing mask would copy the cached stage's tiles for identical output.
    Ok(match sm.filter_mask.as_ref().filter(|m| blend_mask && mask_limits(m)) {
        Some(m) => photocraft_compose::filter_mask::mix(&placed()?.surface, &cur.surface, m),
        None => cur.surface,
    })
}

/// Bytes held by rendered smart filter stages.
pub fn stack_cache_bytes() -> usize {
    stack_cache::bytes()
}

/// Drop every rendered smart filter stage (Edit › Purge › All). Returns the bytes released.
pub fn purge_stack_cache() -> usize {
    stack_cache::purge()
}

/// The smart object's pixels below smart filter `index` (the input that filter edits): the placed
/// source and the filters under it, without the filter mask composited over them. `Ok(None)` when the source is
/// unavailable. For a dialog on the interface thread: a plug-in filter below `index` whose folder is still loading is
/// waited for at most [`crate::silent_path::WAIT`] in all, then left out of these pixels (the edit itself is rendered
/// again by the command that applies it, which waits for the plug-in).
pub fn render_below_filter(doc: &Document, sm: &SmartObject, index: usize) -> Result<Option<Surface>> {
    let mut below = sm.clone();
    below.smart_filters.truncate(index);
    // The mask is kept but not composited: it still selects the algorithm of the filters below (Desaturate, Equalize),
    // so these pixels are the ones the filter at `index` gets when the stack renders.
    render_in_with_source(doc, &below, &JobCtx::for_interface_thread(), None, false)
}

/// The bounds smart filters that work within the object (Blur Gallery, Lens Flare, Clouds, ...)
/// resolve their fractions against: the placed, unfiltered content of smart layer `layer`. `None`
/// for a layer that is not a Smart Object, whose source is unavailable, or whose content is empty.
pub fn object_bounds(doc: &Document, layer: photocraft_doc::LayerId) -> Option<Rect> {
    let LayerContent::Smart(sm) = &doc.layer(layer)?.content else { return None };
    let placed = render_below_filter(doc, sm, 0).ok()??;
    Some(placed.content_bounds()).filter(|b| !b.is_empty())
}

/// Re-renders smart layer `l` (which lives in `doc`) in place. Returns false if its source is
/// unavailable or a visible filter can't be applied (the cache is then left alone).
pub fn refresh_layer(doc: &Document, l: &mut Layer) -> Result<bool> {
    if matches!(&l.content, LayerContent::Smart(sm) if !unapplied_filters(sm).is_empty()) {
        return Ok(false);
    }
    refresh_layer_in(doc, l, &JobCtx::new())
}

pub(super) fn unapplied_filter_warning(name: &str) -> String {
    format!("the {name} smart filter is not supported, so it was not applied")
}

pub(super) fn unapplied_filters(sm: &SmartObject) -> Vec<String> {
    unapplied_filter_names(&sm.smart_filters, sm.filters_enabled).map(str::to_string).collect()
}

/// The visible kept filters that a render of an enabled stack would skip.
pub(super) fn unapplied_filter_names(filters: &[SmartFilter], enabled: bool) -> impl Iterator<Item = &str> {
    filters
        .iter()
        .filter(move |f| enabled && f.visible && crate::commands::find(&f.command).is_none())
        .map(|f| f.params.get("name").and_then(Value::as_str).unwrap_or(&f.command))
}

fn refresh_layer_in(doc: &Document, l: &mut Layer, ctx: &JobCtx) -> Result<bool> {
    let LayerContent::Smart(sm) = &mut l.content else { return Ok(false) };
    ctx.check()?;
    authorize_filters(sm)?;
    let Some((name, original)) = source_bytes(&doc.metadata, &sm.source) else { return Ok(false) };
    let bytes = display_source(sm, &original);
    let is_svg = is_vector_svg(sm, &name, &bytes);
    // Placement, record and pixels change together: callers keep the layer when the render fails.
    let mut updated = sm.clone();
    restate_for_render(doc, &mut updated, &name, &original, &bytes);
    // A PSD layer linked to a file on disk is drawn from the file now: its placement and record are
    // in the file's pixels from here on, so a later resize of the file must not restate them again.
    if matches!(updated.source, SmartSource::Linked { .. })
        && updated.source_size.is_none()
        && updated.psd_raw.is_some()
        && !super::source::is_embedded(&doc.metadata, &updated.source)
        && let Some([x0, y0, x1, y1]) = display_box(doc, &updated, &name, &bytes)
    {
        updated.source_size = Some(Size::new((x1 - x0) as u32, (y1 - y0) as u32));
    }
    let render = |obj: &SmartObject| render_source(doc, obj, ctx, &name, &bytes, is_svg, None);
    if updated.smart_filters.iter().any(|f| f.params["__mockupPendingCalibration"] == true) {
        super::mockup::retry_pending_calibration(doc, &mut updated, ctx, render)?;
    }
    updated.cache = Some(render(&updated)?);
    follow_rebased_record(&mut l.psd_blocks, sm.psd_raw.as_ref(), &updated);
    *sm = updated;
    Ok(true)
}

/// Re-renders the smart object `id` of `doc`.
pub fn refresh(doc: &mut Document, id: LayerId) -> Result<bool> {
    refresh_in(doc, id, &JobCtx::new())
}

fn refresh_in(doc: &mut Document, id: LayerId, ctx: &JobCtx) -> Result<bool> {
    let mut l = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
    if !matches!(l.content, LayerContent::Smart(_)) {
        return Err(other("the layer is not a smart object"));
    }
    let ok = refresh_layer_in(doc, &mut l, ctx)?;
    if ok && let Some(dst) = doc.layer_mut(id) {
        dst.content = l.content;
        dst.psd_blocks = l.psd_blocks;
        // The layer shows the file as it is now: no longer out of date once saved and opened again (#18180).
        crate::link_watch::record_read(doc, id);
    }
    Ok(ok)
}

pub(super) fn refresh_or_fail(doc: &mut Document, id: LayerId) -> Result<()> {
    refresh_or_fail_in(doc, id, &JobCtx::new())
}

pub(super) fn refresh_or_fail_in(doc: &mut Document, id: LayerId, ctx: &JobCtx) -> Result<()> {
    let refreshed = refresh_in(doc, id, ctx)?;
    require_refresh(doc, id, refreshed)
}

pub(crate) fn refresh_modified(doc: &mut Document, id: LayerId) -> Result<bool> {
    refresh_link(doc, id, true, &JobCtx::new())
}

pub(super) fn refresh_link_or_fail(doc: &mut Document, id: LayerId, recenter: bool) -> Result<()> {
    refresh_link_or_fail_in(doc, id, recenter, &JobCtx::new())
}

pub(super) fn refresh_link_or_fail_in(doc: &mut Document, id: LayerId, recenter: bool, ctx: &JobCtx) -> Result<()> {
    let refreshed = refresh_link(doc, id, recenter, ctx)?;
    require_refresh(doc, id, refreshed)
}

/// Refresh from one authorized snapshot so the new size describes the pixels actually shown.
fn refresh_link(doc: &mut Document, id: LayerId, recenter: bool, ctx: &JobCtx) -> Result<bool> {
    ctx.check()?;
    let mut sm = smart(doc, id)?.clone();
    authorize_filters(&sm)?;
    let Some((name, original)) = source_bytes(&doc.metadata, &sm.source) else { return Ok(false) };
    let bytes = display_source(&sm, &original);
    let is_svg = is_vector_svg(&sm, &name, &bytes);
    let prepared = (!is_svg || sm.stack_mode.is_some()).then(|| raster_source(&name, &bytes, doc, &sm, is_svg)).transpose()?;
    let frame = prepared.as_ref().map(|img| img.bounds).or_else(|| photocraft_io::svg::bounded_canvas_bounds(&bytes, 24_000_000).ok());
    let size = frame.filter(|r| !r.is_empty()).map(|r| Size::new(r.width(), r.height()));
    // Contents stored in the PSD itself can't have been edited since: their size is the one the
    // record's stored size stands for, as on any other redraw.
    if !recenter || super::source::is_embedded(&doc.metadata, &sm.source) {
        restate_for_render(doc, &mut sm, &name, &original, &bytes);
    } else if sm.psd_raw.is_some()
        && let Some(pixels) = preview_box(&sm, &original).or_else(|| display_box(doc, &sm, &name, &bytes))
    {
        // An updated file keeps the layer's scale, whatever its new size: from here on the
        // placement is in the new file's pixels, so the record's stored size is too.
        rebase_record(&mut sm, pixels);
    }
    if recenter
        && sm.warp.is_none()
        && sm.perspective.is_none()
        && sm.transform.m[..4] == [1.0, 0.0, 0.0, 1.0]
        && let (Some(old), Some(new)) = (sm.source_size, size)
        && old != new
    {
        sm.transform.m[4] += (f64::from(old.width) - f64::from(new.width)) / 2.0;
        sm.transform.m[5] += (f64::from(old.height) - f64::from(new.height)) / 2.0;
    }
    super::mockup::retry_pending_calibration(doc, &mut sm, ctx, |obj| render_source(doc, obj, ctx, &name, &bytes, is_svg, prepared.as_ref()))?;
    let pixels = render_source(doc, &sm, ctx, &name, &bytes, is_svg, prepared.as_ref())?;
    sm.cache = Some(pixels);
    sm.source_size = size;
    let old_raw = smart(doc, id)?.psd_raw.clone();
    if let Some(l) = doc.layer_mut(id) {
        follow_rebased_record(&mut l.psd_blocks, old_raw.as_ref(), &sm);
    }
    *smart_mut(doc, id)? = sm;
    // The layer shows the file as it is now: no longer out of date once saved and opened again (#18180).
    crate::link_watch::record_read(doc, id);
    Ok(true)
}

pub(crate) fn require_refresh(doc: &Document, id: LayerId, refreshed: bool) -> Result<()> {
    if refreshed {
        return Ok(());
    }
    if let SmartSource::Linked { path } = &smart(doc, id)?.source
        && let Err(why @ crate::doc_path::NotFollowed::Refused(_)) = crate::doc_path::resolve(path)
    {
        return Err(crate::doc_path::refusal("the linked file", path, why));
    }
    Err(other("the smart object's contents are unavailable (missing linked file?), so it can't be re-rendered"))
}

#[cfg(test)]
#[path = "tests/source_work.rs"]
mod source_work_tests;
