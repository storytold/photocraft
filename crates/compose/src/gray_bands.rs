//! Fallible, selection-scoped native samples rendered as Mode > Grayscale (#19069).

use craft_cms::Transform;
use photocraft_color::{ColorMode, read_sample, write_sample};
use photocraft_doc::{Document, Fill, Layer, LayerContent, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{AllocationError, Surface};

use crate::{Buffer, BufferAlloc, FallibleBufferAlloc};

#[derive(Debug)]
pub enum Error<E> {
    Allocation(AllocationError),
    Source(String),
    Sink(E),
}

/// Exact Mode-converted metadata owned by the caller for one immutable document render.
/// Preparing it reserves only bounded metadata, never source pixels or a document clone.
pub struct PreparedGradient {
    layer: LayerId,
    fill: Fill,
    ramp: crate::gradient_fill::Ramp,
    cache_matches: bool,
}

impl PreparedGradient {
    /// The caller supplies render metadata after exact Mode conversion/baking, and the result
    /// of comparing the existing cache with the full hypothetical converted Fill (including
    /// retained interpolation metadata). The render Fill may omit that boxed metadata.
    /// Non-gradient fills return `None`; the metadata ceiling includes ramp sort scratch.
    pub fn try_new(layer: LayerId, fill: Fill, cache_matches: bool, max_ramp_bytes: usize) -> Result<Option<Self>, AllocationError> {
        let Some(ramp) = crate::gradient_fill::Ramp::try_new(&fill, max_ramp_bytes)? else { return Ok(None) };
        Ok(Some(Self { layer, fill, ramp, cache_matches }))
    }

    /// Sort prepared entries by this key before rendering. Duplicate keys are rejected.
    pub fn layer(&self) -> LayerId {
        self.layer
    }
}

fn find_gradient(gradients: &[PreparedGradient], layer: LayerId) -> Option<&PreparedGradient> {
    gradients.binary_search_by_key(&layer, |gradient| gradient.layer).ok().and_then(|index| gradients.get(index))
}

/// Whether native projection supports this document's source samples and style metadata. Callers can retain their legacy capture for the remaining sources.
pub fn supports(doc: &Document) -> bool {
    supports_with_gradients(doc, &[])
}

/// Prepared entries must be unique and sorted by layer identity. A missing gradient keeps the
/// document ineligible, so existing callers cannot accidentally fall through an RGB view.
pub fn supports_with_gradients(doc: &Document, gradients: &[PreparedGradient]) -> bool {
    supports_sources(doc, Some(gradients))
}

/// Allocation-free preflight before preparing any gradients. Other unsupported styles/caches
/// still select the caller's legacy path even if its gradient preparation budget is exhausted.
pub fn supports_gradient_sources(doc: &Document) -> bool {
    supports_sources(doc, None)
}

fn supports_sources(doc: &Document, gradients: Option<&[PreparedGradient]>) -> bool {
    fn layers_supported(layers: &[Layer], mode: ColorMode, depth: usize, gradients: Option<&[PreparedGradient]>) -> bool {
        depth <= 64
            && layers.iter().filter(|l| l.visible).all(|l| {
                l.frame.as_ref().is_none_or(|frame| frame.stroke.is_none())
                    && !crate::effects::has_effects(l)
                    && match &l.content {
                        LayerContent::Group(g) => {
                            // Custom backgrounds are sRGB metadata, including neutral colours; native Gray must not read them as Gray samples.
                            g.artboard.as_ref().is_none_or(|artboard| !matches!(&artboard.background, photocraft_doc::ArtboardBackground::Custom(_)))
                                && g.frame_stroke.is_none()
                                && layers_supported(&g.children, mode, depth + 1, gradients)
                        }
                        LayerContent::Adjustment(_) => true,
                        LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Smart(_) | LayerContent::Strokes(_) => {
                            l.surface().is_none_or(|s| s.format().mode == mode)
                        }
                        LayerContent::Shape(shape) => shape.stroke.is_none() && l.surface().is_none_or(|s| s.format().mode == mode),
                        // A solid descriptor can carry another mode even in a native document; keep the intentional conversion mode-skip.
                        LayerContent::Fill(Fill::Solid(color)) => {
                            color.mode == mode && l.fill_cache.as_ref().is_none_or(|cache| cache.surface.format().mode == mode)
                        }
                        LayerContent::Fill(Fill::Gradient { .. }) => {
                            gradients.is_none_or(|prepared| find_gradient(prepared, l.id).is_some())
                                && l.fill_cache.as_ref().is_none_or(|cache| cache.surface.format().mode == mode)
                        }
                        LayerContent::Fill(_) => false,
                    }
            })
    }
    gradients.is_none_or(|prepared| prepared.array_windows::<2>().all(|[left, right]| left.layer < right.layer))
        && matches!(doc.mode, ColorMode::Cmyk | ColorMode::Lab)
        && layers_supported(&doc.layers, doc.mode, 0, gradients)
}

/// Render native CMYK/Lab layer samples through `transform` before Gray composition, matching
/// Mode > Grayscale's per-layer conversion and depth quantization without a document clone.
/// Only requested source tiles are read; their sample storage and RGBA buffers are fallible.
/// Styles requiring converted colour metadata remain explicitly unsupported rather than falling
/// through an RGB view. Existing render entry points retain their original behavior.
pub fn render<E>(doc: &Document, area: Rect, rows: i32, transform: &Transform, sink: impl FnMut(Buffer) -> Result<(), E>) -> Result<(), Error<E>> {
    render_with_gradients(doc, area, rows, transform, &[], sink)
}

/// Render using exact converted gradients borrowed for the whole call, prepared once rather
/// than cloned or baked per tile. The document must remain unchanged since their preparation.
pub fn render_with_gradients<E>(
    doc: &Document,
    area: Rect,
    rows: i32,
    transform: &Transform,
    gradients: &[PreparedGradient],
    mut sink: impl FnMut(Buffer) -> Result<(), E>,
) -> Result<(), Error<E>> {
    if !matches!(doc.mode, ColorMode::Cmyk | ColorMode::Lab) || transform.inputs() != doc.mode.color_channels() || transform.outputs() != 1 {
        return Err(Error::Source("expected a native CMYK/Lab to Gray transform".into()));
    }
    if !supports_with_gradients(doc, gradients) {
        return Err(Error::Source("native Gray projection does not yet support these styles or source cache formats".into()));
    }
    let alloc = GrayAlloc { transform, mode: doc.mode, selection: doc.selection.as_ref(), gradients };
    match crate::render::render_bands_with_alloc(doc, area, rows, None, &alloc, &mut sink) {
        Ok(()) => Ok(()),
        Err(crate::render::RenderBandsCoreError::Sink(e)) => Err(Error::Sink(e)),
        Err(crate::render::RenderBandsCoreError::Allocation(AllocError::Allocation(e))) => Err(Error::Allocation(e)),
        Err(crate::render::RenderBandsCoreError::Allocation(AllocError::Source(e))) => Err(Error::Source(e)),
    }
}

#[derive(Debug)]
enum AllocError {
    Allocation(AllocationError),
    Source(String),
}

struct GrayAlloc<'a> {
    transform: &'a Transform,
    mode: ColorMode,
    selection: Option<&'a Surface>,
    gradients: &'a [PreparedGradient],
}

impl BufferAlloc for GrayAlloc<'_> {
    type Error = AllocError;
    fn render_mode(&self) -> Option<ColorMode> {
        Some(ColorMode::Grayscale)
    }
    fn fill(&self, fill: &Fill) -> Option<Fill> {
        let Fill::Solid(original) = fill else { return None };
        let mut color = *original;
        photocraft_color::convert::convert_color_with_transform(&mut color, self.mode, ColorMode::Grayscale, self.transform);
        Some(Fill::Solid(color))
    }
    fn gradient(&self, layer: LayerId) -> Option<(&Fill, &crate::gradient_fill::Ramp, bool)> {
        find_gradient(self.gradients, layer).map(|gradient| (&gradient.fill, &gradient.ramp, gradient.cache_matches))
    }
    fn filled(&self, rect: Rect, color: [f32; 4]) -> Result<Buffer, Self::Error> {
        FallibleBufferAlloc.filled(rect, color).map_err(AllocError::Allocation)
    }
    fn clone(&self, buffer: &Buffer) -> Result<Buffer, Self::Error> {
        FallibleBufferAlloc.clone(buffer).map_err(AllocError::Allocation)
    }
    fn scalar_filled(&self, rect: Rect, value: f32) -> Result<Vec<f32>, Self::Error> {
        FallibleBufferAlloc.scalar_filled(rect, value).map_err(AllocError::Allocation)
    }
    fn surface(&self, surface: &Surface, rect: Rect) -> Result<Option<Buffer>, Self::Error> {
        self.surface_with_coverage(surface, rect, None)
    }
    fn surface_with_coverage(&self, surface: &Surface, rect: Rect, coverage: Option<&[f32]>) -> Result<Option<Buffer>, Self::Error> {
        let format = surface.format();
        if format.mode != self.mode {
            return Err(AllocError::Source("brush source surface does not match the document's native colour model".into()));
        }
        let mut output = self.filled(rect, [0.0; 4])?;
        let source = surface.try_read_region(rect).map_err(AllocError::Allocation)?;
        let channels = format.channels();
        let width = rect.width().max(1) as usize;
        let mut converted = [0.0; 16];
        for (i, (pixel, result)) in source.chunks_exact(channels).zip(&mut output.px).enumerate() {
            let alpha = if format.alpha { pixel.get(channels - 1).copied().unwrap_or(0.0) } else { 1.0 };
            let x = rect.x0.saturating_add((i % width) as i32);
            let y = rect.y0.saturating_add((i / width) as i32);
            if alpha == 0.0
                || self.selection.is_some_and(|mask| mask.sample_channel(x, y, 0) == 0.0)
                || coverage.and_then(|mask| mask.get(i)).is_some_and(|value| *value == 0.0)
            {
                continue;
            }
            if pixel.iter().any(|v| !v.is_finite()) {
                return Err(AllocError::Source("brush source contains a non-finite colour channel".into()));
            }
            self.transform.eval(pixel, &mut converted).map_err(|e| AllocError::Source(e.to_string()))?;
            if !converted[0].is_finite() {
                return Err(AllocError::Source("brush source converted to a non-finite gray value".into()));
            }
            // Mode conversion writes back at the source depth before compositing. Match that
            // rounding (and preserve F32 values), then composite these numeric Gray samples.
            let mut encoded = [0u8; 4];
            write_sample(&mut encoded, format.sample, 0, converted[0]);
            let gray = read_sample(&encoded, format.sample, 0);
            *result = [gray, gray, gray, alpha];
        }
        Ok(Some(output))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod render_tests;

#[cfg(test)]
mod gradient_tests;

#[cfg(test)]
mod eligibility_tests;
