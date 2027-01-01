//! Isolated geometric edits of native colour components, a mask or a saved channel.
//! Colour components are scalar data: resampling them must never move the layer's alpha.

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_doc::{Document, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Interrupt, Surface, from_rgba};
use serde_json::{Value, json};

use crate::channel_cmds::ChannelTarget;
use crate::{EngineError, Result, Session};

/// Frozen identity of the channel being transformed by an interactive frontend.
#[derive(Clone, Debug, craft_ui_macros::PlainData)]
pub struct Guard {
    pub layer: Option<LayerId>,
    #[plain_data(assume = "JSON values: plain data")]
    pub target: Value,
    /// An existing layer's live mask preview follows layer eyes and mask enablement.
    /// A provisional copy needs its creation to remain the last history step for Cancel.
    pub live_mask: bool,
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

pub(crate) fn follows_visibility(s: &Session) -> bool {
    s.active().and_then(|st| st.channel_transform.as_ref()).is_some_and(|guard| guard.live_mask && guard.target == "mask") && !s.channel_transform_running()
}

/// Session edits can also come directly from the shell. Check the proposed document
/// against the original with only layer eyes and mask enablement applied, before publishing it.
pub(crate) fn visibility_only(before: &Document, after: &Document) -> bool {
    let mut expected = before.clone();
    for (path, _, layer) in after.walk() {
        let Some(old) = expected.layer_at_mut(&path) else { return false };
        old.visible = layer.visible;
        if let (Some(mask), Some(next)) = (&mut old.mask, &layer.mask)
            && mask.enabled != next.enabled
        {
            mask.enabled = next.enabled;
            // Toggling a Pattern Fill's mask reanchors the tiles without moving them.
            crate::pattern_cmds::keep_tiles_in_place(&mut expected, layer.id, crate::pattern_cmds::fill_anchor(before, layer.id));
        }
    }
    expected == *after
}

/// View commands remain available. Pixel/structural edits cannot invalidate the captured source.
pub(crate) fn refusal(s: &Session, id: &str, params: &Value, journal: bool) -> Option<&'static str> {
    if !locked(s) {
        return None;
    }
    // Video Frames to Layers opens a separate document (#26742). A worker commits by
    // document ID, but an interactive transform still needs its canvas to stay active.
    if id == "file.import.videoFramesToLayers" && s.active().is_some_and(|st| st.channel_transform.is_none()) {
        return None;
    }
    if (id == "layer.layerMask.enabled" || crate::edit_menu_cmds::layer_visibility_only(id, params)) && follows_visibility(s) {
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

/// The Smart Objects alias normally warps the object. An explicit mask still follows
/// the same linkage decision as Edit > Transform > Warp.
pub(crate) fn resolves_geometry(id: &str) -> bool {
    geometric(id) || id == "layer.smartObjects.warp"
}

/// Classify the operation a background job actually performs. The Smart Objects Warp alias
/// defaults to whole-object edits, but accepts explicit scalar targets through the same worker.
pub(crate) fn isolated_job(id: &str, p: &Value) -> bool {
    resolves_geometry(id)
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
            || (p.get("target").is_none_or(Value::is_null)
                && p.get("layer").is_none_or(Value::is_null)
                && p.get("layers").is_none_or(Value::is_null)
                && s.active().is_some_and(|st| st.channel_view.target == ChannelTarget::VectorMask)));
    if !vector {
        // For Smart Objects Warp, an omitted or null target always means the object,
        // whatever the Channels panel shows.
        let resolved = params_with_default(s, p, id == "layer.smartObjects.warp")?;
        // Presets need the original target for the history label before resolving the frame.
        return if matches!(id, "edit.transform" | "edit.transform.warp" | "layer.smartObjects.warp") { transform_target(s, resolved) } else { Ok(resolved) };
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

/// Resolve layer linkage before choosing the preview, frame or worker. A worker only has the
/// document, not the layer selection, so it must receive the same whole-layer decision.
pub fn transform_target(s: &Session, mut p: Value) -> Result<Value> {
    if p["target"] == "mask" {
        if p.get("layers").is_some_and(|v| !v.is_null()) {
            return Err(bad("a mask target cannot be combined with layers"));
        }
        let st = s.active().ok_or(EngineError::NoDocument)?;
        let named = crate::commands::explicit_layer(s, &p)?;
        if crate::transform_cmds::selection_lone_target(st, named, &p)?.is_none() {
            p["target"] = json!("pixels");
        }
    }
    Ok(p)
}

/// Resolve once, without selecting a channel (which would also change its eyes).
pub fn params(s: &Session, p: &Value) -> Result<Value> {
    params_with_default(s, p, false)
}

fn params_with_default(s: &Session, p: &Value, whole_object: bool) -> Result<Value> {
    let mut out = if p.is_null() { json!({}) } else { p.clone() };
    let map = out.as_object_mut().ok_or_else(|| bad("params must be an object"))?;
    if map.get("layer").is_some_and(Value::is_null) {
        map.remove("layer");
    }
    if let Some(layer) = crate::commands::explicit_layer(s, p)? {
        map.insert("layer".into(), json!(layer.0));
    }
    if map.get("target").is_some_and(Value::is_null) {
        map.remove("target");
    }
    if let Some(target) = map.get("target") {
        // A Smart Filter mask can be painted and filtered, but geometric edits move its
        // smart object. Preserve that command behaviour even when the target is explicit.
        if target == "filterMask" {
            map.insert("target".into(), json!("pixels"));
            return Ok(out);
        }
        if target.get("colors").is_some() || target.get("color").is_some() {
            let count = s.active().map_or(0, |st| crate::channel_cmds::color_count(&st.doc));
            let colors = crate::color_channels::explicit(p, count)?.ok_or_else(|| bad("invalid colour target"))?;
            map.insert("target".into(), canonical_target(colors));
            return Ok(out);
        }
        let valid = matches!(target.as_str(), Some("pixels" | "mask" | "quickMask"))
            || target.as_object().is_some_and(|o| o.len() == 1 && o.get("channel").is_some_and(|v| v.as_u64().and_then(|n| usize::try_from(n).ok()).is_some()));
        if !valid {
            return Err(bad("target must be pixels, mask, quickMask, {color:index} or {channel:index}"));
        }
        return Ok(out);
    }
    if whole_object || map.contains_key("layer") || map.get("layers").is_some_and(|v| !v.is_null()) {
        map.insert("target".into(), json!("pixels"));
        return Ok(out);
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let target = match st.channel_view.target {
        ChannelTarget::Color(_) if crate::mask_view_cmds::current(st).is_some_and(|v| !v.filter) => json!("mask"),
        ChannelTarget::Color(_) if crate::mask_view_cmds::current(st).is_some_and(|v| v.filter) => json!("pixels"),
        ChannelTarget::Color(_) => canonical_target(crate::color_channels::selected(s).ok_or_else(|| bad("no colour channel selected"))?),
        ChannelTarget::Alpha(i) if !st.channel_view.all_inks => json!({"channel": i}),
        ChannelTarget::LayerMask => json!("mask"),
        ChannelTarget::Composite if st.channel_view.quick_mask_targeted(&st.doc) => json!("quickMask"),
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

pub(crate) fn canonical_target(colors: crate::color_channels::ColorChannels) -> Value {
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
    // A wrapped Move reads the entire native plane, including sparse samples
    // outside the canvas. Check the same extent as extraction before lifting.
    let native = native_area(doc, layer)?;
    let bytes = tiled_pixels(native).and_then(|n| n.checked_mul(fmt.sample.bytes() as u64)).and_then(|n| n.checked_mul(colors.len() as u64));
    if bytes.is_none_or(|n| n > 512 * 1024 * 1024) {
        return Err(bad("channel transform sources exceed the 512 MiB working buffer limit"));
    }
    let bytes = bytes.ok_or_else(|| bad("channel transform source size overflow"))?;
    validate_area(native)?;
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
    /// Value left by a cut. With a selection this can differ from the stored
    /// value outside the layer, which must survive between disjoint patches.
    pub cut_fill: f32,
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
pub(crate) fn planes_with_interrupt(
    doc: &Document,
    layer: Option<LayerId>,
    p: &Value,
    background: [f32; 4],
    ctl: &photocraft_raster::Interrupt,
) -> Result<Option<Vec<Plane>>> {
    planes_in(doc, layer, p, background, None, ctl)
}

/// A translated selection only needs the original and destination samples.
/// Transforms that can sample the entire source leave the region unrestricted.
fn planes_in(
    doc: &Document,
    layer: Option<LayerId>,
    p: &Value,
    background: [f32; 4],
    region: Option<Rect>,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Option<Vec<Plane>>> {
    if let Some(colors) = crate::color_channels::explicit(p, crate::channel_cmds::color_count(doc))? {
        source_budget(doc, layer, colors)?;
        let mut out = Vec::new();
        for k in colors.indices() {
            let mut target = p.clone();
            target["target"] = json!({"color": k});
            let source = plane_with_interrupt(doc, layer, &target, background, region, ctl)?.ok_or_else(|| bad("missing transform channel"))?;
            out.push(source);
        }
        Ok(Some(out))
    } else {
        Ok(plane_with_interrupt(doc, layer, p, background, None, ctl)?.map(|source| vec![source]))
    }
}

pub mod channel_move;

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
    Ok(plane_with_interrupt(doc, layer, p, background, None, &photocraft_raster::Interrupt::NONE)?.map(|source| source.surface))
}

fn plane_with_interrupt(
    doc: &Document,
    layer: Option<LayerId>,
    p: &Value,
    background: [f32; 4],
    region: Option<Rect>,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Option<Plane>> {
    if ctl.cancelled() {
        return Err(EngineError::Cancelled);
    }
    let Some(k) = color_index(p)? else {
        return Ok(crate::transform_cmds::lone_target(doc, layer, p)?.map(|surface| Plane {
            params: p.clone(),
            surface: surface.clone(),
            area: None,
            cut_fill: surface.default_pixel().first().copied().unwrap_or(0.0),
        }));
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
    let scalar = PixelFormat::new(ColorMode::Grayscale, fmt.sample, false);
    let mut out = Surface::with_default(scalar, &[fill]);
    let cut_fill = out.default_pixel().first().copied().unwrap_or(fill);
    if doc.selection.is_some() {
        let outside = source.default_pixel().get(k).copied().ok_or_else(|| bad("missing colour sample"))?;
        out = Surface::with_default(scalar, &[outside]);
    }
    let native = native_area(doc, layer)?;
    validate_area(native)?;
    let area = region.map_or(native, |r| native.intersect(&r));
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
    Ok(Some(Plane { params: p.clone(), surface: out, area: Some(area), cut_fill }))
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
        // The pixel box uses the stored selection extent, including off-canvas marks.
        // Raster layers budget the lift in split_area. Bound the preview frame too,
        // without applying the scalar resampling limit to ordinary layer pixels.
        let area = if p["target"] == "pixels" { selection.content_bounds() } else { selection_bounds(selection, doc.bounds()) };
        if p["target"] == "pixels" && layer.and_then(|id| doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Raster(_))) {
            validate_frame_storage(area)?;
        } else {
            validate_area(area)?;
        }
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
    validate_frame_storage(r)
}

fn validate_frame_storage(r: Rect) -> Result<()> {
    if tiled_pixels(r).is_none_or(|n| n > 128 * 1024 * 1024) {
        return Err(bad("transform working area needs too much memory; use a smaller frame or selection"));
    }
    Ok(())
}

pub(crate) fn selection_bounds(selection: &Surface, canvas: Rect) -> Rect {
    if has_implicit_coverage(selection) { canvas } else { selection.content_bounds() }
}

pub(crate) fn has_implicit_coverage(selection: &Surface) -> bool {
    selection.default_pixel().first().is_some_and(|v| *v != 0.0)
}

/// Give implicit coverage a finite domain before lifting selected samples or moving the outline.
/// A zero-default selection already has finite coverage, including any off-canvas samples.
pub(crate) fn finite_selection(selection: &Surface, canvas: Rect, ctl: &Interrupt) -> Result<Surface> {
    if !has_implicit_coverage(selection) {
        return Ok(selection.clone());
    }
    validate_area(canvas)?;
    let mut bounded = Surface::new(selection.format());
    for coord in canvas.tiles() {
        if ctl.cancelled() {
            return Err(EngineError::Cancelled);
        }
        let r = coord.rect().intersect(&canvas);
        let bytes = selection.try_to_interleaved(r)?;
        bounded.try_tile_mut(coord)?;
        bounded.write_interleaved(r, &bytes);
    }
    Ok(bounded)
}

pub fn bounds(doc: &Document, layer: Option<LayerId>, plane: &Surface, p: &Value) -> Result<Rect> {
    Ok(if is_color(p) {
        let area = native_area(doc, layer)?;
        doc.selection.as_ref().map_or(area, |s| selection_bounds(s, doc.bounds()).intersect(&area))
    } else if let Some(selection) = &doc.selection {
        // Default-valued selected mask/channel samples move too, so the frame must contain them.
        selection_bounds(selection, doc.bounds())
    } else {
        crate::transform_cmds::target_bounds(doc, plane)
    })
}

/// A component edit would change only the displayed variation, unlike a
/// whole-layer transform that maps all variations together (#28187).
fn colour_edit_refusal(doc: &Document, id: LayerId) -> Option<&'static str> {
    doc.layer(id)?.generative.as_ref().map(|_| crate::generative_cmds::PAINT_REFUSAL)
}

/// Check geometric/pixel locks without interpreting a Background's structural lock as a user lock.
pub fn check_locks(doc: &Document, layer: Option<LayerId>, p: &Value) -> Result<()> {
    if !is_color(p) && !crate::commands::is_mask_target(p) {
        return Ok(());
    }
    let id = layer.ok_or_else(|| bad("no active layer"))?;
    // An unlinked mask ignores position locks, but paint_surface still
    // enforces Lock All (including group locks) when writing its samples.
    let mut copy = doc.clone();
    crate::extra_cmds::background_to_layer(&mut copy, id);
    let locks = copy.effective_locks(id);
    let color = is_color(p);
    let linked_mask = doc.layer(id).and_then(|layer| layer.mask.as_ref()).is_some_and(|mask| mask.linked);
    if locks.all || (locks.position && (color || linked_mask)) || (color && locks.pixels) {
        return Err(bad("the target layer is locked"));
    }
    if color && let Some(reason) = colour_edit_refusal(doc, id) {
        return Err(EngineError::Other(reason.into()));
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
