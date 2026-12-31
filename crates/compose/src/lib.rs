//! CPU reference compositor.
//!
//! Flattens a [`Document`] layer tree into straight-alpha RGBA (f32) for any rectangle. It encodes
//! Photoshop layer semantics in one place:
//! - blend modes, opacity × fill opacity, visibility
//! - layer masks with density
//! - clipping groups (clipped layers composite *atop* their base)
//! - pass-through vs isolated groups
//! - adjustment layers (applied to the composite below)
//! - filter layers (a filter applied to the composite below, see [`filter_layer`])
//! - fill layers, Dissolve
//!
//! This is the reference the GPU backend (milestone M5) must match within 1/255. Compositing
//! currently happens in display RGB. CMYK layers are read through the document's CMYK profile
//! (the built-in coated CMYK when untagged) and composited in sRGB; mode-native (CMYK/Lab)
//! compositing arrives with ICC in M8.
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod adjust;
pub mod advanced;
pub mod bounds;
pub mod cmyk;
pub mod effects;
pub mod fill_layout;
pub mod filter_layer;
pub mod filter_mask;
pub mod gradient_fill;
pub mod gray_bands;
pub mod lut_rows;
pub mod masks;
pub mod multichannel;
pub mod native;
pub mod native_lab;
mod par;
pub mod pattern;
#[cfg(test)]
mod pattern_rotation_origin_tests;
pub mod proxy;
pub mod psblend;
pub mod scripted_pattern;
pub mod shape_paint;
pub mod shape_split;
pub mod smart_mix;
mod uniform;
pub mod viewport;

use photocraft_color::blend::BlendMode;
use photocraft_doc::{Document, Fill, Layer, LayerContent, Pattern};
use photocraft_geom::Rect;
use photocraft_raster::{Rgba8Image, Surface};
use psblend as blend;

pub use advanced::advanced_active;
pub use filter_layer::has_filter_layers;

mod composite;
mod content;
mod ctx;
mod extents;
mod fx_cache;
mod prefix;
mod reduced;
mod render;

pub use composite::{adjustment_quantum, blend_if_active, clipped_group_passes_through, occludes_below, split_layer_fill, text_gamma};
#[cfg(test)]
use composite::{blend_into_fill, blend_into_g, branchless_floor, composite_layer_plain, composite_pixel_layer, pixel_surface, quantize};
use composite::{composite_stack_at, dissolve_noise};
use content::empty_in;
#[cfg(test)]
use content::render_content;
#[cfg(test)]
use content::render_fill;
pub use content::{
    RENDER_TILE, channel_weights, fill_frame, gradient_stroke_layout, layer_shape, pixel_mask_frame_shift, render_fill_content, render_fill_content_bands,
    render_fill_content_in, stroke_frame, surface_to_buffer, try_render_fill_content_over,
};
use ctx::{Ctx, prepare_effects};
#[cfg(test)]
use ctx::{PREPARE_DEPTH, effect_layers, prepare_tones};
use extents::mask_vals;
pub use extents::{
    Ancestors, Placement, adjustment_reach, bounded_fill_mask_area, change_bounds, change_bounds_in, composite_bounds, composite_bounds_uncropped,
    effect_outline, effect_source_bounds, effects_frame, effects_frames, effects_reach, gradient_overlay_box, gradient_overlay_frame_in, hard_shape_bounds,
    layer_bounds, layer_change_bounds, paint_bounds, relayout_damage, shape_bounds, shape_path_frame, shape_render_reach, shape_transform_frame, siblings_of,
    soft_shape_frame, transparent_outside,
};
#[cfg(test)]
use extents::{mask_k, shapeless_stroke_bounds, trim_to_painted};
pub use fx_cache::{
    DEFAULT_FX_CACHE_BUDGET, discard_unreadable_pixel_caches, effect_cache_budget, effect_cache_bytes, group_gradient_stroke_frame, purge_effect_cache,
    set_effect_cache_budget,
};
#[cfg(test)]
use fx_cache::{effect_maps, effect_region, fx_region_bytes};
pub use par::{multithreaded, set_multithreaded};
pub use prefix::{PREFIX_CACHE_BYTES, PrefixCache};
pub use reduced::{
    PROXY_THUMBNAIL_PIXELS, render_reduced, render_reduced_by, render_reduced_damage, render_reduced_rect, render_sampled_by, thumbnail, thumbnail_buffer,
    thumbnail_proxy, thumbnail_size,
};
#[cfg(test)]
use reduced::{ReducedStats, render_reduced_in_bands, render_reduced_with, render_sampled_with};
use render::in_blend_space;
#[cfg(test)]
use render::render_tiled_with;
pub(crate) use render::visible_layers;
pub use render::{
    BAND_PIXELS, MAX_RENDER_PIXELS, MAX_SPATIAL_MARGIN, RenderBandsError, RenderError, band_rows_for, cmyk_space, composite_to_surface,
    composite_to_surface_with_interrupt, flatten, flatten_to_surface, forget_haze, render, render_bands, render_bands_cached, render_cached, render_layer,
    render_layer_in, render_tiled, render_until, render_with_proxy_group_strokes, retain_haze, spatial_margin_in, spatial_reach_above, spatial_reach_in,
    try_render, try_render_bands,
};

/// Straight-alpha RGBA float buffer covering a rectangle.
///
/// The pixel storage comes from, and goes back to, the scratch pool.
#[derive(Debug, PartialEq)]
pub struct Buffer {
    pub rect: Rect,
    pub px: Vec<[f32; 4]>,
}

impl Clone for Buffer {
    fn clone(&self) -> Self {
        let mut px = photocraft_raster::scratch::take(self.px.len(), [0.0; 4]);
        px.copy_from_slice(&self.px);
        Self { rect: self.rect, px }
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        photocraft_raster::scratch::give(std::mem::take(&mut self.px));
    }
}

impl Buffer {
    pub fn transparent(rect: Rect) -> Self {
        Self::filled(rect, [0.0; 4])
    }
    pub fn filled(rect: Rect, c: [f32; 4]) -> Self {
        Self { rect, px: photocraft_raster::scratch::take(rect.width() as usize * rect.height() as usize, c) }
    }
    /// Fallibly allocate a transparent RGBA buffer, preserving `filled`'s scratch-pool slack.
    pub fn try_transparent(rect: Rect) -> Result<Self, photocraft_raster::AllocationError> {
        Self::try_filled(rect, [0.0; 4])
    }
    /// Fallibly allocate and fill an RGBA buffer.
    pub fn try_filled(rect: Rect, c: [f32; 4]) -> Result<Self, photocraft_raster::AllocationError> {
        let width = usize::try_from(rect.width()).map_err(|_| photocraft_raster::AllocationError::SizeOverflow)?;
        let height = usize::try_from(rect.height()).map_err(|_| photocraft_raster::AllocationError::SizeOverflow)?;
        let len = width.checked_mul(height).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let bytes = len.checked_mul(std::mem::size_of::<[f32; 4]>()).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let px = photocraft_raster::scratch::try_take(len, c).ok_or(photocraft_raster::AllocationError::NotEnoughMemory { bytes })?;
        Ok(Self { rect, px })
    }
    /// Fallibly clone the pixel storage while keeping the same rectangle.
    pub fn try_clone(&self) -> Result<Self, photocraft_raster::AllocationError> {
        let bytes = self.px.len().checked_mul(std::mem::size_of::<[f32; 4]>()).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let mut px = photocraft_raster::scratch::try_take(self.px.len(), [0.0; 4]).ok_or(photocraft_raster::AllocationError::NotEnoughMemory { bytes })?;
        px.copy_from_slice(&self.px);
        Ok(Self { rect: self.rect, px })
    }
    /// The pixels, taken out of the buffer (it can't be destructured: it returns them to the
    /// pool on drop).
    pub fn into_px(mut self) -> Vec<[f32; 4]> {
        std::mem::take(&mut self.px)
    }
    #[inline]
    pub fn get(&self, x: i32, y: i32) -> [f32; 4] {
        self.px[((y - self.rect.y0) as usize) * self.rect.width() as usize + (x - self.rect.x0) as usize]
    }
    pub fn to_rgba8(&self) -> Rgba8Image {
        let mut img = Rgba8Image::new(self.rect.width(), self.rect.height());
        let quantize = |out: &mut [[u8; 4]], src: &[[f32; 4]]| {
            for (o, p) in out.iter_mut().zip(src) {
                for (dst, v) in o.iter_mut().zip(p) {
                    *dst = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            }
        };
        let out = img.pixels.as_chunks_mut::<4>().0;
        // In parallel off wasm: a 24 MP composite took 120 ms on one core (the CPU canvas,
        // previews, thumbnails and 8-bit exports all come through here).
        const CHUNK: usize = 16 * 1024;
        par::for_each_chunk(out, CHUNK, |i, o| quantize(o, self.px.get(i * CHUNK..).unwrap_or_default()));
        img
    }
    /// Flatten over an opaque background colour.
    pub fn over_background(&self, bg: [f32; 3]) -> Buffer {
        let mut out = self.clone();
        for p in &mut out.px {
            let a = p[3];
            for i in 0..3 {
                p[i] = p[i] * a + bg[i] * (1.0 - a);
            }
            p[3] = 1.0;
        }
        out
    }
}

/// Selects infallible compatibility behavior or propagating buffer allocation errors in the
/// shared compositor core.
pub(crate) trait BufferAlloc {
    type Error: Send;
    /// A scoped source conversion renders in its destination mode, bypassing native fast paths.
    fn render_mode(&self) -> Option<photocraft_color::ColorMode> {
        None
    }
    /// Native CMYK/Lab → working Gray pattern projection for scoped brush capture (#21405).
    fn native_pattern_gray(&self) -> Option<pattern::NativePatternGray<'_>> {
        None
    }
    /// Override only source surface reads; intermediate compositor buffers retain their values.
    fn surface(&self, _surface: &Surface, _rect: Rect) -> Result<Option<Buffer>, Self::Error> {
        Ok(None)
    }
    /// A source conversion can ignore samples the layer's combined mask hides completely.
    /// Ordinary rendering keeps its existing source read and later mask application.
    fn surface_with_coverage(&self, surface: &Surface, rect: Rect, _coverage: Option<&[f32]>) -> Result<Option<Buffer>, Self::Error> {
        self.surface(surface, rect)
    }
    /// Source read used when building a layer's effect silhouette: pixels outside the active
    /// selection can still cast shadows, glows or strokes into the selection.
    fn surface_for_effect_shape(&self, surface: &Surface, rect: Rect, coverage: Option<&[f32]>) -> Result<Option<Buffer>, Self::Error> {
        self.surface_with_coverage(surface, rect, coverage)
    }
    /// Project fill metadata before validating its cached pixels, matching Mode conversion.
    fn fill(&self, _fill: &photocraft_doc::Fill) -> Option<photocraft_doc::Fill> {
        None
    }
    /// Borrow metadata prepared once for a particular layer, without cloning it per tile.
    fn gradient(&self, _layer: photocraft_doc::LayerId) -> Option<(&photocraft_doc::Fill, &gradient_fill::Ramp, bool)> {
        None
    }
    /// Borrow Mode-converted layer effects prepared once for a particular layer.
    fn effects(&self, _layer: photocraft_doc::LayerId) -> Option<&photocraft_doc::Effects> {
        None
    }
    /// Borrow Mode-converted stroked shape fill and stroke paint prepared once for a particular layer.
    fn shape(&self, _layer: photocraft_doc::LayerId) -> Option<(Option<&photocraft_doc::Fill>, Option<&photocraft_doc::vector::ShapeStroke>)> {
        None
    }
    /// Fill layers' pixels end at this rectangle (the canvas) instead of running on past it: the
    /// shape a group holding fill layers gives its effects (`extents::fill_layer_ends_at_canvas`).
    /// A fill with a valid cache keeps the pixels the cache gives it.
    fn fills_end_at(&self) -> Option<Rect> {
        None
    }
    /// Ask for `bytes` to build effect maps while `held` bytes of finished ones are kept. A
    /// render with a memory limit refuses here, before anything is allocated.
    fn reserve_effect_bytes(&self, _held: u64, _bytes: u64) -> Result<(), Self::Error> {
        Ok(())
    }
    /// Give back a reservation once its build is finished.
    fn release_effect_bytes(&self, _bytes: u64) {}
    /// Asked before each piece of a long pass that takes no buffers: a render that may be told to
    /// stop gives up here.
    fn check(&self) -> Result<(), Self::Error> {
        Ok(())
    }
    /// A filter layer's filter failed with `message`. Fallible allocators return `Err` so the
    /// render fails rather than returning unfiltered pixels; infallible ones return `Ok(())`.
    fn filter_failed(&self, _message: String) -> Result<(), Self::Error> {
        Ok(())
    }
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error>;
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error>;
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error>;
}

pub(crate) struct InfallibleBufferAlloc;
impl BufferAlloc for InfallibleBufferAlloc {
    type Error = std::convert::Infallible;
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
        Ok(Buffer::filled(rect, color))
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
        Ok(buffer.clone())
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        Ok(photocraft_raster::scratch::take(rect.width() as usize * rect.height() as usize, value))
    }
}

pub(crate) struct FallibleBufferAlloc;
impl BufferAlloc for FallibleBufferAlloc {
    type Error = photocraft_raster::AllocationError;
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
        Buffer::try_filled(rect, color)
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
        buffer.try_clone()
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        let width = usize::try_from(rect.width()).map_err(|_| photocraft_raster::AllocationError::SizeOverflow)?;
        let height = usize::try_from(rect.height()).map_err(|_| photocraft_raster::AllocationError::SizeOverflow)?;
        let len = width.checked_mul(height).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        let bytes = len.checked_mul(std::mem::size_of::<f32>()).ok_or(photocraft_raster::AllocationError::SizeOverflow)?;
        photocraft_raster::scratch::try_take(len, value).ok_or(photocraft_raster::AllocationError::NotEnoughMemory { bytes })
    }
}

#[cfg(test)]
mod prefix_tests;
#[cfg(test)]
mod soft_shape_tests;
#[cfg(test)]
mod stroke_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod adjust_vibrance_temperature_tint_tests;

#[cfg(test)]
mod adjust_vibrance_modern_tests;

#[cfg(test)]
mod advanced_tests;

#[cfg(test)]
mod exposure_dark_toe_tests;

#[cfg(test)]
mod color_lookup_layer_cmyk_lab_tests;

// About threads, which the web build does not have.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod multithreaded_pref_tests;
