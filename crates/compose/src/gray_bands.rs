//! Fallible, selection-scoped native samples rendered as Mode > Grayscale (#19069).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use craft_cms::Transform;
use photocraft_color::{ColorMode, PixelFormat, SampleType, read_sample, write_sample};
use photocraft_doc::vector::ShapeStroke;
use photocraft_doc::{Document, Effects, Fill, Layer, LayerContent, LayerId};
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

/// Exact Mode-converted layer effects owned by the caller for one immutable document render.
pub struct PreparedEffects {
    layer: LayerId,
    effects: Effects,
}

impl PreparedEffects {
    pub fn new(layer: LayerId, effects: Effects) -> Self {
        Self { layer, effects }
    }

    /// Sort prepared entries by this key before rendering. Duplicate keys are rejected.
    pub fn layer(&self) -> LayerId {
        self.layer
    }
}

/// Exact Mode-converted stroked shape fill and stroke metadata owned by the caller for one render.
pub struct PreparedShape {
    layer: LayerId,
    fill: Option<Fill>,
    stroke: Option<ShapeStroke>,
}

impl PreparedShape {
    pub fn new(layer: LayerId, fill: Option<Fill>, stroke: Option<ShapeStroke>) -> Self {
        Self { layer, fill, stroke }
    }

    /// Sort prepared entries by this key before rendering. Duplicate keys are rejected.
    pub fn layer(&self) -> LayerId {
        self.layer
    }
}

/// Borrowed Mode-converted style metadata for one immutable native Gray render.
#[derive(Default)]
pub struct PreparedStyles<'a> {
    pub gradients: &'a [PreparedGradient],
    pub effects: &'a [PreparedEffects],
    pub shapes: &'a [PreparedShape],
    /// Working bytes the layer effects' maps and silhouettes may take together; a build that would
    /// pass it is refused before it allocates. `None`: no limit.
    pub max_effect_bytes: Option<u64>,
}

fn find_gradient(gradients: &[PreparedGradient], layer: LayerId) -> Option<&PreparedGradient> {
    gradients.binary_search_by_key(&layer, |gradient| gradient.layer).ok().and_then(|index| gradients.get(index))
}

fn find_effects(effects: &[PreparedEffects], layer: LayerId) -> Option<&PreparedEffects> {
    effects.binary_search_by_key(&layer, |entry| entry.layer).ok().and_then(|index| effects.get(index))
}

fn find_shape(shapes: &[PreparedShape], layer: LayerId) -> Option<&PreparedShape> {
    shapes.binary_search_by_key(&layer, |entry| entry.layer).ok().and_then(|index| shapes.get(index))
}

/// Whether native projection supports this document without extra prepared style metadata.
pub fn supports(doc: &Document) -> bool {
    supports_styles(doc, &PreparedStyles::default())
}

/// Prepared entries must be unique and sorted by layer identity. A missing prepared entry keeps
/// the document ineligible, so callers cannot accidentally fall through an RGB view.
pub fn supports_with_gradients(doc: &Document, gradients: &[PreparedGradient]) -> bool {
    supports_styles(doc, &PreparedStyles { gradients, ..PreparedStyles::default() })
}

/// Prepared entries must be unique and sorted by layer identity. Every visible gradient fill,
/// enabled effect stack, and stroked shape must have a matching prepared entry.
pub fn supports_styles(doc: &Document, styles: &PreparedStyles<'_>) -> bool {
    supports_sources(doc, Some(styles))
}

/// Allocation-free preflight before preparing any style metadata.
pub fn supports_gradient_sources(doc: &Document) -> bool {
    supports_sources(doc, None)
}

fn supports_sources(doc: &Document, styles: Option<&PreparedStyles<'_>>) -> bool {
    fn layers_supported(layers: &[Layer], depth: usize, styles: Option<&PreparedStyles<'_>>) -> bool {
        depth <= 64
            && layers.iter().filter(|l| l.visible).all(|l| {
                let fx_ok = !crate::effects::has_effects(l) || styles.is_none_or(|prepared| find_effects(prepared.effects, l.id).is_some());
                fx_ok
                    && match &l.content {
                        LayerContent::Group(g) => layers_supported(&g.children, depth + 1, styles),
                        LayerContent::Adjustment(_) | LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Smart(_) => true,
                        LayerContent::Shape(shape) => shape.stroke.is_none() || styles.is_none_or(|prepared| find_shape(prepared.shapes, l.id).is_some()),
                        LayerContent::Fill(Fill::Gradient { .. }) => styles.is_none_or(|prepared| find_gradient(prepared.gradients, l.id).is_some()),
                        LayerContent::Fill(Fill::Solid(_) | Fill::Pattern { .. }) => true,
                        LayerContent::Filter(_) => false,
                    }
            })
    }
    let sorted = styles.is_none_or(|prepared| {
        prepared.gradients.array_windows::<2>().all(|[left, right]| left.layer < right.layer)
            && prepared.effects.array_windows::<2>().all(|[left, right]| left.layer < right.layer)
            && prepared.shapes.array_windows::<2>().all(|[left, right]| left.layer < right.layer)
    });
    sorted && matches!(doc.mode, ColorMode::Cmyk | ColorMode::Lab) && layers_supported(&doc.layers, 0, styles)
}

/// Render native CMYK/Lab layer samples through `transform` before Gray composition, matching
/// Mode > Grayscale's per-layer conversion and depth quantization without a document clone.
/// Only requested source tiles are read; their sample storage and RGBA buffers are fallible.
/// Existing render entry points retain their original behavior.
pub fn render<E>(doc: &Document, area: Rect, rows: i32, transform: &Transform, sink: impl FnMut(Buffer) -> Result<(), E>) -> Result<(), Error<E>> {
    render_with_styles(doc, area, rows, transform, &PreparedStyles::default(), sink)
}

/// Render using exact converted gradients borrowed for the whole call, prepared once rather
/// than cloned or baked per tile. The document must remain unchanged since their preparation.
pub fn render_with_gradients<E>(
    doc: &Document,
    area: Rect,
    rows: i32,
    transform: &Transform,
    gradients: &[PreparedGradient],
    sink: impl FnMut(Buffer) -> Result<(), E>,
) -> Result<(), Error<E>> {
    render_with_styles(doc, area, rows, transform, &PreparedStyles { gradients, ..PreparedStyles::default() }, sink)
}

/// Render using exact Mode-converted gradients, effects, stroked shapes, and pattern space
/// borrowed for the whole call. The document must remain unchanged since their preparation.
pub fn render_with_styles<E>(
    doc: &Document,
    area: Rect,
    rows: i32,
    transform: &Transform,
    styles: &PreparedStyles<'_>,
    mut sink: impl FnMut(Buffer) -> Result<(), E>,
) -> Result<(), Error<E>> {
    if !matches!(doc.mode, ColorMode::Cmyk | ColorMode::Lab) || transform.inputs() != doc.mode.color_channels() || transform.outputs() != 1 {
        return Err(Error::Source("expected a native CMYK/Lab to Gray transform".into()));
    }
    if !supports_styles(doc, styles) {
        return Err(Error::Source("native Gray projection is missing required prepared style metadata".into()));
    }
    let cmyk = crate::cmyk_space(doc);
    let pattern_failed = AtomicBool::new(false);
    let alloc = GrayAlloc {
        transform,
        mode: doc.mode,
        doc_depth: doc.depth,
        cmyk: cmyk.as_ref(),
        selection: doc.selection.as_ref(),
        styles,
        pattern_failed: &pattern_failed,
        effect_bytes: AtomicU64::new(0),
    };
    let result = match crate::render::render_bands_with_alloc(doc, area, rows, None, &alloc, &mut sink) {
        Ok(()) => Ok(()),
        Err(crate::render::RenderBandsCoreError::Sink(e)) => Err(Error::Sink(e)),
        Err(crate::render::RenderBandsCoreError::Allocation(AllocError::Allocation(e))) => Err(Error::Allocation(e)),
        Err(crate::render::RenderBandsCoreError::Allocation(AllocError::Source(e))) => Err(Error::Source(e)),
    };
    if result.is_ok() && pattern_failed.load(Ordering::Relaxed) {
        return Err(Error::Source("a pattern has a colour that cannot be converted to gray".into()));
    }
    result
}

#[derive(Debug)]
enum AllocError {
    Allocation(AllocationError),
    Source(String),
}

struct GrayAlloc<'a> {
    transform: &'a Transform,
    mode: ColorMode,
    doc_depth: SampleType,
    cmyk: Option<&'a std::sync::Arc<photocraft_color::convert::CmykSpace>>,
    selection: Option<&'a Surface>,
    styles: &'a PreparedStyles<'a>,
    /// See [`crate::pattern::NativePatternGray::failed`].
    pattern_failed: &'a AtomicBool,
    /// Bytes reserved by the effect builds under way.
    effect_bytes: AtomicU64,
}

impl GrayAlloc<'_> {
    /// `silhouette`: the read shapes an effect, so unselected pixels count too. Only their alpha
    /// matters there, so a colour that cannot be converted is no error for them.
    fn read_surface(&self, surface: &Surface, rect: Rect, coverage: Option<&[f32]>, silhouette: bool) -> Result<Option<Buffer>, AllocError> {
        let mut output = self.filled(rect, [0.0; 4])?;
        let format = surface.format();
        let channels = format.channels();
        let width = rect.width().max(1) as usize;
        // A silhouette can span the whole canvas: hold the source samples of a few rows only.
        let mut top = rect.y0;
        while top < rect.y1 {
            let bottom = top.saturating_add(crate::RENDER_TILE).min(rect.y1);
            let source = surface.try_read_region(Rect::new(rect.x0, top, rect.x1, bottom)).map_err(AllocError::Allocation)?;
            let first = (top - rect.y0) as usize * width;
            for (i, (pixel, result)) in source.chunks_exact(channels).zip(output.px.iter_mut().skip(first)).enumerate() {
                let alpha = if format.alpha { pixel.get(channels - 1).copied().unwrap_or(0.0) } else { 1.0 };
                if alpha == 0.0 || coverage.and_then(|mask| mask.get(first + i)).is_some_and(|value| *value == 0.0) {
                    continue;
                }
                let x = rect.x0.saturating_add((i % width) as i32);
                let y = top.saturating_add((i / width) as i32);
                let selected = self.selection.is_none_or(|mask| mask.sample_channel(x, y, 0) != 0.0);
                if !selected && !silhouette {
                    continue;
                }
                *result = match self.convert(&format, pixel, alpha) {
                    Ok(gray) => gray,
                    Err(_) if !selected && alpha.is_finite() => [0.0, 0.0, 0.0, alpha],
                    Err(e) => return Err(e),
                };
            }
            top = bottom;
        }
        Ok(Some(output))
    }

    /// One source pixel as Mode > Grayscale stores it, in RGBA.
    fn convert(&self, format: &PixelFormat, pixel: &[f32], alpha: f32) -> Result<[f32; 4], AllocError> {
        if pixel.iter().any(|v| !v.is_finite()) {
            return Err(AllocError::Source("brush source contains a non-finite colour channel".into()));
        }
        let native = format.mode == self.mode;
        let quantize_depth = if native { format.sample } else { self.doc_depth };
        let raw_gray = if native {
            let mut converted = [0.0; 16];
            self.transform.eval(pixel, &mut converted).map_err(|e| AllocError::Source(e.to_string()))?;
            converted[0]
        } else if matches!(format.mode, ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone) {
            pixel[0]
        } else {
            let rgba = photocraft_raster::to_rgba(format, pixel);
            photocraft_color::convert::rgb_to_gray([rgba[0], rgba[1], rgba[2]])
        };
        if !raw_gray.is_finite() {
            return Err(AllocError::Source("brush source converted to a non-finite gray value".into()));
        }
        // Mode conversion writes back at the target depth before compositing. Match that
        // rounding (and preserve F32 values), then composite these numeric Gray samples.
        let mut encoded = [0u8; 4];
        write_sample(&mut encoded, quantize_depth, 0, raw_gray);
        let gray = read_sample(&encoded, quantize_depth, 0);
        let out_alpha = if !native && format.alpha && format.sample != quantize_depth {
            write_sample(&mut encoded, quantize_depth, 0, alpha);
            read_sample(&encoded, quantize_depth, 0)
        } else {
            alpha
        };
        Ok([gray, gray, gray, out_alpha])
    }
}

impl BufferAlloc for GrayAlloc<'_> {
    type Error = AllocError;
    fn render_mode(&self) -> Option<ColorMode> {
        Some(ColorMode::Grayscale)
    }
    fn native_pattern_gray(&self) -> Option<crate::pattern::NativePatternGray<'_>> {
        Some(crate::pattern::NativePatternGray {
            mode: self.mode,
            depth: self.doc_depth,
            transform: self.transform,
            cmyk: self.cmyk,
            failed: self.pattern_failed,
        })
    }
    fn fill(&self, fill: &Fill) -> Option<Fill> {
        let Fill::Solid(original) = fill else { return None };
        let mut color = *original;
        photocraft_color::convert::convert_color_with_transform(&mut color, self.mode, ColorMode::Grayscale, self.transform);
        Some(Fill::Solid(color))
    }
    fn gradient(&self, layer: LayerId) -> Option<(&Fill, &crate::gradient_fill::Ramp, bool)> {
        find_gradient(self.styles.gradients, layer).map(|gradient| (&gradient.fill, &gradient.ramp, gradient.cache_matches))
    }
    fn effects(&self, layer: LayerId) -> Option<&Effects> {
        find_effects(self.styles.effects, layer).map(|entry| &entry.effects)
    }
    fn shape(&self, layer: LayerId) -> Option<(Option<&Fill>, Option<&ShapeStroke>)> {
        find_shape(self.styles.shapes, layer).map(|entry| (entry.fill.as_ref(), entry.stroke.as_ref()))
    }
    fn reserve_effect_bytes(&self, held: u64, bytes: u64) -> Result<(), Self::Error> {
        let building = self.effect_bytes.fetch_add(bytes, Ordering::Relaxed);
        let needed = held.saturating_add(building).saturating_add(bytes);
        if self.styles.max_effect_bytes.is_some_and(|limit| needed > limit) {
            self.release_effect_bytes(bytes);
            return Err(AllocError::Allocation(AllocationError::NotEnoughMemory { bytes: usize::try_from(needed).unwrap_or(usize::MAX) }));
        }
        Ok(())
    }
    fn release_effect_bytes(&self, bytes: u64) {
        self.effect_bytes.fetch_sub(bytes, Ordering::Relaxed);
    }
    fn filter_failed(&self, message: String) -> Result<(), Self::Error> {
        Err(AllocError::Source(message))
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
        self.read_surface(surface, rect, None, false)
    }
    fn surface_with_coverage(&self, surface: &Surface, rect: Rect, coverage: Option<&[f32]>) -> Result<Option<Buffer>, Self::Error> {
        self.read_surface(surface, rect, coverage, false)
    }
    fn surface_for_effect_shape(&self, surface: &Surface, rect: Rect, coverage: Option<&[f32]>) -> Result<Option<Buffer>, Self::Error> {
        self.read_surface(surface, rect, coverage, true)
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

#[cfg(test)]
mod source_limit_tests;
