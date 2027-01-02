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
//!
//! Effects hidden with the eye of the layer's Effects row are not drawn, so none of them is baked
//! (#30590): the content becomes pixels as Rasterize › Type, Shape, Fill Content or Smart Object
//! makes them, the effects go, and the layer keeps its blending and its masks.

use photocraft_color::BlendMode;
use photocraft_doc::{BlendRange, Effect, Knockout, Layer, LayerContent, LayerId};
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const ID: &str = "layer.rasterize.layerStyle";

/// Whether Rasterize › Layer Style applies to `l`: an effect that is switched on, on a layer whose
/// content can become pixels (not a group or an adjustment layer). The eye of the layer's Effects
/// row does not decide it (#30590): `bake_one` removes effects hidden with it without baking.
/// Effects that are each switched off are refused, as before (not measured).
pub fn can_bake(l: &Layer) -> bool {
    l.effects.items.iter().any(Effect::enabled) && !matches!(l.content, LayerContent::Group(_) | LayerContent::Adjustment(_))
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
        // Hidden effects are not baked (#30590), so they ask for no room.
        let baked_fill = l.effects.enabled && matches!(l.content, LayerContent::Fill(_));
        let bake = if baked_fill { render_area(&d.doc, l) } else { photocraft_geom::Rect::EMPTY };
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
        if !l.effects.enabled {
            // Hidden effects drew nothing, so nothing is baked (#30590): the layer keeps its pixels, its
            // blending and its masks, and only loses the effects.
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            if unlock {
                l.locks = Default::default();
            }
            l.effects.items.clear();
            l.effects.psd_raw = None;
            l.effects.reference = None;
            l.effects.enabled = true;
            // Preserved Photoshop style data would bring the effects back on export.
            l.psd_blocks.retain(|(key, _)| !matches!(key, b"lrFX" | b"lmfx"));
            return Ok(());
        }
        let fmt = doc.pixel_format();
        // Only some modes apply Blend If and excluded channels (the compositor leaves them out in
        // CMYK, Lab and Multichannel). Where they never reached the pixels, they stay on the layer.
        let blend_if_applied = photocraft_compose::blend_if_active(&l, doc.mode);
        let channels_applied = photocraft_compose::channel_weights(&l, doc.mode).is_some();
        // The pixels (also those past the canvas) and everything the effects reach from them.
        let area = render_area(doc, &l);
        check_render_area(area, fmt)?;
        let mut alone = l.clone();
        alone.visible = true;
        // Dissolve needs no backdrop: its dither goes into the pixels.
        if alone.blend != BlendMode::Dissolve {
            alone.blend = BlendMode::Normal;
        }
        alone.clipped = false;
        // These depend on the layers beneath.
        alone.advanced.knockout = Knockout::None;
        for [_, underlying] in &mut alone.blend_if.ranges {
            *underlying = BlendRange::FULL;
        }
        alone.excluded_channels = 0;
        let mut px = Surface::new(fmt);
        if !area.is_empty() {
            // Render the layer on its own with the document's settings (mode, depth, global
            // light, patterns), then put the real stack back.
            let stack = std::mem::replace(&mut doc.layers, vec![alone].into());
            let buf = photocraft_compose::render(doc, area);
            doc.layers = stack;
            if !buf.rect.is_empty() {
                let n = fmt.channels();
                let mut data = vec![0.0f32; buf.px.len() * n];
                // Separate CMYK through the document's profile, the one the render read it with.
                photocraft_color::convert::with_cmyk_space(photocraft_compose::cmyk_space(doc).as_ref(), || {
                    for (p, out) in buf.px.iter().zip(data.chunks_exact_mut(n)) {
                        from_rgba_into(&fmt, *p, out);
                    }
                });
                px.write_region(buf.rect, &data);
            }
        }
        px.prune();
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
            // pixels (#30588). Leave effects that are each switched off and other unstyled kinds alone.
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
        params: r##"{"layer":id?} (no layer: selected layers with effects and any plain shapes selected with them; bakes the effects, fill opacity and masks into the pixels; effects hidden with the eye of the Effects row are removed unbaked, and the layer keeps its blending and masks)"##,
        enabled,
        run: rasterize_layer_style,
        journal: true,
    }]
}

#[cfg(test)]
mod tests;
