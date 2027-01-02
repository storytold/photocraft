//! GPU-accelerated stationary mask preview for Free Transform (#36025).
//!
//! When a layer with no layer styles and no backdrop blend mode is transformed inside one or more
//! masked groups (#27058) or with an unlinked mask (#4560), its moving pixels and the stationary
//! document-space masks can be combined directly on the GPU:
//! - The moving layer's texture is uploaded once per mip level (and display key).
//! - The product of all stationary masks (unlinked layer masks + enclosing group masks) is
//!   rasterized once per document revision into an `R8Unorm` texture.
//! - Each drag frame updates only a small uniform buffer and draws 2 triangles — zero CPU
//!   resampling, zero per-frame mask sampling, and zero per-frame texture uploads.
//!
//! When wgpu is unavailable or the device is unhealthy, callers fall back seamlessly to the CPU
//! `StyledPreview` path (`LayerStyleSource`).

use std::sync::{Arc, Weak};

use craft::behavior::geometry::Homography;
use craft::behavior::kurbo::Point;
use craft::imaging::ui::transform_preview::{PreviewDisplay, PreviewMap, PreviewTextures};
use craft::ui::canvas::canvas_space;
use craft::ui::runtime::env::Env;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor};
use eframe::wgpu;
use egui::ColorImage;
use photocraft_doc::LayerId;
use photocraft_geom::Rect;

use crate::PhotocraftApp;
use crate::transform_fx::{LayerStyleSource, PlacedMask};

/// Number of `f32` values in the uniform buffer (11 × `vec4<f32>` = 176 bytes).
const UNIFORM_FLOATS: usize = 44;
const UNIFORM_SIZE: u64 = (UNIFORM_FLOATS * size_of::<f32>()) as u64;
/// Cap on the stationary mask texture's longer side (4096 × 4096 R8Unorm = 16 MiB).
const MAX_MASK_SIDE: u32 = 4096;
/// Coarse alignment step (in mask texels) for viewport-clipped large-canvas masks so small pans
/// stay within the cached texture without re-rasterizing or re-uploading.
const MASK_TILE_TEXELS: u32 = 256;

const MASKED_QUAD_WGSL: &str = r#"
struct Uniforms {
    c0_c1: vec4<f32>,       // p0.xy, p1.xy (logical screen pts)
    c2_c3: vec4<f32>,       // p2.xy, p3.xy (logical screen pts)
    doc_rect: vec4<f32>,    // draw_x0, draw_y0, draw_x1, draw_y1
    screen_info: vec4<f32>, // screen_w_px, screen_h_px, ppp, out_linear
    h0: vec4<f32>,          // m0, m1, m2, side
    h1: vec4<f32>,          // m3, m4, m5, opacity
    h2: vec4<f32>,          // m6, m7, m8, nearest
    tex_info: vec4<f32>,    // tex_w, tex_h, tw, th
    mask_info: vec4<f32>,   // mask_x0, mask_y0, mask_extent_w, mask_extent_h
    canvas_info: vec4<f32>, // canvas_w, canvas_h, mask_linear, has_columns
    col_info: vec4<f32>,    // col_left, col_right, 0.0, 0.0
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var layer_tex: texture_2d<f32>;
@group(0) @binding(2) var mask_tex: texture_2d<f32>;
@group(0) @binding(3) var linear_samp: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) doc_pos: vec2<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3(2.4));
    return select(hi, lo, c <= vec3(0.04045));
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> VOut {
    var pt: vec2<f32>;
    var dp: vec2<f32>;
    // Two triangles: (0, 1, 2) and (0, 2, 3) for TL, TR, BR, BL.
    if (vi == 0u || vi == 3u) {
        pt = u.c0_c1.xy;
        dp = u.doc_rect.xy;
    } else if (vi == 1u) {
        pt = u.c0_c1.zw;
        dp = vec2(u.doc_rect.z, u.doc_rect.y);
    } else if (vi == 2u || vi == 4u) {
        pt = u.c2_c3.xy;
        dp = u.doc_rect.zw;
    } else {
        pt = u.c2_c3.zw;
        dp = vec2(u.doc_rect.x, u.doc_rect.w);
    }
    let px = pt * u.screen_info.z;
    let ndc = vec2(px.x / u.screen_info.x * 2.0 - 1.0, 1.0 - px.y / u.screen_info.y * 2.0);
    var out: VOut;
    out.pos = vec4(ndc, 0.0, 1.0);
    out.doc_pos = dp;
    return out;
}

@fragment
fn fs_main(v: VOut) -> @location(0) vec4<f32> {
    let p = v.doc_pos;
    if (p.x < 0.0 || p.y < 0.0 || p.x >= u.canvas_info.x || p.y >= u.canvas_info.y) {
        discard;
    }
    if (u.canvas_info.w > 0.5 && (p.x < u.col_info.x || p.x > u.col_info.y)) {
        discard;
    }
    let lx = p.x - u.doc_rect.x;
    let ly = p.y - u.doc_rect.y;
    let w = u.h2.x * lx + u.h2.y * ly + u.h2.z;
    if (w * u.h0.w <= 1e-12) {
        discard;
    }
    let su = (u.h0.x * lx + u.h0.y * ly + u.h0.z) / w;
    let sv = (u.h1.x * lx + u.h1.y * ly + u.h1.z) / w;
    let tw = u.tex_info.z;
    let th = u.tex_info.w;
    let tx = su * tw;
    let ty = sv * th;
    var col: vec4<f32>;
    if (u.h2.w > 0.5) {
        if (tx < 0.0 || ty < 0.0 || tx >= tw || ty >= th) {
            discard;
        }
        let dims = vec2<i32>(textureDimensions(layer_tex, 0));
        let q = clamp(vec2<i32>(floor(vec2(tx, ty))), vec2(0), dims - vec2(1));
        col = textureLoad(layer_tex, q, 0);
    } else {
        let cover = clamp(min(tx + 0.5, tw - tx + 0.5), 0.0, 1.0) * clamp(min(ty + 0.5, th - ty + 0.5), 0.0, 1.0);
        if (cover <= 0.0) {
            discard;
        }
        let lo = vec2(min(0.5, tw * 0.5), min(0.5, th * 0.5));
        let hi = vec2(max(tw - 0.5, lo.x), max(th - 0.5, lo.y));
        let sample_uv = clamp(vec2(tx, ty), lo, hi) / u.tex_info.xy;
        col = textureSampleLevel(layer_tex, linear_samp, sample_uv, 0.0) * cover;
    }
    let mask_uv = (p - u.mask_info.xy) / u.mask_info.zw;
    var m: f32;
    if (u.canvas_info.z > 0.5) {
        m = textureSampleLevel(mask_tex, linear_samp, mask_uv, 0.0).r;
    } else {
        let mdims = vec2<i32>(textureDimensions(mask_tex, 0));
        let mq = clamp(vec2<i32>(floor(mask_uv * vec2<f32>(mdims))), vec2(0), mdims - vec2(1));
        m = textureLoad(mask_tex, mq, 0).r;
    }
    let out_col = col * (u.h1.w * m);
    if (out_col.a <= 0.0) {
        discard;
    }
    var rgb = out_col.rgb;
    if (u.screen_info.w > 0.5) {
        // Match egui-wgpu's fs_main_linear_framebuffer: convert the premultiplied gamma RGB directly.
        rgb = srgb_to_linear(clamp(rgb, vec3(0.0), vec3(1.0)));
    }
    return vec4(rgb, out_col.a);
}
"#;

#[derive(Clone)]
struct LayerKey {
    session: u64,
    level: u32,
    display_key: u64,
    image: Weak<ColorImage>,
}

impl LayerKey {
    fn matches(&self, session: u64, level: u32, display_key: u64, image: &Arc<ColorImage>) -> bool {
        self.session == session && self.level == level && self.display_key == display_key && self.image.upgrade().is_some_and(|prev| Arc::ptr_eq(&prev, image))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MaskDocKey {
    session: u64,
    doc_revision: u64,
    layer: LayerId,
    part: bool,
    canvas: Rect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MaskKey {
    doc: MaskDocKey,
    area: Rect,
    k: u32,
}

impl MaskKey {
    fn covers(&self, doc: MaskDocKey, required: Rect, k: u32) -> bool {
        self.doc == doc && self.k == k && rect_contains(self.area, required)
    }
}

fn rect_contains(outer: Rect, inner: Rect) -> bool {
    outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && outer.x1 >= inner.x1 && outer.y1 >= inner.y1
}

struct CachedLayer {
    key: LayerKey,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
}

struct CachedMask {
    key: MaskKey,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: [u32; 2],
    k: u32,
}

/// GPU pipeline and cached textures for the stationary-mask Free Transform preview.
pub(crate) struct GpuMaskResources {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    linear_sampler: wgpu::Sampler,
    uniform_buf: wgpu::Buffer,
    out_linear: bool,
    health: photocraft_gpu::DeviceHealth,
    layer: Option<CachedLayer>,
    mask: Option<CachedMask>,
    prepared_masks: Option<(MaskDocKey, Arc<Vec<PlacedMask>>)>,
    bind_group: Option<wgpu::BindGroup>,
    #[cfg(test)]
    layer_uploads: u64,
    #[cfg(test)]
    mask_uploads: u64,
    #[cfg(test)]
    draws: u64,
}

impl GpuMaskResources {
    fn new(device: &wgpu::Device, target: wgpu::TextureFormat, health: photocraft_gpu::DeviceHealth) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pc_transform_masked_quad"),
            source: wgpu::ShaderSource::Wgsl(MASKED_QUAD_WGSL.into()),
        });
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                multisampled: false,
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("pc_transform_masked_quad"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(UNIFORM_SIZE),
                    },
                    count: None,
                },
                tex_entry(1),
                tex_entry(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pc_transform_masked_quad"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        // Premultiplied "over", matching `gpu_canvas` and egui's alpha rule.
        let blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::OneMinusDstAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("pc_transform_masked_quad"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState { count: 1, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState { format: target, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("pc_transform_masked_linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pc_transform_masked_uniform"),
            size: UNIFORM_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            bgl,
            linear_sampler,
            uniform_buf,
            out_linear: target.is_srgb(),
            health,
            layer: None,
            mask: None,
            prepared_masks: None,
            bind_group: None,
            #[cfg(test)]
            layer_uploads: 0,
            #[cfg(test)]
            mask_uploads: 0,
            #[cfg(test)]
            draws: 0,
        }
    }

    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        let (Some(layer), Some(mask)) = (&self.layer, &self.mask) else {
            self.bind_group = None;
            return;
        };
        self.bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pc_transform_masked_quad"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniform_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&layer.view) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&mask.view) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
            ],
        }));
    }

    fn has_cached(&self) -> bool {
        self.layer.is_some() || self.mask.is_some() || self.prepared_masks.is_some() || self.bind_group.is_some()
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> (u64, u64, u64) {
        (self.layer_uploads, self.mask_uploads, self.draws)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        !self.has_cached()
    }

    #[cfg(test)]
    pub(crate) fn is_ready(&self) -> bool {
        self.health.is_ok() && self.bind_group.is_some()
    }
}

/// Removes any cached `GpuMaskResources` from `rs` so a GPU canvas rebuild (`set_wgpu`) never
/// leaves a stale `DeviceHealth` or device resources behind.
pub(crate) fn reset(rs: &eframe::egui_wgpu::RenderState) {
    if rs.renderer.read().callback_resources.get::<GpuMaskResources>().is_some() {
        rs.renderer.write().callback_resources.remove::<GpuMaskResources>();
    }
}

/// Drops the cached moving-layer and stationary-mask GPU textures when Free Transform ends,
/// cancels, or switches documents so VRAM is not retained after the session closes.
pub(super) fn clear(app: &PhotocraftApp) {
    let Some(rs) = app.gpu_render_state.as_ref() else { return };
    let needs_clear = rs.renderer.read().callback_resources.get::<GpuMaskResources>().is_some_and(GpuMaskResources::has_cached);
    if !needs_clear {
        return;
    }
    let mut renderer = rs.renderer.write();
    if let Some(res) = renderer.callback_resources.get_mut::<GpuMaskResources>() {
        res.layer = None;
        res.mask = None;
        res.prepared_masks = None;
        res.bind_group = None;
    }
}

struct PendingLayer {
    key: LayerKey,
    rgba: Vec<u8>,
    size: [u32; 2],
}

struct PendingMask {
    key: MaskKey,
    r8: Vec<u8>,
    size: [u32; 2],
    k: u32,
}

struct MaskedQuadCallback {
    uniforms: [f32; UNIFORM_FLOATS],
    pending_layer: Option<PendingLayer>,
    pending_mask: Option<PendingMask>,
}

fn f32_bytes(data: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(std::mem::size_of_val(data));
    for &v in data {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

impl CallbackTrait for MaskedQuadCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<GpuMaskResources>() else { return Vec::new() };
        if !res.health.is_ok() {
            return Vec::new();
        }
        let health = res.health.clone();
        let mut need_bg = res.bind_group.is_none();
        if let Some(layer) = &self.pending_layer {
            let [w, h] = layer.size;
            let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
            let uploaded = health.guard(Some(device), || {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("pc_transform_layer"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    &layer.rgba,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                    extent,
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                CachedLayer { key: layer.key.clone(), _texture: texture, view }
            });
            if let Some(cached) = uploaded {
                res.layer = Some(cached);
                #[cfg(test)]
                {
                    res.layer_uploads += 1;
                }
                need_bg = true;
            }
        }
        if let Some(mask) = &self.pending_mask {
            let [w, h] = mask.size;
            let extent = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
            let uploaded = health.guard(Some(device), || {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("pc_transform_mask"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                    &mask.r8,
                    wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w), rows_per_image: Some(h) },
                    extent,
                );
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                CachedMask { key: mask.key, _texture: texture, view, size: mask.size, k: mask.k }
            });
            if let Some(cached) = uploaded {
                res.mask = Some(cached);
                #[cfg(test)]
                {
                    res.mask_uploads += 1;
                }
                need_bg = true;
            }
        }
        if need_bg {
            res.rebuild_bind_group(device);
        }
        let mut data = self.uniforms;
        data[12] = screen.size_in_pixels[0].max(1) as f32;
        data[13] = screen.size_in_pixels[1].max(1) as f32;
        data[14] = screen.pixels_per_point;
        data[15] = if res.out_linear { 1.0 } else { 0.0 };
        if let Some(mask) = &res.mask {
            data[32] = mask.key.area.x0 as f32;
            data[33] = mask.key.area.y0 as f32;
            data[34] = (mask.size[0].saturating_mul(mask.k)).max(1) as f32;
            data[35] = (mask.size[1].saturating_mul(mask.k)).max(1) as f32;
            data[38] = if mask.k > 1 { 1.0 } else { 0.0 };
        }
        let _ = health.guard(Some(device), || queue.write_buffer(&res.uniform_buf, 0, &f32_bytes(&data)));
        Vec::new()
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        let Some(res) = resources.get::<GpuMaskResources>() else { return };
        if !res.health.is_ok() {
            return;
        }
        let Some(bg) = &res.bind_group else { return };
        let [sw, sh] = info.screen_size_px;
        let clip = info.clip_rect_in_pixels();
        let sx = clip.left_px.clamp(0, sw as i32) as u32;
        let sy = clip.top_px.clamp(0, sh as i32) as u32;
        let cw = (clip.width_px.max(0) as u32).min(sw.saturating_sub(sx));
        let ch = (clip.height_px.max(0) as u32).min(sh.saturating_sub(sy));
        if cw == 0 || ch == 0 {
            return;
        }
        pass.set_viewport(0.0, 0.0, sw as f32, sh as f32, 0.0, 1.0);
        pass.set_scissor_rect(sx, sy, cw, ch);
        pass.set_pipeline(&res.pipeline);
        pass.set_bind_group(0, bg, &[]);
        pass.draw(0..6, 0..1);
    }
}

/// Result of sizing the stationary mask cache for the current viewport and zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaskPlan {
    /// Canvas is completely outside the viewport; nothing to draw.
    Offscreen,
    /// Rasterize `area` (padded/tile-aligned) at integer reduction `k >= 1` (`k == 1` preserves
    /// every document pixel), or reuse an existing cached mask at the same `k` that already
    /// covers `required`.
    Cache { required: Rect, area: Rect, k: u32 },
    /// Even viewport-clipped, `k > 1` would drop detail visible at the current zoom; fall back to CPU.
    FallbackCpu,
}

fn align_down(v: i32, base: i32, step: i32) -> i32 {
    base.saturating_add(v.saturating_sub(base).div_euclid(step).saturating_mul(step))
}

fn align_up(v: i32, base: i32, step: i32) -> i32 {
    let d = v.saturating_sub(base);
    base.saturating_add(d.saturating_add(step - 1).div_euclid(step).saturating_mul(step))
}

/// Expands a viewport-clipped mask axis `[lo, hi]` onto a coarse `MASK_TILE_TEXELS * k` grid
/// (with headroom when the budget `max_mask * k` permits) so small pans reuse the cached mask
/// without ever increasing `k`.
fn expand_axis(lo: i32, hi: i32, min: i32, max: i32, k: u32, max_mask: u32) -> (i32, i32) {
    let cap = max_mask.saturating_mul(k);
    let step = MASK_TILE_TEXELS.saturating_mul(k);
    let Ok(step_i) = i32::try_from(step) else {
        return (lo, hi);
    };
    if step_i <= 1 {
        return (lo, hi);
    }
    let half = step_i / 2;
    for margin in [half, 0] {
        let slo = align_down(lo.saturating_sub(margin), min, step_i).clamp(min, max);
        let shi = align_up(hi.saturating_add(margin), min, step_i).clamp(min, max);
        if shi >= slo && u32::try_from(shi.saturating_sub(slo)).is_ok_and(|w| w <= cap) {
            return (slo, shi);
        }
    }
    (lo, hi)
}

fn plan_mask_cache(canvas: Rect, view_rect: egui::Rect, zoom: f32, max_mask: u32, to_doc: impl Fn(egui::Pos2) -> Point) -> MaskPlan {
    if !(zoom.is_finite() && zoom > 0.0) {
        return MaskPlan::FallbackCpu;
    }
    let max_mask = max_mask.max(1);
    if canvas.width() <= max_mask && canvas.height() <= max_mask {
        return MaskPlan::Cache { required: canvas, area: canvas, k: 1 };
    }
    let corners = [view_rect.left_top(), view_rect.right_top(), view_rect.right_bottom(), view_rect.left_bottom()];
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    let mut all_finite = true;
    for c in corners {
        let p = to_doc(c);
        if !(p.x.is_finite() && p.y.is_finite()) {
            all_finite = false;
            break;
        }
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    let visible = if !all_finite {
        canvas
    } else {
        let x0 = ((min_x.floor() - 2.0).max(f64::from(canvas.x0)) as i32).clamp(canvas.x0, canvas.x1);
        let y0 = ((min_y.floor() - 2.0).max(f64::from(canvas.y0)) as i32).clamp(canvas.y0, canvas.y1);
        let x1 = ((max_x.ceil() + 2.0).min(f64::from(canvas.x1)) as i32).clamp(canvas.x0, canvas.x1);
        let y1 = ((max_y.ceil() + 2.0).min(f64::from(canvas.y1)) as i32).clamp(canvas.y0, canvas.y1);
        let visible = Rect::new(x0, y0, x1, y1);
        if visible.is_empty() {
            return MaskPlan::Offscreen;
        }
        visible
    };
    let mut k = visible.width().max(visible.height()).div_ceil(max_mask).max(1);
    let mut required = visible;
    if k > 1 {
        // Keep reduced-mask origins on a fixed document-space grid for `k` so panning by a single
        // document pixel cannot shift the sampling phase of `rasterize_combined`, and extend upper
        // bounds outward to complete `k × k` blocks with a `k`-pixel linear-filtering margin.
        let base_area = visible;
        loop {
            let ki = i32::try_from(k).unwrap_or(i32::MAX);
            let ax0 = align_down(base_area.x0.saturating_sub(ki), canvas.x0, ki).clamp(canvas.x0, canvas.x1);
            let ay0 = align_down(base_area.y0.saturating_sub(ki), canvas.y0, ki).clamp(canvas.y0, canvas.y1);
            let ax1 = align_up(base_area.x1.saturating_add(ki), canvas.x0, ki).clamp(canvas.x0, canvas.x1);
            let ay1 = align_up(base_area.y1.saturating_add(ki), canvas.y0, ki).clamp(canvas.y0, canvas.y1);
            let aligned = Rect::new(ax0, ay0, ax1, ay1);
            let new_k = aligned.width().max(aligned.height()).div_ceil(max_mask).max(1);
            if new_k <= k {
                required = aligned;
                break;
            }
            k = new_k;
        }
    }
    if k > 1 && zoom * (k as f32) > 1.0 {
        return MaskPlan::FallbackCpu;
    }
    let (ex0, ex1) = expand_axis(required.x0, required.x1, canvas.x0, canvas.x1, k, max_mask);
    let (ey0, ey1) = expand_axis(required.y0, required.y1, canvas.y0, canvas.y1, k, max_mask);
    let area = Rect::new(ex0, ey0, ex1, ey1);
    MaskPlan::Cache { required, area, k }
}

/// Attempts to build a GPU-accelerated masked-quad paint callback for a mask-only Free Transform
/// preview (no layer styles, no backdrop blend, no clipping group). Returns `None` when wgpu is
/// unavailable or the preview requires full CPU compositing.
pub(super) fn try_show(
    app: &PhotocraftApp,
    ui: &egui::Ui,
    rect: egui::Rect,
    map: &PreviewMap<'_>,
    display: Option<&PreviewDisplay>,
    layer_source: &LayerStyleSource<'_>,
) -> Option<egui::Shape> {
    if !layer_source.is_mask_only() {
        return None;
    }
    let (t, pv) = (app.ui.transform.as_ref()?, app.transform_preview.as_ref()?);
    let textures = &pv.textures;
    let PreviewMap::Quad(quad) = *map else { return None };
    let rs = app.gpu_render_state.as_ref().filter(|_| app.gpu.is_some())?;
    let health = app.window_device.as_ref().map(|(_, h)| h.clone())?;
    if !health.is_ok() {
        return None;
    }
    let space = canvas_space(&Env::of(ui).view())?;
    let canvas = layer_source.doc_bounds();
    if canvas.is_empty() {
        return None;
    }
    let to_unit = Homography::unit_to_quad(quad)?.inverse()?;
    let inside = Point::new(quad.iter().map(|p| p.x / 4.0).sum(), quad.iter().map(|p| p.y / 4.0).sum());
    let [orig_m0, orig_m1, orig_m2] = to_unit.row(0);
    let [orig_m3, orig_m4, orig_m5] = to_unit.row(1);
    let [orig_m6, orig_m7, orig_m8] = to_unit.row(2);
    let side = (orig_m6 * inside.x + orig_m7 * inside.y + orig_m8).signum();
    if !side.is_finite() || side == 0.0 {
        return None;
    }

    // Determine document draw rectangle: quad AABB (inflated by 2 px) intersected with canvas when
    // all four corners lie in front of the horizon, otherwise the full canvas.
    let all_front = quad.iter().all(|p| p.x.is_finite() && p.y.is_finite() && (orig_m6 * p.x + orig_m7 * p.y + orig_m8) * side > 1e-9);
    let (draw_x0, draw_y0, draw_x1, draw_y1) = if all_front {
        let (min_x, min_y, max_x, max_y) =
            quad.iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)));
        let x0 = (min_x.floor() - 2.0).max(f64::from(canvas.x0));
        let y0 = (min_y.floor() - 2.0).max(f64::from(canvas.y0));
        let x1 = (max_x.ceil() + 2.0).min(f64::from(canvas.x1));
        let y1 = (max_y.ceil() + 2.0).min(f64::from(canvas.y1));
        if x1 <= x0 || y1 <= y0 {
            return Some(egui::Shape::Noop);
        }
        (x0, y0, x1, y1)
    } else {
        (f64::from(canvas.x0), f64::from(canvas.y0), f64::from(canvas.x1), f64::from(canvas.y1))
    };

    // Shift `to_unit` to local coordinates relative to `(draw_x0, draw_y0)` and normalize for f32 precision.
    let shifted = [
        orig_m0,
        orig_m1,
        orig_m0 * draw_x0 + orig_m1 * draw_y0 + orig_m2,
        orig_m3,
        orig_m4,
        orig_m3 * draw_x0 + orig_m4 * draw_y0 + orig_m5,
        orig_m6,
        orig_m7,
        orig_m6 * draw_x0 + orig_m7 * draw_y0 + orig_m8,
    ];
    let norm = shifted.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
    if !(norm.is_finite() && norm > 0.0) {
        return None;
    }
    let m: [f32; 9] = shifted.map(|v| (v / norm) as f32);

    let zoom = space.view.zoom as f32 * space.pixels_per_point;
    let source_scale = map.source_scale(textures.size());
    let nearest_opt = super::draw::preview_nearest(app, t);
    let choice = PreviewTextures::choose(zoom, source_scale, nearest_opt);
    let (image, uv) = textures.level_image(choice.level)?;
    let [iw, ih] = image.size;
    let max_dim = rs.device.limits().max_texture_dimension_2d as usize;
    if iw == 0 || ih == 0 || iw > max_dim || ih > max_dim {
        return None;
    }

    let max_mask = (max_dim as u32).clamp(1, MAX_MASK_SIDE);
    let (mask_required, mask_area, mask_k) = match plan_mask_cache(canvas, rect, zoom, max_mask, |c| space.view.to_doc(c)) {
        MaskPlan::Offscreen => return Some(egui::Shape::Noop),
        MaskPlan::Cache { required, area, k } => (required, area, k),
        MaskPlan::FallbackCpu => return None,
    };

    let display_key = display.map_or(0, |d| d.key);
    let doc_key =
        MaskDocKey { session: pv.session, doc_revision: layer_source.doc_revision(), layer: layer_source.layer_id(), part: layer_source.is_part(), canvas };
    let mask_key = MaskKey { doc: doc_key, area: mask_area, k: mask_k };

    // Lazily create (or rebuild after a fault/canvas rebuild) GpuMaskResources and check whether
    // cached textures match.
    let (need_layer, need_mask, cached_mask_info, cached_prepared) = {
        let mut renderer = rs.renderer.write();
        if renderer.callback_resources.get::<GpuMaskResources>().is_none_or(|r| !r.health.is_ok()) {
            let res = health.guard(Some(&rs.device), || GpuMaskResources::new(&rs.device, rs.target_format, health.clone()))?;
            renderer.callback_resources.insert(res);
        }
        let res = renderer.callback_resources.get_mut::<GpuMaskResources>()?;
        let layer_ok = res.layer.as_ref().is_some_and(|l| l.key.matches(pv.session, choice.level, display_key, &image));
        let mask_ok = res.mask.as_ref().is_some_and(|m| m.key.covers(doc_key, mask_required, mask_k));
        let prepared = (!mask_ok).then(|| res.prepared_masks.as_ref().filter(|(k, _)| *k == doc_key).map(|(_, m)| Arc::clone(m))).flatten();
        #[cfg(test)]
        {
            res.draws += 1;
        }
        (!layer_ok, !mask_ok, res.mask.as_ref().map(|m| (m.key.area, m.size, m.k)), prepared)
    };

    let pending_layer = if need_layer {
        let converted = display.map(|d| (d.convert)(&image));
        let src = converted.as_ref().unwrap_or(&image);
        let mut rgba = Vec::with_capacity(iw * ih * 4);
        for p in &src.pixels {
            rgba.extend_from_slice(&p.to_array());
        }
        Some(PendingLayer {
            key: LayerKey { session: pv.session, level: choice.level, display_key, image: Arc::downgrade(&image) },
            rgba,
            size: [iw as u32, ih as u32],
        })
    } else {
        None
    };

    let pending_mask = if need_mask {
        let masks = match cached_prepared {
            Some(masks) => masks,
            None => {
                let masks = Arc::new(layer_source.stationary_masks());
                let mut renderer = rs.renderer.write();
                if let Some(res) = renderer.callback_resources.get_mut::<GpuMaskResources>() {
                    res.prepared_masks = Some((doc_key, Arc::clone(&masks)));
                }
                masks
            }
        };
        let (r8, size) = PlacedMask::rasterize_combined(&masks, mask_area, mask_k);
        Some(PendingMask { key: mask_key, r8, size, k: mask_k })
    } else {
        None
    };

    let (effective_area, mask_size, mask_k) = match (&pending_mask, cached_mask_info) {
        (Some(pm), _) => (pm.key.area, pm.size, pm.k),
        (None, Some(info)) => info,
        (None, None) => return None,
    };

    let p0 = space.view.to_screen(Point::new(draw_x0, draw_y0));
    let p1 = space.view.to_screen(Point::new(draw_x1, draw_y0));
    let p2 = space.view.to_screen(Point::new(draw_x1, draw_y1));
    let p3 = space.view.to_screen(Point::new(draw_x0, draw_y1));
    let (has_cols, col_left, col_right) = match layer_source.columns() {
        Some((l, r)) => (1.0f32, l as f32, r as f32),
        None => (0.0f32, 0.0f32, 0.0f32),
    };

    let uniforms: [f32; UNIFORM_FLOATS] = [
        p0.x,
        p0.y,
        p1.x,
        p1.y,
        p2.x,
        p2.y,
        p3.x,
        p3.y,
        draw_x0 as f32,
        draw_y0 as f32,
        draw_x1 as f32,
        draw_y1 as f32,
        1.0,
        1.0,
        1.0,
        0.0, // screen_info filled in prepare()
        m[0],
        m[1],
        m[2],
        side as f32,
        m[3],
        m[4],
        m[5],
        layer_source.layer_opacity(),
        m[6],
        m[7],
        m[8],
        if choice.nearest { 1.0 } else { 0.0 },
        iw as f32,
        ih as f32,
        uv[0] * iw as f32,
        uv[1] * ih as f32,
        effective_area.x0 as f32,
        effective_area.y0 as f32,
        (mask_size[0].saturating_mul(mask_k)).max(1) as f32,
        (mask_size[1].saturating_mul(mask_k)).max(1) as f32,
        canvas.width() as f32,
        canvas.height() as f32,
        if mask_k > 1 { 1.0 } else { 0.0 },
        has_cols,
        col_left,
        col_right,
        0.0,
        0.0,
    ];

    Some(egui::Shape::Callback(egui_wgpu::Callback::new_paint_callback(rect, MaskedQuadCallback { uniforms, pending_layer, pending_mask })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_doc_key(canvas: Rect) -> MaskDocKey {
        MaskDocKey { session: 1, doc_revision: 1, layer: LayerId(1), part: false, canvas }
    }

    #[test]
    fn large_canvas_zoomed_in_clips_mask_to_viewport_at_full_resolution() {
        let canvas = Rect::new(0, 0, 8192, 200);
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1100.0, 200.0));
        // 100% zoom around origin: visible document width is 1102 px <= 4096, so k must be 1
        // and the padded area snaps outward to a 256 px tile grid with pan headroom.
        let plan = plan_mask_cache(canvas, view, 1.0, MAX_MASK_SIDE, |c| Point::new(f64::from(c.x), f64::from(c.y)));
        assert_eq!(plan, MaskPlan::Cache { required: Rect::new(0, 0, 1102, 200), area: Rect::new(0, 0, 1280, 200), k: 1 });
    }

    #[test]
    fn large_canvas_falls_back_to_cpu_when_reduction_drops_visible_detail() {
        let canvas = Rect::new(0, 0, 8192, 200);
        // 5000-px-wide viewport at 100% zoom exceeds MAX_MASK_SIDE=4096 -> k=2, zoom*k=2.0 > 1.0.
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(5000.0, 200.0));
        let plan = plan_mask_cache(canvas, view, 1.0, MAX_MASK_SIDE, |c| Point::new(f64::from(c.x), f64::from(c.y)));
        assert_eq!(plan, MaskPlan::FallbackCpu);
    }

    #[test]
    fn large_canvas_zoomed_out_uses_reduced_mask_when_finer_than_screen() {
        let canvas = Rect::new(0, 0, 8192, 8192);
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(2048.0, 2048.0));
        // 25% zoom: each screen pixel spans 4 doc pixels, while k=2 spans 2 doc pixels (zoom*k = 0.5 <= 1.0).
        let plan = plan_mask_cache(canvas, view, 0.25, MAX_MASK_SIDE, |c| Point::new(f64::from(c.x) * 4.0, f64::from(c.y) * 4.0));
        assert_eq!(plan, MaskPlan::Cache { required: canvas, area: canvas, k: 2 });
    }

    #[test]
    fn reduced_mask_origin_stays_on_fixed_document_grid_while_panning() {
        let canvas = Rect::new(0, 0, 16384, 200);
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1250.0, 50.0));
        // 25% zoom: 1250 screen px = 5000 doc px -> k = 2. Panning by 1 doc px keeps x0 aligned to 2
        // and reuses the same tile-padded area.
        let p0 = plan_mask_cache(canvas, view, 0.25, MAX_MASK_SIDE, |c| Point::new(100.0 + f64::from(c.x) * 4.0, f64::from(c.y) * 4.0));
        let p1 = plan_mask_cache(canvas, view, 0.25, MAX_MASK_SIDE, |c| Point::new(101.0 + f64::from(c.x) * 4.0, f64::from(c.y) * 4.0));
        assert_eq!(p0, MaskPlan::Cache { required: Rect::new(96, 0, 5104, 200), area: Rect::new(0, 0, 5632, 200), k: 2 });
        assert_eq!(p1, MaskPlan::Cache { required: Rect::new(96, 0, 5106, 200), area: Rect::new(0, 0, 5632, 200), k: 2 });
    }

    #[test]
    fn reduced_mask_alignment_terminates_at_boundary_without_oscillating() {
        let canvas = Rect::new(0, 0, 16384, 200);
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(2047.0, 50.0));
        let plan = plan_mask_cache(canvas, view, 0.25, MAX_MASK_SIDE, |c| Point::new(101.0 + f64::from(c.x) * 4.0, f64::from(c.y) * 4.0));
        match plan {
            MaskPlan::Cache { required, area, k } => {
                assert!(rect_contains(area, required));
                assert!(area.width().div_ceil(k) <= MAX_MASK_SIDE);
                assert!(area.height().div_ceil(k) <= MAX_MASK_SIDE);
                assert_eq!((area.x0 - canvas.x0) % (k as i32), 0);
            }
            other => panic!("expected bounded reduced cache, got {other:?}"),
        }
    }

    #[test]
    fn reduced_mask_preserves_complete_blocks_at_clipped_edges() {
        let canvas = Rect::new(0, 0, 32768, 200);
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(3750.0, 25.0));
        let plan = plan_mask_cache(canvas, view, 0.125, MAX_MASK_SIDE, |c| Point::new(98.0 + f64::from(c.x) * 8.0, f64::from(c.y) * 8.0));
        assert_eq!(plan, MaskPlan::Cache { required: Rect::new(88, 0, 30112, 200), area: Rect::new(0, 0, 32768, 200), k: 8 });
    }

    #[test]
    fn large_canvas_panning_at_full_resolution_reuses_cached_mask_across_steps() {
        let canvas = Rect::new(0, 0, 8192, 8192);
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1100.0, 760.0));
        let doc = dummy_doc_key(canvas);
        let plan_at = |ox: f64, oy: f64| match plan_mask_cache(canvas, view, 1.0, MAX_MASK_SIDE, |c| Point::new(ox + f64::from(c.x), oy + f64::from(c.y))) {
            MaskPlan::Cache { required, area, k } => (required, area, k),
            other => panic!("expected Cache plan, got {other:?}"),
        };

        let (_, initial_area, k) = plan_at(512.0, 512.0);
        assert_eq!(k, 1);
        let cached = MaskKey { doc, area: initial_area, k };

        // Panning by 1 px, 10 px, or 100 px in either direction must stay inside the cached mask.
        for (ox, oy) in [(513.0, 512.0), (511.0, 512.0), (522.0, 520.0), (420.0, 420.0), (610.0, 610.0)] {
            let (required, _, k_step) = plan_at(ox, oy);
            assert!(cached.covers(doc, required, k_step), "pan to ({ox}, {oy}) should reuse cached area {:?} for required {:?}", cached.area, required,);
        }

        // Panning far outside the padded area misses and plans a new padded cache window.
        let (far_req, far_area, far_k) = plan_at(1500.0, 512.0);
        assert!(!cached.covers(doc, far_req, far_k));
        assert!(rect_contains(far_area, far_req));
        assert_eq!(far_k, 1);
    }

    #[test]
    fn large_canvas_tile_padding_never_bumps_k_near_max_mask() {
        let canvas = Rect::new(0, 0, 8192, 200);
        // 4050 px visible (+ 4 px margin = 4054 px) is just under MAX_MASK_SIDE = 4096.
        // Tile padding must stay within 4096 so k stays 1 instead of falling back to CPU.
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(4050.0, 200.0));
        let plan = plan_mask_cache(canvas, view, 1.0, MAX_MASK_SIDE, |c| Point::new(50.0 + f64::from(c.x), f64::from(c.y)));
        match plan {
            MaskPlan::Cache { required, area, k } => {
                assert_eq!(k, 1);
                assert!(rect_contains(area, required));
                assert!(area.width() <= MAX_MASK_SIDE);
                assert!(area.height() <= MAX_MASK_SIDE);
            }
            other => panic!("expected k=1 cache near max_mask, got {other:?}"),
        }
    }

    #[test]
    fn reduced_cached_mask_is_not_reused_when_zoomed_in_to_full_resolution() {
        let canvas = Rect::new(0, 0, 8192, 8192);
        let doc = dummy_doc_key(canvas);
        let cached = MaskKey { doc, area: canvas, k: 2 };
        assert!(!cached.covers(doc, Rect::new(0, 0, 1000, 1000), 1));
    }
}
