//! Cached native RGB samples for channel previews. Only geometry/view uniforms change while
//! dragging. Unsupported stacks, monitor transforms and devices use the CPU preview oracle.

use std::sync::{Arc, OnceLock};

use eframe::{egui_wgpu::RenderState, wgpu};
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_engine::channel_cmds::ChannelView;

use super::channel_transform_preview::Geometry;

#[path = "channel_transform_gpu_validation.rs"]
mod validation;
use validation::{ErrorScopes, Validated, validated};
#[path = "channel_move_native.rs"]
mod native_move;

const OUTPUT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const FLOAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
const UNIFORM_BYTES: u64 = 160;

fn supports_channels(rs: &RenderState) -> bool {
    #[cfg(test)]
    if FORCE_UNSUPPORTED.with(std::cell::Cell::get) {
        return false;
    }
    rs.adapter.get_texture_format_features(FLOAT).allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
}

#[cfg(test)]
thread_local! {
    static FORCE_UNSUPPORTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FORCE_RESOURCE_ERROR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct UnsupportedChannelsGuard {
    previous: bool,
    // This guard must restore the flag on the thread that installed it.
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

#[cfg(test)]
pub(crate) fn force_unsupported_for_test() -> UnsupportedChannelsGuard {
    UnsupportedChannelsGuard { previous: FORCE_UNSUPPORTED.with(|flag| flag.replace(true)), _thread: std::marker::PhantomData }
}

#[cfg(test)]
impl Drop for UnsupportedChannelsGuard {
    fn drop(&mut self) {
        FORCE_UNSUPPORTED.with(|flag| flag.set(self.previous));
    }
}

struct Pipelines {
    inputs: wgpu::BindGroupLayout,
    moved: wgpu::BindGroupLayout,
    scalar: OnceLock<Validated<Option<Passes>>>,
    multiple: OnceLock<Validated<Option<Passes>>>,
    native_inputs: wgpu::BindGroupLayout,
    native_scalar: OnceLock<Validated<Option<wgpu::RenderPipeline>>>,
    native_multiple: OnceLock<Validated<Option<wgpu::RenderPipeline>>>,
}

struct Passes {
    affine: wgpu::RenderPipeline,
    warp: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
}

pub(crate) struct Preview {
    rs: RenderState,
    pipes: Arc<Validated<Pipelines>>,
    allocation: Arc<Validated<()>>,
    uniform: wgpu::Buffer,
    inputs: wgpu::BindGroup,
    moved: wgpu::BindGroup,
    moved_view: wgpu::TextureView,
    output_view: wgpu::TextureView,
    _output: wgpu::Texture,
    id: egui::TextureId,
    size: [u32; 2],
    opacity: f32,
    steps: f32,
    sample: SampleType,
    fill: [f32; 4],
    content: [photocraft_geom::Rect; 3],
    lifted: [photocraft_geom::Rect; 3],
    selection: Option<photocraft_geom::Rect>,
    selected: bool,
    last: Option<(Geometry, ChannelView, bool, bool, Option<photocraft_geom::Rect>)>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    native: Option<[u32; 3]>,
}

#[derive(Default)]
struct ResourceValidations(Vec<std::sync::Weak<Validated<()>>>);

fn resource_scope(device: &wgpu::Device) -> ErrorScopes {
    let scopes = ErrorScopes::new(device);
    #[cfg(test)]
    if FORCE_RESOURCE_ERROR.with(std::cell::Cell::get) {
        // Fail validation without allocating memory or putting a real device under pressure.
        let _ = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("channel preview allocation regression"),
            size: 16,
            usage: wgpu::BufferUsages::empty(),
            mapped_at_creation: false,
        });
    }
    scopes
}

/// Resource creation has the same deferred scopes as pipeline compilation. Keep
/// repainting while a retained capture settles, without retaining an abandoned capture's VRAM.
fn track_resources(rs: &RenderState, scopes: ErrorScopes) -> Arc<Validated<()>> {
    let validation = Arc::new(scopes.finish(()));
    let _ = validation.get();
    if validation.is_pending() {
        let mut renderer = rs.renderer.write();
        if renderer.callback_resources.get::<ResourceValidations>().is_none() {
            renderer.callback_resources.insert(ResourceValidations::default());
        }
        if let Some(checks) = renderer.callback_resources.get_mut::<ResourceValidations>() {
            checks.0.retain(|weak| weak.upgrade().is_some_and(|v| v.is_pending()));
            checks.0.push(Arc::downgrade(&validation));
        }
    }
    validation
}

fn upload_mesh(
    rs: &RenderState,
    vertices: &mut wgpu::Buffer,
    indices: &mut wgpu::Buffer,
    allocation: &mut Arc<Validated<()>>,
    mesh: (Vec<f32>, Vec<u32>),
) -> Option<u32> {
    let (points, triangles) = mesh;
    let vb = bytes(&points);
    let ib: Vec<u8> = triangles.iter().flat_map(|v| v.to_le_bytes()).collect();
    if vb.len() > 8 * 1024 * 1024 || ib.len() > 8 * 1024 * 1024 {
        return None;
    }
    if vb.len() as u64 > vertices.size() || ib.len() as u64 > indices.size() {
        let scopes = resource_scope(&rs.device);
        let grow = |buffer: &mut wgpu::Buffer, size: usize, usage| {
            if size as u64 > buffer.size() {
                *buffer = rs.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("channel warp geometry"),
                    size: (size as u64).next_power_of_two(),
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
        };
        grow(vertices, vb.len(), wgpu::BufferUsages::VERTEX);
        grow(indices, ib.len(), wgpu::BufferUsages::INDEX);
        *allocation = track_resources(rs, scopes);
        allocation.get()?;
    }
    rs.queue.write_buffer(vertices, 0, &vb);
    rs.queue.write_buffer(indices, 0, &ib);
    u32::try_from(triangles.len()).ok()
}

/// Deliberately narrow: no flattened RGB shortcut may change a mask, blending or ICC result.
fn source(doc: &Document, layer: Option<LayerId>) -> Option<(&Layer, bool)> {
    if doc.mode != ColorMode::Rgb {
        return None;
    }
    let mut visible = doc.layers.iter().filter(|l| l.visible);
    // Document layers are stored bottom to top. An opaque active layer at the top hides
    // lower layers and can be displayed by the same single-layer shader.
    let l = visible.next_back()?;
    let beneath = visible.next_back().is_some();
    (Some(l.id) == layer
        && doc.walk().iter().filter(|(_, _, other)| other.id == l.id).count() == 1
        && matches!(l.content, photocraft_doc::LayerContent::Raster(_))
        && l.surface().is_some_and(|s| s.format().mode == ColorMode::Rgb && s.format().sample == doc.depth)
        && l.blend == BlendMode::Normal
        && !l.clipped
        && l.mask.is_none()
        && l.vector_mask.is_none()
        && !photocraft_compose::effects::has_effects(l)
        && l.excluded_channels == 0
        && l.blend_if == Default::default()
        && l.advanced == Default::default()
        && l.video.is_none()
        && (0.0..=1.0).contains(&l.opacity)
        && (0.0..=1.0).contains(&l.fill_opacity)
        && (!beneath || (l.opacity == 1.0 && l.fill_opacity == 1.0 && l.surface().is_some_and(|s| doc.bounds().contains_rect(&s.content_bounds())))))
    .then_some((l, beneath))
}

impl Preview {
    /// A settled local failure releases this capture's VRAM; pending scopes keep it private.
    pub(crate) fn allocation_failed(&self) -> bool {
        self.allocation.get().is_none() && !self.allocation.is_pending()
    }

    pub(crate) fn new(gpu: &crate::gpu_canvas::GpuCanvas, doc: &Document, layer: Option<LayerId>, fill: [f32; 4]) -> Option<Self> {
        let generation = photocraft_raster::spill::read_error_generation();
        let captured = Self::capture(gpu, doc, layer, fill);
        photocraft_engine::channel_transform::check_capture(doc, generation).ok()?;
        captured
    }

    fn capture(gpu: &crate::gpu_canvas::GpuCanvas, doc: &Document, layer: Option<LayerId>, fill: [f32; 4]) -> Option<Self> {
        let (l, beneath) = source(doc, layer)?;
        let surf = l.surface()?;
        if !doc.bounds().contains_rect(&surf.content_bounds()) {
            // Off-canvas native samples require the CPU source; this upload is canvas-sized.
            return None;
        }
        let selection_bounds = doc.selection.as_ref().map(photocraft_raster::Surface::content_bounds);
        if doc.selection.as_ref().is_some_and(|s| s.default_pixel().first().copied().unwrap_or(0.0) != 0.0)
            || selection_bounds.is_some_and(|b| !doc.bounds().contains_rect(&b))
        {
            // The GPU upload expects finite, explicitly stored coverage inside the canvas.
            // Use the CPU preview for implicit coverage or selected samples beyond the upload.
            return None;
        }
        let size = [doc.size.width, doc.size.height];
        let rs = gpu.render_state();
        let limit = rs.device.limits().max_texture_dimension_2d;
        // Source, selection, moved component and display: checked before GPU/CPU allocations.
        let bytes = doc.size.area().checked_mul(40)?;
        if !gpu.health().is_ok()
            || size.contains(&0)
            || size.into_iter().any(|n| n > limit)
            || bytes > gpu.memory_budget().unwrap_or(256 * 1024 * 1024).min(512 * 1024 * 1024)
            || fill.iter().any(|v| !v.is_finite() || v.abs() > 65504.0)
            || !supports_channels(rs)
        {
            return None;
        }
        let pipes = {
            let mut renderer = rs.renderer.write();
            if let Some(p) = renderer.callback_resources.get::<Arc<Validated<Pipelines>>>() {
                p.clone()
            } else {
                let p = Arc::new(validated(&rs.device, || Pipelines::build(&rs.device)));
                renderer.callback_resources.insert(p.clone());
                p
            }
        };
        let layouts = pipes.get()?;
        let scopes = resource_scope(&rs.device);
        let texture = |label, format, usage| {
            rs.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let input_usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let rgb = texture("channel source", FLOAT, input_usage);
        let selection = texture("channel selection", wgpu::TextureFormat::R32Float, input_usage);
        let steps = match doc.depth {
            SampleType::U8 => 255.0,
            SampleType::U16 => 65535.0,
            SampleType::F32 => 0.0,
        };
        let fill = fill.map(|v| if steps > 0.0 { (v.clamp(0.0, 1.0) * steps + 0.5).floor() / steps } else { v });
        let mut content = [photocraft_geom::Rect::EMPTY; 3];
        let mut lifted = [photocraft_geom::Rect::EMPTY; 3];
        // Upload bounded bands at native precision, once. No RGBA8 conversion of HDR samples.
        for y in (0..size[1]).step_by(32) {
            let rows = (size[1] - y).min(32);
            let r = photocraft_geom::Rect::from_xywh(0, y as i32, size[0], rows);
            let native = surf.try_read_region(r).ok()?;
            let values = match &doc.selection {
                Some(s) => s.try_read_region(r).ok()?,
                None => vec![1.0; (size[0] as usize).checked_mul(rows as usize)?],
            };
            if values.len() != (size[0] as usize).checked_mul(rows as usize)? || values.iter().any(|v| !(0.0..=1.0).contains(v)) {
                return None;
            }
            let channels = surf.channels();
            let mut rgba = Vec::new();
            rgba.try_reserve_exact(native.len().checked_div(channels)?.checked_mul(4)?).ok()?;
            for (i, p) in native.chunks_exact(channels).enumerate() {
                let colors = p.get(..3)?;
                rgba.extend_from_slice(colors);
                let x = (i % size[0] as usize) as i32;
                let y = (i / size[0] as usize) as i32 + y as i32;
                let pixel = photocraft_geom::Rect::new(x, y, x + 1, y + 1);
                let weight = *values.get(i)?;
                let coverage = if steps > 0.0 { (weight * steps + 0.5).floor() / steps } else { weight };
                // Match the extracted scalar plane's encoded default, including F32 signed
                // zero. Cache its bounds during upload rather than scanning while dragging.
                for (c, value) in colors.iter().enumerate() {
                    if value.to_bits() != fill.get(c)?.to_bits() {
                        let bounds = content.get_mut(c)?;
                        *bounds = bounds.union(&pixel);
                    }
                    if selection_bounds.is_some_and(|b| b.contains(x, y)) && (value.to_bits() != 0 || coverage.to_bits() != 0) {
                        let bounds = lifted.get_mut(c)?;
                        *bounds = bounds.union(&pixel);
                    }
                }
                let alpha = p.get(3).copied().unwrap_or(1.0);
                // A fully opaque top raster hides every layer below it. That common unlocked-
                // image stack can use the same single-layer shader without compositing a base.
                if !(0.0..=1.0).contains(&alpha) || (beneath && alpha != 1.0) {
                    return None;
                }
                rgba.push(alpha);
            }
            if rgba.iter().any(|v| !v.is_finite() || v.abs() > 65504.0) {
                return None;
            }
            write_band(rs, &rgb, size[0], y, rows, 4, &rgba);
            write_band(rs, &selection, size[0], y, rows, 1, &values);
        }
        let render_usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT;
        let moved = texture("transformed channel", FLOAT, render_usage);
        let output = texture("channel display", OUTPUT, render_usage | wgpu::TextureUsages::COPY_SRC);
        let moved_view = moved.create_view(&Default::default());
        let output_view = output.create_view(&Default::default());
        let uniform = rs.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("channel transform parameters"),
            size: UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let inputs = rs.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("channel transform source"),
            layout: &layouts.inputs,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&rgb.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&selection.create_view(&Default::default())) },
            ],
        });
        let moved = rs.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("channel transform result"),
            layout: &layouts.moved,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&moved_view) }],
        });
        let id = rs.renderer.write().register_native_texture(&rs.device, &output_view, wgpu::FilterMode::Linear);
        let buffer = |label, usage| {
            rs.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let vertices = buffer("channel warp vertices", wgpu::BufferUsages::VERTEX);
        let indices = buffer("channel warp triangles", wgpu::BufferUsages::INDEX);
        let allocation = track_resources(rs, scopes);
        Some(Self {
            rs: rs.clone(),
            pipes,
            allocation,
            uniform,
            inputs,
            moved,
            moved_view,
            output_view,
            _output: output,
            id,
            size,
            opacity: l.opacity.clamp(0.0, 1.0) * l.fill_opacity.clamp(0.0, 1.0),
            steps,
            sample: doc.depth,
            fill,
            content,
            lifted,
            selection: selection_bounds,
            selected: doc.selection.is_some(),
            last: None,
            vertices,
            indices,
            native: None,
        })
        .filter(|p| p.allocation.get().is_some() || p.allocation.is_pending())
    }

    pub(crate) fn new_move(gpu: &crate::gpu_canvas::GpuCanvas, doc: &Document, layer: Option<LayerId>, fill: [f32; 4], factor: u32) -> Option<Self> {
        let generation = photocraft_raster::spill::read_error_generation();
        let captured = if factor > 1 { Self::capture_native_move(gpu, doc, layer, fill, factor) } else { Self::new(gpu, doc, layer, fill) };
        photocraft_engine::channel_transform::check_capture(doc, generation).ok()?;
        captured
    }

    pub(crate) fn texture(&mut self, t: &Geometry, view: &ChannelView, in_color: bool, encode: bool, factor: u32) -> Option<egui::TextureId> {
        if self.native.is_some() {
            return None;
        }
        self.texture_with_mode(t, view, in_color, encode, factor, None)
    }

    /// The Move tool uses the same cached source and affine shader, but changes only the
    /// channel's original content rectangle. Samples outside it retain their source value.
    pub(crate) fn texture_move(
        &mut self,
        t: &Geometry,
        view: &ChannelView,
        in_color: bool,
        encode: bool,
        factor: u32,
        bounds: photocraft_geom::Rect,
    ) -> Option<egui::TextureId> {
        if t.warp.is_some() {
            return None;
        }
        if self.native.is_some() {
            return self.texture_native_move(t, view, in_color, encode, factor, bounds);
        }
        self.texture_with_mode(t, view, in_color, encode, factor, Some(bounds))
    }

    fn texture_with_mode(
        &mut self,
        t: &Geometry,
        view: &ChannelView,
        in_color: bool,
        encode: bool,
        factor: u32,
        move_bounds: Option<photocraft_geom::Rect>,
    ) -> Option<egui::TextureId> {
        self.allocation.get()?;
        let colors = photocraft_engine::color_channels::explicit(&serde_json::json!({"target":t.target}), 3).ok()??;
        let component = colors.indices().next()?;
        let mask = colors.indices().fold(0u32, |bits, k| bits | (1 << k));
        if self.last.as_ref().is_some_and(|(old, v, c, e, bounds)| old == t && v == view && *c == in_color && *e == encode && *bounds == move_bounds) {
            return Some(self.id);
        }
        let k = f64::from(factor);
        let rect = t.rect.map(|v| v / k);
        let quad = t.quad.map(|p| p.map(|v| v / k));
        let h = photocraft_algo::transform::Homography::rect_to_quad(rect, quad)?;
        let h = if move_bounds.is_none() && t.warp.is_none() { photocraft_engine::transform_cmds::channel_landing(h, factor) } else { h };
        if crosses_horizon(&h, rect) {
            return None;
        }
        let inv = h.inverse()?;
        let frame = photocraft_geom::Rect::new(rect[0].floor() as i32, rect[1].floor() as i32, rect[2].ceil() as i32, rect[3].ceil() as i32);
        let source_bounds = if let Some(bounds) = move_bounds {
            let canvas = photocraft_geom::Rect::from_xywh(0, 0, self.size[0], self.size[1]);
            if self.selected || bounds.is_empty() || !canvas.contains_rect(&bounds) {
                return None;
            }
            bounds
        } else if self.selected {
            if t.warp.is_some() && !frame.contains_rect(&self.selection?) {
                return None;
            }
            *self.lifted.get(component as usize)?
        } else if t.warp.is_none() {
            *self.content.get(component as usize)?
        } else {
            if frame != photocraft_geom::Rect::from_xywh(0, 0, self.size[0], self.size[1]) {
                // A smaller frame clips the vacated region; a larger one lifts default
                // samples outside the upload. Both need the CPU's framed coverage.
                return None;
            }
            frame
        };
        // Shared coverage is exact only when the scalar resamplers use the same source
        // outline. Differently sparse components retain the CPU oracle, never a union that
        // would change edge-repeat sampling or Warp's source triangulation.
        if move_bounds.is_none() && (self.selected || t.warp.is_none()) {
            let bounds = if self.selected { &self.lifted } else { &self.content };
            if colors.indices().any(|c| bounds.get(c).is_none_or(|b| *b != source_bounds)) {
                return None;
            }
        }
        let source_rect = [source_bounds.x0, source_bounds.y0, source_bounds.x1, source_bounds.y1].map(f64::from);
        // Commit checks the original selection bounds, including coverage that rounds
        // to zero at the layer's depth and is absent from the GPU sampler's outline.
        let checked = self.selection.unwrap_or(source_bounds);
        if t.warp.is_none() && crosses_horizon(&h, [checked.x0, checked.y0, checked.x1, checked.y1].map(f64::from)) {
            return None;
        }
        use photocraft_algo::transform::{Interp, uses_plain_bicubic, warp_interpolation};
        let requested = Interp::parse_all(&t.interpolation);
        let method = if t.warp.is_some() { requested.without_variants() } else { warp_interpolation(&h, source_bounds, requested) };
        let mut interp = match method {
            Interp::Nearest => 0.0,
            Interp::Bilinear => 1.0,
            Interp::Bicubic => 2.0,
            // The shader has the plain Keys kernel. Resizes that use another filter
            // need the native CPU sampler so the preview matches the commit.
            Interp::BicubicSmoother | Interp::BicubicSharper | Interp::BicubicAutomatic => return None,
        };
        // Affine/projective Bicubic now prefilters even mild reductions on the CPU. Warp has
        // its own per-triangle footprint filter below; Bilinear samples the source directly.
        if t.warp.is_none() && interp == 2.0 && !uses_plain_bicubic(&h, source_bounds) {
            return None;
        }
        let m = h.0;
        let integer_translation = t.warp.is_none()
            && m.iter().all(|v| v.is_finite())
            && [m[0] - 1.0, m[1], m[3], m[4] - 1.0, m[6], m[7], m[8] - 1.0, m[2] - m[2].round(), m[5] - m[5].round()].iter().all(|v| v.abs() < 1e-9);
        // f32 inverse coordinates cannot reproduce the CPU's f64 nearest-neighbour ties under
        // fractional transforms. Preserve those pixel choices via the CPU oracle.
        if interp == 0.0 && !integer_translation {
            return None;
        }
        if integer_translation {
            interp = 0.0;
        }
        let (output, clip, hard_edges) = match move_bounds {
            Some(bounds) => (bounds, bounds, false),
            None if t.warp.is_none() && interp != 0.0 => smooth_preview_bounds(source_bounds, &h, self.sample, interp)?,
            None => (photocraft_geom::Rect::EMPTY, photocraft_geom::Rect::EMPTY, false),
        };
        let mut data = Vec::with_capacity(UNIFORM_BYTES as usize / size_of::<f32>());
        let flags = [photocraft_geom::TILE_SIZE as f32, f32::from(hard_edges), 0.0];
        for (row, flag) in inv.0.as_chunks::<3>().0.iter().zip(flags) {
            data.extend(row.iter().map(|v| *v as f32));
            data.push(flag);
        }
        // Retain the original scalar uniform values; sets use the same layout with a mask.
        let target = if colors.len() == 1 { [component as f32, *self.fill.get(component)?] } else { [mask as f32, 0.0] };
        data.extend([self.size[0] as f32, self.size[1] as f32, target[0], target[1]]);
        data.extend(source_rect.map(|v| v as f32));
        let visible = (0..3).fold(0u32, |v, c| v | (u32::from(view.color_visible(c)) << c));
        data.extend([visible as f32, f32::from(in_color), self.opacity, f32::from(encode)]);
        let identity = t.warp.as_ref().map_or_else(|| h.is_identity(), photocraft_geom::warp::Warp::is_identity);
        data.extend([interp, f32::from(self.selected), self.steps, if move_bounds.is_some() { 2.0 } else { f32::from(identity) }]);
        data.extend([output.x0, output.y0, output.x1, output.y1].map(|v| v as f32));
        data.extend(self.fill);
        data.extend([clip.x0, clip.y0, clip.x1, clip.y1].map(|v| v as f32));
        if data.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let geometry = match &t.warp {
            Some(w) => Some(warp_geometry(w, source_rect, k)?),
            None => None,
        };
        let passes = self.pipes.get()?.passes(&self.rs.device, colors.len() > 1)?;
        // Uniform-only drags retain the fast path. Waiting for a fresh asynchronous scope
        // on every frame would keep continuous WebGPU drags on the CPU indefinitely.
        let mesh_indices =
            if let Some(mesh) = geometry { Some(upload_mesh(&self.rs, &mut self.vertices, &mut self.indices, &mut self.allocation, mesh)?) } else { None };
        self.rs.queue.write_buffer(&self.uniform, 0, &bytes(&data));
        let mut encoder = self.rs.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("channel preview") });
        if let Some(count) = mesh_indices {
            {
                let mut pass = render_pass(&mut encoder, &self.moved_view);
                pass.set_pipeline(&passes.warp);
                pass.set_bind_group(0, &self.inputs, &[]);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..count, 0, 0..1);
            }
            let mut pass = render_pass(&mut encoder, &self.output_view);
            pass.set_pipeline(&passes.finish);
            pass.set_bind_group(0, &self.inputs, &[]);
            pass.set_bind_group(1, &self.moved, &[]);
            pass.draw(0..3, 0..1);
        } else {
            let mut pass = render_pass(&mut encoder, &self.output_view);
            pass.set_pipeline(&passes.affine);
            pass.set_bind_group(0, &self.inputs, &[]);
            pass.draw(0..3, 0..1);
        }
        self.rs.queue.submit([encoder.finish()]);
        self.last = Some((t.clone(), view.clone(), in_color, encode, move_bounds));
        Some(self.id)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.rs.renderer.write().free_texture(&self.id);
    }
}

#[cfg(test)]
impl Preview {
    pub(super) fn readback(&self) -> Vec<egui::Color32> {
        let row = (self.size[0] * 4).div_ceil(256) * 256;
        let buffer = self.rs.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("channel preview readback"),
            size: u64::from(row) * u64::from(self.size[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.rs.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self._output, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(self.size[1]) },
            },
            wgpu::Extent3d { width: self.size[0], height: self.size[1], depth_or_array_layers: 1 },
        );
        self.rs.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
        self.rs.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(std::time::Duration::from_secs(10)) }).unwrap();
        let data = buffer.slice(..).get_mapped_range().unwrap();
        let pixels = data
            .chunks(row as usize)
            .flat_map(|r| r[..self.size[0] as usize * 4].as_chunks::<4>().0.iter().map(|p| egui::Color32::from_rgba_premultiplied(p[0], p[1], p[2], p[3])))
            .collect();
        drop(data);
        buffer.unmap();
        pixels
    }
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A projective horizon through any part of the source is refused by commit as well.
/// Keep the same pixels as the native edit while measuring perspective footprints over its full tiles.
fn smooth_preview_bounds(
    source: photocraft_geom::Rect,
    h: &photocraft_algo::transform::Homography,
    sample: SampleType,
    interp: f32,
) -> Option<(photocraft_geom::Rect, photocraft_geom::Rect, bool)> {
    use photocraft_algo::transform::{Interp, direct_warp_edge_clip, warp_output_bounds};
    if source.is_empty() {
        return Some((source, source, false));
    }
    let margin = source.inflate(1);
    if crosses_horizon(h, [margin.x0, margin.y0, margin.x1, margin.y1].map(f64::from)) {
        return None;
    }
    let interp = if interp == 1.0 { Interp::Bilinear } else { Interp::Bicubic };
    let (clip, hard_edges) = direct_warp_edge_clip(source, h, sample, interp);
    let output = if hard_edges { clip? } else { warp_output_bounds(source, h)? };
    Some((output, clip.unwrap_or(output), hard_edges))
}

fn crosses_horizon(h: &photocraft_algo::transform::Homography, rect: [f64; 4]) -> bool {
    let denominators = [[rect[0], rect[1]], [rect[2], rect[1]], [rect[2], rect[3]], [rect[0], rect[3]]].map(|[x, y]| h.0[6] * x + h.0[7] * y + h.0[8]);
    denominators.iter().any(|v| !v.is_finite() || v.abs() < 1e-12 || v.signum() != denominators[0].signum())
}

fn write_band(rs: &RenderState, texture: &wgpu::Texture, width: u32, y: u32, rows: u32, channels: u32, values: &[f32]) {
    rs.queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d { x: 0, y, z: 0 }, aspect: wgpu::TextureAspect::All },
        &bytes(values),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * channels * 4), rows_per_image: Some(rows) },
        wgpu::Extent3d { width, height: rows, depth_or_array_layers: 1 },
    );
}

/// Detect curved outline coverage that changes on the GPU's subpixel raster grid. This
/// visits at most 4096 pixel centres per segment; oversized/degenerate edges use the CPU.
fn rounded_outline_changes_coverage(a: [f64; 2], b: [f64; 2]) -> bool {
    let axis = usize::from((b[1] - a[1]).abs() > (b[0] - a[0]).abs());
    let other = 1 - axis;
    let lo = (a[axis].min(b[axis]) - 0.5).ceil();
    let hi = (a[axis].max(b[axis]) - 0.5).floor();
    let count = hi - lo + 1.0;
    if count <= 0.0 {
        return false;
    }
    if !count.is_finite() || count > 4096.0 || lo.abs().max(hi.abs()) > f64::from(1 << 24) {
        return true;
    }
    let span = b[axis] - a[axis];
    if span.abs() < 1e-12 {
        return true;
    }
    (0..count as usize).any(|i| {
        let at = lo + i as f64 + 0.5;
        let v = a[other] + (at - a[axis]) * (b[other] - a[other]) / span - 0.5;
        // Vulkan guarantees at least four fractional raster bits, not eight. Check
        // 4..16-bit grids and bound finer rounding rather than assuming one adapter.
        // https://docs.vulkan.org/spec/latest/chapters/limits.html#limits-minmax
        let fine_error = 2.0 * (1.0 + ((b[other] - a[other]) / span).abs()) / 65536.0;
        !v.is_finite()
            || (v - v.round()).abs() <= fine_error
            || (4..=16).any(|bits| {
                let scale = f64::from(1 << bits);
                let rounded = |p: [f64; 2]| p.map(|v| (v * scale).round() / scale);
                let (ra, rb) = (rounded(a), rounded(b));
                let rspan = rb[axis] - ra[axis];
                if rspan.abs() < 1e-12 {
                    return true;
                }
                let rv = ra[other] + (at - ra[axis]) * (rb[other] - ra[other]) / rspan - 0.5;
                !rv.is_finite() || v.floor() != rv.floor() || (rv - rv.round()).abs() < 1e-9
            })
    })
}

/// Together with positive triangle Jacobians, a simple boundary keeps the GPU mesh unfolded.
/// A mesh can wrap over itself with positive Jacobians everywhere, so local tests alone do
/// not suffice. Such overlaps need the CPU's fold ordering and coverage compositing.
fn unfolded_boundary(points: &[[f64; 2]], row: usize) -> Option<()> {
    let rows = points.len().checked_div(row)?;
    if !(2..=513).contains(&row) || !(2..=513).contains(&rows) || !points.len().is_multiple_of(row) {
        return None;
    }
    let vertex = |x: usize, y: usize| points.get(y.checked_mul(row)?.checked_add(x)?).copied();
    let mut boundary = Vec::new();
    for x in 0..row {
        boundary.push(vertex(x, 0)?);
    }
    for y in 1..rows {
        boundary.push(vertex(row - 1, y)?);
    }
    for x in (0..row - 1).rev() {
        boundary.push(vertex(x, rows - 1)?);
    }
    for y in (1..rows - 1).rev() {
        boundary.push(vertex(0, y)?);
    }
    if boundary.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    // Be conservative about contacts that f32 vertex rounding could turn into crossings.
    let epsilon = boundary.iter().flatten().fold(1.0f64, |a, v| a.max(v.abs())) * f64::from(f32::EPSILON) * 2.0;
    let mut edges: Vec<_> = boundary.iter().copied().zip(boundary.iter().copied().cycle().skip(1)).take(boundary.len()).enumerate().collect();
    edges.sort_unstable_by(|(_, (a, b)), (_, (c, d))| a[0].min(b[0]).total_cmp(&c[0].min(d[0])));
    let side = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let (x, y, u, v) = (b[0] - a[0], b[1] - a[1], c[0] - a[0], c[1] - a[1]);
        let cross = x * v - y * u;
        let tolerance = epsilon * (x.abs() + y.abs() + u.abs() + v.abs() + epsilon);
        if cross.abs() <= tolerance { 0.0 } else { cross.signum() }
    };
    for (i, &(index, (a, b))) in edges.iter().enumerate() {
        for &(other, (c, d)) in edges.get(i + 1..)? {
            if c[0].min(d[0]) > a[0].max(b[0]) + epsilon {
                break;
            }
            let distance = index.abs_diff(other);
            if distance == 1 || distance + 1 == boundary.len() || c[1].min(d[1]) > a[1].max(b[1]) + epsilon || a[1].min(b[1]) > c[1].max(d[1]) + epsilon {
                continue;
            }
            if side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0 {
                return None;
            }
        }
    }
    Some(())
}

fn warp_geometry(w: &photocraft_geom::warp::Warp, rect: [f64; 4], factor: f64) -> Option<(Vec<f32>, Vec<u32>)> {
    // Bound cloning, tessellation and index allocation before visiting input-driven knots.
    if !factor.is_finite() || factor <= 0.0 || w.mesh.as_ref().is_some_and(|m| m.us.len() > 65 || m.vs.len() > 65 || m.points.len() > 193 * 193) {
        return None;
    }
    let mesh = w.to_mesh(1, 1);
    if !mesh.is_valid() {
        return None;
    }
    // The scalar CPU oracle lifts an integer source region before tessellation, including
    // the enclosing pixels of fractional proxy frames.
    let bounds = photocraft_geom::Rect::new(rect[0] as i32, rect[1] as i32, rect[2] as i32, rect[3] as i32);
    let affine = mesh.us.len() == 2
        && mesh.vs.len() == 2
        && rect[0] * factor >= w.bounds[0]
        && rect[1] * factor >= w.bounds[1]
        && rect[2] * factor <= w.bounds[2]
        && rect[3] * factor <= w.bounds[3]
        && mesh.points.first().zip(mesh.points.get(3)).zip(mesh.points.get(12)).is_some_and(|((o, x), y)| {
            mesh.points.iter().enumerate().all(|(i, p)| {
                p.iter().zip(o).zip(x).zip(y).all(|(((p, o), x), y)| (p - (o + (x - o) * (i % 4) as f64 / 3.0 + (y - o) * (i / 4) as f64 / 3.0)).abs() < 1e-9)
            })
        });
    let map = |x: f64, y: f64| {
        let (u, v) = w.map(x * factor, y * factor);
        (u / factor, v / factor)
    };
    // An affine Bezier patch has identical sampling through any tessellation. Keep translations,
    // scaling and shear cheap; curved maps share the CPU grid in source and destination pixels.
    let (nx, ny) = if affine { (1, 1) } else { photocraft_algo::warp::mesh_grid(bounds, &map) };
    let us: Vec<f64> = (0..=nx).map(|i| i as f64 / nx as f64).collect();
    let vs: Vec<f64> = (0..=ny).map(|i| i as f64 / ny as f64).collect();
    let mut vertices = Vec::with_capacity(us.len().checked_mul(vs.len())?.checked_mul(4)?);
    let mut mapped = Vec::with_capacity(us.len().checked_mul(vs.len())?);
    for v in &vs {
        for u in &us {
            let src = [rect[0] + u * (rect[2] - rect[0]), rect[1] + v * (rect[3] - rect[1])];
            let dst = map(src[0], src[1]);
            let dst = [dst.0, dst.1];
            if dst.iter().any(|v| !v.is_finite() || !(*v as f32).is_finite()) {
                return None;
            }
            mapped.push(dst);
            vertices.extend([dst[0] as f32, dst[1] as f32, src[0] as f32, src[1] as f32]);
        }
    }
    // Strong reductions and folds need the CPU oracle. Unfolded triangles can use row order;
    // overlapping ones need its fold ordering and coverage compositing.
    let mut indices = Vec::new();
    for j in 0..vs.len().saturating_sub(1) {
        for i in 0..us.len().saturating_sub(1) {
            let a = u32::try_from(j.checked_mul(us.len())?.checked_add(i)?).ok()?;
            let stride = u32::try_from(us.len()).ok()?;
            let point = |v: u32| -> Option<[f64; 2]> {
                // Decide CPU filtering from unrounded geometry. f32 vertex rounding can
                // otherwise move a near-threshold footprint below the two-sample boundary.
                mapped.get(usize::try_from(v).ok()?).copied()
            };
            let right_index = a.checked_add(1)?;
            let bottom_index = a.checked_add(stride)?;
            let diagonal_index = bottom_index.checked_add(1)?;
            let (origin, right, bottom, diagonal) = (point(a)?, point(right_index)?, point(bottom_index)?, point(diagonal_index)?);
            // CPU triangles include their boundary. GPU top-left rasterization can omit an
            // outer axis-aligned edge through pixel centres, losing a whole colour column.
            // Preserve the CPU coverage for these ties rather than nudging source geometry.
            let through_centres =
                |a: [f64; 2], b: [f64; 2]| (0..2).any(|axis| (a[axis] - b[axis]).abs() < 1e-9 && (a[axis] - 0.5 - (a[axis] - 0.5).round()).abs() < 1e-6);
            let needs_cpu = |a, b| through_centres(a, b) || (!affine && rounded_outline_changes_coverage(a, b));
            if (i == 0 && needs_cpu(origin, bottom))
                || (i + 1 == nx && needs_cpu(right, diagonal))
                || (j == 0 && needs_cpu(origin, right))
                || (j + 1 == ny && needs_cpu(bottom, diagonal))
            {
                return None;
            }
            let dx = (us.get(i + 1)? - us.get(i)?) * (rect[2] - rect[0]);
            let dy = (vs.get(j + 1)? - vs.get(j)?) * (rect[3] - rect[1]);
            if dx <= 0.0 || dy <= 0.0 {
                return None;
            }
            // Check both triangles: a pulled fourth corner can fold just one of them.
            for (x0, x1, y0, y1) in [(origin, right, right, diagonal), (bottom, diagonal, origin, bottom)] {
                let x = [(x1[0] - x0[0]) / dx, (x1[1] - x0[1]) / dx];
                let y = [(y1[0] - y0[0]) / dy, (y1[1] - y0[1]) / dy];
                let determinant = x[0] * y[1] - x[1] * y[0];
                // warp_triangles starts bilinear footprint averaging when either inverse
                // axis length rounds to two samples. A single GPU sample must not alias it.
                let footprint_x = y[1].hypot(x[1]) / determinant;
                let footprint_y = y[0].hypot(x[0]) / determinant;
                if !determinant.is_finite() || determinant <= 0.0 || footprint_x >= 1.5 - 1e-6 || footprint_y >= 1.5 - 1e-6 {
                    return None;
                }
            }
            indices.extend([a, right_index, diagonal_index, a, diagonal_index, bottom_index]);
        }
    }
    if !affine {
        unfolded_boundary(&mapped, us.len())?;
    }
    Some((vertices, indices))
}

fn render_pass<'a>(encoder: &'a mut wgpu::CommandEncoder, view: &wgpu::TextureView) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("channel preview"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

// Both variants share bindings and textures; only the sampler vector width differs.
impl Pipelines {
    fn passes(&self, device: &wgpu::Device, multiple: bool) -> Option<&Passes> {
        let cache = if multiple { &self.multiple } else { &self.scalar };
        cache.get_or_init(|| validated(device, || Passes::build(device, self, multiple))).get()?.as_ref()
    }

    fn build(device: &wgpu::Device) -> Self {
        let tex = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let inputs = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("channel preview inputs"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(UNIFORM_BYTES),
                    },
                    count: None,
                },
                tex(1),
                tex(2),
            ],
        });
        let moved = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("channel preview moved"), entries: &[tex(0)] });
        let native_inputs = native_move::input_layout(device);
        Self {
            inputs,
            moved,
            scalar: OnceLock::new(),
            multiple: OnceLock::new(),
            native_inputs,
            native_scalar: OnceLock::new(),
            native_multiple: OnceLock::new(),
        }
    }
}

fn shader_source(multiple: bool) -> Option<std::borrow::Cow<'static, str>> {
    specialize_shader(include_str!("channel_transform_gpu.wgsl"), multiple)
}

fn specialize_shader(shared: &str, multiple: bool) -> Option<std::borrow::Cow<'_, str>> {
    // include_str preserves Windows checkout line endings. Match declarations separately
    // so both variants accept LF and CRLF without normalizing/copying the scalar source.
    const SCALAR: &str = "alias Sample = vec2<f32>;";
    const COMPONENTS: &str = "const COMPONENTS: u32 = 1u;";
    let (prefix, suffix) = shared.split_once(SCALAR)?;
    let (space, body) = suffix.split_once(COMPONENTS)?;
    Some(if multiple {
        std::borrow::Cow::Owned(format!("{prefix}alias Sample = vec4<f32>;{space}const COMPONENTS: u32 = 3u;{body}"))
    } else {
        std::borrow::Cow::Borrowed(shared)
    })
}

impl Passes {
    fn build(device: &wgpu::Device, layouts: &Pipelines, multiple: bool) -> Option<Self> {
        let source = shader_source(multiple)?;
        let simple = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("channel preview"),
            bind_group_layouts: &[Some(&layouts.inputs)],
            immediate_size: 0,
        });
        let finish_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("channel preview finish"),
            bind_group_layouts: &[Some(&layouts.inputs), Some(&layouts.moved)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("channel preview"), source: wgpu::ShaderSource::Wgsl(source) });
        let pipe = |layout: &wgpu::PipelineLayout, vertex, fragment, format, mesh| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("channel preview"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    buffers: if mesh {
                        &[Some(wgpu::VertexBufferLayout {
                            array_stride: 16,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 0 }],
                        })]
                    } else {
                        &[]
                    },
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let affine = pipe(&simple, "vs_full", "fs_affine", OUTPUT, false);
        let warp = pipe(&simple, "vs_mesh", "fs_warp", FLOAT, true);
        let finish = pipe(&finish_layout, "vs_full", "fs_finish", OUTPUT, false);
        Some(Self { affine, warp, finish })
    }
}

/// Pending scopes need another frame, including when the first capture used the CPU fallback.
pub(crate) fn validation_pending(gpu: &crate::gpu_canvas::GpuCanvas) -> bool {
    validation_pending_for(gpu.render_state())
}

fn validation_pending_for(rs: &RenderState) -> bool {
    let renderer = rs.renderer.read();
    let resources = renderer
        .callback_resources
        .get::<ResourceValidations>()
        .is_some_and(|checks| checks.0.iter().filter_map(std::sync::Weak::upgrade).any(|v| v.is_pending()));
    let Some(cache) = renderer.callback_resources.get::<Arc<Validated<Pipelines>>>() else { return resources };
    if cache.is_pending() {
        return true;
    }
    resources
        || cache.get().is_some_and(|pipes| {
            [&pipes.scalar, &pipes.multiple].into_iter().any(|slot| slot.get().is_some_and(Validated::is_pending))
                || [&pipes.native_scalar, &pipes.native_multiple].into_iter().any(|slot| slot.get().is_some_and(Validated::is_pending))
        })
}

/// Advance even abandoned captures, and request one final frame when a scope settles so a
/// capture that used the CPU earlier in this frame gets another chance to use the GPU.
pub(crate) fn poll_validation(gpu: &crate::gpu_canvas::GpuCanvas) -> bool {
    poll_validation_for(gpu.render_state())
}

fn poll_validation_for(rs: &RenderState) -> bool {
    let mut renderer = rs.renderer.write();
    let mut pending = false;
    if let Some(checks) = renderer.callback_resources.get_mut::<ResourceValidations>() {
        checks.0.retain(|weak| {
            let Some(v) = weak.upgrade() else { return false };
            pending |= v.is_pending();
            let _ = v.get();
            v.is_pending()
        });
    }
    let Some(cache) = renderer.callback_resources.get::<Arc<Validated<Pipelines>>>() else { return pending };
    pending |= cache.is_pending();
    if let Some(pipes) = cache.get() {
        for slot in [&pipes.scalar, &pipes.multiple] {
            if let Some(validation) = slot.get() {
                pending |= validation.is_pending();
                let _ = validation.get();
            }
        }
        for slot in [&pipes.native_scalar, &pipes.native_multiple] {
            if let Some(validation) = slot.get() {
                pending |= validation.is_pending();
                let _ = validation.get();
            }
        }
    }
    pending
}

#[cfg(test)]
pub(crate) fn test_supported(rs: &RenderState) -> bool {
    let supported = supports_channels(rs);
    if !supported {
        eprintln!("Adapter cannot render RGBA32Float; channel transforms use the CPU oracle");
    }
    supported
}

/// A test drives the same deferred validation as repainting the app, instead of assuming that
/// scopes settle on their first poll (DX12 and WebGPU can take another device poll/frame).
#[cfg(test)]
pub(crate) fn test_wait<T>(rs: &RenderState, mut operation: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut value = operation();
    loop {
        if !validation_pending_for(rs) {
            return value;
        }
        assert!(std::time::Instant::now() < deadline, "channel pipeline validation timed out");
        let _ = rs.device.poll(wgpu::PollType::Poll);
        poll_validation_for(rs);
        std::thread::sleep(std::time::Duration::from_millis(1));
        if value.is_none() {
            value = operation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::Color;
    use photocraft_doc::{Layer, LayerMask, Size};
    use photocraft_geom::warp::{BezierMesh, Warp};

    #[test]
    fn scalar_and_set_shaders_have_no_dynamically_indexed_stores_for_fxc() {
        use wgpu::naga::{Arena, Block, Expression, Statement};
        fn dynamic(pointer: wgpu::naga::Handle<Expression>, expressions: &Arena<Expression>) -> bool {
            match expressions[pointer] {
                Expression::Access { .. } => true,
                Expression::AccessIndex { base, .. } => dynamic(base, expressions),
                _ => false,
            }
        }
        fn check(block: &Block, expressions: &Arena<Expression>) {
            for statement in block {
                match statement {
                    Statement::Store { pointer, .. } => assert!(!dynamic(*pointer, expressions), "FXC cannot compile a dynamically indexed store"),
                    Statement::Block(inner) => check(inner, expressions),
                    Statement::If { accept, reject, .. } => {
                        check(accept, expressions);
                        check(reject, expressions);
                    }
                    Statement::Switch { cases, .. } => {
                        for case in cases {
                            check(&case.body, expressions);
                        }
                    }
                    Statement::Loop { body, continuing, .. } => {
                        check(body, expressions);
                        check(continuing, expressions);
                    }
                    _ => {}
                }
            }
        }
        for multiple in [false, true] {
            for source in [shader_source(multiple).unwrap().into_owned(), native_move::shader_source(multiple).unwrap()] {
                let module = wgpu::naga::front::wgsl::parse_str(&source).expect("valid WGSL");
                wgpu::naga::valid::Validator::new(wgpu::naga::valid::ValidationFlags::all(), wgpu::naga::valid::Capabilities::all())
                    .validate(&module)
                    .expect("valid specialized shader");
                for (_, function) in module.functions.iter() {
                    check(&function.body, &function.expressions);
                }
                for entry in &module.entry_points {
                    check(&entry.function.body, &entry.function.expressions);
                }
            }
        }
    }

    #[test]
    fn shader_specialization_accepts_both_checkout_line_endings() {
        let lf = include_str!("channel_transform_gpu.wgsl").replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for multiple in [false, true] {
            let expected = if multiple {
                lf.replace("alias Sample = vec2<f32>;", "alias Sample = vec4<f32>;").replace("const COMPONENTS: u32 = 1u;", "const COMPONENTS: u32 = 3u;")
            } else {
                lf.clone()
            };
            for source in [&lf, &crlf] {
                let actual = specialize_shader(source, multiple).expect("both Windows and Unix checkouts build the same shader");
                assert_eq!(actual.replace("\r\n", "\n"), expected);
            }
        }
        assert!(matches!(specialize_shader(&crlf, false), Some(std::borrow::Cow::Borrowed(_))));
    }

    #[test]
    fn incomplete_shader_headers_fail_gracefully() {
        for source in ["", "alias Sample = vec2<f32>;", "const COMPONENTS: u32 = 1u;"] {
            assert!(specialize_shader(source, false).is_none());
            assert!(specialize_shader(source, true).is_none());
        }
    }

    #[test]
    fn forced_fallback_restores_nested_state_and_stays_on_its_thread() {
        assert!(!FORCE_UNSUPPORTED.with(std::cell::Cell::get));
        let outer = force_unsupported_for_test();
        {
            let _inner = force_unsupported_for_test();
            assert!(FORCE_UNSUPPORTED.with(std::cell::Cell::get));
        }
        assert!(FORCE_UNSUPPORTED.with(std::cell::Cell::get));
        assert!(!std::thread::spawn(|| FORCE_UNSUPPORTED.with(std::cell::Cell::get)).join().unwrap());
        drop(outer);
        assert!(!FORCE_UNSUPPORTED.with(std::cell::Cell::get));
    }

    #[test]
    fn unsupported_stacks_keep_the_cpu_oracle() {
        let doc = Document::with_background("eligibility", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let id = doc.layers[0].id;
        assert!(source(&doc, Some(id)).is_some());
        let mut opaque_stack = doc.clone();
        let mut top = Layer::raster("opaque top", doc.pixel_format());
        top.surface_mut().unwrap().fill_rect(doc.bounds(), &[0.2, 0.4, 0.6, 1.0]);
        let top_id = top.id;
        opaque_stack.layers.push(top);
        assert!(source(&opaque_stack, Some(top_id)).is_some(), "an opaque top layer can hide its Background");
        assert!(source(&opaque_stack, Some(id)).is_none(), "a covered lower layer cannot use the one-layer shader");
        opaque_stack.layers.last_mut().unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(-1, 0, 0, 1), &[0.1, 0.2, 0.3, 1.0]);
        assert!(source(&opaque_stack, Some(top_id)).is_none(), "a moved off-canvas source needs the CPU preview");
        for case in 0..10 {
            let mut d = doc.clone();
            match case {
                0 => d.mode = ColorMode::Cmyk,
                1 => d.layers[0].mask = Some(LayerMask::reveal_all()),
                2 => d.layers[0].clipped = true,
                3 => d.layers[0].blend = BlendMode::Multiply,
                4 => d.layers[0].excluded_channels = 1,
                5 => d.layers[0].opacity = f32::NAN,
                6 => d.layers[0].visible = false,
                7 => d.layers.push(doc.layers[0].clone()),
                8 => d.layers[0].opacity = -1.0,
                9 => d.layers[0].fill_opacity = 2.0,
                _ => {}
            }
            assert!(source(&d, Some(id)).is_none(), "case={case}");
        }
        assert!(source(&doc, None).is_none());
    }

    #[test]
    fn invalid_or_strongly_reduced_warps_retain_the_cpu_filter() {
        let rect = [0.0, 0.0, 32.0, 24.0];
        let m = BezierMesh::identity(rect, 1, 1);
        assert!(warp_geometry(&Warp::custom(m.clone(), rect), rect, 1.0).is_some());
        for scale in [-1.0, 0.0, 0.2, 0.55, 0.6, 0.65, 2.0 / 3.0, f64::NAN, f64::INFINITY] {
            let w = Warp::custom(m.map_points(|p| [p[0] * scale, p[1]]), rect);
            assert!(warp_geometry(&w, rect, 1.0).is_none(), "scale={scale}");
        }
        let w = Warp::custom(m.map_points(|p| [p[0] * 0.75, p[1] * 0.75]), rect);
        assert!(warp_geometry(&w, rect, 1.0).is_some());
        let w = Warp::custom(m.map_points(|p| [100_000.0 + p[0] * 0.66666, p[1]]), rect);
        assert!(warp_geometry(&w, rect, 1.0).is_none(), "rounding vertices must not bypass the CPU footprint filter");
        let mut folded = m.clone();
        *folded.points.last_mut().unwrap() = [0.0, 0.0];
        assert!(warp_geometry(&Warp::custom(folded, rect), rect, 1.0).is_none());
        let w = Warp::custom(BezierMesh { us: vec![], vs: vec![], points: vec![] }, rect);
        assert!(warp_geometry(&w, rect, 1.0).is_none());
        // The CPU covers pixel (27, 0), but rounding this curved top edge to the GPU
        // subpixel grid moves it just below that pixel's centre.
        assert!(rounded_outline_changes_coverage([24.88888888888889, 0.4240329218106997], [28.444444444444443, 0.5267489711934157]));
        assert!(
            rounded_outline_changes_coverage([21.57758620689655, 43.97146254458978], [24.68103448275862, 45.68370986920333]),
            "coarser raster grids also need the CPU coverage"
        );
        assert!(!rounded_outline_changes_coverage([0.0, 0.0], [4.0, 0.0]));
        assert!(rounded_outline_changes_coverage([0.0, 0.0], [10000.0, 1.0]), "outline scans stay bounded");
    }

    #[test]
    fn a_positive_jacobian_does_not_admit_an_overlapping_warp_boundary() {
        let row = 5;
        let rows = 65;
        // A strip wrapped twice around a ring. Every cell keeps its orientation, but
        // two different source regions cover the same destination and need fold stacking.
        let mapped: Vec<[f64; 2]> = (0..rows)
            .flat_map(|y| {
                (0..row).map(move |x| {
                    let angle = 4.0 * std::f64::consts::PI * y as f64 / (rows - 1) as f64;
                    let radius = 20.0 + x as f64;
                    [radius * angle.cos(), radius * angle.sin()]
                })
            })
            .collect();
        for y in 0..rows - 1 {
            for x in 0..row - 1 {
                let a = y * row + x;
                for [i, j, k] in [[a, a + 1, a + row + 1], [a, a + row + 1, a + row]] {
                    let (p, q, r) = (mapped[i], mapped[j], mapped[k]);
                    assert!((q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]) > 0.0);
                }
            }
        }
        assert!(unfolded_boundary(&mapped, row).is_none());
    }

    #[test]
    fn an_unfolded_thin_boundary_is_accepted_and_invalid_grids_are_refused() {
        let mapped: Vec<[f64; 2]> = (0..5).flat_map(|y| (0..9).map(move |x| [x as f64 + y as f64 * 0.05, y as f64 * 0.1])).collect();
        assert!(unfolded_boundary(&mapped, 9).is_some());
        assert!(unfolded_boundary(&mapped, 0).is_none());
        assert!(unfolded_boundary(&mapped, 1).is_none());
        assert!(unfolded_boundary(&mapped, 8).is_none());
        assert!(unfolded_boundary(&[[f64::NAN, 0.0]; 4], 2).is_none());
    }

    mod gpu_tests {
        use super::*;

        #[test]
        fn abandoned_captures_finish_validation_and_stop_requesting_frames() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            for valid in [true, false] {
                let count = Arc::new(AtomicUsize::new(0));
                let polls = count.clone();
                let future =
                    std::future::poll_fn(
                        move |_| if polls.fetch_add(1, Ordering::SeqCst) < 2 { std::task::Poll::Pending } else { std::task::Poll::Ready(valid) },
                    );
                let cache = Arc::new(Validated::new(Pipelines::build(&rs.device), future));
                rs.renderer.write().callback_resources.insert(cache.clone());
                for _ in 0..3 {
                    assert!(poll_validation(&gpu));
                }
                assert!(!validation_pending(&gpu));
                assert!(!poll_validation(&gpu), "settled or failed validation cannot keep an idle view repainting");
                assert_eq!(cache.get().is_some(), valid);
                assert_eq!(count.load(Ordering::SeqCst), 3);
            }
        }

        #[test]
        fn resource_failures_stay_local_for_transform_and_native_move_captures() {
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                eprintln!("no software GPU adapter for local preview error handling");
                return;
            };
            if !test_supported(&rs) {
                return;
            }
            let doc = Document::with_background("local preview errors", Size::new(16, 8), ColorMode::Rgb, SampleType::U8, Color::WHITE);
            let mut session = photocraft_engine::Session::new();
            session.add_document(doc.clone(), None);
            session.execute("channel.target", serde_json::json!({"channel":"red"})).unwrap();
            let mut app = crate::PhotocraftApp::new(session, crate::Services::default());
            app.sync_views();
            crate::transform_tool::begin(&mut app, &egui::Context::default()).unwrap();
            let mut t = crate::channel_transform_preview::Geometry::of(app.ui.transform.as_ref().unwrap());
            t.quad = t.quad.map(|[x, y]| [x + 1.0, y]);
            let view = app.session.active().unwrap().channel_view.clone();
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            struct Reset(bool);
            impl Drop for Reset {
                fn drop(&mut self) {
                    FORCE_RESOURCE_ERROR.with(|flag| flag.set(self.0));
                }
            }
            for factor in [1, 2] {
                let id = Some(doc.layers[0].id);
                let mut preview = test_wait(&rs, || Preview::new_move(&gpu, &doc, id, [0.0; 4], factor)).unwrap();
                test_wait(&rs, || preview.texture_move(&t, &view, true, false, factor, doc.bounds())).unwrap();
                {
                    let _reset = Reset(FORCE_RESOURCE_ERROR.with(|flag| flag.replace(true)));
                    let mut failed = Preview::new_move(&gpu, &doc, id, [0.0; 4], factor);
                    assert!(test_wait(&rs, || failed.as_mut()?.texture_move(&t, &view, true, false, factor, doc.bounds())).is_none());
                    if factor == 1 {
                        let mut changed = t.clone();
                        changed.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 2, 2).map_points(|[x, y]| [x + 1.0, y]), t.rect));
                        assert!(test_wait(&rs, || preview.texture(&changed, &view, true, false, factor)).is_none());
                        assert!(preview.allocation_failed(), "a failed mesh allocation is remembered until the capture is released");
                    } else {
                        let mut changed = t.clone();
                        changed.quad = changed.quad.map(|[x, y]| [x + 1.0, y]);
                        test_wait(&rs, || preview.texture_move(&changed, &view, true, false, factor, doc.bounds())).unwrap();
                        assert!(!preview.allocation_failed(), "a uniform-only drag does not allocate or wait for resource scopes");
                    }
                    assert!(gpu.health().is_ok(), "a preview resource failure must not fault the shared GPU");
                }
                let mut recovered = test_wait(&rs, || Preview::new_move(&gpu, &doc, id, [0.0; 4], factor)).unwrap();
                test_wait(&rs, || recovered.texture_move(&t, &view, true, false, factor, doc.bounds())).unwrap();
                assert!(gpu.health().is_ok());
                assert_eq!(doc.layers, app.session.active().unwrap().doc.layers, "captures and failed draws do not edit the document");
            }
        }

        #[test]
        fn deferred_resource_checks_settle_and_abandoned_captures_do_not_keep_repainting() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };
            for valid in [false, true] {
                let polls = Arc::new(AtomicUsize::new(0));
                let count = polls.clone();
                let validation = Arc::new(Validated::new(
                    (),
                    std::future::poll_fn(
                        move |_| if count.fetch_add(1, Ordering::SeqCst) < 2 { std::task::Poll::Pending } else { std::task::Poll::Ready(valid) },
                    ),
                ));
                rs.renderer.write().callback_resources.insert(ResourceValidations(vec![Arc::downgrade(&validation)]));
                for _ in 0..3 {
                    assert!(poll_validation_for(&rs));
                }
                assert!(!validation_pending_for(&rs));
                assert!(!poll_validation_for(&rs));
                assert_eq!(validation.get().is_some(), valid);
                assert_eq!(polls.load(Ordering::SeqCst), 3);
            }
            let captures = std::cell::Cell::new(0);
            let retained = test_wait(&rs, || {
                captures.set(captures.get() + 1);
                let count = Arc::new(AtomicUsize::new(0));
                let check = Arc::new(Validated::new(
                    (),
                    std::future::poll_fn(
                        move |_| if count.fetch_add(1, Ordering::SeqCst) < 2 { std::task::Poll::Pending } else { std::task::Poll::Ready(true) },
                    ),
                ));
                rs.renderer.write().callback_resources.insert(ResourceValidations(vec![Arc::downgrade(&check)]));
                Some(check)
            })
            .unwrap();
            assert!(retained.get().is_some());
            assert_eq!(captures.get(), 1, "a returned capture stays alive while its resource scopes settle");
            let pending = Arc::new(Validated::new((), std::future::pending()));
            rs.renderer.write().callback_resources.insert(ResourceValidations(vec![Arc::downgrade(&pending)]));
            assert!(validation_pending_for(&rs));
            drop(pending);
            assert!(!poll_validation_for(&rs));
            assert!(!validation_pending_for(&rs));
        }
    }
}
