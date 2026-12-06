//! Isolated geometric edits of native colour components, a mask or a saved channel.
//! Colour components are scalar data: resampling them must never move the layer's alpha.

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};
use serde_json::{Value, json};

use crate::channel_cmds::ChannelTarget;
use crate::{EngineError, Result, Session};

/// Frozen identity of the channel being transformed by an interactive frontend.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct Guard {
    pub layer: Option<LayerId>,
    #[plain_data(assume = "JSON values: plain data")]
    pub target: Value,
}

pub const LOCKED: &str = "Commit or cancel the channel transform before changing its target or document pixels";
pub const HIDDEN: &str = "Show each selected channel using its eye before starting a transform";

/// Never admit derived pixels or bounds built across a failed or recovered scratch read.
/// Previously captured immutable pixels remain valid; unreadable placeholders do not.
pub fn check_capture(doc: &Document, generation: u64) -> Result<()> {
    photocraft_raster::spill::check_since(generation).map_err(EngineError::Other)?;
    doc.scratch_health().map_err(EngineError::Other)
}

/// Retry a bounded batch of failed native tiles. A reduced preview otherwise only reads
/// its healthy proxy and could never discover that the backing storage has recovered.
pub fn retry_capture(doc: &Document) -> Result<()> {
    if doc.scratch_health().is_ok() {
        return Ok(());
    }
    let generation = photocraft_raster::spill::read_error_generation();
    let mut remaining = 8;
    doc.for_each_surface(|surface| {
        for (_, tile) in surface.tiles() {
            if remaining == 0 {
                break;
            }
            if tile.scratch_health().is_err() {
                remaining -= 1;
                // Health/generation below report failed reads and recovery transitions.
                drop(tile.try_bytes());
            }
        }
    });
    check_capture(doc, generation)
}

/// The captured target stays locked until its background commit has ended too.
pub fn locked(s: &Session) -> bool {
    s.active().is_some_and(|st| st.channel_transform.is_some()) || s.channel_transform_running()
}

/// View commands remain available. Pixel/structural edits cannot invalidate the captured source.
pub(crate) fn refusal(s: &Session, id: &str, params: &Value, journal: bool) -> Option<&'static str> {
    if !locked(s) {
        return None;
    }
    (journal && id != "channel.setVisible" && !crate::warp_cmds::inline_edit(id, params)
        || id.starts_with("channel.target")
        || id.starts_with("layer.select")
        || (id.starts_with("timeline.") && id != "timeline.info")
        || matches!(id, "select.editInQuickMaskMode" | "edit.undo" | "edit.redo" | "history.undo" | "history.redo"))
    .then_some(LOCKED)
}

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "edit.transform".into(), msg: message.into() }
}

/// Geometric commands sharing scalar-channel resolution (mesh-editing commands are separate).
pub(crate) fn geometric(id: &str) -> bool {
    matches!(
        id,
        "edit.transform"
            | "edit.transform.warp"
            | "edit.transform.rotate180"
            | "edit.transform.rotate90Cw"
            | "edit.transform.rotate90Ccw"
            | "edit.transform.flipHorizontal"
            | "edit.transform.flipVertical"
    )
}

/// Classify the operation a background job actually performs. The Smart Objects Warp alias
/// defaults to whole-object edits, but accepts explicit scalar targets through the same worker.
pub(crate) fn isolated_job(id: &str, p: &Value) -> bool {
    (geometric(id) || id == "layer.smartObjects.warp")
        && (is_color(p)
            || matches!(
                crate::channel_cmds::target_of(p),
                crate::channel_cmds::Target::Mask | crate::channel_cmds::Target::Alpha(_) | crate::channel_cmds::Target::QuickMask
            ))
}

/// Presets also follow a vector-mask target, which keeps its path-transform workflow.
/// Other geometric commands retain their scalar resolver and reject a vector-mask string.
pub(crate) fn command_params(s: &Session, id: &str, p: &Value) -> Result<Value> {
    let vector = crate::channel_cmds::follows_vector_mask_target(id)
        && (p.get("target").and_then(Value::as_str) == Some("vectorMask")
            || (p.get("target").is_none()
                && p.get("layer").is_none_or(Value::is_null)
                && p.get("layers").is_none_or(Value::is_null)
                && s.active().is_some_and(|st| st.channel_view.target == ChannelTarget::VectorMask)));
    if !vector {
        return params(s, p);
    }
    if p.get("layers").is_some_and(|v| !v.is_null()) {
        return Err(bad("a vector-mask target cannot be combined with layers"));
    }
    // Reuse object and explicit-layer validation without passing a path target to scalar code.
    let mut pixels = if p.is_null() { json!({}) } else { p.clone() };
    pixels.as_object_mut().ok_or_else(|| bad("params must be an object"))?.insert("target".into(), json!("pixels"));
    let mut out = params(s, &pixels)?;
    out["target"] = json!("vectorMask");
    Ok(out)
}

/// Resolve once, without selecting a channel (which would also change its eyes).
pub fn params(s: &Session, p: &Value) -> Result<Value> {
    let mut out = if p.is_null() { json!({}) } else { p.clone() };
    let map = out.as_object_mut().ok_or_else(|| bad("params must be an object"))?;
    if map.get("layer").is_some_and(Value::is_null) {
        map.remove("layer");
    }
    if let Some(layer) = crate::commands::explicit_layer(s, p)? {
        map.insert("layer".into(), json!(layer.0));
    }
    if let Some(target) = map.get("target") {
        // A Smart Filter mask can be painted and filtered, but geometric edits move its
        // smart object. Preserve that command behaviour even when the target is explicit.
        if target == "filterMask" {
            map.insert("target".into(), json!("pixels"));
            return Ok(out);
        }
        if target.get("colors").is_some() {
            let count = s.active().map_or(0, |st| crate::channel_cmds::color_count(&st.doc));
            let colors = crate::color_channels::explicit(p, count)?.ok_or_else(|| bad("invalid colour target"))?;
            map.insert("target".into(), canonical_target(colors));
            return Ok(out);
        }
        let valid = matches!(target.as_str(), Some("pixels" | "mask" | "quickMask"))
            || target.as_object().is_some_and(|o| {
                o.len() == 1 && (o.get("color").or_else(|| o.get("channel"))).is_some_and(|v| v.as_u64().and_then(|n| usize::try_from(n).ok()).is_some())
            });
        if !valid {
            return Err(bad("target must be pixels, mask, quickMask, {color:index} or {channel:index}"));
        }
        return Ok(out);
    }
    if map.contains_key("layer") || map.get("layers").is_some_and(|v| !v.is_null()) {
        map.insert("target".into(), json!("pixels"));
        return Ok(out);
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let target = match st.channel_view.target {
        ChannelTarget::Color(_) if crate::mask_view_cmds::current(st).is_some_and(|v| !v.filter) => json!("mask"),
        ChannelTarget::Color(_) if crate::mask_view_cmds::current(st).is_some_and(|v| v.filter) => json!("pixels"),
        ChannelTarget::Color(_) => canonical_target(crate::color_channels::selected(s).ok_or_else(|| bad("no colour channel selected"))?),
        ChannelTarget::Alpha(i) => json!({"channel": i}),
        ChannelTarget::LayerMask => json!("mask"),
        ChannelTarget::Composite if st.doc.quick_mask.is_some() => json!("quickMask"),
        ChannelTarget::Composite if crate::mask_view_cmds::current(st).is_some_and(|v| !v.filter) => json!("mask"),
        _ => json!("pixels"),
    };
    map.insert("target".into(), target);
    Ok(out)
}

/// A colour set shares one geometry; individual planes retain native scalar sampling semantics.
pub fn is_color(p: &Value) -> bool {
    p.get("target").is_some_and(|t| t.get("color").is_some() || t.get("colors").is_some())
}

fn canonical_target(colors: crate::color_channels::ColorChannels) -> Value {
    if colors.len() == 1 { json!({"color": colors.indices().next().unwrap_or(0)}) } else { colors.params() }
}

/// Native stored samples can extend beyond the canvas. Use raw sample bounds, including
/// colour hidden under transparent alpha; compositing bounds would discard those samples.
pub(crate) fn native_area(doc: &Document, layer: Option<LayerId>) -> Result<Rect> {
    let id = layer.ok_or_else(|| bad("no active layer"))?;
    let surface = doc.layer(id).and_then(|l| l.surface()).ok_or_else(|| bad("colour transforms require a raster layer"))?;
    Ok(doc.bounds().union(&photocraft_compose::bounds::content_bounds(surface)))
}

/// Bound the aggregate native source buffers before extraction or opening an interactive box.
fn source_budget(doc: &Document, layer: Option<LayerId>, colors: crate::color_channels::ColorChannels) -> Result<u64> {
    let id = layer.ok_or_else(|| bad("no active layer"))?;
    let fmt = doc.layer(id).and_then(|l| l.surface()).ok_or_else(|| bad("colour transforms require a raster layer"))?.format();
    let bytes = tiled_pixels(native_area(doc, layer)?).and_then(|n| n.checked_mul(fmt.sample.bytes() as u64)).and_then(|n| n.checked_mul(colors.len() as u64));
    if bytes.is_none_or(|n| n > 512 * 1024 * 1024) {
        return Err(bad("channel transform sources exceed the 512 MiB working buffer limit"));
    }
    let bytes = bytes.ok_or_else(|| bad("channel transform source size overflow"))?;
    crate::transform_cmds::check_source_budget(bytes)?;
    Ok(bytes)
}

/// The native scalar sources retained together during a colour transform. A small output
/// or selection does not reduce the full native planes extracted by the worker.
pub(crate) fn retained_source_bytes(doc: &Document, layer: Option<LayerId>, params: &Value) -> Result<u64> {
    crate::color_channels::explicit(params, crate::channel_cmds::color_count(doc))?.map_or(Ok(0), |colors| source_budget(doc, layer, colors))
}

/// A captured scalar source and its original native extent. Writes of earlier components
/// must not enlarge later components' write regions within the same transaction.
pub(crate) struct Plane {
    pub surface: Surface,
    params: Value,
    area: Option<Rect>,
}

impl Plane {
    pub(crate) fn target(&self) -> crate::channel_cmds::Target {
        crate::channel_cmds::target_of(&self.params)
    }

    pub(crate) fn original_area(&self) -> Option<Rect> {
        self.area
    }

    pub(crate) fn write(&self, doc: &mut Document, layer: Option<LayerId>, moved: Surface, ctl: &photocraft_raster::Interrupt) -> Result<()> {
        write_plane_with_interrupt(doc, layer, &self.params, moved, self.area, ctl)
    }
}

/// Captured scalar sources share geometry and the original selection; the edit transaction
/// publishes their writes together or discards them all on failure.
pub(crate) fn planes(doc: &Document, layer: Option<LayerId>, p: &Value, background: [f32; 4]) -> Result<Option<Vec<Plane>>> {
    planes_with_interrupt(doc, layer, p, background, &photocraft_raster::Interrupt::NONE)
}

pub(crate) fn planes_with_interrupt(
    doc: &Document,
    layer: Option<LayerId>,
    p: &Value,
    background: [f32; 4],
    ctl: &photocraft_raster::Interrupt,
) -> Result<Option<Vec<Plane>>> {
    if let Some(colors) = crate::color_channels::explicit(p, crate::channel_cmds::color_count(doc))? {
        source_budget(doc, layer, colors)?;
        let area = Some(native_area(doc, layer)?);
        let mut out = Vec::new();
        for k in colors.indices() {
            let mut target = p.clone();
            target["target"] = json!({"color": k});
            let source = plane_with_interrupt(doc, layer, &target, background, ctl)?.ok_or_else(|| bad("missing transform channel"))?;
            out.push(Plane { params: target, surface: source, area });
        }
        Ok(Some(out))
    } else {
        Ok(plane_with_interrupt(doc, layer, p, background, ctl)?.map(|source| vec![Plane { params: p.clone(), surface: source, area: None }]))
    }
}

/// Integer Move of selected colour samples, with one selection-outline update.
pub(crate) fn move_selected_colors(
    doc: &mut Document,
    layer: LayerId,
    colors: crate::color_channels::ColorChannels,
    dx: i32,
    dy: i32,
    background: [f32; 4],
    wrap: Option<Rect>,
) -> Result<()> {
    let params = json!({"target": colors.params()});
    check_locks(doc, Some(layer), &params)?;
    let selected = doc.selection.as_ref().ok_or_else(|| bad("no selected pixels"))?;
    let (dx, dy) = wrap.map_or((dx, dy), |tile| crate::layer_multi_cmds::wrapped_delta(dx, dy, tile));
    if dx == 0 && dy == 0 {
        return Ok(());
    }
    // Only implicit coverage allocates here; ordinary masks are cheap COW clones.
    // Price those sources before materialization, without repeating the normal capture's check.
    if selected.default_pixel().first().is_some_and(|v| *v != 0.0) {
        source_budget(doc, Some(layer), colors)?;
    }
    let selection = crate::layer_multi_cmds::bounded_move_selection(selected, doc.bounds())?;
    let bounds = selection.content_bounds();
    validate_area(bounds)?;
    if wrap.is_none()
        && [
            f64::from(bounds.x0) + f64::from(dx),
            f64::from(bounds.x1) + f64::from(dx),
            f64::from(bounds.y0) + f64::from(dy),
            f64::from(bounds.y1) + f64::from(dy),
        ]
        .iter()
        .any(|v| v.abs() > f64::from(1 << 28))
    {
        return Err(bad("selected channel move coordinates are out of range"));
    }
    // Capture (and price) the native planes before allocating clipped wrapping coverage.
    let planes = planes(doc, Some(layer), &params, background)?.ok_or_else(|| bad("no selected colour channels"))?;
    // Wrapping leaves samples already outside the canvas untouched. Limit the lifted
    // coverage too, otherwise stationary feathered samples there would be blended twice.
    let inside = if let Some(tile) = wrap {
        validate_area(tile)?;
        let mut inside = Surface::new(selection.format());
        for coord in bounds.intersect(&tile).tiles() {
            let r = coord.rect().intersect(&bounds).intersect(&tile);
            let bytes = selection.try_to_interleaved(r)?;
            inside.try_tile_mut(coord)?;
            inside.write_interleaved(r, &bytes);
        }
        Some(inside)
    } else {
        None
    };
    let coverage = inside.as_ref().unwrap_or(&selection);
    let h = photocraft_algo::transform::Homography([1.0, 0.0, f64::from(dx), 0.0, 1.0, f64::from(dy), 0.0, 0.0, 1.0]);
    for plane in planes {
        let moved = if let Some(tile) = wrap {
            let shift = |s: &Surface, _| Ok(crate::layer_multi_cmds::wrap_surface(s, dx, dy, tile));
            let whole = |s: &Surface| Ok(crate::layer_multi_cmds::wrap_surface(s, dx, dy, tile));
            crate::transform_cmds::move_gray_selected(&plane.surface, coverage, &shift, &whole)?
        } else {
            crate::transform_cmds::warp_gray_selected(&plane.surface, &selection, &h, photocraft_algo::transform::Interp::Nearest)?
        };
        plane.write(doc, Some(layer), moved, &photocraft_raster::Interrupt::NONE)?;
    }
    doc.selection = Some(match wrap {
        Some(tile) => crate::layer_multi_cmds::wrapped_selection(&selection, dx, dy, tile)?,
        None => selection.translated(dx, dy, bounds),
    });
    Ok(())
}

mod preview;
pub use preview::AffinePreviewBounds;

pub fn color_index(p: &Value) -> Result<Option<usize>> {
    let Some(target) = p.get("target") else { return Ok(None) };
    let index = if let Some(colors) = target.get("colors") {
        let values = colors.as_array().filter(|v| v.len() == 1).ok_or_else(|| bad("a scalar plane requires one colour channel"))?;
        values.first()
    } else {
        target.get("color")
    };
    index.map(|v| v.as_u64().and_then(|v| usize::try_from(v).ok()).ok_or_else(|| bad("invalid colour channel index"))).transpose()
}

/// Whether the target is visible, including an enabled mask applied in the composite.
pub fn visible(s: &Session, p: &Value) -> Result<bool> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if let Some(colors) = crate::color_channels::explicit(p, crate::channel_cmds::color_count(&st.doc))? {
        return Ok(colors.indices().all(|k| st.channel_view.color_visible(k))
            && crate::mask_view_cmds::current(st).is_none_or(|v| v.mode != crate::mask_view_cmds::MaskViewMode::Gray));
    }
    Ok(match crate::channel_cmds::target_of(p) {
        crate::channel_cmds::Target::Mask => {
            let layer = crate::commands::explicit_layer(s, p)?.or(st.active_layer);
            let view = st.channel_view.layer_mask.filter(|_| st.channel_view.shown_layer_mask(&st.doc).is_some());
            if view.is_some_and(|v| !v.filter && Some(v.layer) == layer) {
                true
            } else {
                // A normal thumbnail click targets the applied mask without enabling its
                // separate gray/overlay view. Preserve those eyes rather than requiring it.
                let applied = layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| l.mask.as_ref().is_some_and(|m| m.enabled));
                let shown = layer.and_then(|id| st.doc.path_of(id)).is_some_and(|path| st.doc.shown_at(&path));
                applied
                    && shown
                    && st.channel_view.visible_colors(crate::channel_cmds::color_count(&st.doc)) > 0
                    && view.is_none_or(|v| v.mode != crate::mask_view_cmds::MaskViewMode::Gray)
            }
        }
        crate::channel_cmds::Target::Alpha(i) => st.channel_view.alpha_shown(i),
        crate::channel_cmds::Target::QuickMask => !st.channel_view.quick_mask_hidden,
        _ => true,
    })
}

/// Scalar source at the document's native sample depth; None means an ordinary layer transform.
pub fn plane(doc: &Document, layer: Option<LayerId>, p: &Value, background: [f32; 4]) -> Result<Option<Surface>> {
    plane_with_interrupt(doc, layer, p, background, &photocraft_raster::Interrupt::NONE)
}

fn plane_with_interrupt(
    doc: &Document,
    layer: Option<LayerId>,
    p: &Value,
    background: [f32; 4],
    ctl: &photocraft_raster::Interrupt,
) -> Result<Option<Surface>> {
    if ctl.cancelled() {
        return Err(EngineError::Cancelled);
    }
    let Some(k) = color_index(p)? else {
        return crate::transform_cmds::lone_target(doc, layer, p).map(|s| s.cloned());
    };
    let id = layer.ok_or_else(|| bad("no active layer"))?;
    let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Raster(source) = &l.content else {
        return Err(bad("individual colour transforms require a raster layer"));
    };
    let fmt = source.format();
    if k >= fmt.mode.color_channels() {
        return Err(bad("colour channel index is out of range"));
    }
    let space = photocraft_compose::cmyk_space(doc);
    let native = photocraft_color::convert::with_cmyk_space(space.as_ref(), || from_rgba(&fmt, background));
    let fill = native.get(k).copied().ok_or_else(|| bad("missing background component"))?;
    let mut out = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, fmt.sample, false), &[fill]);
    let area = native_area(doc, layer)?;
    validate_area(area)?;
    for tile in area.tiles() {
        if ctl.cancelled() {
            return Err(EngineError::Cancelled);
        }
        let r = tile.rect().intersect(&area);
        let values = crate::allocation::read_region(source, r, "extracting a transform channel")?;
        let mut gray = crate::allocation::capacity(values.len() / fmt.channels(), "extracting a transform channel")?;
        for pixel in values.chunks_exact(fmt.channels()) {
            gray.push(pixel.get(k).copied().ok_or_else(|| bad("missing colour sample"))?);
        }
        out.try_write_region(r, &gray)?;
    }
    Ok(Some(out))
}

/// Resolve and validate an interactive scalar frame without allocating its full-resolution source.
pub fn source_bounds(doc: &Document, layer: Option<LayerId>, p: &Value) -> Result<Option<Rect>> {
    retry_capture(doc)?;
    let generation = photocraft_raster::spill::read_error_generation();
    let result = source_bounds_inner(doc, layer, p);
    check_capture(doc, generation)?;
    result
}

fn source_bounds_inner(doc: &Document, layer: Option<LayerId>, p: &Value) -> Result<Option<Rect>> {
    check_locks(doc, layer, p)?;
    if let Some(selection) = &doc.selection {
        validate_area(selection.content_bounds())?;
    }
    if let Some(colors) = crate::color_channels::explicit(p, crate::channel_cmds::color_count(doc))? {
        source_budget(doc, layer, colors)?;
        let id = layer.ok_or_else(|| bad("no active layer"))?;
        let surface = doc
            .layer(id)
            .and_then(|l| if let LayerContent::Raster(s) = &l.content { Some(s) } else { None })
            .ok_or_else(|| bad("individual colour transforms require a raster layer"))?;
        if colors.indices().any(|k| k >= surface.format().mode.color_channels()) {
            return Err(bad("colour channel index is out of range"));
        }
        validate_area(native_area(doc, layer)?)?;
        return bounds(doc, layer, surface, p).map(Some);
    }
    crate::transform_cmds::lone_target(doc, layer, p)?
        .map(|surface| {
            if doc.selection.is_none() {
                validate_area(surface.content_bounds())?;
            }
            bounds(doc, layer, surface, p)
        })
        .transpose()
}

/// Tile padding matters for long, thin frames: one million pixels in a single row
/// can otherwise materialize hundreds of millions of stored scalar samples.
fn tiled_pixels(r: Rect) -> Option<u64> {
    if r.is_empty() {
        return Some(0);
    }
    let side = i64::from(photocraft_geom::TILE_SIZE);
    let cols = u64::try_from((i64::from(r.x1) - 1).div_euclid(side) - i64::from(r.x0).div_euclid(side) + 1).ok()?;
    let rows = u64::try_from((i64::from(r.y1) - 1).div_euclid(side) - i64::from(r.y0).div_euclid(side) + 1).ok()?;
    cols.checked_mul(rows)?.checked_mul((side as u64).checked_mul(side as u64)?)
}

/// Reject enormous scalar buffers, including tile padding, before resampling.
pub fn validate_area(r: Rect) -> Result<()> {
    if u64::from(r.width()).saturating_mul(u64::from(r.height())) > 100_000_000 {
        return Err(bad("channel transform exceeds the 100 megapixel working area limit"));
    }
    if tiled_pixels(r).is_none_or(|n| n > 128 * 1024 * 1024) {
        return Err(bad("channel transform working area needs too much memory; use a smaller frame or selection"));
    }
    Ok(())
}

pub fn bounds(doc: &Document, layer: Option<LayerId>, plane: &Surface, p: &Value) -> Result<Rect> {
    Ok(if is_color(p) {
        let area = native_area(doc, layer)?;
        doc.selection.as_ref().map_or(area, |s| s.content_bounds().intersect(&area))
    } else if let Some(selection) = &doc.selection {
        // Default-valued selected mask/channel samples move too, so the frame must contain them.
        selection.content_bounds()
    } else {
        crate::transform_cmds::target_bounds(doc, plane)
    })
}

/// Check geometric/pixel locks without interpreting a Background's structural lock as a user lock.
pub fn check_locks(doc: &Document, layer: Option<LayerId>, p: &Value) -> Result<()> {
    if !is_color(p) && !crate::commands::is_mask_target(p) {
        return Ok(());
    }
    let id = layer.ok_or_else(|| bad("no active layer"))?;
    let mut copy = doc.clone();
    crate::extra_cmds::background_to_layer(&mut copy, id);
    let locks = copy.effective_locks(id);
    if locks.all || locks.position || (is_color(p) && locks.pixels) {
        return Err(bad("the target layer is locked"));
    }
    Ok(())
}

/// Replace only the native encoded bytes of the edited component. Other components stay bit-exact.
pub fn write_plane(doc: &mut Document, layer: Option<LayerId>, p: &Value, plane: Surface) -> Result<()> {
    write_plane_with_interrupt(doc, layer, p, plane, None, &photocraft_raster::Interrupt::NONE)
}

fn write_plane_with_interrupt(
    doc: &mut Document,
    layer: Option<LayerId>,
    p: &Value,
    plane: Surface,
    source_area: Option<Rect>,
    ctl: &photocraft_raster::Interrupt,
) -> Result<()> {
    if ctl.cancelled() {
        return Err(EngineError::Cancelled);
    }
    check_locks(doc, layer, p)?;
    let Some(k) = color_index(p)? else {
        let (dst, _) = crate::channel_cmds::target_surface(doc, layer, p)?;
        *dst = plane;
        return Ok(());
    };
    let original = match source_area {
        Some(area) => area,
        None => native_area(doc, layer)?,
    };
    let area = original.union(&plane.content_bounds());
    validate_area(area)?;
    let id = layer.ok_or_else(|| bad("no active layer"))?;
    let dst = doc.layer_mut(id).and_then(|l| l.surface_mut()).ok_or(EngineError::NoLayer(id))?;
    let fmt = dst.format();
    if k >= fmt.mode.color_channels() || plane.format().sample != fmt.sample || plane.format().mode != ColorMode::Grayscale || plane.channels() != 1 {
        return Err(bad("incompatible transform channel"));
    }
    let bytes = fmt.sample.bytes();
    let offset = k.checked_mul(bytes).ok_or_else(|| bad("colour offset overflow"))?;
    for tile in area.tiles() {
        if ctl.cancelled() {
            return Err(EngineError::Cancelled);
        }
        let r = tile.rect().intersect(&area);
        let mut pixels = dst.try_to_interleaved(r)?;
        let values = plane.try_to_interleaved(r)?;
        for (pixel, value) in pixels.chunks_exact_mut(fmt.bytes_per_pixel()).zip(values.chunks_exact(bytes)) {
            let slot = pixel.get_mut(offset..offset + bytes).ok_or_else(|| bad("missing colour sample"))?;
            slot.copy_from_slice(value);
        }
        // The region is tile-bounded and bytes were fallibly allocated at its exact encoded size.
        dst.try_tile_mut(tile)?;
        dst.write_interleaved(r, &pixels);
    }
    dst.prune();
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod set_tests;

#[cfg(test)]
mod move_review_tests;

#[cfg(test)]
mod visibility_tests;
