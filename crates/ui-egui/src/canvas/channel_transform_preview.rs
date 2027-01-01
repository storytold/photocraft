//! Channel transforms preview through the normal compositor and current channel eyes.
//! The captured proxy is immutable; geometry is resampled only when it changes, never per frame.

use photocraft_engine::color_cmds::ColorExt;
use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use photocraft_doc::{Document, LayerId};
use photocraft_engine::channel_cmds::ChannelView;
use serde_json::{Value, json};

use crate::PhotocraftApp;
mod geometry;
pub(crate) use geometry::Geometry;
#[cfg(test)]
pub(crate) use geometry::edit;

struct LinkedSource {
    revision: u64,
    interpolation: photocraft_engine::prefs::Interpolation,
    reduced: bool,
    path: Option<String>,
    authorize: Option<crate::services::AutomationAuthorizeFn>,
}

impl LinkedSource {
    fn matches(&self, other: &Self) -> bool {
        self.revision == other.revision
            && self.interpolation == other.interpolation
            && self.reduced == other.reduced
            && self.path == other.path
            && match (self.authorize, other.authorize) {
                (Some(a), Some(b)) => std::ptr::fn_addr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

pub(crate) struct Preview {
    base: Arc<Document>,
    native: Arc<Document>,
    // Whole-layer transforms allow live edits. Invalidate the captured proxy when
    // the document, outline interpolation or reduced-preview preference changes.
    linked_source: Option<LinkedSource>,
    affine_bounds: Option<(Value, photocraft_engine::channel_transform::AffinePreviewBounds)>,
    checked: Option<(Geometry, u64, Result<(), String>)>,
    layer: Option<LayerId>,
    background: [f32; 4],
    factor: u32,
    display_factor: u32,
    geometry: Value,
    failed: Option<String>,
    reported_error: Option<String>,
    shown: Arc<Document>,
    textures: HashMap<Option<u32>, CpuTexture>,
    gpu: Option<crate::channel_transform_gpu::Preview>,
    gpu_attempted: bool,
    /// GPU-only frames don't resample `shown`. Replay this geometry once if native
    /// preflight later refuses a drag, so CPU fallback retains the last visible placement.
    gpu_geometry: Option<Geometry>,
    retry_after: f64,
}

struct CpuTexture {
    view: Option<(ChannelView, crate::channel_view::Look, u64)>,
    texture: TextureHandle,
}

impl Preview {
    #[cfg(test)]
    fn new(doc: &Document, layer: Option<LayerId>, background: [f32; 4], reduced: bool) -> Result<Self, String> {
        Self::capture(&Arc::new(doc.clone()), layer, background, reduced, false)
    }

    /// Keep the native document identity so channel eye changes reuse the same proxy.
    pub(crate) fn capture(doc: &Arc<Document>, layer: Option<LayerId>, background: [f32; 4], reduced: bool, native_geometry: bool) -> Result<Self, String> {
        let generation = photocraft_raster::spill::read_error_generation();
        // Effects and vector masks need document-space geometry, so retain full resolution there.
        let (factor, display_factor) = preview_scales(doc, reduced, native_geometry)?;
        let base = Arc::new(crate::proxy::proxy_document(doc, factor));
        photocraft_engine::channel_transform::check_capture(doc, generation).map_err(|e| e.to_string())?;
        Ok(Self {
            native: doc.clone(),
            linked_source: None,
            affine_bounds: None,
            checked: None,
            shown: base.clone(),
            base,
            layer,
            background,
            factor,
            display_factor,
            geometry: Value::Null,
            failed: None,
            reported_error: None,
            textures: HashMap::new(),
            gpu: None,
            gpu_attempted: false,
            gpu_geometry: None,
            retry_after: 0.0,
        })
    }

    pub(crate) fn guard(&self, target: Value, live_mask: bool) -> photocraft_engine::channel_transform::Guard {
        photocraft_engine::channel_transform::Guard { layer: self.layer, target, live_mask }
    }

    pub(crate) fn background(&self) -> [f32; 4] {
        self.background
    }

    fn recovered(&mut self, status: &mut String, status_error: &mut bool) {
        if let Some(own) = self.reported_error.take()
            && *status_error
            && *status == own
        {
            status.clear();
            *status_error = false;
        }
    }

    fn check_native(&mut self, t: &Geometry) -> Result<(), String> {
        for doc in [&self.native, &self.base, &self.shown] {
            if let Err(error) = doc.scratch_health() {
                let now = crate::gpu_canvas::now_ms();
                if now < self.retry_after {
                    return Err(error);
                }
                self.retry_after = now + 250.0;
                photocraft_engine::channel_transform::retry_capture(doc).map_err(|e| e.to_string())?;
            }
        }
        self.retry_after = 0.0;
        let budget = photocraft_engine::transform_cmds::budget();
        if let Some((old, limit, result)) = &self.checked
            && old == t
            && *limit == budget
        {
            return result.clone();
        }
        let params = json!({"target":t.target});
        let generation = photocraft_raster::spill::read_error_generation();
        let result = if let Some(warp) = &t.warp {
            photocraft_engine::warp_cmds::check_channel_warp_geometry(&self.native, self.layer, &params, t.rect, warp)
        } else {
            self.check_affine(t, &params)
        };
        let result = photocraft_engine::channel_transform::check_capture(&self.native, generation).and(result);
        let stable = matches!(&result, Ok(_) | Err(photocraft_engine::EngineError::BadParams { .. }));
        let result = result.map_err(|e| e.to_string());
        if stable {
            self.checked = Some((t.clone(), budget, result.clone()));
        }
        result
    }

    fn check_affine(&mut self, t: &Geometry, params: &Value) -> photocraft_engine::Result<()> {
        if self.affine_bounds.as_ref().is_none_or(|(old, _)| old != params) {
            let bounds = photocraft_engine::channel_transform::AffinePreviewBounds::new(self.native.clone(), self.layer, params, self.background)?;
            self.affine_bounds = Some((params.clone(), bounds));
        }
        let h = photocraft_algo::transform::Homography::rect_to_quad(t.rect, t.quad)
            .ok_or_else(|| photocraft_engine::EngineError::BadParams { cmd: "edit.transform".into(), msg: "degenerate quad".into() })?;
        match &mut self.affine_bounds {
            Some((_, bounds)) => bounds.check(&photocraft_engine::transform_cmds::channel_landing(h, 1)),
            None => Err(photocraft_engine::EngineError::Other("missing native preview bounds".into())),
        }
    }

    /// Resample only when geometry changes; cache deterministic geometry failures as well.
    fn update(&mut self, t: &Geometry) -> Result<(), String> {
        self.update_for(t, &[], None)
    }

    fn update_for(&mut self, t: &Geometry, layers: &[u64], type_move: Option<[i32; 2]>) -> Result<(), String> {
        let k = f64::from(self.factor);
        let mut params = json!({"target": t.target, "rect": t.rect.map(|v| v / k), "interpolation": t.interpolation});
        if !layers.is_empty() {
            params["layers"] = json!(layers);
        } else if let Some(layer) = self.layer {
            params["layer"] = json!(layer.0);
        }
        let command = if let Some(warp) = &t.warp {
            let mut warp = warp.clone();
            warp.bounds = warp.bounds.map(|v| v / k);
            warp.mesh = warp.mesh.map(|m| m.map_points(|p| [p[0] / k, p[1] / k]));
            if warp.style == photocraft_geom::warp::WarpStyle::Cylinder {
                // The engine rebuilds this mesh from its silhouettes. Only those four
                // document-space coordinates scale; the depth and wrap values are ratios.
                for value in warp.values.iter_mut().take(4) {
                    *value /= k;
                }
            }
            if let Some(by) = type_move {
                params["move"] = json!(by);
            }
            params["warp"] = json!(warp);
            "edit.transform.warp"
        } else {
            params["quad"] = json!(t.quad.map(|p| p.map(|v| v / k)));
            "edit.transform"
        };
        if self.geometry == params {
            return self.failed.clone().map_or(Ok(()), Err);
        }
        let mut session = photocraft_engine::Session::new();
        if let Some(source) = &self.linked_source {
            // Warp reads the outline rule separately from the sampling parameter.
            session.prefs.edit(|prefs| prefs.general.image_interpolation = source.interpolation);
            session.authorize = source.authorize;
        }
        // This is the preview of an already open box, including when its host was hidden during the edit.
        session.committing_warp_box = true;
        session.transform_proxy_factor = self.factor;
        session.tools.background = self.background;
        session.add_document((*self.base).clone(), self.linked_source.as_ref().and_then(|source| source.path.clone()));
        if let Some(layer) = self.layer {
            session.select_layer(layer).map_err(|e| e.to_string())?;
        }
        if let Err(error) = session.execute(command, params.clone()) {
            // Invalid geometry is stable for this captured source. An allocation or other
            // transient failure must remain retryable when memory becomes available.
            let stable = matches!(&error, photocraft_engine::EngineError::BadParams { .. });
            let error = error.to_string();
            if stable {
                self.geometry = params;
                self.failed = Some(error.clone());
            }
            return Err(error);
        }
        self.shown = session.active().ok_or("no channel preview document")?.doc.clone();
        self.geometry = params;
        self.failed = None;
        self.gpu_geometry = None;
        for entry in self.textures.values_mut() {
            entry.view = None;
        }
        Ok(())
    }

    /// Composite the captured pixels through the current eyes without changing the source.
    fn image(
        &self,
        view: &ChannelView,
        look: crate::channel_view::Look,
        display: Option<&photocraft_engine::display_color::CanvasDisplay>,
        screen: &crate::channel_view::Screen,
    ) -> ColorImage {
        let size = [self.shown.size.width.div_ceil(self.display_factor) as usize, self.shown.size.height.div_ceil(self.display_factor) as usize];
        let overlay = match crate::channel_view::render_for_display_bounded(&self.shown, view, self.shown.bounds(), self.display_factor, look, display, screen)
        {
            // Solo/partial colour views already contain the opaque composite. Do not render it twice.
            Some(pixels) if pixels.iter().all(|p| p.a() == 255) => {
                return ColorImage::new(size, pixels);
            }
            overlay => overlay,
        };
        let buffer = if self.display_factor == 1 { photocraft_compose::flatten(&self.shown) } else { sampled_composite(&self.shown, self.display_factor) };
        let mut image = crate::canvas::display_image(display, &buffer);
        if let Some(overlay) = overlay {
            crate::channel_view::blend_overlay(&mut image.pixels, overlay);
        }
        image
    }
}

/// A dense proxy of a sparse surface can traverse an enormous empty bounding rectangle.
/// Keep those sources sparse and resample only the selected native region; reduce their
/// displayed image separately. Ordinary captures retain their existing proxy path.
pub(crate) fn preview_scales(doc: &Document, reduced: bool, native_geometry: bool) -> Result<(u32, u32), String> {
    let factor = if photocraft_compose::proxy::proxy_faithful(doc) { crate::proxy::preview_factor(doc, reduced) } else { 1 };
    let mut sparse = false;
    doc.for_each_surface(|surface| {
        if !sparse && photocraft_engine::channel_transform::validate_area(photocraft_compose::bounds::content_bounds(surface)).is_err() {
            sparse = true;
        }
    });
    // A small mark on an otherwise empty canvas still needs a full display
    // buffer. Check the actual preview dimensions before any dense allocation.
    let width = doc.size.width.div_ceil(factor);
    let height = doc.size.height.div_ceil(factor);
    let fits = |w: u32, h: u32| w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 100_000_000 && u64::from(w) * 16 <= 16 << 20;
    if !sparse && (!native_geometry || factor == 1) && fits(width, height) {
        return Ok((factor, 1));
    }
    // Band compositing bounds row storage independently from the sparse source's extent.
    if !fits(doc.size.width, doc.size.height) {
        return Err("Could not transform: the sparse preview canvas exceeds its working area limit".into());
    }
    // render_bands rounds upward to full render tiles, even on very wide canvases.
    let rows = (photocraft_compose::band_rows_for(doc.size.width, 1) as u64).min(u64::from(doc.size.height));
    if u64::from(doc.size.width).saturating_mul(rows).saturating_mul(16) > 64 << 20 {
        return Err("Could not transform: the sparse preview band exceeds its memory limit".into());
    }
    let display = crate::proxy::preview_factor(doc, reduced).max(doc.size.width.div_ceil(4096)).max(doc.size.height.div_ceil(4096));
    if !reduced && doc.size.area().saturating_mul(20) > 512 << 20 {
        return Err("Could not transform: the sparse preview exceeds its memory limit; enable Low Resolution Previews".into());
    }
    Ok((1, if reduced { display } else { 1 }))
}

/// Sample the native composite in bounded bands without materializing the native canvas.
fn sampled_composite(doc: &Document, factor: u32) -> photocraft_compose::Buffer {
    let bounds = doc.bounds();
    let width = bounds.width().div_ceil(factor);
    let height = bounds.height().div_ceil(factor);
    let mut out = photocraft_compose::Buffer::transparent(photocraft_geom::Rect::new(0, 0, width as i32, height as i32));
    let step = factor as i32;
    let _ = photocraft_compose::render_bands(doc, bounds, 1, |band| -> Result<(), std::convert::Infallible> {
        let first = band.rect.y0 + (bounds.y0 - band.rect.y0).rem_euclid(step);
        for y in (first..band.rect.y1).step_by(factor as usize) {
            for x in (bounds.x0..bounds.x1).step_by(factor as usize) {
                let index = ((y - bounds.y0) / step) as usize * width as usize + ((x - bounds.x0) / step) as usize;
                let native_index = (y - band.rect.y0) as usize * band.rect.width() as usize + (x - band.rect.x0) as usize;
                if let (Some(pixel), Some(native)) = (out.px.get_mut(index), band.px.get(native_index)) {
                    *pixel = *native;
                }
            }
        }
        Ok(())
    });
    out
}

/// Keep uploads within the renderer's limit, including very long, narrow documents.
fn limit_image(image: ColorImage, max_side: usize) -> ColorImage {
    let k = image.size.into_iter().max().unwrap_or(1).div_ceil(max_side.max(1)).max(1);
    if k == 1 {
        return image;
    }
    let size = image.size.map(|v| v.div_ceil(k));
    let pixels = image.pixels.chunks(image.size[0].max(1)).step_by(k).flat_map(|row| row.iter().step_by(k).copied()).collect();
    ColorImage::new(size, pixels)
}

/// Paints the cached composited preview through the shared canvas placement, including view rotation and aspect.
pub(crate) fn paint(texture: egui::TextureId, size: [u32; 2]) -> craft::ui::canvas::AppPaint<'static, craft::behavior::CanvasView> {
    craft::ui::canvas::AppPaint::new(move |painter, view: craft::behavior::CanvasView| {
        let mut mesh = egui::Mesh::with_texture(texture);
        for ([x, y], uv) in
            [([0.0, 0.0], [0.0, 0.0]), ([size[0] as f64, 0.0], [1.0, 0.0]), ([size[0] as f64, size[1] as f64], [1.0, 1.0]), ([0.0, size[1] as f64], [0.0, 1.0])]
        {
            mesh.vertices.push(egui::epaint::Vertex {
                pos: view.to_screen(craft::behavior::kurbo::Point::new(x, y)),
                uv: egui::pos2(uv[0], uv[1]),
                color: Color32::WHITE,
            });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.painter.add(egui::Shape::mesh(mesh));
    })
}

/// Free device-owned captures on fallback or renderer replacement. The immutable source and
/// CPU textures stay valid, so the transform can continue and recapture on a recovered GPU.
pub(crate) fn release_gpu(app: &mut PhotocraftApp) {
    if let Some(preview) = app.transform_preview.as_mut().and_then(|p| p.channel.as_mut()) {
        preview.gpu = None;
        preview.gpu_attempted = false;
    }
}

/// The ordinary canvas can also show the active layer mask implicitly
/// when Composite is targeted and every colour and alpha eye is off.
fn mask_view(st: &photocraft_engine::DocState) -> Option<photocraft_engine::mask_view_cmds::LayerMaskView> {
    use photocraft_engine::mask_view_cmds::{LayerMaskView, MaskViewMode};
    st.channel_view.layer_mask.or_else(|| {
        st.channel_view.fallback_layer_mask(&st.doc, st.active_layer)?;
        Some(LayerMaskView { layer: st.active_layer?, mode: MaskViewMode::Gray, filter: false })
    })
}

/// A linked mask view replaces the ordinary moving RGB overlay, including
/// when a preview cannot be allocated and the static mask must stay visible.
pub(super) fn linked_mask_layer(app: &PhotocraftApp, idx: usize) -> Option<LayerId> {
    let st = app.session.documents().get(idx)?;
    let transform = app.ui.transform.as_ref()?;
    let view = mask_view(st)?;
    let pv = app.transform_preview.as_ref()?;
    if app.session.active_index() != Some(idx)
        || st.doc.id != pv.doc.id
        || pv.channel.is_some()
        || view.filter
        || view.layer.0 != transform.layer
        || transform.target.is_some()
        || transform.selection
        || transform.path.is_some()
        || transform.content_aware.is_some()
        || crate::frame_tool::frame_transform(transform)
        || !st.doc.layer(view.layer)?.mask.as_ref()?.linked
    {
        return None;
    }
    Some(view.layer)
}

/// Capture a viewed linked mask lazily. Ordinary layer boxes without a mask
/// view continue to use their existing canvas renderer.
fn texture_geometry(app: &mut PhotocraftApp, idx: usize) -> Option<Geometry> {
    if app.session.active_index() != Some(idx) {
        return None;
    }
    let pv = app.transform_preview.as_ref()?;
    let st = app.session.documents().get(idx)?;
    let transform = app.ui.transform.as_ref()?;
    if st.doc.id != pv.doc.id {
        return None;
    }
    // Ordinary transforms draw the moving texels directly. When a linked
    // mask is shown in gray or as a tint, composite the moved layer and mask
    // together instead of painting RGB over the original mask.
    let linked = pv.channel.is_none();
    if linked {
        let layer = linked_mask_layer(app, idx)?;
        let reduced = crate::proxy::reduced_previews(app);
        let source = LinkedSource {
            revision: st.revision,
            interpolation: app.session.prefs().general.image_interpolation,
            reduced,
            path: st.link_path().map(str::to_owned),
            authorize: crate::transform_tool::source_authorization(app),
        };
        let background = app.session.tools.background;
        if pv.linked_mask_view.as_ref().is_none_or(|p| p.linked_source.as_ref().is_none_or(|old| !old.matches(&source)) || p.background != background) {
            // Proxy documents scale cached pixels but retain native shape, type and
            // Smart Object coordinates. Transform those at source size and sample
            // the display afterwards, including when a group contains such layers.
            let native_geometry = std::iter::once(layer)
                .chain(transform.layers.iter().copied().map(LayerId))
                .any(|id| st.doc.layer(id).is_some_and(|l| !matches!(l.content, photocraft_doc::LayerContent::Raster(_))));
            let mut preview = Preview::capture(&st.doc, Some(layer), background, reduced, native_geometry).ok()?;
            // Only the proxy is composited. A small layer may sit on a much
            // larger canvas than the native dense working-area limit.
            photocraft_engine::channel_transform::validate_area(preview.base.bounds()).ok()?;
            preview.linked_source = Some(source);
            app.transform_preview.as_mut()?.linked_mask_view = Some(Box::new(preview));
        }
    } else if let Some(channel) = pv.channel.as_ref()
        && transform.target.as_ref().is_some_and(|target| target == "mask")
        && !Arc::ptr_eq(&channel.native, &st.doc)
    {
        // Warp and partial channel views use the isolated renderer even for a live mask.
        // A newly visible layer may require a different proxy scale.
        let preview = Preview::capture(&st.doc, channel.layer, channel.background, crate::proxy::reduced_previews(app), false).ok()?;
        app.transform_preview.as_mut()?.channel = Some(Box::new(preview));
    }
    let mut geometry = Geometry::of(transform);
    geometry.warp = geometry.warp.or_else(|| crate::transform_tool::held_warp(transform, app.transform_preview.as_ref()?));
    if linked {
        if let Some(warp) = &geometry.warp {
            geometry.rect = warp.bounds;
        } else if transform.placed.is_some() {
            (geometry.rect, geometry.quad) = transform.doc_map()?.geometry();
        }
    }
    Some(geometry)
}

/// Current preview texture: the eyes affect rendering only, never the captured source or target.
pub(crate) fn texture(app: &mut PhotocraftApp, ctx: &egui::Context, idx: usize, output: Option<u32>) -> Option<egui::TextureId> {
    let geometry = texture_geometry(app, idx)?;
    let st = app.session.documents().get(idx)?;
    let (display, display_key) = crate::canvas::canvas_display(app, &st.doc, output);
    let transform = app.ui.transform.as_ref()?;
    let linked = app.transform_preview.as_ref()?.channel.is_none();
    let t = &geometry;
    let mut view = st.channel_view.clone();
    if linked {
        view.layer_mask = mask_view(st);
    }
    let gray = crate::channel_view::GrayRamp::for_view(app, &st.doc, &view, output);
    let pv = app.transform_preview.as_mut()?;
    let preview = pv.channel.as_mut().or(pv.linked_mask_view.as_mut())?;
    let look = crate::channel_view::Look::of(&app.session, st);
    let in_color = look.in_color;
    // Colour mixing is performed on the native layer, before any display conversion. Other
    // modes/stacks and non-identity monitor transforms retain the CPU compositor oracle.
    let fast_view = display.as_ref().is_none_or(|d| d.transform.is_none())
        && view.shown_layer_mask(&preview.base).is_none()
        && (0..preview.base.channels.len()).all(|i| !view.alpha_shown(i))
        && (preview.base.quick_mask.is_none() || view.quick_mask_hidden);
    // Only isolated channels have a scalar source budget. The ordinary
    // layer command checks its own geometry and memory limits below.
    let mut refused = if linked { None } else { preview.check_native(t).err() };
    if let Some(error) = &mut refused
        && let Some(last) = preview.gpu_geometry.take()
        && let Err(replay) = preview.update(&last)
    {
        preview.gpu_geometry = Some(last);
        *error = format!("{error}; could not restore the last preview: {replay}");
    }
    if refused.is_none()
        && let Some(gpu) = &app.gpu
        && gpu.health().is_ok()
        && fast_view
        && photocraft_engine::channel_transform::is_color(&json!({"target":t.target}))
    {
        if !preview.gpu_attempted {
            let generation = photocraft_raster::spill::read_error_generation();
            preview.gpu = crate::channel_transform_gpu::Preview::new(gpu, &preview.base, preview.layer, preview.background);
            preview.gpu_attempted = preview.gpu.is_some()
                || (!crate::channel_transform_gpu::validation_pending(gpu)
                    && photocraft_engine::channel_transform::check_capture(&preview.base, generation).is_ok());
        }
        let texture = preview.gpu.as_mut().and_then(|g| g.texture(t, &view, in_color, display.as_ref().is_some_and(|d| d.encode_srgb), preview.factor));
        if preview.gpu.as_ref().is_some_and(crate::channel_transform_gpu::Preview::allocation_failed) {
            preview.gpu = None;
        }
        if let Some(tex) = texture {
            // Ordinary GPU dragging avoids CPU resampling. After a refusal, the geometry
            // must pass the oracle before showing the GPU result or clearing its error.
            if preview.reported_error.is_some() {
                match preview.update(t) {
                    Ok(()) => preview.recovered(&mut app.ui.status, &mut app.ui.status_error),
                    Err(error) => refused = Some(error),
                }
            }
            if refused.is_none() {
                preview.gpu_geometry = Some(t.clone());
                return Some(tex);
            }
        }
    }
    // Reuse a failure already checked above; transient failures must not extract twice in a frame.
    let updated = match refused {
        Some(error) => Err(error),
        None if linked => preview.update_for(t, &transform.layers, transform.session.warp().and_then(crate::state::SessionWarp::type_move)),
        None => preview.update(t),
    };
    if let Err(error) = updated {
        preview.reported_error = Some(error.clone());
        app.ui.status = error;
        app.ui.status_error = true;
        // A refused commit keeps the box open. Its last valid pixels still follow the
        // current eyes and display profile, even while this geometry cannot be resampled.
    } else {
        preview.recovered(&mut app.ui.status, &mut app.ui.status_error);
    }
    let inks = crate::channel_view::prints_inks(&preview.shown, &view);
    let screen_key = if inks { crate::channel_view::Screen::key(app.session.color(), &preview.shown, output) } else { 0 };
    let gray_key = gray.as_ref().map_or(0, |ramp| ramp.key());
    let key = (view.clone(), look, display_key ^ screen_key.rotate_left(17) ^ gray_key);
    if preview.shown.scratch_health().is_ok() && preview.textures.get(&output).is_none_or(|entry| entry.view.as_ref() != Some(&key)) {
        let generation = photocraft_raster::spill::read_error_generation();
        let screen = if inks { crate::channel_view::Screen::of(app.session.color(), &preview.shown, output) } else { crate::channel_view::Screen::default() };
        let bounds = preview.shown.bounds();
        let factor = preview.display_factor;
        let image = match gray.and_then(|ramp| ramp.pixels(&preview.shown, &view, bounds, factor)) {
            Some(pixels) => ColorImage::new([bounds.width().div_ceil(factor) as usize, bounds.height().div_ceil(factor) as usize], pixels),
            None => preview.image(&view, look, display.as_deref(), &screen),
        };
        let image = limit_image(image, ctx.input(|i| i.max_texture_side));
        // Match the ordinary canvas at native resolution. A proxy, sparse display reduction
        // or renderer-limited upload still needs filtered magnification of its reduced texels.
        let full_resolution = image.size == [preview.native.size.width as usize, preview.native.size.height as usize];
        let options = super::textures::canvas_texture_options(if full_resolution { 1 } else { 2 });
        let view = photocraft_engine::channel_transform::check_capture(&preview.shown, generation).is_ok().then_some(key);
        match preview.textures.get_mut(&output) {
            Some(entry) => {
                entry.texture.set(image, options);
                entry.view = view;
            }
            None => {
                let texture = ctx.load_texture(format!("channel-transform-{}-{:?}", t.session, output), image, options);
                preview.textures.insert(output, CpuTexture { view, texture });
            }
        }
    }
    // Keep the previous image while its source is unreadable. Re-compositing it on
    // every pointer frame would retry all failed display tiles outside the bounded
    // retry gate above. A window with no previous image gets a transparent placeholder.
    preview.textures.entry(output).or_insert_with(|| CpuTexture {
        view: None,
        texture: ctx.load_texture(
            format!("channel-transform-{}-{:?}", t.session, output),
            ColorImage::new([1, 1], vec![Color32::TRANSPARENT]),
            TextureOptions::LINEAR,
        ),
    });
    if preview.retry_after > 0.0 || [&preview.native, &preview.base, &preview.shown].iter().any(|doc| doc.scratch_health().is_err()) {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
    preview.textures.get(&output).map(|entry| entry.texture.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{Color, ColorMode, SampleType};
    use photocraft_doc::{LayerMask, Size};
    use photocraft_engine::{Session, channel_cmds::ChannelTarget};
    use photocraft_geom::{
        Rect,
        warp::{BezierMesh, Warp},
    };

    fn gpu_oracle_document(depth: SampleType, selection: usize) -> Document {
        let mut doc = Document::with_background("GPU oracle", Size::new(32, 24), ColorMode::Rgb, depth, Color::WHITE);
        doc.layers[0].opacity = 0.7;
        let s = doc.layers[0].surface_mut().unwrap();
        for y in 0..24 {
            for x in 0..32 {
                s.write_pixel(x, y, &[0.1 + x as f32 / 40.0, 0.1 + y as f32 / 32.0, 0.3, 0.75]);
            }
        }
        if depth == SampleType::F32 {
            s.fill_rect(Rect::new(10, 8, 14, 12), &[2.0, -0.2, 0.4, 0.8]);
        }
        if selection == 1 {
            let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
            sel.fill_rect(Rect::new(4, 4, 24, 20), &[0.5]);
            sel.fill_rect(Rect::new(8, 8, 20, 16), &[1.0]);
            doc.selection = Some(sel);
        }
        if selection == 2 {
            let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            sel.fill_rect(doc.bounds(), &[1.0]);
            doc.selection = Some(sel);
        }
        doc
    }

    pub(super) fn app() -> Box<PhotocraftApp> {
        let mut session = Session::new();
        let mut doc = Document::with_background("channel preview", Size::new(32, 24), ColorMode::Rgb, SampleType::F32, Color::WHITE);
        let s = doc.layers[0].surface_mut().unwrap();
        s.fill_rect(Rect::new(0, 0, 32, 24), &[0.2, 0.4, 0.6, 0.75]);
        s.fill_rect(Rect::new(4, 4, 16, 16), &[0.8, 0.1, 0.3, 0.5]);
        session.add_document(doc, None);
        let mut app = PhotocraftApp::new(session, crate::Services::default());
        app.sync_views();
        app
    }

    #[test]
    fn solo_alpha_transform_uses_the_same_working_gray_as_the_canvas() {
        let mut a = PhotocraftApp::new(Session::new(), crate::Services::default());
        a.run("file.new", json!({"width":16,"height":16})).unwrap();
        a.run("channel.new", json!({})).unwrap();
        a.run("channel.target", json!({"channel":0})).unwrap();
        a.session
            .edit("levels", |doc, _| {
                let b = doc.bounds();
                doc.channels[0].surface.fill_rect(b, &[0.5]);
                Ok(())
            })
            .unwrap();
        let ctx = egui::Context::default();
        let mut tones = Vec::new();
        for gray in ["dot-gain-20-compat", "gray-gamma-2.2"] {
            a.run("edit.colorSettings", json!({"workingGray":gray,"monitorProfile":"srgb"})).unwrap();
            let doc = a.session.active().unwrap().doc.clone();
            let expected = crate::channel_view::Overlay::of(&a, 0, &doc, None).unwrap().render(&doc, doc.bounds(), 1).unwrap();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            let id = texture(&mut a, &ctx, 0, None).unwrap();
            let mut delta = ctx.tex_manager().write().take_delta();
            let egui::ImageData::Color(image) = &delta.set.get(&id).unwrap()[0].image;
            assert_eq!(image.pixels, expected);
            tones.push(expected[0]);
            delta.clear();
            crate::transform_tool::cancel(&mut a);
        }
        assert_ne!(tones[0], tones[1]);
    }

    #[test]
    fn cpu_preview_keeps_each_window_display_profile_and_texture() {
        use photocraft_engine::color_cmds::resolve_profile;
        use photocraft_engine::display_color::Display;

        let mut a = app();
        let icc = |id: &str| Some(resolve_profile(id, None, None).unwrap().to_bytes());
        a.session.color_mut().set_displays(Ok(vec![
            Display { id: 1, name: "sRGB".into(), frame: [0.0, 0.0, 100.0, 100.0], profile_name: None, icc: icc("srgb") },
            Display { id: 4, name: "Display P3".into(), frame: [100.0, 0.0, 100.0, 100.0], profile_name: None, icc: icc("display-p3") },
        ]));
        a.session.color_mut().main_display = Some(1);
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
        assert_eq!(a.session.active().unwrap().channel_view.visible_colors(3), 3);
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        let doc = a.session.active().unwrap().doc.clone();
        let (display_a, key_a) = crate::canvas::canvas_display(&a, &doc, Some(1));
        let (display_b, key_b) = crate::canvas::canvas_display(&a, &doc, Some(4));
        assert_ne!(key_a, key_b);

        let tex_a = texture(&mut a, &ctx, 0, Some(1)).unwrap();
        let tex_b = texture(&mut a, &ctx, 0, Some(4)).unwrap();
        assert_ne!(tex_a, tex_b, "simultaneous windows keep separate display pixels");
        let mut delta = ctx.tex_manager().write().take_delta();
        let image = |id| {
            let egui::ImageData::Color(image) = &delta.set.get(&id).unwrap()[0].image;
            image.pixels.clone()
        };
        let pixels_a = image(tex_a);
        let pixels_b = image(tex_b);
        delta.clear();
        let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
        let view = &a.session.active().unwrap().channel_view;
        assert_eq!(pixels_a, preview.image(view, crate::channel_view::Look::default(), display_a.as_deref(), &crate::channel_view::Screen::default()).pixels);
        assert_eq!(pixels_b, preview.image(view, crate::channel_view::Look::default(), display_b.as_deref(), &crate::channel_view::Screen::default()).pixels);
        assert_ne!(pixels_a, pixels_b, "the two monitor profiles produce different preview colours");

        assert_eq!(texture(&mut a, &ctx, 0, Some(1)), Some(tex_a));
        assert_eq!(texture(&mut a, &ctx, 0, Some(4)), Some(tex_b));
        let mut idle = ctx.tex_manager().write().take_delta();
        assert!(idle.set.is_empty(), "steady previews need no new upload");
        idle.clear();

        crate::channel_transform_preview::edit(&mut a, |transform| {
            transform.quad = transform.quad.map(|[x, y]| [x + 2.0, y]);
        });
        assert_eq!(texture(&mut a, &ctx, 0, Some(1)), Some(tex_a));
        assert_eq!(texture(&mut a, &ctx, 0, Some(4)), Some(tex_b));
        let mut changed = ctx.tex_manager().write().take_delta();
        assert!(changed.set.contains_key(&tex_a) && changed.set.contains_key(&tex_b), "geometry changes refresh both windows in place");
        changed.clear();
        crate::transform_tool::cancel(&mut a);
    }

    #[test]
    fn tinted_solo_channel_preview_uses_each_window_display_profile() {
        use photocraft_engine::color_cmds::resolve_profile;
        use photocraft_engine::display_color::Display;

        let mut a = app();
        let icc = |id: &str| Some(resolve_profile(id, None, None).unwrap().to_bytes());
        a.session.color_mut().set_displays(Ok(vec![
            Display { id: 1, name: "sRGB".into(), frame: [0.0, 0.0, 100.0, 100.0], profile_name: None, icc: icc("srgb") },
            Display { id: 4, name: "Display P3".into(), frame: [100.0, 0.0, 100.0, 100.0], profile_name: None, icc: icc("display-p3") },
        ]));
        a.session.color_mut().main_display = Some(1);
        a.run("prefs.set", json!({"values":{"interface.showChannelsInColor":true}})).unwrap();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        assert_eq!(a.session.active().unwrap().channel_view.visible_colors(3), 1);
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        let doc = a.session.active().unwrap().doc.clone();
        let (srgb, _) = crate::canvas::canvas_display(&a, &doc, Some(1));
        let (p3, _) = crate::canvas::canvas_display(&a, &doc, Some(4));
        assert!(srgb.as_ref().unwrap().is_identity());
        assert!(!p3.as_ref().unwrap().is_identity());
        let srgb_tex = texture(&mut a, &ctx, 0, Some(1)).unwrap();
        let p3_tex = texture(&mut a, &ctx, 0, Some(4)).unwrap();
        let mut delta = ctx.tex_manager().write().take_delta();
        let image = |id| {
            let egui::ImageData::Color(image) = &delta.set.get(&id).unwrap()[0].image;
            image.pixels.clone()
        };
        let srgb_pixels = image(srgb_tex);
        let p3_pixels = image(p3_tex);
        delta.clear();
        let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
        let view = &a.session.active().unwrap().channel_view;
        let source = crate::channel_view::render(
            &preview.shown,
            view,
            preview.shown.bounds(),
            1,
            crate::channel_view::Look { in_color: true, ..crate::channel_view::Look::default() },
            preview.layer,
        )
        .unwrap();
        assert_eq!(srgb_pixels, source);
        assert_ne!(p3_pixels, source, "a tinted solo channel must change for another monitor profile");
        let buffer = photocraft_compose::Buffer {
            rect: preview.shown.bounds(),
            px: source.iter().map(|pixel| pixel.to_array().map(|component| f32::from(component) / 255.0)).collect(),
        };
        assert_eq!(p3_pixels, crate::canvas::display_image(p3.as_deref(), &buffer).pixels);
        crate::transform_tool::cancel(&mut a);
    }

    #[test]
    fn linear_solo_channel_preview_keeps_dark_detail() {
        let mut doc = Document::with_background("linear shadow", Size::new(4, 4), ColorMode::Rgb, SampleType::F32, Color::rgb(0.001, 0.002, 0.003));
        doc.icc_profile = Some(craft::cms::Builtin::LinearSrgb.profile().to_bytes());
        let mut session = Session::new();
        session.add_document(doc, None);
        let mut a = PhotocraftApp::new(session, crate::Services::default());
        a.sync_views();
        a.run("prefs.set", json!({"values":{"interface.showChannelsInColor":true}})).unwrap();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        let doc = a.session.active().unwrap().doc.clone();
        let (display, _) = crate::canvas::canvas_display(&a, &doc, None);
        assert!(display.as_ref().unwrap().encode_srgb);
        let tex = texture(&mut a, &ctx, 0, None).unwrap();
        let mut delta = ctx.tex_manager().write().take_delta();
        let egui::ImageData::Color(image) = &delta.set.get(&tex).unwrap()[0].image;
        let green = image.pixels[0].g();
        assert!(green > 1, "encoding precedes 8-bit quantization of a 0.002 linear sample: {green}");
        delta.clear();
        crate::transform_tool::cancel(&mut a);
    }

    #[test]
    fn isolated_transform_captures_the_selection_after_a_type_mask_commit() {
        for hidden in [false, true] {
            let mut a = app();
            a.run("channel.new", json!({"name":"saved"})).unwrap();
            a.run("channel.target", json!({"channel":"saved"})).unwrap();
            let text = a.run("type.create", json!({"text":"I","size":10,"x":5,"y":16})).unwrap()["layer"].as_u64().unwrap();
            let ctx = a.ctx().clone();
            crate::type_tool::edit_active(&mut a, &ctx).unwrap();
            let ed = a.ui.text_edit.as_mut().unwrap();
            ed.mask = true;
            ed.created = true;
            if hidden {
                a.run("channel.setVisible", json!({"channel":"saved","visible":false})).unwrap();
            }
            let before = a.session.active().unwrap().doc.clone();
            let result = crate::transform_tool::begin(&mut a, &egui::Context::default());
            if hidden {
                assert!(result.unwrap_err().contains(photocraft_engine::channel_transform::HIDDEN));
                assert!(a.ui.text_edit.is_some());
                assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
            } else {
                result.unwrap();
                let doc = &a.session.active().unwrap().doc;
                assert!(a.ui.text_edit.is_none());
                assert!(doc.layer(LayerId(text)).is_none());
                assert!(doc.selection.is_some());
                let preview = a.transform_preview.as_ref().unwrap();
                assert!(Arc::ptr_eq(&preview.doc, doc));
                let b = doc.selection.as_ref().unwrap().content_bounds();
                assert_eq!(a.ui.transform.as_ref().unwrap().rect_array(), [b.x0, b.y0, b.x1, b.y1].map(f64::from));
            }
        }
    }

    #[test]
    fn invalid_preview_geometry_is_cached_until_the_geometry_changes() {
        let mut a = app();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
        let st = a.session.active().unwrap();
        let mut preview = Preview::new(&st.doc, st.active_layer, [1.0; 4], false).unwrap();
        let mut t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
        let valid = t.clone();
        let [x0, y0, x1, y1] = t.rect;
        let (w, h) = (x1 - x0, y1 - y0);
        t.quad = [[x0, y0], [x0 + 3.0 * w, y0], [x0 + 0.6 * w, y0 + 0.6 * h], [x0, y0 + 3.0 * h]];
        let shown = preview.shown.clone();
        let error = preview.update(&t).unwrap_err();
        assert!(error.contains("perspective horizon"), "{error}");
        assert!(preview.failed.is_some() || preview.checked.as_ref().is_some_and(|(_, _, result)| result.is_err()));
        assert_eq!(preview.update(&t), Err(error));
        assert!(Arc::ptr_eq(&shown, &preview.shown));
        preview.update(&valid).unwrap();
        assert!(preview.failed.is_none());
        assert!(!Arc::ptr_eq(&shown, &preview.shown));
        crate::transform_tool::cancel(&mut a);
    }

    #[test]
    fn layer_style_cannot_implicitly_finish_an_isolated_channel_transform() {
        let mut a = app();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        let before = a.session.active().unwrap().doc.clone();
        let history = a.session.active().unwrap().history.entries();
        let captured = a.ui.transform.clone();
        assert!(crate::layer_style::open(&mut a, Some("dropShadow")).is_none());
        assert!(a.ui.status.contains(photocraft_engine::channel_transform::LOCKED));
        assert_eq!(a.ui.transform, captured);
        assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
        assert_eq!(a.session.active().unwrap().history.entries(), history);
        assert!(photocraft_engine::channel_transform::locked(&a.session));
        crate::transform_tool::cancel(&mut a);
        assert!(crate::layer_style::open(&mut a, Some("dropShadow")).is_some());
    }

    #[test]
    fn new_layer_prechecks_never_apply_an_isolated_channel_transform() {
        let mut a = app();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        crate::channel_transform_preview::edit(&mut a, |t| {
            t.quad = t.quad.map(|[x, y]| [x + 3.0, y + 2.0]);
        });
        let captured = a.ui.transform.clone();
        let before = a.session.active().unwrap().doc.clone();
        let history = a.session.active().unwrap().history.past_len();
        for id in photocraft_engine::PRECHECKED {
            assert!(a.run(id, json!({})).unwrap_err().contains(photocraft_engine::channel_transform::LOCKED), "{id}");
            assert_eq!(a.ui.transform, captured);
            assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
            assert_eq!(a.session.active().unwrap().history.past_len(), history);
            assert!(photocraft_engine::channel_transform::locked(&a.session));
        }
        a.run("channel.setVisible", json!({"channel":"green","visible":false})).unwrap();
        assert_eq!(a.ui.transform, captured);
        crate::transform_tool::cancel(&mut a);
        assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
        assert!(!a.session.active().unwrap().channel_view.color_visible(1));
        assert!(!photocraft_engine::channel_transform::locked(&a.session));
    }

    #[test]
    fn narrow_preview_obeys_texture_limit() {
        let image = ColorImage::new([9000, 2], vec![Color32::WHITE; 18000]);
        let result = limit_image(image, 4096);
        assert_eq!(result.size, [3000, 1]);
        assert_eq!(result.pixels.len(), 3000);
    }

    #[test]
    fn visible_mask_overlay_never_overrides_the_channels_colour_target() {
        for warp in [false, true] {
            let mut a = app();
            a.run("layer.layerMask.revealAll", json!({})).unwrap();
            a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
            a.run("channel.target", json!({"channel":"green"})).unwrap();
            a.ui.mask_target = true; // A Layers thumbnail or a stale UI target must not win.
            let before = a.session.active().unwrap().doc.clone();
            let view = a.session.active().unwrap().channel_view.clone();
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            assert_eq!(a.ui.transform.as_ref().unwrap().target, Some(json!({"color":1})));
            assert_eq!(a.session.active().unwrap().channel_view, view);
            let mut t = crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = t.quad.map(|[x, y]| [x + 3.0, y]);
            });
            if warp {
                t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 3.0, p[1]]), t.rect));
            }
            crate::channel_transform_preview::edit(&mut a, |state| *state = t.clone());
            let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
            let pv = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
            pv.update(&t).unwrap();
            let shown = pv.shown.clone();
            crate::transform_tool::commit(&mut a);
            assert!(!a.ui.status_error, "{}", a.ui.status);
            let after = &a.session.active().unwrap().doc;
            assert_eq!(after.layers[0].mask, before.layers[0].mask);
            assert_eq!(after.layers, shown.layers);
            assert_ne!(after.layers[0].surface(), before.layers[0].surface());
            for y in 0..24 {
                for x in 0..32 {
                    for k in [0, 2, 3] {
                        assert_eq!(after.layers[0].surface().unwrap().sample_channel(x, y, k), before.layers[0].surface().unwrap().sample_channel(x, y, k));
                    }
                }
            }
        }
    }

    #[test]
    fn bicubic_variants_preview_and_commit_the_same_isolated_channel_set() {
        let mut results = Vec::new();
        for method in ["bicubic", "bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
            let mut session = Session::new();
            session.add_document(gpu_oracle_document(SampleType::U16, 1), None);
            let mut a = PhotocraftApp::new(session, crate::Services::default());
            a.run("channel.target", json!({"colors":[0,1]})).unwrap();
            let before = a.session.active().unwrap().doc.clone();
            crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
            edit(&mut a, |t| {
                t.interpolation = method.into();
                t.quad = t.quad.map(|[x, y]| [x * 1.5 + 2.0, y * 0.7 + 1.0]);
            });

            let t = Geometry::of(a.ui.transform.as_ref().unwrap());
            assert_eq!(t.interpolation, method);
            let preview = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
            preview.update(&t).unwrap();
            let shown = preview.shown.clone();
            crate::transform_tool::commit(&mut a);
            assert!(!a.ui.status_error, "{}", a.ui.status);

            let after = &a.session.active().unwrap().doc;
            assert_eq!(after.layers, shown.layers, "{method}");
            assert_eq!(after.selection, shown.selection, "{method}");
            let source = before.layers[0].surface().unwrap();
            let output = after.layers[0].surface().unwrap();
            for y in 0..24 {
                for x in 0..32 {
                    for channel in [2, 3] {
                        assert_eq!(source.sample_channel(x, y, channel), output.sample_channel(x, y, channel), "{method}");
                    }
                }
            }
            results.push(output.clone());
        }

        for variant in &results[1..] {
            assert_ne!(variant, &results[0], "the channel set must use the chosen variant's filter");
        }
    }

    #[test]
    fn inline_warp_grid_and_splits_work_for_every_captured_scalar_target() {
        for target in [json!("green"), json!("mask"), json!(0), json!("quickMask")] {
            let mut a = app();
            match target.as_str() {
                Some("mask") => {
                    a.run("layer.layerMask.revealAll", json!({})).unwrap();
                    a.run("layer.layerMask.linked", json!({"linked":false})).unwrap();
                }
                Some("quickMask") => {
                    a.run("select.editInQuickMaskMode", json!({"on":true})).unwrap();
                }
                _ if target == 0 => {
                    a.run("channel.new", json!({})).unwrap();
                }
                _ => {}
            }
            if target != "quickMask" {
                a.run("channel.target", json!({"channel":target})).unwrap();
            }
            if target == "mask" {
                a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
            }
            if target == 0 {
                a.session.active_mut().unwrap().set_active_layer(None);
            }
            let before = a.session.active().unwrap().doc.clone();
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            crate::transform_tool::enter_warp(&mut a, &ctx).unwrap();
            let captured = a.ui.transform.as_ref().unwrap().target.clone();
            crate::transform_tool::edit_session_warp(&mut a, "edit.transform.warpGrid", &json!({"size":3})).unwrap();
            assert_eq!(a.ui.transform.as_ref().unwrap().session.warp().unwrap().warp.mesh.as_ref().unwrap().us.len(), 4);
            for id in [
                "edit.transform.splitWarpCrosswise",
                "edit.transform.splitWarpHorizontally",
                "edit.transform.splitWarpVertically",
                "edit.transform.removeWarpSplit",
            ] {
                crate::transform_tool::edit_session_warp(&mut a, id, &json!({})).unwrap();
                assert_eq!(a.ui.transform.as_ref().unwrap().target, captured);
                assert!(a.session.active().unwrap().channel_transform.is_some());
                assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
            }
            crate::transform_tool::cancel(&mut a);
            assert!(a.session.active().unwrap().channel_transform.is_none());
        }
    }

    #[test]
    fn cmyk_preview_and_commit_share_the_embedded_background_conversion() {
        for warp in [false, true] {
            let mut session = Session::new();
            let mut doc = Document::with_background("CMYK preview", Size::new(32, 24), ColorMode::Cmyk, SampleType::F32, Color::WHITE);
            doc.icc_profile = Some(
                craft::cms::synth::cmyk_profile(&craft::cms::synth::CmykParams {
                    description: "Preview Uncoated".into(),
                    tvi: [0.26, 0.26, 0.26, 0.3],
                    grid_a2b: 5,
                    grid_b2a: 9,
                    ..Default::default()
                })
                .unwrap()
                .to_bytes(),
            );
            let bounds = doc.bounds();
            doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[0.1, 0.2, 0.3, 0.4, 1.0]);
            session.tools.background = [0.8, 0.2, 0.4, 1.0];
            let space = photocraft_compose::cmyk_space(&doc).unwrap();
            let expected =
                photocraft_color::convert::with_cmyk_space(Some(&space), || photocraft_raster::from_rgba(&doc.pixel_format(), session.tools.background))[1];
            session.add_document(doc, None);
            let mut a = PhotocraftApp::new(session, crate::Services::default());
            // App startup restores the remembered swatches; choose the fixture colour afterward.
            a.run("tools.setColors", json!({"background":[0.8,0.2,0.4,1.0]})).unwrap();
            a.run("channel.target", json!({"channel":{"color":1}})).unwrap();
            crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
            let mut t = crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = t.quad.map(|[x, y]| [x + 3.0, y]);
            });
            if warp {
                t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 3.0, p[1]]), t.rect));
            }
            crate::channel_transform_preview::edit(&mut a, |state| *state = t.clone());
            let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
            let pv = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
            pv.update(&t).unwrap();
            let shown = pv.shown.clone();
            assert!((shown.layers[0].surface().unwrap().sample_channel(0, 0, 1) - expected).abs() < 1e-5);
            crate::transform_tool::commit(&mut a);
            assert!(!a.ui.status_error, "{}", a.ui.status);
            assert_eq!(a.session.active().unwrap().doc.layers, shown.layers);
        }
    }

    #[test]
    fn implicit_selection_previews_and_commits_the_full_canvas_frame() {
        for warp in [false, true] {
            let mut a = app();
            a.session
                .edit("implicit selection", |doc, _| {
                    let mut selection = photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]);
                    selection.fill_rect(Rect::new(12, 12, 20, 16), &[0.0]);
                    doc.selection = Some(selection);
                    Ok(())
                })
                .unwrap();
            a.run("channel.target", json!({"channel":"green"})).unwrap();
            a.session.tools.background = [1.0; 4];
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            edit(&mut a, |t| {
                assert_eq!(t.rect, [0.0, 0.0, 32.0, 24.0]);
                if warp {
                    t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 4.0, p[1]]), t.rect));
                } else {
                    t.quad = t.quad.map(|[x, y]| [x + 4.0, y]);
                }
            });
            texture(&mut a, &ctx, 0, None).unwrap();
            assert!(!a.ui.status_error, "{}", a.ui.status);
            let shown = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().shown.clone();
            let green = |x, y| shown.layers[0].surface().unwrap().sample_channel(x, y, 1);
            assert!((green(1, 8) - 1.0).abs() < 0.001, "channel coverage well outside the hole moves");
            assert!((green(17, 13) - 0.4).abs() < 0.001, "the hole keeps its original pixels");
            crate::transform_tool::commit(&mut a);
            assert!(!a.ui.status_error, "{}", a.ui.status);
            let committed = &a.session.active().unwrap().doc;
            assert_eq!(committed.layers, shown.layers);
            assert_eq!(committed.selection, shown.selection);
        }
    }

    #[test]
    fn reduced_warp_preview_preserves_samples_outside_a_fractional_selection_frame() {
        let mut session = Session::new();
        let mut doc = Document::with_background("Reduced Warp", Size::new(2400, 2400), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2400, 2400), &[0.2, 0.4, 0.6, 1.0]);
        session.add_document(doc, None);
        let mut a = PhotocraftApp::new(session, crate::Services::default());
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        a.run("select.rect", json!({"x":101,"y":101,"width":100,"height":100})).unwrap();
        crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
        crate::channel_transform_preview::edit(&mut a, |t| {
            t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 4.0, p[1]]), t.rect));
        });
        let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
        let pv = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
        assert_eq!(pv.factor, 2);
        pv.update(&t).unwrap();
        let shown = pv.shown.layers[0].surface().unwrap().clone();
        let original = pv.base.layers[0].surface().unwrap();
        assert_eq!(shown.pixel(10, 10), original.pixel(10, 10));
        assert!((shown.sample_channel(51, 70, 1) - 1.0).abs() < 0.01, "vacated channel uses the captured background");
        assert!((shown.sample_channel(80, 70, 1) - 0.4).abs() < 0.01);
        crate::transform_tool::commit(&mut a);
        assert!(!a.ui.status_error, "{}", a.ui.status);
        let committed = crate::proxy::downsample(a.session.active().unwrap().doc.layers[0].surface().unwrap(), 2);
        for (x, y) in [(10, 10), (51, 70), (80, 70), (104, 70)] {
            assert_eq!(shown.pixel(x, y), committed.pixel(x, y), "proxy and full-resolution commit at ({x},{y})");
        }
    }

    #[test]
    fn quick_mask_preview_scales_once_with_the_document() {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for (size, reduced, factor) in [(Size::new(3000, 2000), false, 1), (Size::new(3000, 2000), true, 2), (Size::new(6000, 4000), true, 4)] {
                let mut doc = Document::new("Quick Mask proxy", size, ColorMode::Rgb, depth);
                let mut mask = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, depth, false));
                mask.fill_rect(Rect::new(400, 400, 800, 800), &[1.0]);
                mask.fill_rect(Rect::new(480, 480, 720, 720), &[0.5]);
                doc.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", mask));
                let original = doc.quick_mask.clone();
                let preview = Preview::new(&doc, None, [1.0; 4], reduced).unwrap();
                assert_eq!(preview.factor, factor);
                assert_eq!(preview.base.size, Size::new(size.width / factor, size.height / factor));
                let mask = &preview.base.quick_mask.as_ref().unwrap().surface;
                assert_eq!(mask.format().sample, depth);
                let k = factor as i32;
                assert_eq!(mask.content_bounds(), Rect::new(400 / k, 400 / k, 800 / k, 800 / k));
                assert_eq!(
                    mask.to_interleaved(mask.content_bounds()),
                    crate::proxy::downsample(&original.as_ref().unwrap().surface, factor).to_interleaved(mask.content_bounds())
                );
                assert_eq!(doc.quick_mask, original, "capturing a proxy must not change the source");
            }
        }
    }

    #[test]
    fn reduced_quick_mask_affine_and_warp_previews_match_commit_and_leave_cancel_unchanged() {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for (size, factor) in [(Size::new(3000, 2000), 2), (Size::new(6000, 4000), 4)] {
                for warp in [false, true] {
                    for commit in [false, true] {
                        let mut doc = Document::new("Reduced Quick Mask transform", size, ColorMode::Rgb, depth);
                        doc.layers.push(photocraft_doc::Layer::raster("pixels", doc.pixel_format()));
                        let mut mask = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, depth, false));
                        mask.fill_rect(Rect::new(400, 400, 800, 800), &[1.0]);
                        mask.fill_rect(Rect::new(480, 480, 720, 720), &[0.5]);
                        doc.quick_mask = Some(photocraft_doc::AlphaChannel::new("Quick Mask", mask));
                        let mut session = Session::new();
                        session.add_document(doc, None);
                        let mut a = PhotocraftApp::new(session, crate::Services::default());
                        let before = a.session.active().unwrap().doc.clone();
                        let eyes = a.session.active().unwrap().channel_view.clone();
                        crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                        assert_eq!(a.session.active().unwrap().channel_view, eyes);
                        let mut t = crate::channel_transform_preview::edit(&mut a, |t| {
                            assert_eq!(t.target, Some(json!("quickMask")));
                            t.quad = t.quad.map(|[x, y]| [x + 40.0, y + 24.0]);
                        });
                        if warp {
                            t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 40.0, p[1] + 24.0]), t.rect));
                        }
                        crate::channel_transform_preview::edit(&mut a, |state| *state = t.clone());
                        let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                        let pv = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
                        assert_eq!(pv.factor, factor);
                        pv.update(&t).unwrap();
                        let shown = pv.shown.quick_mask.as_ref().unwrap().surface.clone();
                        let k = factor as i32;
                        assert_eq!(shown.content_bounds(), Rect::new(440 / k, 424 / k, 840 / k, 824 / k));
                        assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc), "preview must not edit document pixels");
                        if commit {
                            crate::transform_tool::commit(&mut a);
                            assert!(!a.ui.status_error, "{}", a.ui.status);
                            let after = a.session.active().unwrap().doc.clone();
                            let full = &after.quick_mask.as_ref().unwrap().surface;
                            assert_eq!(full.content_bounds(), Rect::new(440, 424, 840, 824));
                            let committed = crate::proxy::downsample(full, factor);
                            let area = Rect::new(0, 0, 900 / k, 900 / k);
                            assert_eq!(shown.to_interleaved(area), committed.to_interleaved(area), "{depth:?}, factor {factor}, warp {warp}");
                            assert_eq!(after.layers, before.layers);
                            a.run("edit.undo", json!({})).unwrap();
                            assert_eq!(a.session.active().unwrap().doc.quick_mask, before.quick_mask);
                            a.run("edit.redo", json!({})).unwrap();
                            assert_eq!(a.session.active().unwrap().doc.quick_mask.as_ref().unwrap().surface, *full);
                        } else {
                            crate::transform_tool::cancel(&mut a);
                            assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
                        }
                        assert_eq!(a.session.active().unwrap().channel_view, eyes);
                        assert!(!photocraft_engine::channel_transform::locked(&a.session));
                    }
                }
            }
        }
    }

    #[test]
    fn hidden_target_refuses_to_start_without_changing_eyes() {
        for target in [json!("red"), json!(0), json!("mask"), json!("composite")] {
            let mut a = app();
            if target == 0 {
                a.run("channel.new", json!({})).unwrap();
            }
            if target == "mask" {
                a.run("layer.layerMask.revealAll", json!({})).unwrap();
                a.run("layer.layerMask.linked", json!({"linked":false})).unwrap();
            }
            if target == "composite" {
                a.run("select.editInQuickMaskMode", json!({"on":true})).unwrap();
            }
            a.run("channel.target", json!({"channel":target})).unwrap();
            if target == "red" {
                a.run("channel.setVisible", json!({"channel":"green","visible":true})).unwrap();
            }
            if target == "mask" {
                a.run("view.layerMask", json!({"mode":"off"})).unwrap();
                // A partial channel view has no live mask's grey fallback.
                a.run("channel.setVisible", json!({"channel":"red","visible":false})).unwrap();
                a.run("layer.layerMask.enabled", json!({"enabled":false})).unwrap();
            } else {
                a.run("channel.setVisible", json!({"channel": if target=="composite" { json!("quickMask") } else { target.clone() },"visible":false})).unwrap();
            }
            let before = a.session.active().unwrap().channel_view.clone();
            assert!(
                crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap_err().contains(photocraft_engine::channel_transform::HIDDEN),
                "{target}"
            );
            assert_eq!(a.session.active().unwrap().channel_view, before);
            assert!(a.session.active().unwrap().channel_transform.is_none());
            assert!(a.ui.transform.is_none());
            if target == "mask" {
                a.run("select.rect", json!({"x":2,"y":2,"width":4,"height":4})).unwrap();
                a.run("select.float", json!({"target":"mask","dx":1})).unwrap();
                let steps = a.session.active().unwrap().history.past_len();
                let error = crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap_err();
                assert!(error.contains(photocraft_engine::channel_transform::HIDDEN), "{error}");
                let st = a.session.active().unwrap();
                assert_eq!(st.history.past_len(), steps);
                assert_eq!(photocraft_engine::float_cmds::floating(st).unwrap().offset, (1, 0));
            }
        }
    }

    #[test]
    fn eyes_recompose_captured_preview_and_persist_through_commit_cancel_and_undo() {
        for selection in 0..4 {
            for warp in [false, true] {
                for commit in [false, true] {
                    check_eye_lifecycle(selection, warp, commit);
                }
            }
        }
    }

    fn check_eye_lifecycle(selection: u8, warp: bool, commit: bool) {
        let mut a = app();
        if selection == 1 {
            a.run("select.all", json!({})).unwrap();
        }
        if selection >= 2 {
            a.run("select.rect", json!({"x":4,"y":4,"width":12,"height":12})).unwrap();
        }
        if selection == 3 {
            a.run("select.modify.feather", json!({"radius":1})).unwrap();
        }
        a.run("channel.new", json!({"name":"overlay"})).unwrap();
        a.run("channel.target", json!({"channel":"red"})).unwrap();
        a.run("channel.setVisible", json!({"channel":"green","visible":true})).unwrap();
        a.run("channel.setVisible", json!({"channel":0,"visible":true})).unwrap();
        let before = a.session.active().unwrap().doc.clone();
        let view = a.session.active().unwrap().channel_view.clone();
        let history = a.session.active().unwrap().history.past_len();
        crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
        assert_eq!(a.session.active().unwrap().channel_view, view, "start preserves every eye");
        let mut t = crate::channel_transform_preview::edit(&mut a, |t| {
            t.quad = t.quad.map(|[x, y]| [x + 3.0, y]);
        });
        if warp {
            t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 3.0, p[1]]), t.rect));
        }
        crate::channel_transform_preview::edit(&mut a, |state| *state = t.clone());
        let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
        let pv = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
        pv.update(&t).unwrap();
        let shown = pv.shown.clone();
        let expected_image = pv.image(&view, crate::channel_view::Look::default(), None, &crate::channel_view::Screen::default());
        for (cmd, p) in [
            ("channel.target", json!({"channel":"green"})),
            ("layer.select", json!({"layer":t.layer})),
            ("channel.delete", json!({"channel":0})),
            ("layer.delete", json!({})),
            ("select.editInQuickMaskMode", json!({})),
            ("history.selectState", json!({"state":0})),
        ] {
            assert!(a.run(cmd, p).is_err(), "{cmd}");
            assert_eq!(a.ui.transform.as_ref().unwrap().quad_array(), t.quad);
        }
        let ctx = egui::Context::default();
        let (req, _) = crate::control::ControlRequest::new("ui.set", json!({"maskTarget":true}));
        let crate::control::Reply::Done(reply) = crate::control::handle(&mut a, &ctx, &req) else { panic!("immediate reply") };
        assert_eq!(reply["ok"], false);
        a.run("channel.setVisible", json!({"channel":"red","visible":false})).unwrap();
        assert!(a.ui.transform.is_some(), "hiding target keeps handles active");
        let hidden = a.session.active().unwrap().channel_view.clone();
        let pv = a.transform_preview.as_mut().unwrap().channel.as_mut().unwrap();
        pv.update(&t).unwrap();
        assert!(Arc::ptr_eq(&shown, &pv.shown), "eyes do not resample or change captured geometry");
        assert_ne!(pv.image(&hidden, crate::channel_view::Look::default(), None, &crate::channel_view::Screen::default()).pixels, expected_image.pixels);
        a.run("channel.setVisible", json!({"channel":"red","visible":true})).unwrap();
        let restored = a.session.active().unwrap().channel_view.clone();
        assert_eq!(
            a.transform_preview
                .as_ref()
                .unwrap()
                .channel
                .as_ref()
                .unwrap()
                .image(&restored, crate::channel_view::Look::default(), None, &crate::channel_view::Screen::default())
                .pixels,
            expected_image.pixels
        );
        a.run("channel.setVisible", json!({"channel":"composite","visible":false})).unwrap();
        a.run("channel.setVisible", json!({"channel":0,"visible":false})).unwrap();
        let final_view = a.session.active().unwrap().channel_view.clone();
        assert_eq!(final_view.visible_colors(3), 0);
        assert_eq!(a.session.active().unwrap().channel_view.target, ChannelTarget::Color(0));
        assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc), "live preview never edits the document");
        if commit {
            crate::transform_tool::commit(&mut a);
        } else {
            crate::transform_tool::cancel(&mut a);
        }
        assert!(!a.ui.status_error, "{}", a.ui.status);
        let st = a.session.active().unwrap();
        assert!(st.channel_transform.is_none());
        assert_eq!(st.channel_view, final_view);
        assert_eq!(st.history.past_len(), history + usize::from(commit));
        if commit {
            assert_eq!(st.doc.layers[0].surface(), shown.layers[0].surface(), "native preview and commit agree");
            a.session.undo();
            assert_eq!(a.session.active().unwrap().doc.layers[0].surface(), before.layers[0].surface());
            assert_eq!(a.session.active().unwrap().channel_view, final_view, "undo does not undo eyes");
            a.session.redo();
            assert_eq!(a.session.active().unwrap().doc.layers[0].surface(), shown.layers[0].surface());
        } else {
            assert!(Arc::ptr_eq(&before, &st.doc));
        }
        a.run("channel.target", json!({"channel":"blue"})).unwrap();
    }

    #[test]
    fn recovered_preview_clears_only_its_own_error() {
        let mut a = app();
        let ctx = egui::Context::default();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        let good = a.ui.transform.as_ref().unwrap().quad_array().map(|[x, y]| [x + 2.0, y]);
        for unrelated in [false, true] {
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = [[0.0; 2]; 4];
            });
            let id = texture(&mut a, &ctx, 0, None).unwrap();
            uploaded_preview_pixels(&ctx, id);
            assert!(a.ui.status_error);
            if unrelated {
                a.ui.status = "another command failed".into();
            }
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = good;
            });
            texture(&mut a, &ctx, 0, None).unwrap();
            uploaded_preview_pixels(&ctx, id);
            assert_eq!(a.ui.status_error, unrelated);
            assert_eq!(a.ui.status, if unrelated { "another command failed" } else { "" });
        }
    }

    fn uploaded_preview_pixels(ctx: &egui::Context, id: egui::TextureId) -> Option<Vec<Color32>> {
        let mut delta = ctx.tex_manager().write().take_delta();
        let pixels = delta.set.get(&id).and_then(|deltas| deltas.last()).map(|delta| {
            let egui::ImageData::Color(image) = &delta.image;
            image.pixels.clone()
        });
        delta.clear();
        pixels
    }

    fn check_refused_commit_visibility(target: Value, horizon: bool) {
        let mut a = app();
        a.run("channel.target", json!({"colors":target})).unwrap();
        a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
        let before = a.session.active().unwrap().doc.clone();
        let history = a.session.active().unwrap().history.past_len();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        crate::channel_transform_preview::edit(&mut a, |t| {
            t.quad = t.quad.map(|[x, y]| [x + 3.0, y]);
        });
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let original = uploaded_preview_pixels(&ctx, id).unwrap();
        assert!(original.iter().any(|p| *p != Color32::WHITE));
        let shown = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().shown.clone();
        edit(&mut a, |t| {
            let [x0, y0, x1, y1] = t.rect;
            let (w, h) = (x1 - x0, y1 - y0);
            t.quad = if horizon { [[x0, y0], [x0 + 3.0 * w, y0], [x0 + 0.6 * w, y0 + 0.6 * h], [x0, y0 + 3.0 * h]] } else { [[0.0; 2]; 4] };
        });
        let geometry = a.ui.transform.clone();
        crate::transform_tool::commit(&mut a);
        assert!(a.ui.status_error);
        assert_eq!(a.ui.transform, geometry);
        assert!(photocraft_engine::channel_transform::locked(&a.session));
        for (channel, visible) in [("composite", false), ("red", true), ("green", true), ("composite", true)] {
            a.run("channel.setVisible", json!({"channel":channel,"visible":visible})).unwrap();
            assert_eq!(texture(&mut a, &ctx, 0, None), Some(id));
            let actual = uploaded_preview_pixels(&ctx, id).expect("eyes must refresh the texture even while geometry is refused");
            let st = a.session.active().unwrap();
            let (display, _) = crate::canvas::canvas_display(&a, &st.doc, None);
            let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
            let expected =
                preview.image(&st.channel_view, crate::channel_view::Look::of(&a.session, st), display.as_deref(), &crate::channel_view::Screen::default());
            assert_eq!(actual, expected.pixels, "{target}/horizon={horizon}/{channel}={visible}");
            assert!(Arc::ptr_eq(&shown, &preview.shown), "eye changes cannot replace the last valid transformed pixels");
            assert!(preview.failed.is_some() || preview.checked.as_ref().is_some_and(|(_, _, result)| result.is_err()));
            assert_eq!(a.ui.transform, geometry);
            assert!(Arc::ptr_eq(&before, &st.doc));
            assert_eq!(st.history.past_len(), history);
        }
        // Display conversion is view state too, including while a refused box stays open.
        let icc = photocraft_engine::color_cmds::resolve_profile("display-p3", None, None).unwrap().to_bytes();
        a.session.color_mut().set_displays(Ok(vec![photocraft_engine::display_color::Display {
            id: 4,
            name: "Display P3".into(),
            frame: [0.0, 0.0, 100.0, 100.0],
            profile_name: None,
            icc: Some(icc),
        }]));
        a.session.color_mut().main_display = Some(4);
        assert_eq!(texture(&mut a, &ctx, 0, None), Some(id));
        let actual = uploaded_preview_pixels(&ctx, id).expect("display changes must also refresh a refused preview");
        let st = a.session.active().unwrap();
        let (display, _) = crate::canvas::canvas_display(&a, &st.doc, None);
        let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
        assert_eq!(
            actual,
            preview.image(&st.channel_view, crate::channel_view::Look::of(&a.session, st), display.as_deref(), &crate::channel_view::Screen::default()).pixels
        );
        crate::transform_tool::cancel(&mut a);
        assert!(!photocraft_engine::channel_transform::locked(&a.session));
        assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
    }

    #[test]
    fn refused_channel_commits_still_refresh_eyes_and_display_profiles() {
        for target in [json!([1]), json!([0, 2])] {
            for horizon in [false, true] {
                check_refused_commit_visibility(target.clone(), horizon);
            }
        }
    }

    #[test]
    fn refused_channel_commit_keeps_its_box_and_document_switch_releases_it() {
        let mut a = app();
        a.run("channel.target", json!({"channel":"red"})).unwrap();
        let before = a.session.active().unwrap().doc.clone();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        crate::channel_transform_preview::edit(&mut a, |t| {
            t.quad = [[0.0; 2]; 4];
        });
        a.session.tools.background = [0.25, 0.5, 0.75, 1.0];
        crate::transform_tool::commit(&mut a);
        assert!(a.ui.status_error);
        assert!(a.session.active().unwrap().channel_transform.is_some());
        assert_eq!(a.ui.transform.as_ref().unwrap().quad_array(), [[0.0; 2]; 4]);
        assert!(a.run("channel.target", json!({"channel":"blue"})).is_err());
        assert!(Arc::ptr_eq(&before, &a.session.active().unwrap().doc));
        assert_eq!(a.session.tools.background, [0.25, 0.5, 0.75, 1.0]);
        crate::channel_transform_preview::edit(&mut a, |t| {
            t.quad = crate::transform_tool::corners(t.rect).map(|[x, y]| [x + 1.0, y]);
        });
        crate::transform_tool::commit(&mut a);
        assert!(a.ui.transform.is_none());
        assert!(a.session.active().unwrap().channel_transform.is_none());
        assert!(a.session.undo());
        let before = a.session.active().unwrap().doc.clone();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        a.session.add_document(Document::new("other", Size::new(8, 8), ColorMode::Rgb, SampleType::U8), None);
        crate::transform_tool::end_if_left(&mut a);
        assert!(a.ui.transform.is_none());
        assert!(a.session.documents().iter().all(|st| st.channel_transform.is_none()));
        assert!(Arc::ptr_eq(&before, &a.session.documents()[0].doc));
    }

    #[test]
    fn hiding_the_last_mask_eye_keeps_the_canvas_empty_after_transform() {
        for commit in [false, true] {
            let mut a = app();
            a.run("layer.layerMask.revealAll", json!({})).unwrap();
            a.run("layer.layerMask.linked", json!({"linked":false})).unwrap();
            a.run("channel.target", json!({"channel":"composite"})).unwrap();
            a.session
                .edit("Mask fixture", |doc, active| {
                    doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface.fill_rect(Rect::new(4, 4, 16, 16), &[0.0]);
                    Ok(())
                })
                .unwrap();
            a.run("channel.setVisible", json!({"channel":"composite","visible":false})).unwrap();
            a.run("view.layerMask", json!({"mode":"gray"})).unwrap();
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 1.0, y]));
            a.run("view.layerMask", json!({"mode":"off"})).unwrap();
            let assert_hidden = |a: &PhotocraftApp| {
                let st = a.session.active().unwrap();
                assert_eq!(st.channel_view.visible_colors(3), 0);
                let pixels =
                    crate::channel_view::render(&st.doc, &st.channel_view, st.doc.bounds(), 1, crate::channel_view::Look::default(), st.active_layer).unwrap();
                assert!(pixels.iter().all(|pixel| *pixel == Color32::WHITE));
            };
            assert_hidden(&a);
            assert!(a.ui.transform.is_some());
            if commit {
                crate::transform_tool::commit(&mut a);
            } else {
                crate::transform_tool::cancel(&mut a);
            }
            assert!(a.ui.transform.is_none());
            assert_hidden(&a);
        }
    }

    #[test]
    fn held_colour_warp_matches_the_commit_after_moving_the_box() {
        let mut a = app();
        a.run("channel.target", json!({"channel":"green"})).unwrap();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        crate::transform_tool::enter_warp(&mut a, &ctx).unwrap();
        edit(&mut a, |t| {
            let warp = t.warp.as_mut().unwrap();
            let mut mesh = warp.to_mesh(1, 1);
            mesh.points[5][1] += 5.0;
            *warp = photocraft_geom::warp::Warp::custom(mesh, warp.bounds);
        });
        crate::transform_tool::hold_warp(&mut a);
        assert!(a.ui.transform.as_ref().unwrap().session.warp().is_none());
        edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 3.0, y + 1.0]));
        texture(&mut a, &ctx, 0, None).expect("held warp preview");
        let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
        let layer = preview.layer.unwrap();
        let shown = preview.shown.layer(layer).unwrap().surface().unwrap().clone();
        assert_ne!(&shown, preview.base.layer(layer).unwrap().surface().unwrap());
        crate::transform_tool::commit(&mut a);
        let committed = a.session.active().unwrap().doc.layer(layer).unwrap().surface().unwrap();
        assert_eq!(&shown, committed);
    }

    fn committed_pixels(a: &PhotocraftApp) -> Vec<Color32> {
        let st = a.session.active().unwrap();
        let layer = st.active_layer.unwrap();
        let committed = Preview::new(&st.doc, Some(layer), a.session.tools.background, false).unwrap();
        let (display, _) = crate::canvas::canvas_display(a, &st.doc, None);
        let image =
            committed.image(&st.channel_view, crate::channel_view::Look::of(&a.session, st), display.as_deref(), &crate::channel_view::Screen::default());
        image.pixels
    }

    fn open_linked_overlay(a: &mut PhotocraftApp, ctx: &egui::Context) {
        a.run("layer.layerMask.revealAll", json!({})).unwrap();
        a.run("channel.target", json!({"channel":"mask"})).unwrap();
        a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
        crate::transform_tool::begin(a, ctx).unwrap();
    }

    #[test]
    fn large_canvas_checks_the_reduced_linked_mask_preview_area() {
        let mut session = Session::new();
        let mut doc = Document::new("large canvas", Size::new(10_001, 10_000), ColorMode::Rgb, SampleType::U8);
        let mut layer = photocraft_doc::Layer::raster("pixels", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 140, 140), &[1., 0., 0., 1.]);
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.fill_rect(Rect::new(14, 14, 70, 70), &[0.]);
        layer.mask = Some(mask);
        let id = layer.id;
        doc.layers.push(layer);
        assert!(photocraft_engine::channel_transform::validate_area(doc.bounds()).is_err());
        session.add_document(doc, None);
        let mut a = PhotocraftApp::new(session, crate::Services::default());
        a.sync_views();
        a.session.prefs.edit(|p| p.performance.low_resolution_previews = true);
        a.run("channel.target", json!({"channel":"mask"})).unwrap();
        a.run("view.layerMask", json!({"mode":"gray"})).unwrap();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 70., y]));
        let tex = texture(&mut a, &ctx, 0, None).unwrap();
        let pixels = uploaded_preview_pixels(&ctx, tex).unwrap();
        let preview = a.transform_preview.as_ref().unwrap().linked_mask_view.as_ref().unwrap();
        assert_eq!(preview.factor, 7);
        let row = 4 * preview.base.size.width as usize;
        assert_eq!(pixels[row + 4], Color32::WHITE);
        assert_eq!(pixels[row + 14], Color32::BLACK);
        // At native size the same allocation is refused. The RGB picture must
        // still stay out of the mask view when there is no replacement texture.
        a.session.prefs.edit(|p| p.performance.low_resolution_previews = false);
        assert!(texture(&mut a, &ctx, 0, None).is_none());
        assert_eq!(linked_mask_layer(&a, 0), Some(id));
        a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
        assert!(texture(&mut a, &ctx, 0, None).is_none());
        assert_eq!(linked_mask_layer(&a, 0), Some(id));
        let (shown, _) = crate::canvas::display_doc(&mut a, 0);
        assert!(shown.layer(id).unwrap().visible);
        assert_eq!(shown.layers, a.session.active().unwrap().doc.layers);
    }

    #[test]
    fn implicit_grayscale_tracks_the_linked_mask_without_changing_the_eyes() {
        let mut a = app();
        a.run("layer.layerMask.revealAll", json!({})).unwrap();
        a.session
            .edit("paint mask", |doc, id| {
                let mask = doc.layer_mut(id.unwrap()).unwrap().mask.as_mut().unwrap();
                mask.surface.fill_rect(Rect::new(4, 4, 8, 8), &[0.]);
                Ok(())
            })
            .unwrap();
        a.run("channel.target", json!({"channel":"composite"})).unwrap();
        a.run("channel.setVisible", json!({"channel":"composite","visible":false})).unwrap();
        let st = a.session.active().unwrap();
        let eyes = st.channel_view.clone();
        assert!(eyes.layer_mask.is_none());
        assert!(eyes.fallback_layer_mask(&st.doc, st.active_layer).is_some());
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 8., y]));
        let tex = texture(&mut a, &ctx, 0, None).unwrap();
        let pixels = uploaded_preview_pixels(&ctx, tex).unwrap();
        assert_eq!(pixels[5 * 32 + 5], Color32::WHITE);
        assert_eq!(pixels[5 * 32 + 13], Color32::BLACK);
        assert_eq!(a.session.active().unwrap().channel_view, eyes);
        crate::transform_tool::commit(&mut a);
        let st = a.session.active().unwrap();
        assert_eq!(st.channel_view, eyes);
        let mask = eyes.fallback_layer_mask(&st.doc, st.active_layer).unwrap();
        assert_eq!(mask.surface.sample_channel(13, 5, 0), 0.);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_mask_overlay_respects_the_document_path_and_file_gate() {
        check_linked_overlay(false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_mask_overlay_resolves_relative_sources_from_an_unsaved_documents_link_base() {
        check_linked_overlay(true);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn check_linked_overlay(unsaved: bool) {
        let dir = tempfile::tempdir().unwrap();
        let black = Document::with_background("source", Size::new(32, 24), ColorMode::Rgb, SampleType::F32, Color::BLACK);
        std::fs::write(dir.path().join("source.pcraft"), photocraft_engine::smart_cmds::encode_source(&black).unwrap()).unwrap();
        let mut a = app();
        a.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let st = a.session.active_mut().unwrap();
        let base = Some(dir.path().join("doc.pcraft").to_string_lossy().into_owned());
        if unsaved {
            st.path = None;
            st.link_base = base;
        } else {
            st.path = base;
        }
        a.session
            .edit("Link", |d, id| {
                let photocraft_doc::LayerContent::Smart(sm) = &mut d.layer_mut(id.unwrap()).unwrap().content else { panic!() };
                sm.source = photocraft_doc::SmartSource::Linked { path: "source.pcraft".into() };
                Ok(())
            })
            .unwrap();
        let ctx = egui::Context::default();
        open_linked_overlay(&mut a, &ctx);
        edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 2., y]));
        let get = |a: &mut PhotocraftApp| {
            let id = texture(a, &ctx, 0, None).unwrap();
            uploaded_preview_pixels(&ctx, id).unwrap()
        };
        a.session.authorize =
            Some(
                |id, _| if id == "layer.smartObjects.updateModifiedContent" { Err(photocraft_engine::EngineError::Other("test gate".into())) } else { Ok(()) },
            );
        let denied = get(&mut a);
        a.session.authorize = None;
        let allowed = get(&mut a);
        assert_ne!(denied[12 * 32 + 16], Color32::BLACK);
        assert_eq!(allowed[12 * 32 + 16], Color32::BLACK);
        crate::transform_tool::commit(&mut a);
        assert!(!a.ui.status_error, "{}", a.ui.status);
        assert_eq!(allowed, committed_pixels(&a));
    }

    #[test]
    fn reduced_linked_mask_overlay_transforms_shapes_in_native_coordinates() {
        let mut a = PhotocraftApp::new(Session::new(), crate::Services::default());
        a.run("file.new", json!({"width":3000,"height":2000,"background":"transparent"})).unwrap();
        a.run("shape.create", json!({"kind":"rect","rect":[2000,100,100,100],"fill":"#ff0000"})).unwrap();
        a.sync_views();
        let ctx = egui::Context::default();
        open_linked_overlay(&mut a, &ctx);
        edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 100., y]));
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let pixels = uploaded_preview_pixels(&ctx, id).unwrap();
        assert_eq!(pixels.len(), 1500 * 1000);
        assert_eq!(pixels[65 * 1500 + 1070], Color32::RED);
        assert_eq!(pixels[65 * 1500 + 1020], Color32::TRANSPARENT);
    }

    #[test]
    fn linked_mask_overlay_reset_clears_the_warp_under_a_rotation() {
        let mut a = PhotocraftApp::new(Session::new(), crate::Services::default());
        a.run("file.new", json!({"width":64,"height":64})).unwrap();
        a.run("layer.new.layer", json!({})).unwrap();
        a.run("select.rect", json!({"x":16,"y":16,"width":32,"height":32})).unwrap();
        a.run("edit.fill", json!({"color":"#c03020"})).unwrap();
        a.run("select.deselect", json!({})).unwrap();
        a.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        a.run("edit.transform.warp", json!({"style":"arc","bend":50,"rect":[16,16,48,48]})).unwrap();
        a.run("edit.transform", json!({"rotate":30,"reference":[32,32]})).unwrap();
        a.run("layer.layerMask.revealAll", json!({})).unwrap();
        a.run("channel.target", json!({"channel":"mask"})).unwrap();
        a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
        a.sync_views();
        let ctx = egui::Context::default();
        crate::transform_tool::begin_warp(&mut a, &ctx).unwrap();
        crate::transform_tool::reset_warp(&mut a);
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let pixels = uploaded_preview_pixels(&ctx, id).unwrap();
        crate::transform_tool::commit(&mut a);
        assert!(!a.ui.status_error, "{}", a.ui.status);
        assert_eq!(pixels, committed_pixels(&a));
    }

    #[test]
    fn warp_nudge_previews_match_commit_on_a_colour_channel_and_a_linked_type_mask() {
        for on_type in [false, true] {
            let ctx = egui::Context::default();
            let mut a = if on_type {
                let mut a = PhotocraftApp::new(Session::new(), crate::Services::default());
                a.run("file.new", json!({"width":400,"height":200})).unwrap();
                a.sync_views();
                a.run("type.create", json!({"x":60,"y":120,"text":"Hello"})).unwrap();
                a.run("type.warpText", json!({"style":"flag","bend":30})).unwrap();
                a.run("layer.layerMask.revealAll", json!({})).unwrap();
                a.run("channel.target", json!({"channel":"mask"})).unwrap();
                a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
                a
            } else {
                let mut a = app();
                a.run("channel.target", json!({"channel":"red"})).unwrap();
                a
            };
            crate::transform_tool::begin_warp(&mut a, &ctx).unwrap();
            let id = texture(&mut a, &ctx, 0, None).unwrap();
            let before = uploaded_preview_pixels(&ctx, id).unwrap();
            crate::transform_tool::nudge_warp(&mut a, craft::behavior::kurbo::Vec2::new(4.0, 0.0), 0.0);
            let id = texture(&mut a, &ctx, 0, None).unwrap();
            let moved = uploaded_preview_pixels(&ctx, id).expect("a nudge invalidates the preview");
            assert!(before != moved, "nudge should move the preview (type={on_type})");
            crate::transform_tool::commit(&mut a);
            assert!(!a.ui.status_error, "{}", a.ui.status);
            assert!(moved == committed_pixels(&a), "preview should match commit (type={on_type})");
        }
    }

    #[test]
    fn linked_mask_overlay_refreshes_after_a_live_opacity_edit() {
        let mut a = app();
        let ctx = egui::Context::default();
        open_linked_overlay(&mut a, &ctx);
        edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 4., y]));
        let initial = texture(&mut a, &ctx, 0, None).unwrap();
        let old = uploaded_preview_pixels(&ctx, initial).unwrap();
        let layer = a.session.active().unwrap().active_layer.unwrap();
        a.run("layer.setProps", json!({"layer":layer.0, "opacity":0.25})).unwrap();
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let pixels = uploaded_preview_pixels(&ctx, id).unwrap();
        assert_ne!(pixels, old);
        crate::transform_tool::commit(&mut a);
        assert!(!a.ui.status_error, "{}", a.ui.status);
        assert_eq!(pixels, committed_pixels(&a));
    }

    #[test]
    fn linked_mask_overlay_warp_uses_the_current_outline_preference() {
        let mut session = Session::new();
        let mut doc = Document::new("warp outline", Size::new(32, 24), ColorMode::Rgb, SampleType::U8);
        let mut layer = photocraft_doc::Layer::raster("pixels", doc.pixel_format());
        layer.surface_mut().unwrap().fill_rect(Rect::new(4, 4, 24, 20), &[1., 0., 0., 1.]);
        doc.layers.push(layer);
        session.add_document(doc, None);
        let mut a = PhotocraftApp::new(session, crate::Services::default());
        a.sync_views();
        let ctx = egui::Context::default();
        open_linked_overlay(&mut a, &ctx);
        crate::transform_tool::enter_warp(&mut a, &ctx).unwrap();
        edit(&mut a, |t| {
            let warp = t.warp.as_mut().unwrap();
            let mut mesh = warp.to_mesh(1, 1);
            mesh.points[1][1] += 6.;
            *warp = photocraft_geom::warp::Warp::custom(mesh, warp.bounds);
        });
        let initial = texture(&mut a, &ctx, 0, None).unwrap();
        let smooth = uploaded_preview_pixels(&ctx, initial).unwrap();
        a.session.prefs.edit(|p| p.general.image_interpolation = photocraft_engine::prefs::Interpolation::Nearest);
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let hard = uploaded_preview_pixels(&ctx, id).unwrap();
        assert_ne!(hard, smooth);
        crate::transform_tool::commit(&mut a);
        assert!(!a.ui.status_error, "{}", a.ui.status);
        assert_eq!(hard, committed_pixels(&a));
    }

    #[test]
    fn a_viewed_linked_mask_renders_the_moving_layer_and_mask_as_committed() {
        for mode in ["gray", "overlay"] {
            for warp in [false, true] {
                let mut a = app();
                a.run("layer.layerMask.revealAll", json!({})).unwrap();
                a.session
                    .edit("paint the mask", |doc, id| {
                        let mask = doc.layer_mut(id.unwrap()).unwrap().mask.as_mut().unwrap();
                        mask.surface.fill_rect(Rect::new(6, 6, 12, 12), &[0.]);
                        Ok(())
                    })
                    .unwrap();
                a.run("channel.target", json!({"channel":"mask"})).unwrap();
                a.run("view.layerMask", json!({"mode":mode})).unwrap();
                let ctx = egui::Context::default();
                let before = a.session.active().unwrap().doc.clone();
                let layer = a.session.active().unwrap().active_layer.unwrap();
                crate::transform_tool::begin(&mut a, &ctx).unwrap();
                assert!(a.ui.transform.as_ref().unwrap().target.is_none());
                let initial = texture(&mut a, &ctx, 0, None).unwrap();
                let old = uploaded_preview_pixels(&ctx, initial).unwrap();
                if warp {
                    crate::transform_tool::enter_warp(&mut a, &ctx).unwrap();
                    edit(&mut a, |t| {
                        let warp = t.warp.as_mut().unwrap();
                        let mut mesh = warp.to_mesh(1, 1);
                        mesh.points[5][1] += 8.;
                        *warp = photocraft_geom::warp::Warp::custom(mesh, warp.bounds);
                    });
                } else {
                    edit(&mut a, |t| t.quad = t.quad.map(|[x, y]| [x + 4., y]));
                }
                let id = texture(&mut a, &ctx, 0, None).unwrap();
                let pixels = uploaded_preview_pixels(&ctx, id).unwrap();
                assert_ne!(pixels, old, "{mode}, warp={warp}");
                if mode == "gray" {
                    assert!(pixels.iter().all(|p| p.r() == p.g() && p.g() == p.b()));
                }
                assert_eq!(a.session.active().unwrap().doc, before);
                assert!(a.session.active().unwrap().channel_transform.is_none());
                crate::transform_tool::commit(&mut a);
                assert!(!a.ui.status_error, "{}", a.ui.status);
                let st = a.session.active().unwrap();
                assert_ne!(st.doc.layer(layer).unwrap().mask, before.layer(layer).unwrap().mask);
                assert_eq!(pixels, committed_pixels(&a), "{mode}, warp={warp}");
            }
        }
    }

    #[test]
    fn a_linked_mask_overlay_enters_whole_layer_warp_unless_a_selection_is_present() {
        for selected in [false, true] {
            let mut a = app();
            a.run("layer.layerMask.revealAll", json!({})).unwrap();
            a.run("channel.target", json!({"channel":"mask"})).unwrap();
            a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
            if selected {
                a.run("select.rect", json!({"x":4,"y":4,"width":12,"height":12})).unwrap();
            }
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            crate::transform_tool::enter_warp(&mut a, &ctx).unwrap();
            assert_eq!(a.ui.transform.as_ref().unwrap().target, selected.then(|| json!("mask")));
            assert_eq!(a.session.active().unwrap().channel_transform.is_some(), selected);
            crate::transform_tool::cancel(&mut a);
        }
    }

    #[test]
    fn targeted_mask_can_hide_reappear_and_warp_without_retargeting() {
        let mut a = app();
        a.session
            .edit("mask", |doc, active| {
                let mut mask = LayerMask::reveal_all();
                mask.linked = false;
                mask.surface.fill_rect(Rect::new(4, 4, 16, 16), &[0.0]);
                doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
                Ok(())
            })
            .unwrap();
        a.run("channel.target", json!({"channel":"mask"})).unwrap();
        a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
        let ctx = egui::Context::default();
        crate::transform_tool::begin(&mut a, &ctx).unwrap();
        crate::transform_tool::enter_warp(&mut a, &ctx).unwrap();
        let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
        assert_eq!(t.target, Some(json!("mask")));
        a.run("view.layerMask", json!({"mode":"off"})).unwrap();
        a.sync_mask_targets();
        assert!(a.ui.mask_target);
        assert_eq!(a.ui.transform.as_ref().unwrap().target, t.target);
        assert!(a.ui.transform.as_ref().unwrap().session.warp().is_some());
        // The isolated Warp texture must also follow layer visibility edits.
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let masked = uploaded_preview_pixels(&ctx, id).unwrap();
        a.run("layer.layerMask.enabled", json!({"enabled":false})).unwrap();
        let id = texture(&mut a, &ctx, 0, None).unwrap();
        let unmasked = uploaded_preview_pixels(&ctx, id).unwrap();
        assert_ne!(unmasked, masked);
        assert_eq!(unmasked, committed_pixels(&a), "an identity warp shows the current document");
        a.run("view.layerMask", json!({"mode":"overlay"})).unwrap();
        crate::transform_tool::cancel(&mut a);
        assert!(photocraft_engine::mask_view_cmds::current(a.session.active().unwrap()).is_some());
        assert!(!a.session.active().unwrap().doc.layers[0].mask.as_ref().unwrap().enabled);
    }

    #[test]
    fn every_nonmask_eye_reveals_its_channel_during_a_grayscale_mask_transform() {
        for channel in [json!("composite"), json!("green"), json!(0), json!("quickMask")] {
            let mut a = app();
            a.run("channel.new", json!({})).unwrap();
            a.run("channel.target.composite", json!({})).unwrap();
            a.run("select.editInQuickMaskMode", json!({"on":true})).unwrap();
            a.run("layer.layerMask.revealAll", json!({})).unwrap();
            a.run("channel.target", json!({"channel":"mask"})).unwrap();
            a.run("view.layerMask", json!({"mode":"gray"})).unwrap();
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            let t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
            let before = a.session.active().unwrap().doc.clone();
            let eyes = a.session.active().unwrap().channel_view.clone();
            assert!(a.run("channel.setVisible", json!({"channel":"mask","visible":true})).is_err());
            assert_eq!(a.session.active().unwrap().channel_view, eyes, "invalid eyes cannot change the mask view");
            a.run("channel.setVisible", json!({"channel":channel,"visible":true})).unwrap();
            let st = a.session.active().unwrap();
            assert_eq!(photocraft_engine::mask_view_cmds::current(st).unwrap().mode, photocraft_engine::mask_view_cmds::MaskViewMode::Overlay);
            assert_eq!(st.channel_view.target, ChannelTarget::LayerMask);
            assert_eq!(a.ui.transform.as_ref().unwrap().target, t.target);
            assert!(Arc::ptr_eq(&before, &st.doc));
            let final_eyes = st.channel_view.clone();
            crate::transform_tool::cancel(&mut a);
            assert_eq!(a.session.active().unwrap().channel_view, final_eyes);
        }
    }

    mod gpu_tests {
        use super::*;

        #[test]
        fn gpu_pixel_stretch_matches_native_channel_commit_across_tile_edges() {
            let _gpu_test = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                eprintln!("no GPU adapter for channel preview readback");
                return;
            };

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                for selected in [false, true] {
                    let mut doc = Document::with_background("channel pixel stretch", Size::new(320, 24), ColorMode::Rgb, depth, Color::WHITE);
                    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(250, 4, 251, 20), &[0.2, 0.6, 0.8, 0.75]);
                    if selected {
                        let mut selection = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
                        selection.fill_rect(Rect::new(250, 4, 251, 20), &[1.0]);
                        doc.selection = Some(selection);
                    }
                    let mut a = app();
                    a.session.add_document(doc, None);
                    a.run("channel.target", json!({"channel":"red"})).unwrap();
                    a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
                    crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                    let st = a.session.active().unwrap();
                    let doc = &st.doc;
                    let mut fast =
                        crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, doc, st.active_layer, [1.0; 4]))
                            .unwrap();
                    for interpolation in ["bilinear", "bicubic"] {
                        for perspective in [false, true] {
                            let mut t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                            t.interpolation = interpolation.into();
                            t.quad = t.quad.map(|[x, y]| [250.0 + (x - 250.0) * 16.0, y]);
                            if perspective {
                                t.quad[2][0] += 0.75;
                                t.quad[2][1] += 2.0;
                            }
                            let texture = crate::channel_transform_gpu::test_wait(&rs, || fast.texture(&t, &st.channel_view, false, false, 1));
                            let mut oracle = Preview::new(doc, st.active_layer, [1.0; 4], false).unwrap();
                            oracle.update(&t).unwrap();
                            if perspective && interpolation == "bicubic" {
                                assert!(texture.is_none(), "perspective Bicubic uses the native footprint filter");
                            } else {
                                assert!(texture.is_some(), "stretch stays on the cached GPU path");
                                let actual = fast.readback();
                                let expected =
                                    oracle.image(&st.channel_view, crate::channel_view::Look::default(), None, &crate::channel_view::Screen::default());
                                let max = actual
                                    .iter()
                                    .zip(&expected.pixels)
                                    .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)))
                                    .max()
                                    .unwrap();
                                assert!(max <= 2, "{depth:?} selected={selected} {interpolation} perspective={perspective}: {max}");
                            }
                            let before = doc.layers[0].surface().unwrap();
                            let after = oracle.shown.layers[0].surface().unwrap();
                            for y in 0..24 {
                                for x in 0..320 {
                                    for channel in [1, 2, 3] {
                                        assert_eq!(after.sample_channel(x, y, channel), before.sample_channel(x, y, channel));
                                    }
                                }
                            }
                            if !perspective {
                                for x in 250..266 {
                                    assert!((after.sample_channel(x, 12, 0) - 0.2).abs() < 0.005, "stretched column stays solid at {x}");
                                }
                            }
                        }
                    }
                }
            }
        }

        #[test]
        fn gpu_sparse_and_high_frequency_channels_match_the_cpu_or_fall_back() {
            let _gpu_test = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                eprintln!("no GPU adapter for channel preview readback");
                return;
            };

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                for pattern in 0..2 {
                    for selection in 0..3 {
                        let mut doc = Document::with_background("scalar edge oracle", Size::new(32, 24), ColorMode::Rgb, depth, Color::WHITE);
                        let s = doc.layers[0].surface_mut().unwrap();
                        if pattern == 0 {
                            s.fill_rect(Rect::new(8, 8, 16, 16), &[0.5, 1.0, 1.0, 1.0]);
                        } else {
                            for y in 0..24 {
                                for x in 0..32 {
                                    s.write_pixel(x, y, &[((x + y) % 2) as f32, 1.0, 1.0, 1.0]);
                                }
                            }
                        }
                        if selection != 0 {
                            let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
                            sel.fill_rect(doc.bounds(), &[1.0]);
                            if selection == 2 {
                                sel.fill_rect(Rect::new(0, 0, 16, 24), &[0.5]);
                            }
                            doc.selection = Some(sel);
                        }
                        let mut a = app();
                        a.session.add_document(doc, None);
                        a.run("channel.target", json!({"channel":"red"})).unwrap();
                        a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
                        crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                        let st = a.session.active().unwrap();
                        let doc = &st.doc;
                        let fill = [1.0; 4];
                        let mut fast =
                            crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, doc, st.active_layer, fill))
                                .unwrap();
                        for interpolation in ["bilinear", "bicubic"] {
                            for geometry in 0..10 {
                                let mut t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                                t.interpolation = interpolation.into();
                                let factor = if geometry == 4 { 3 } else { 1 };
                                match geometry {
                                    0 => t.quad = t.quad.map(|[x, y]| [x + 0.25, y + 0.25]),
                                    1 | 2 => {
                                        let scale = if geometry == 1 { 0.6 } else { 0.75 };
                                        t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] * scale, p[1] * scale]), t.rect));
                                    }
                                    3 => {
                                        t.warp =
                                            Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0], p[1] + 0.02 * p[0] * p[0]]), t.rect))
                                    }
                                    4 => {
                                        // An integer full-resolution selection becomes a fractional
                                        // proxy frame. CPU lifting encloses its boundary pixels.
                                        t.rect = [1.0, 1.0, 95.0, 71.0];
                                        let [x0, y0, x1, y1] = t.rect;
                                        t.quad = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
                                        t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 0.75, p[1] + 0.75]), t.rect));
                                    }
                                    5 => {
                                        t.quad = t.quad.map(|[x, y]| [x + 3.0, y + 2.0]);
                                        t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1), t.rect));
                                    }
                                    8 | 9 => {
                                        let scale = if geometry == 8 { 0.75 } else { 0.998 };
                                        t.quad = t.quad.map(|[x, y]| [x * scale, y * scale]);
                                    }
                                    _ => {
                                        t.rect = if geometry == 6 { [-4.0, -4.0, 36.0, 28.0] } else { [4.0, 4.0, 28.0, 20.0] };
                                        let [x0, y0, x1, y1] = t.rect;
                                        t.quad = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
                                        t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 0.25, p[1] + 0.25]), t.rect));
                                    }
                                }
                                let texture = crate::channel_transform_gpu::test_wait(&rs, || fast.texture(&t, &st.channel_view, false, false, factor));
                                if geometry == 1
                                    || (geometry == 3 && texture.is_none())
                                    || (geometry == 6 && selection == 0)
                                    || geometry == 7
                                    || (geometry >= 8 && interpolation == "bicubic")
                                {
                                    assert!(texture.is_none(), "shrinking or explicitly clipped Warp needs the CPU oracle");
                                    continue;
                                }
                                texture.unwrap();
                                let actual = fast.readback();
                                let mut oracle = Preview::new(doc, st.active_layer, fill, false).unwrap();
                                oracle.factor = factor;
                                oracle.update(&t).unwrap();
                                let expected =
                                    oracle.image(&st.channel_view, crate::channel_view::Look::default(), None, &crate::channel_view::Screen::default());
                                let max = actual
                                    .iter()
                                    .zip(&expected.pixels)
                                    .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)))
                                    .max()
                                    .unwrap();
                                assert!(max <= 2, "{depth:?}/{pattern}/{selection}/{interpolation}/{geometry}: max error {max}");
                            }
                        }
                    }
                }
            }
        }

        #[test]
        fn gpu_stretched_thin_channel_warp_matches_native_sampling() {
            let _gpu_test = photocraft_testkit::gpu_lock();
            let rs = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            }));
            let Ok(rs) = rs else {
                eprintln!("no GPU adapter for stretched channel Warp readback");
                return;
            };

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                for selected in [false, true] {
                    let mut doc = Document::with_background("thin channel Warp", Size::new(128, 128), ColorMode::Rgb, depth, Color::rgba(0.0, 0.4, 0.6, 0.75));
                    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(40, 20, 43, 60), &[0.8, 0.4, 0.6, 0.75]);
                    if selected {
                        let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
                        sel.fill_rect(Rect::new(40, 20, 43, 60), &[1.0]);
                        sel.fill_rect(Rect::new(40, 20, 41, 60), &[0.5]);
                        doc.selection = Some(sel);
                    }
                    let mut session = Session::new();
                    session.add_document(doc, None);
                    let mut a = PhotocraftApp::new(session, crate::Services::default());
                    a.session.tools.background = [0.0, 0.0, 0.0, 1.0];
                    a.run("channel.target", json!({"channel":"red"})).unwrap();
                    a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
                    crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                    let st = a.session.active().unwrap();
                    let doc = &st.doc;
                    let fill = [0.0, 0.0, 0.0, 1.0];
                    let mut fast =
                        crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, doc, st.active_layer, fill)).unwrap();
                    for factor in [1, 2] {
                        for offset in [0.0, 0.125] {
                            for interpolation in ["bilinear", "bicubic"] {
                                let mut t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                                let k = f64::from(factor);
                                // The 3 px source becomes a 90 px band with a 30 px sag. A grid sized
                                // only by the source has one cell across and loses the entire curve.
                                // Factor 2 also checks the map in reduced-preview coordinates.
                                t.rect = [40.0, 20.0, 43.0, 60.0].map(|v| v * k);
                                let mesh = BezierMesh::identity(t.rect, 1, 1).map_points(|p| {
                                    let u = (p[0] / k - 40.0) / 3.0;
                                    [k * (41.5 + (p[0] / k - 41.5) * 30.0 + offset), p[1] + k * 180.0 * u * (1.0 - u)]
                                });
                                t.warp = Some(Warp::custom(mesh, t.rect));
                                t.interpolation = interpolation.into();
                                let texture = crate::channel_transform_gpu::test_wait(&rs, || fast.texture(&t, &st.channel_view, false, false, factor));
                                let mut oracle = Preview::new(doc, st.active_layer, fill, false).unwrap();
                                oracle.factor = factor;
                                oracle.update(&t).unwrap();
                                let expected =
                                    oracle.image(&st.channel_view, crate::channel_view::Look::default(), None, &crate::channel_view::Screen::default());
                                if selected && offset != 0.0 {
                                    texture.expect("unfolded selected thin Warp keeps the GPU path");
                                    let actual = fast.readback();
                                    let max = actual
                                        .iter()
                                        .zip(&expected.pixels)
                                        .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)))
                                        .max()
                                        .unwrap();
                                    assert!(max <= 2, "{depth:?}, selected={selected}, factor={factor}, offset={offset}, {interpolation}: max error {max}");
                                } else {
                                    // An explicit frame smaller than the canvas has clipped coverage;
                                    // the existing CPU fallback must remain in force without a selection.
                                    assert!(texture.is_none(), "clipped frames and pixel-centre edge ties keep the CPU oracle");
                                }
                                let shown = oracle.shown.layers[0].surface().unwrap();
                                assert!(shown.sample_channel(41, 70, 0) > 0.6, "the middle follows the sag");
                                assert!(shown.sample_channel(41, 20, 0) < 0.01, "the old straight band is cleared");
                                for y in 0..128 {
                                    for x in 0..128 {
                                        for c in [1, 2, 3] {
                                            assert_eq!(
                                                shown.sample_channel(x, y, c).to_bits(),
                                                doc.layers[0].surface().unwrap().sample_channel(x, y, c).to_bits()
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        fn assert_bicubic_variant_gpu_routing(
            rs: &eframe::egui_wgpu::RenderState,
            fast: &mut crate::channel_transform_gpu::Preview,
            initial: &Geometry,
            view: &photocraft_engine::channel_cmds::ChannelView,
            encode: bool,
        ) {
            for method in ["bicubicSmoother", "bicubicSharper", "bicubicAutomatic"] {
                let mut t = initial.clone();
                t.interpolation = method.into();
                t.quad = initial.quad.map(|[x, y]| [1.5 * x + 2.0, 0.7 * y + 1.0]);
                assert!(
                    crate::channel_transform_gpu::test_wait(rs, || fast.texture(&t, view, false, encode, 1)).is_none(),
                    "{method} scaling needs the native CPU sampler"
                );
                t.quad = initial.quad.map(|[x, y]| [x + 3.0, y + 2.0]);
                assert!(
                    crate::channel_transform_gpu::test_wait(rs, || fast.texture(&t, view, false, encode, 1)).is_some(),
                    "{method} translation should keep the GPU preview"
                );
            }
        }

        fn assert_bicubic_anisotropic_downscale_uses_cpu(
            rs: &eframe::egui_wgpu::RenderState,
            fast: &mut crate::channel_transform_gpu::Preview,
            initial: &Geometry,
            view: &photocraft_engine::channel_cmds::ChannelView,
            encode: bool,
        ) {
            let mut t = initial.clone();
            t.interpolation = "bicubic".into();
            // The area grows, but the shorter axis still needs to be prefiltered.
            t.quad = initial.quad.map(|[x, y]| [x * 0.75, y * 1.5]);
            assert!(crate::channel_transform_gpu::test_wait(rs, || fast.texture(&t, view, false, encode, 1)).is_none());
        }

        #[test]
        fn gpu_colour_preview_matches_cpu_for_depth_selection_geometry_and_eyes() {
            let _gpu_test = photocraft_testkit::gpu_lock();
            let rs = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            }));
            let Ok(rs) = rs else {
                eprintln!("no GPU adapter for channel preview readback");
                return;
            };

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            eprintln!("channel preview adapter: {:?}", rs.adapter.get_info());
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                for selection in 0..3 {
                    let mut a = app();
                    let doc = gpu_oracle_document(depth, selection);
                    a.session.add_document(doc, None);
                    a.run("channel.target", json!({"channel":"green"})).unwrap();
                    crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                    let st = a.session.active().unwrap();
                    let doc = st.doc.clone();
                    let layer = st.active_layer;
                    let (display, _) = crate::canvas::canvas_display(&a, &doc, None);
                    assert!(display.as_ref().unwrap().transform.is_none());
                    let encode = display.as_ref().is_some_and(|d| d.encode_srgb);
                    let fill = [0.15, 0.35, 0.65, 1.0];
                    let mut fast = crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, fill))
                        .expect("GPU colour fast path");
                    let initial = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                    assert_bicubic_variant_gpu_routing(&rs, &mut fast, &initial, &st.channel_view, encode);
                    assert_bicubic_anisotropic_downscale_uses_cpu(&rs, &mut fast, &initial, &st.channel_view, encode);
                    for (geometry, interpolation) in (0..9).flat_map(|g| ["nearest", "bilinear", "bicubic"].map(|i| (g, i))) {
                        for component in 1u32..8 {
                            let mut t = initial.clone();
                            let colors: Vec<_> = (0..3).filter(|k| component & (1 << k) != 0).collect();
                            t.target = Some(if let [k] = colors.as_slice() { json!({"color":k}) } else { json!({"colors":colors}) });
                            t.interpolation = interpolation.into();
                            match geometry {
                                1 => t.quad = t.quad.map(|[x, y]| [x + 3.0, y + 2.0]),
                                2 => t.quad = t.quad.map(|[x, y]| [x * 0.85 + 2.5, y * 0.9 + 1.25]),
                                3 => t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 3.0, p[1] + 2.0]), t.rect)),
                                4 => t.quad = t.quad.map(|[x, y]| [x + 0.1 * y, y + 0.05 * x]),
                                5 => t.quad = t.quad.map(|[x, y]| [0.94 * x - 0.342 * y + 4.0, 0.342 * x + 0.94 * y]),
                                6 => {
                                    t.quad[2][0] += 4.0;
                                    t.quad[2][1] += 2.0;
                                }
                                7 => {
                                    t.warp =
                                        Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0], p[1] + 0.02 * p[0] * p[0] / 32.0]), t.rect))
                                }
                                8 => {
                                    let [x0, y0, x1, y1] = t.rect;
                                    let (w, h) = (x1 - x0, y1 - y0);
                                    t.quad = [[x0, y0], [x0 + 3.0 * w, y0], [x0 + 0.6 * w, y0 + 0.6 * h], [x0, y0 + 3.0 * h]];
                                }
                                _ => {}
                            }
                            let mut oracle = Preview::new(&doc, layer, fill, false).unwrap();
                            if geometry == 8 {
                                // The scalar engine rejects unbounded perspective geometry; neither
                                // preview path may turn it into a wrapped or mirrored sample.
                                let before = oracle.shown.clone();
                                assert!(oracle.update(&t).unwrap_err().contains("perspective horizon"));
                                assert!(Arc::ptr_eq(&before, &oracle.shown));
                                assert!(crate::channel_transform_gpu::test_wait(&rs, || fast.texture(&t, &st.channel_view, false, encode, 1)).is_none());
                                continue;
                            }
                            oracle.update(&t).unwrap();
                            for visible in 0..8 {
                                let mut view = st.channel_view.clone();
                                // Exercise public eye commands rather than depending on the view representation.
                                let mut session = Session::new();
                                session.add_document((*doc).clone(), None);
                                session.execute("channel.target", json!({"channel":"green"})).unwrap();
                                session.active_mut().unwrap().channel_transform = st.channel_transform.clone();
                                for (i, name) in ["red", "green", "blue"].iter().enumerate() {
                                    session.execute("channel.setVisible", json!({"channel":name,"visible": visible & (1<<i) != 0})).unwrap();
                                }
                                view.clone_from(&session.active().unwrap().channel_view);
                                for in_color in [false, true] {
                                    let texture = crate::channel_transform_gpu::test_wait(&rs, || fast.texture(&t, &view, in_color, encode, 1));
                                    if (interpolation == "nearest" && geometry > 1)
                                        || (interpolation == "bicubic" && matches!(geometry, 2 | 6))
                                        || (geometry == 7 && selection != 1)
                                    {
                                        assert!(
                                            texture.is_none(),
                                            "fractional nearest ties, Bicubic reductions or perspective, and ambiguous curved outlines use the CPU oracle"
                                        );
                                        continue;
                                    }
                                    texture.unwrap();
                                    let actual = fast.readback();
                                    let expected = oracle.image(
                                        &view,
                                        crate::channel_view::Look { in_color, ..crate::channel_view::Look::default() },
                                        display.as_deref(),
                                        &crate::channel_view::Screen::default(),
                                    );
                                    let max = actual
                                        .iter()
                                        .zip(&expected.pixels)
                                        .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)))
                                        .max()
                                        .unwrap();
                                    if max > 2 {
                                        let (at, (got, want)) = actual
                                            .iter()
                                            .zip(&expected.pixels)
                                            .enumerate()
                                            .max_by_key(|(_, (a, b))| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)).max())
                                            .unwrap();
                                        eprintln!("worst pixel {at}: {got:?} != {want:?}; view={view:?}");
                                    }
                                    assert!(
                                        max <= 2,
                                        "{depth:?} selection={selection} geometry={geometry} interpolation={interpolation} component={component} eyes={visible} colour={in_color}: max error {max}"
                                    );
                                }
                            }
                        }
                    }
                    assert!(gpu.health().is_ok(), "{:?}", gpu.fault());
                }
            }
            let mut doc = Document::with_background("allocation guard", Size::new(4, 4), ColorMode::Rgb, SampleType::U8, Color::WHITE);
            let layer = Some(doc.layers[0].id);
            gpu.set_memory_budget(1);
            assert!(crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).is_none());
            gpu.set_memory_budget(256 * 1024 * 1024);
            doc.size = Size::new(u32::MAX, u32::MAX);
            assert!(crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).is_none());
            doc.size = Size::new(4, 4);
            for coverage in [2.0, f32::NAN, f32::INFINITY] {
                let mut selection = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
                selection.fill_rect(doc.bounds(), &[coverage]);
                doc.selection = Some(selection);
                assert!(crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).is_none());
            }
            let mut outside = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            outside.fill_rect(Rect::new(-2, 0, 4, 4), &[1.0]);
            doc.selection = Some(outside);
            assert!(
                crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).is_none(),
                "off-canvas selected defaults use the CPU oracle"
            );
            doc.selection = Some(photocraft_raster::Surface::with_default(photocraft_color::PixelFormat::GRAY8, &[1.0]));
            assert!(
                crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).is_none(),
                "implicit selection coverage uses the CPU oracle"
            );
            doc.selection = None;
            gpu.health().mark(photocraft_gpu::Fault::Lost("synthetic loss".into()));
            assert!(crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).is_none());
        }

        #[test]
        fn gpu_recovery_releases_channel_preview_without_changing_the_transform() {
            let _gpu_test = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                eprintln!("no GPU adapter for channel preview recovery");
                return;
            };
            let mut a = app();

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            a.set_wgpu(rs.clone());
            a.run("channel.target", json!({"channel":"green"})).unwrap();
            a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = t.quad.map(|[x, y]| [x + 3.0, y]);
            });
            let (document, view, transform) =
                (a.session.active().unwrap().doc.clone(), a.session.active().unwrap().channel_view.clone(), a.ui.transform.clone());
            let original = crate::channel_transform_gpu::test_wait(&rs, || texture(&mut a, &ctx, 0, None)).unwrap();
            let pixels = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().gpu.as_ref().unwrap().readback();

            // A replacement renderer must not reuse a texture registered on the previous one.
            a.set_wgpu(rs.clone());
            let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
            assert!(preview.gpu.is_none() && !preview.gpu_attempted, "renderer replacement releases the old capture");
            assert_ne!(
                crate::channel_transform_gpu::test_wait(&rs, || texture(&mut a, &ctx, 0, None)),
                Some(original),
                "the preview recaptures its GPU source"
            );

            // Upstream's automatic OOM recovery frees preview allocations before retrying too.
            a.gpu_health().unwrap().mark(photocraft_gpu::Fault::Error("Out of Memory".into()));
            crate::gpu_status::check(&mut a, &ctx);
            assert!(a.gpu_active());
            let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
            assert!(preview.gpu.is_none() && !preview.gpu_attempted, "OOM recovery releases the old capture");
            assert!(crate::channel_transform_gpu::test_wait(&rs, || texture(&mut a, &ctx, 0, None)).is_some());
            let recovered = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().gpu.as_ref().unwrap().readback();
            assert_eq!(recovered, pixels, "recapturing preserves the transformed preview");

            // A permanent fallback releases its GPU allocations and can render through the CPU.
            a.gpu_health().unwrap().mark(photocraft_gpu::Fault::Error("Validation Error".into()));
            crate::gpu_status::check(&mut a, &ctx);
            assert!(!a.gpu_active());
            assert!(a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().gpu.is_none());
            assert!(crate::channel_transform_gpu::test_wait(&rs, || texture(&mut a, &ctx, 0, None)).is_some());
            assert_eq!(a.ui.transform, transform);
            assert_eq!(a.session.active().unwrap().doc, document);
            assert_eq!(a.session.active().unwrap().channel_view, view);
            assert!(photocraft_engine::channel_transform::locked(&a.session));
            crate::transform_tool::cancel(&mut a);
            assert!(!photocraft_engine::channel_transform::locked(&a.session));
            assert_eq!(a.session.active().unwrap().doc, document);
        }

        #[test]
        fn gpu_linear_channel_views_match_the_cpu_display_for_affine_and_warp() {
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let mut doc = gpu_oracle_document(depth, 0);
                doc.icc_profile = Some(craft::cms::Builtin::LinearSrgb.profile().to_bytes());
                let mut a = app();
                a.session.add_document(doc, None);
                a.run("channel.target", json!({"channel":"green"})).unwrap();
                crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                let st = a.session.active().unwrap();
                let doc = st.doc.clone();
                let layer = st.active_layer;
                let (display, _) = crate::canvas::canvas_display(&a, &doc, None);
                assert!(display.as_ref().unwrap().encode_srgb);
                assert!(display.as_ref().unwrap().transform.is_none());
                let mut gpu_preview =
                    crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).unwrap();
                for warp in [false, true] {
                    let mut t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                    t.interpolation = "bilinear".into();
                    if warp {
                        t.warp = Some(Warp::custom(BezierMesh::identity(t.rect, 1, 1).map_points(|p| [p[0] + 2.0, p[1]]), t.rect));
                    } else {
                        t.quad = t.quad.map(|[x, y]| [x + 2.0, y]);
                    }
                    let mut cpu = Preview::new(&doc, layer, [1.0; 4], false).unwrap();
                    cpu.update(&t).unwrap();
                    for eyes in [vec![1], vec![0, 1]] {
                        let mut view = st.channel_view.clone();
                        view.color_hidden = (0..3).map(|c| !eyes.contains(&c)).collect();
                        for in_color in [false, true] {
                            assert!(crate::channel_transform_gpu::test_wait(&rs, || gpu_preview.texture(&t, &view, in_color, true, 1)).is_some());
                            let expected = cpu.image(
                                &view,
                                crate::channel_view::Look { in_color, ..Default::default() },
                                display.as_deref(),
                                &crate::channel_view::Screen::default(),
                            );
                            let actual = gpu_preview.readback();
                            let max = actual
                                .iter()
                                .zip(expected.pixels)
                                .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)))
                                .max()
                                .unwrap();
                            assert!(max <= 2, "{depth:?}, warp={warp}, eyes={eyes:?}, in_color={in_color}: {max}");
                        }
                    }
                }
            }
            assert!(gpu.health().is_ok());
        }

        #[test]
        fn gpu_rejects_a_perspective_horizon_outside_the_box_but_inside_the_source() {
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };

            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            for faint_selection in [false, true] {
                let mut a = app();
                if faint_selection {
                    let mut doc = Document::with_background("faint selection", Size::new(32, 24), ColorMode::Rgb, SampleType::U8, Color::BLACK);
                    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(2, 2, 8, 8), &[0.2, 0.4, 0.6, 1.0]);
                    let mut selection = photocraft_raster::Surface::new(photocraft_color::PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false));
                    selection.fill_rect(Rect::new(2, 2, 30, 10), &[1e-8]);
                    selection.fill_rect(Rect::new(2, 2, 8, 8), &[1.0]);
                    doc.selection = Some(selection);
                    a.session.add_document(doc, None);
                }
                a.run("channel.target", json!({"channel":"red"})).unwrap();
                crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                let st = a.session.active().unwrap();
                let doc = st.doc.clone();
                let layer = st.active_layer;
                let view = st.channel_view.clone();
                let mut t = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                // Nearest already falls back for projective maps, independently of the horizon.
                t.interpolation = "bilinear".into();
                t.rect = [2.0, 2.0, 10.0, 10.0];
                let h = photocraft_algo::transform::Homography([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -0.05, 0.0, 1.0]);
                t.quad = crate::transform_tool::corners(t.rect).map(|[x, y]| {
                    let (x, y) = h.apply(x, y);
                    [x, y]
                });
                let mut fast =
                    crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new(&gpu, &doc, layer, [1.0; 4])).unwrap();
                assert!(
                    crate::channel_transform_gpu::test_wait(&rs, || fast.texture(&t, &view, false, false, 1)).is_none(),
                    "faint_selection={faint_selection}"
                );
                let mut cpu = Preview::new(&doc, layer, [1.0; 4], false).unwrap();
                assert!(cpu.update(&t).unwrap_err().contains("horizon"));
            }
        }

        #[test]
        fn gpu_refusal_keeps_the_last_valid_cpu_preview() {
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };
            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let mut a = app();
            let ctx = egui::Context::default();
            a.run("channel.target", json!({"channel":"green"})).unwrap();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            let valid = a.ui.transform.as_ref().unwrap().quad_array().map(|[x, y]| [x + 3.0, y]);
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = valid;
            });
            let cpu = texture(&mut a, &ctx, 0, None).unwrap();
            uploaded_preview_pixels(&ctx, cpu);
            let last_valid = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().shown.clone();
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = [[0.0, 0.0], [20000.0, 0.0], [20000.0, 15000.0], [0.0, 15000.0]];
            });
            assert_eq!(texture(&mut a, &ctx, 0, None), Some(cpu));
            uploaded_preview_pixels(&ctx, cpu);
            assert!(a.ui.status_error);
            let message = a.ui.status.clone();
            a.set_wgpu(rs.clone());
            let shown = crate::channel_transform_gpu::test_wait(&rs, || texture(&mut a, &ctx, 0, None)).unwrap();
            assert_eq!(shown, cpu, "refused GPU geometry must show the last valid CPU texture");
            assert!(Arc::ptr_eq(&last_valid, &a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap().shown));
            assert!(a.ui.status_error);
            assert_eq!(a.ui.status, message);
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = valid;
            });
            crate::channel_transform_gpu::test_wait(&rs, || texture(&mut a, &ctx, 0, None)).unwrap();
            assert!(!a.ui.status_error, "a valid resample really clears the owned error");
            let mut delta = ctx.tex_manager().write().take_delta();
            delta.clear();
        }

        #[test]
        fn unsupported_float_render_targets_use_the_cpu_preview() {
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };
            let _forced = crate::channel_transform_gpu::force_unsupported_for_test();
            let mut a = app();
            a.set_wgpu(rs.clone());
            a.run("channel.target", json!({"colors":[0,2]})).unwrap();
            a.run("channel.setVisible", json!({"channel":"composite","visible":true})).unwrap();
            let ctx = egui::Context::default();
            crate::transform_tool::begin(&mut a, &ctx).unwrap();
            crate::channel_transform_preview::edit(&mut a, |t| {
                t.quad = t.quad.map(|[x, y]| [x + 2.0, y]);
            });
            let id = texture(&mut a, &ctx, 0, None).unwrap();
            let actual = uploaded_preview_pixels(&ctx, id).unwrap();
            let st = a.session.active().unwrap();
            let (display, _) = crate::canvas::canvas_display(&a, &st.doc, None);
            let preview = a.transform_preview.as_ref().unwrap().channel.as_ref().unwrap();
            assert!(preview.gpu.is_none());
            assert!(
                crate::channel_transform_gpu::Preview::new_move(a.gpu.as_ref().unwrap(), &st.doc, st.active_layer, a.session.tools.background, 2).is_none()
            );
            assert_eq!(
                actual,
                preview
                    .image(&st.channel_view, crate::channel_view::Look::of(&a.session, st), display.as_deref(), &crate::channel_view::Screen::default())
                    .pixels
            );
            assert!(a.gpu.as_ref().unwrap().health().is_ok());
        }

        #[test]
        fn reduced_move_reads_native_samples_at_every_integer_phase() {
            let _lock = photocraft_testkit::gpu_lock();
            let Ok(rs) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                egui_kittest::wgpu::create_render_state(crate::gpu_canvas::wgpu_setup(), Default::default())
            })) else {
                return;
            };
            let gpu = crate::gpu_canvas::GpuCanvas::new(&rs);
            if !crate::channel_transform_gpu::test_supported(&rs) {
                return;
            }
            let background = [0.125, 0.25, 0.375, 1.0];
            for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
                let mut doc = Document::with_background("native Move phases", Size::new(32, 24), ColorMode::Rgb, depth, Color::BLACK);
                let id = doc.layers[0].id;
                for y in 0..24 {
                    for x in 0..32 {
                        let alpha = 0.25 + ((x + y) % 4) as f32 * 0.25;
                        let red = if x % 2 == 0 { 0.15 } else { 0.85 };
                        let blue = if y % 2 == 0 { 0.9 } else { 0.1 };
                        doc.layers[0].surface_mut().unwrap().write_pixel(x, y, &[red, (x % 3) as f32 / 2.0, blue, alpha]);
                    }
                }
                if depth == SampleType::F32 {
                    doc.layers[0].surface_mut().unwrap().write_pixel(5, 3, &[1.5, -0.2, 0.6, 0.7]);
                }
                for k in [2, 3] {
                    let mut fast =
                        crate::channel_transform_gpu::test_wait(&rs, || crate::channel_transform_gpu::Preview::new_move(&gpu, &doc, Some(id), background, k))
                            .unwrap();
                    for target in [json!({"color":1}), json!({"colors":[0,2]})] {
                        let colors = photocraft_engine::color_channels::explicit(&json!({"target":target}), 3).unwrap().unwrap();
                        let mut a = app();
                        a.session.add_document(doc.clone(), None);
                        a.run("channel.target", json!({"colors":colors.indices().collect::<Vec<_>>()})).unwrap();
                        crate::transform_tool::begin(&mut a, &egui::Context::default()).unwrap();
                        let initial = crate::channel_transform_preview::Geometry::of(a.ui.transform.as_ref().unwrap());
                        for (dx, dy) in [(1, 0), (0, 1), (-1, -3), (3, 2)] {
                            let mut expected = doc.clone();
                            photocraft_engine::channel_cmds::move_color_channels(&mut expected, id, colors, dx, dy, background).unwrap();
                            let reduced = crate::proxy::proxy_document(&expected, k);
                            let oracle = Preview::new(&reduced, Some(id), background, false).unwrap();
                            let mut t = initial.clone();
                            t.target = Some(target.clone());
                            t.quad = t.quad.map(|[x, y]| [x + f64::from(dx), y + f64::from(dy)]);
                            for visible in [0u8, 1, 3, 7] {
                                for in_color in [false, true] {
                                    let mut view = a.session.active().unwrap().channel_view.clone();
                                    view.color_hidden = (0..3).map(|i| visible & (1 << i) == 0).collect();
                                    crate::channel_transform_gpu::test_wait(&rs, || fast.texture_move(&t, &view, in_color, false, k, doc.bounds())).unwrap();
                                    let actual = fast.readback();
                                    let expected = oracle.image(
                                        &view,
                                        crate::channel_view::Look { in_color, ..Default::default() },
                                        None,
                                        &crate::channel_view::Screen::default(),
                                    );
                                    let max = actual
                                        .iter()
                                        .zip(&expected.pixels)
                                        .flat_map(|(a, b)| a.to_array().into_iter().zip(b.to_array()).map(|(a, b)| a.abs_diff(b)))
                                        .max()
                                        .unwrap_or(0);
                                    assert!(max <= 2, "{depth:?}/k={k}/{target}/{dx},{dy}/eyes={visible}: {max}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod set_tests;

#[cfg(test)]
mod cylinder_tests;

#[cfg(test)]
mod limits_tests;

#[cfg(test)]
mod mask_view_tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "channel_transform_preview/scratch_tests.rs"]
mod scratch_gpu_tests;
