//! Layer › Rasterize › Layer Style (#2245): bake a layer's effects into its pixels.
//!
//! The layer is rendered alone by the compositor (the same path as the canvas) in Normal mode (in
//! Dissolve for a Dissolve layer), so its effects, opacity, fill opacity, masks and the This Layer
//! ranges of Blend If end up in the pixels. What is left is a plain Normal layer at 100 %
//! (#30587): the blend mode, knockout, excluded channels and the Underlying Layer ranges need the
//! layers beneath and are dropped, so an outside stroke on a Multiply layer keeps its colour.
//! Dissolve is baked as its dither. Blend If and excluded channels are dropped only in the modes
//! that apply them (RGB, Grayscale, Duotone); in other modes they never reached the pixels and
//! stay on the layer. For a Normal layer without knockout, excluded channels or Underlying Layer
//! ranges, whose effects blend Normal, the document looks the same before and after. An
//! effect in another mode (a Multiply shadow, a Screen glow) is evaluated against the
//! transparent backdrop of the isolated layer, so it can look different afterwards; no single
//! layer of pixels can blend one part Multiply and another Screen.

use photocraft_color::BlendMode;
use photocraft_doc::{BlendRange, Knockout, Layer, LayerContent, LayerId};
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const ID: &str = "layer.rasterize.layerStyle";

/// Whether Rasterize › Layer Style applies to `l`: visible effects on a layer whose content can
/// become pixels (not a group or an adjustment layer).
pub fn can_bake(l: &Layer) -> bool {
    photocraft_compose::effects::has_effects(l) && !matches!(l.content, LayerContent::Group(_) | LayerContent::Adjustment(_))
}

/// Some selected layer (or the active one) has effects to bake.
fn enabled(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let ids = d.selected_layers().iter().copied().chain(d.active_layer);
    if ids.filter_map(|id| d.doc.layer(id)).any(can_bake) { Ok(()) } else { Err("no selected layer has layer effects to rasterize".into()) }
}

/// The area rendered while baking `l`, with room for its effects.
fn render_area(doc: &photocraft_doc::Document, l: &Layer) -> photocraft_geom::Rect {
    photocraft_compose::layer_bounds(l, doc.bounds()).inflate(photocraft_compose::effects::margin(l).max(0))
}

/// Refuse an area the compositor cannot render: past its pixel cap the render returns an empty
/// buffer, which used to reach the region length assert (#25695). Up to the cap it returns a full
/// buffer, so every size the compositor still renders keeps baking. On 32-bit targets, where a
/// buffer past `isize::MAX` bytes cannot be allocated, each of the two buffers the bake holds (the
/// render at 16 bytes a pixel and the converted data at 4 bytes a channel) must also fit one
/// allocation (the allocator is asked for each separately, as a trial reservation cannot exceed
/// `isize::MAX` bytes), and both together must fit what is left of the module's linear memory.
fn check_render_area(area: photocraft_geom::Rect, fmt: photocraft_color::PixelFormat) -> Result<()> {
    const PURPOSE: &str = "Rasterize Layer Style";
    if area.is_empty() {
        return Ok(());
    }
    let channel_bytes = 4 * fmt.channels() as u64;
    let bytes = 16 + channel_bytes;
    crate::allocation::check_dense_within(area, bytes, photocraft_compose::MAX_RENDER_PIXELS * bytes, PURPOSE)?;
    if cfg!(target_pointer_width = "32") {
        crate::allocation::check_dense_within(area, 16.max(channel_bytes), isize::MAX as u64, PURPOSE)?;
        let px = u64::from(area.width()) * u64::from(area.height());
        let (render, data) = (16 * px, channel_bytes * px);
        // One trial reservation each, as the two buffers are allocated one after the other; one
        // trial for their sum would fail past `isize::MAX` bytes whatever memory is free.
        photocraft_engine_core::memory_gate::ensure("rasterize the layer style", render)?;
        photocraft_engine_core::memory_gate::ensure("rasterize the layer style", data)?;
        // Both are live at once: they must fit the linear memory left (a reading, not a reservation).
        let both = render + data;
        if photocraft_raster::headroom::below(both + photocraft_raster::headroom::RESERVE) {
            return Err(crate::allocation::error(PURPOSE, &format!("about {} MB for the render and the converted pixels", both.div_ceil(1 << 20))));
        }
    }
    Ok(())
}

const PURPOSE: &str = "Rasterize Layer Style";
const BAKE_BAND_PIXELS: u64 = photocraft_compose::BAND_PIXELS;
/// Hard per-band pixel cap, enforced by [`check_bake_plan`] (not by the plan itself). The plan
/// targets [`BAKE_BAND_PIXELS`] pixels per band, but rounding the row count up to whole render
/// tiles can overshoot that target without bound for very wide areas (a 1,000,000-wide area
/// plans one 256-row band of 256M px), so the cap is what actually bounds a band's buffers.
const BAKE_BAND_CAP_PIXELS: u64 = 2 * BAKE_BAND_PIXELS;

/// The horizontal bands a bake of `area` renders in: whole render-tile rows, each planned
/// against [`BAKE_BAND_PIXELS`] pixels as a target. The plan alone does not bound a band: a
/// very wide area can plan a band past [`BAKE_BAND_CAP_PIXELS`], and [`check_bake_plan`]
/// refuses such a plan before any band renders. A logical plan only: building it allocates no
/// pixel buffer, so the large sizes are checked without a full-size render.
fn bake_plan(area: photocraft_geom::Rect) -> Vec<photocraft_geom::Rect> {
    if area.is_empty() {
        return Vec::new();
    }
    let rows = photocraft_compose::band_rows_for(area.width(), (BAKE_BAND_PIXELS / u64::from(area.width().max(1))).max(1) as i32);
    let mut bands = Vec::new();
    let mut y = area.y0;
    while y < area.y1 {
        let y1 = y.saturating_add(rows).min(area.y1);
        bands.push(photocraft_geom::Rect::new(area.x0, y, area.x1, y1));
        y = y1;
    }
    bands
}

/// Refuse a bake whose dense buffers or output tiles cannot be bounded. Unlike
/// [`check_render_area`], this bounds one band at a time (at most [`BAKE_BAND_CAP_PIXELS`]
/// pixels per band) and the output surface's tiles, so an area past the compositor's
/// single-render cap still bakes when its bands and tiles fit.
fn check_bake_plan(area: photocraft_geom::Rect, fmt: photocraft_color::PixelFormat) -> Result<()> {
    if area.is_empty() {
        return Ok(());
    }
    crate::allocation::check_layer_tiles(area, &fmt, PURPOSE)?;
    let channel_bytes = 4 * fmt.channels() as u64;
    let bytes = 16 + channel_bytes;
    for band in bake_plan(area) {
        crate::allocation::check_dense_within(band, bytes, BAKE_BAND_CAP_PIXELS * bytes, PURPOSE)?;
        if cfg!(target_pointer_width = "32") {
            crate::allocation::check_dense_within(band, 16.max(channel_bytes), isize::MAX as u64, PURPOSE)?;
            let px = u64::from(band.width()) * u64::from(band.height());
            let (render, data) = (16 * px, channel_bytes * px);
            // One trial reservation each, as the two buffers are allocated one after the other; one
            // trial for their sum would fail past `isize::MAX` bytes whatever memory is free.
            photocraft_engine_core::memory_gate::ensure("rasterize the layer style", render)?;
            photocraft_engine_core::memory_gate::ensure("rasterize the layer style", data)?;
            // Both are live at once: they must fit the linear memory left (a reading, not a reservation).
            let both = render + data;
            if photocraft_raster::headroom::below(both + photocraft_raster::headroom::RESERVE) {
                return Err(crate::allocation::error(PURPOSE, &format!("about {} MB for the render and the converted pixels", both.div_ceil(1 << 20))));
            }
        }
    }
    Ok(())
}

/// The layer rendered alone for the bake: visible, Normal (except Dissolve), and with the
/// backdrop-dependent settings dropped.
fn alone_layer(l: &Layer) -> Layer {
    let mut alone = l.clone();
    alone.visible = true;
    if alone.blend != BlendMode::Dissolve {
        alone.blend = BlendMode::Normal;
    }
    alone.clipped = false;
    alone.advanced.knockout = Knockout::None;
    for [_, underlying] in &mut alone.blend_if.ranges {
        *underlying = BlendRange::FULL;
    }
    alone.excluded_channels = 0;
    alone
}

/// Render `alone` alone over `area` into a sparse surface, one band at a time. The stack is
/// restored before any error returns, and the caller only installs the surface after this
/// succeeds, so a refused band leaves the document as it was. `band_rows` is the compositor's
/// band height (a whole number of render-tile rows); `render_bands` cuts spatial margins at
/// `area`, not at each band, so seams do not appear.
fn bake_surface(doc: &mut photocraft_doc::Document, area: photocraft_geom::Rect, alone: Layer, fmt: photocraft_color::PixelFormat, band_rows: i32) -> Result<Surface> {
    let mut px = Surface::new(fmt);
    if area.is_empty() {
        return Ok(px);
    }
    let stack = std::mem::replace(&mut doc.layers, vec![alone].into());
    let space = photocraft_compose::cmyk_space(doc);
    let n = fmt.channels();
    let result = photocraft_compose::try_render_bands(doc, area, band_rows, |band| -> std::result::Result<(), EngineError> {
        if band.rect.is_empty() {
            return Ok(());
        }
        let mut data = photocraft_raster::scratch::try_take(band.px.len() * n, 0.0f32)
            .ok_or_else(|| crate::allocation::error(PURPOSE, "allocating a band's converted pixels"))?;
        photocraft_color::convert::with_cmyk_space(space.as_ref(), || {
            for (p, out) in band.px.iter().zip(data.chunks_exact_mut(n)) {
                from_rgba_into(&fmt, *p, out);
            }
        });
        let written = px.try_write_region(band.rect, &data);
        photocraft_raster::scratch::give(data);
        written.map_err(|e| crate::allocation::error(PURPOSE, &format!("writing a band: {e:?}")))
    });
    doc.layers = stack;
    match result {
        Ok(()) => {
            px.prune();
            Ok(px)
        }
        Err(photocraft_compose::RenderBandsError::Allocation(e)) => Err(crate::allocation::error(PURPOSE, &format!("rendering a band: {e:?}"))),
        Err(photocraft_compose::RenderBandsError::Sink(e)) => Err(e),
    }
}

/// Bake one layer (type, shape, fill and Smart Object content is rasterized first, in the same
/// history step). Returns false when the layer has nothing to bake.
fn bake_one(s: &mut Session, id: LayerId, key: &str) -> Result<bool> {
    let (pre_area, pre_bake_area, fmt, unlock) = {
        let d = s.active().ok_or(EngineError::NoDocument)?;
        let Some(l) = d.doc.layer(id).filter(|l| can_bake(l)) else { return Ok(false) };
        // Check the source before rasterization replaces the type layer. A locked group
        // and a partial lock keep their existing behavior (#30589).
        let unlock = l.locks.all
            && matches!(l.content, LayerContent::Text(_))
            && d.doc.layers.index().parent(id).is_none_or(|parent| !d.doc.effective_locks(parent).any());
        // Fill content is rendered over the whole canvas by the preliminary step; a smart object
        // without a cache falls back to the same render. A shape or type layer renders only its own
        // pixels, clipped to the canvas, and its area (path bounds included) is measured by the
        // bake below, after the pixels exist.
        let whole_canvas = match &l.content {
            LayerContent::Fill(_) => true,
            LayerContent::Smart(sm) => sm.cache.is_none(),
            _ => false,
        };
        let area = if whole_canvas { d.doc.bounds() } else { photocraft_geom::Rect::EMPTY };
        // A fill layer's bake also covers its effects; refusing that area here saves rendering and
        // converting the whole canvas first. The check after rasterization still covers every kind.
        let bake = if matches!(l.content, LayerContent::Fill(_)) { render_area(&d.doc, l) } else { photocraft_geom::Rect::EMPTY };
        (area, bake, d.doc.pixel_format(), unlock)
    };
    // Preliminary rasterization renders the canvas on its own, before the bake below.
    check_render_area(pre_area, fmt)?;
    check_render_area(pre_bake_area, fmt)?;
    if let Some(kind) = crate::extra_cmds::kind_of(s, id) {
        crate::extra_cmds::rasterize_one(s, id, Some(kind), key)?;
    }
    s.coalesce_request = Some(key.to_string());
    let r = s.edit("Rasterize Layer Style", |doc, _| {
        let l = doc.layer(id).cloned().ok_or(EngineError::NoLayer(id))?;
        if !matches!(l.content, LayerContent::Raster(_)) {
            return Err(EngineError::Other("the layer could not be rasterized".into()));
        }
        let fmt = doc.pixel_format();
        // Only some modes apply Blend If and excluded channels (the compositor leaves them out in
        // CMYK, Lab and Multichannel). Where they never reached the pixels, they stay on the layer.
        let blend_if_applied = photocraft_compose::blend_if_active(&l, doc.mode);
        let channels_applied = photocraft_compose::channel_weights(&l, doc.mode).is_some();
        // The pixels (also those past the canvas) and everything the effects reach from them.
        let area = render_area(doc, &l);
        check_bake_plan(area, fmt)?;
        let band_rows = bake_plan(area).first().map_or(0, |b| b.height() as i32);
        let alone = alone_layer(&l);
        let px = bake_surface(doc, area, alone, fmt, band_rows)?;
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        l.content = LayerContent::Raster(px);
        if unlock {
            l.locks = Default::default();
        }
        l.fill_cache = None;
        // All of these are in the pixels now, or gone with the backdrop they needed.
        l.blend = BlendMode::Normal;
        l.opacity = 1.0;
        l.fill_opacity = 1.0;
        if blend_if_applied {
            l.blend_if = Default::default();
        }
        if channels_applied {
            l.excluded_channels = 0;
        }
        l.advanced.knockout = Knockout::None;
        l.mask = None;
        l.vector_mask = None;
        l.effects.items.clear();
        l.effects.psd_raw = None;
        l.effects.reference = None;
        l.effects.enabled = true;
        l.advanced.blend_interior = false;
        l.advanced.layer_mask_hides_effects = false;
        l.advanced.vector_mask_hides_effects = false;
        Ok(())
    });
    s.coalesce_request = None;
    r?;
    Ok(true)
}

/// `{"layer":id?}`: with a layer, just that one; otherwise every selected layer with effects, in
/// one history step.
fn rasterize_layer_style(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = crate::layer_multi_cmds::targets(s, p)?;
    bake_layers(s, ids, bake_one)
}

/// Bake `ids` with `bake` as one history step; a layer that fails takes back the ones baked before
/// it (#4974).
fn bake_layers(s: &mut Session, ids: Vec<LayerId>, bake: impl Fn(&mut Session, LayerId, &str) -> Result<bool>) -> Result<Value> {
    let many = ids.len() > 1;
    let nothing = || EngineError::Other(if many { "none of the selected layers has layer effects" } else { "the layer has no layer effects" }.into());
    // Refused before a step starts: a failed `compound` still moves the revision, and a command
    // that changes nothing must leave it alone.
    if !ids.iter().any(|&id| s.active().and_then(|d| d.doc.layer(id)).is_some_and(can_bake)) {
        return Err(nothing());
    }
    let key = crate::extra_cmds::step_key(s, "rasterizeLayerStyle");
    let (first, done) = crate::analysis_cmds::compound(s, "Rasterize Layer Style", |s| {
        let mut done = Vec::new();
        for id in ids {
            // Once a styled layer qualifies the selection, plain shapes also become
            // pixels (#30588). Leave hidden effects and other unstyled kinds alone.
            let plain_shape =
                many && s.active().and_then(|d| d.doc.layer(id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_)) && l.effects.items.is_empty());
            let converted = if plain_shape { crate::extra_cmds::rasterize_one(s, id, Some("shape"), &key)? } else { bake(s, id, &key)? };
            if converted {
                done.push(id.0);
            }
        }
        let Some(&first) = done.first() else { return Err(nothing()) };
        Ok((first, done))
    })?;
    let active = s.active().and_then(|d| d.active_layer).map(|id| id.0).filter(|id| done.contains(id));
    Ok(json!({"layer": active.unwrap_or(first), "layers": done}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: ID,
        label: "Layer Style",
        menu: &["Layer", "Rasterize"],
        shortcut: None,
        params: r##"{"layer":id?} (no layer: selected layers with effects and any plain shapes selected with them; bakes the effects, fill opacity and masks into the pixels)"##,
        enabled,
        run: rasterize_layer_style,
        journal: true,
    }]
}

#[cfg(test)]
mod tests;
