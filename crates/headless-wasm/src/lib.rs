#![cfg(target_arch = "wasm32")]

//! Browser and server bindings for reading and rendering a layered document.

mod psd_source;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use craft_psd::descriptor::Value;
use photocraft_algo::transform::Homography;
use photocraft_algo::warp::{place_source_projective_sampled, place_source_sampled};
use photocraft_color::convert::with_cmyk_space;
use photocraft_color::{ColorMode, PixelFormat};
use photocraft_compose::{Buffer, change_bounds, cmyk_space, render_bands};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, SmartObject, SmartSource};
use photocraft_geom::Rect;
use photocraft_io::{ImportOptions, IoError, import_source_with_options};
use photocraft_raster::{Interrupt, Surface};
use psd_source::PsdReader;
use wasm_bindgen::prelude::*;

/// The compositor draws square tiles, and a band of them at a time.
const TILE: i32 = photocraft_compose::RENDER_TILE;

/// The name of the JavaScript error for a PSD that does not fit in memory.
const MEMORY_LIMIT_ERROR: &str = "PsdMemoryLimit";

thread_local! {
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// A panic otherwise reaches JavaScript as a bare "unreachable".
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| PANIC.set(Some(info.to_string()))));
}

/// Why the engine stopped, or nothing when it ran out of memory, which aborts without a panic.
#[wasm_bindgen(js_name = panicMessage)]
pub fn panic_message() -> Option<String> {
    PANIC.take()
}

fn err(message: impl std::fmt::Display) -> JsError {
    JsError::new(&message.to_string())
}

fn memory_limit(message: impl std::fmt::Display) -> JsValue {
    let error = js_sys::Error::new(&message.to_string());
    error.set_name(MEMORY_LIMIT_ERROR);
    error.into()
}

fn open_error(error: &IoError) -> JsValue {
    match error {
        IoError::PsdImportBudget { .. } | IoError::PsdApprovalRequired { .. } | IoError::OutOfMemory(_) => memory_limit(error),
        _ => err(error).into(),
    }
}

#[wasm_bindgen(typescript_custom_section)]
const OPEN_OPTIONS: &str = "
export interface OpenOptions {
    /** ICC profile for an untagged CMYK document. Defaults to PhotoCraft's conversion. */
    defaultCmykProfile?: Uint8Array;
    /** Discard the pixels of hidden layers while opening. Defaults to false. */
    skipHiddenPixels?: boolean;
    /** Reject documents the importer could only recover partially. Defaults to false. */
    rejectDamaged?: boolean;
    /** Approve imports above PhotoCraft's default memory threshold. Defaults to false. */
    allowLargePsd?: boolean;
}
";

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "OpenOptions")]
    pub type OpenOptions;

    #[wasm_bindgen(method, getter, js_name = defaultCmykProfile)]
    fn default_cmyk_profile(this: &OpenOptions) -> Option<js_sys::Uint8Array>;
    #[wasm_bindgen(method, getter, js_name = skipHiddenPixels)]
    fn skip_hidden_pixels(this: &OpenOptions) -> Option<bool>;
    #[wasm_bindgen(method, getter, js_name = rejectDamaged)]
    fn reject_damaged(this: &OpenOptions) -> Option<bool>;
    #[wasm_bindgen(method, getter, js_name = allowLargePsd)]
    fn allow_large_psd(this: &OpenOptions) -> Option<bool>;
}

fn rgba_size(width: u32, height: u32) -> Option<usize> {
    (width as usize).checked_mul(height as usize)?.checked_mul(4)
}

fn checked_rect(left: i32, top: i32, width: u32, height: u32) -> Result<Rect, JsError> {
    let right = i32::try_from(i64::from(left) + i64::from(width));
    let bottom = i32::try_from(i64::from(top) + i64::from(height));
    let (Ok(right), Ok(bottom)) = (right, bottom) else {
        return Err(err("the layer bounds exceed the supported coordinate range"));
    };
    if width > i32::MAX as u32 || height > i32::MAX as u32 || rgba_size(width, height).is_none() {
        return Err(err("the layer area is too large"));
    }
    Ok(Rect::new(left, top, right, bottom))
}

/// A layer whose contents can be replaced.
#[wasm_bindgen(getter_with_clone)]
pub struct SmartObjectLayer {
    /// The layer's place among all layers, because not every PSD gives its layers ids.
    #[wasm_bindgen(readonly)]
    pub layer: u32,
    /// The contents it shows, which several layers can share.
    #[wasm_bindgen(readonly)]
    pub contents: String,
    #[wasm_bindgen(readonly)]
    pub name: String,
    /// The size of the original contents, when the file says.
    #[wasm_bindgen(readonly)]
    pub width: Option<f64>,
    #[wasm_bindgen(readonly)]
    pub height: Option<f64>,
}

#[wasm_bindgen]
pub struct PsdDocument {
    doc: Document,
    /// Photoshop's own rendering of each replaced smart object, for putting the original back.
    originals: HashMap<LayerId, Option<Surface>>,
    /// Straight-alpha RGBA of the whole canvas at `reduction`, kept so an edit only redraws what
    /// it changed.
    pixels: Vec<u8>,
    warnings: Vec<String>,
    reduction: u32,
    /// What `pixels` no longer shows correctly.
    stale: Rect,
}

#[wasm_bindgen]
impl PsdDocument {
    #[wasm_bindgen(constructor)]
    pub fn new(psd: PsdReader, options: Option<OpenOptions>) -> Result<PsdDocument, JsValue> {
        let import_options =
            ImportOptions { psd_high_memory_approved: options.as_ref().and_then(OpenOptions::allow_large_psd).unwrap_or(false), ..ImportOptions::default() };
        let skip_hidden_pixels = options.as_ref().and_then(OpenOptions::skip_hidden_pixels).unwrap_or(false);
        let reject_damaged = options.as_ref().and_then(OpenOptions::reject_damaged).unwrap_or(false);
        let opened = psd_source::with_source(psd, |source| {
            let source = if skip_hidden_pixels { psd_source::without_hidden_pixels(source) } else { source };
            import_source_with_options("document.psd", source, &Interrupt::NONE, &import_options)
        })?;
        let (opened, damaged) = opened.map_err(|error| open_error(&error))?;
        if reject_damaged && damaged {
            // The importer leaves out what it cannot read, which would be a wrong document.
            return Err(err(format!("the PSD is damaged: {}", opened.warnings.join("; "))).into());
        }
        let mut doc = opened.document;
        // Only a PSD save reads these, and the embedded art in them can outweigh the layers.
        doc.metadata.psd_global_blocks.clear();
        doc.metadata.psd_resources.clear();
        drop_embedded_files(&mut doc.layers);
        if doc.mode == ColorMode::Cmyk && doc.icc_profile.is_none() {
            doc.icc_profile = options.and_then(|options| options.default_cmyk_profile()).map(|profile| Arc::new(profile.to_vec()));
        }
        let stale = doc.bounds();
        let warnings = opened.warnings;
        Ok(PsdDocument { doc, originals: HashMap::new(), pixels: Vec::new(), warnings, reduction: 1, stale })
    }

    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.doc.size.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.doc.size.height
    }

    /// Diagnostics emitted by the PSD importer.
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }

    /// The smart objects, bottom to top.
    #[wasm_bindgen(js_name = smartObjects)]
    pub fn smart_objects(&self) -> Vec<SmartObjectLayer> {
        (0..).zip(self.doc.walk()).filter_map(|(index, (_, _, layer))| describe(index, layer)).collect()
    }

    /// Draws `rgba` (straight alpha, as many pixels as the smart object's original contents) in
    /// place of the contents, through the object's transform, perspective and warp.
    #[wasm_bindgen(js_name = setContents)]
    pub fn set_contents(&mut self, layer: u32, width: u32, height: u32, rgba: &[u8]) -> Result<(), JsError> {
        if rgba_size(width, height) != Some(rgba.len()) || width == 0 || height == 0 {
            return Err(err("the contents do not match their size"));
        }
        let id = self.find(layer)?;
        let object = smart(self.doc.layer(id))?;
        // A warp is defined over its own box, which does not always start at the origin.
        let (left, top) = object.warp.as_ref().map_or((0, 0), |w| (w.bounds[0].round() as i32, w.bounds[1].round() as i32));
        let bounds = checked_rect(left, top, width, height)?;
        let format = self.doc.pixel_format();
        let contents = Surface::from_interleaved(PixelFormat::RGBA8, bounds, rgba);
        let contents = if contents.format() == format { contents } else { self.convert(&contents, format) };
        let placed = place(object, &contents, bounds)?;
        self.replace_rendering(id, Some(placed))
    }

    /// Puts Photoshop's own rendering of the original contents back.
    #[wasm_bindgen(js_name = resetContents)]
    pub fn reset_contents(&mut self, layer: u32) -> Result<(), JsError> {
        let id = self.find(layer)?;
        match self.originals.get(&id).cloned() {
            Some(original) => self.replace_rendering(id, original),
            None => Ok(()),
        }
    }

    /// Composites what changed since the last call, averaging squares of `reduction` pixels (a
    /// power of two) into one, and returns the address of the RGBA pixels. Each side is rounded
    /// up. Valid until the next call.
    pub fn render(&mut self, reduction: u32) -> Result<*const u8, JsValue> {
        if !reduction.is_power_of_two() || reduction > TILE as u32 {
            return Err(err("the reduction must be a power of two no larger than a tile").into());
        }
        let canvas = self.doc.bounds();
        if reduction != self.reduction {
            self.reduction = reduction;
            self.pixels = Vec::new();
            self.stale = canvas;
        }
        let width = canvas.width().div_ceil(reduction);
        let height = canvas.height().div_ceil(reduction);
        let size = rgba_size(width, height).ok_or_else(|| memory_limit("render is too large"))?;
        let stride = rgba_size(width, 1).ok_or_else(|| memory_limit("render row is too large"))?;
        self.pixels.try_reserve_exact(size - self.pixels.len()).map_err(memory_limit)?;
        self.pixels.resize(size, 0);
        // Whole tiles, so the squares being averaged always line up.
        let area = whole_tiles(self.stale).intersect(&canvas);
        if !area.is_empty() {
            let pixels = &mut self.pixels;
            let step = reduction as i32;
            let drawn = render_bands(&self.doc, area, TILE, |band| {
                let (left, top) = ((band.rect.x0 / step) as usize * 4, (band.rect.y0 / step) as usize);
                let row = band.rect.width().div_ceil(reduction) as usize * 4;
                for (y, line) in reduce(&band, reduction).chunks_exact(row).enumerate() {
                    let at = (top + y) * stride + left;
                    if let Some(out) = pixels.get_mut(at..at + row) {
                        out.copy_from_slice(line);
                    }
                }
                Ok::<(), std::convert::Infallible>(())
            });
            match drawn {
                Ok(()) => self.stale = Rect::EMPTY,
                Err(never) => match never {},
            }
        }
        Ok(self.pixels.as_ptr())
    }

    /// The document at full size, whatever size it is being shown at.
    #[wasm_bindgen(js_name = toPng)]
    pub fn to_png(&self) -> Result<Vec<u8>, JsError> {
        use std::io::Write;

        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, self.width(), self.height());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(err)?;
        // A band at a time, so the full-size pixels are never all in memory.
        let mut rows = writer.stream_writer().map_err(err)?;
        render_bands(&self.doc, self.doc.bounds(), TILE, |band| rows.write_all(&band.to_rgba8().pixels)).map_err(err)?;
        rows.finish().map_err(err)?;
        writer.finish().map_err(err)?;
        Ok(file)
    }

    /// A smart object's own pixels inside an area, for writing it into a PSD.
    #[wasm_bindgen(js_name = layerPixels)]
    pub fn layer_pixels(&self, layer: u32, left: i32, top: i32, width: u32, height: u32) -> Result<Vec<u8>, JsError> {
        let id = self.find(layer)?;
        let Some(surface) = smart(self.doc.layer(id))?.cache.as_ref() else {
            return Err(err("the smart object has no rendering"));
        };
        let area = checked_rect(left, top, width, height)?;
        Ok(self.convert(surface, PixelFormat::RGBA8).to_interleaved(area))
    }

    /// Where a smart object's pixels are: left, top, right, bottom.
    #[wasm_bindgen(js_name = layerBounds)]
    pub fn layer_bounds(&self, layer: u32) -> Result<Vec<i32>, JsError> {
        let id = self.find(layer)?;
        let b = smart(self.doc.layer(id))?.cache.as_ref().map_or(Rect::EMPTY, Surface::content_bounds);
        Ok(vec![b.x0, b.y0, b.x1, b.y1])
    }
}

impl PsdDocument {
    fn find(&self, index: u32) -> Result<LayerId, JsError> {
        self.doc.walk().get(index as usize).map(|(_, _, layer)| layer.id).ok_or_else(|| err(format!("the PSD has no layer {index}")))
    }

    /// Art placed in a CMYK document has to turn into ink, and back, the way the rest of it does.
    fn convert(&self, surface: &Surface, format: PixelFormat) -> Surface {
        with_cmyk_space(cmyk_space(&self.doc).as_ref(), || surface.convert(format))
    }

    fn replace_rendering(&mut self, id: LayerId, rendering: Option<Surface>) -> Result<(), JsError> {
        let original = smart(self.doc.layer(id))?.cache.clone();
        self.originals.entry(id).or_insert(original);
        self.edit(id, |l| {
            let LayerContent::Smart(sm) = &mut l.content else { return Err(err("the layer is not a smart object")) };
            sm.cache = rendering;
            Ok(())
        })
    }

    /// Runs `change` on one layer and marks everything its old and new appearance reach as stale.
    fn edit(&mut self, id: LayerId, change: impl FnOnce(&mut Layer) -> Result<(), JsError>) -> Result<(), JsError> {
        let canvas = self.doc.bounds();
        let before = self.reach(id, canvas);
        change(self.doc.layer_mut(id).ok_or_else(|| err("the layer is gone"))?)?;
        let after = self.reach(id, canvas);
        self.stale = join(join(self.stale, before), after).intersect(&canvas);
        Ok(())
    }

    /// Takes the whole root layer: inside a group, the group's own effects and masks decide how
    /// far a change spreads.
    fn reach(&self, id: LayerId, canvas: Rect) -> Rect {
        let root = self.doc.layers.iter().find(|root| contains(root, id));
        root.and_then(|root| change_bounds(root, canvas)).unwrap_or(canvas)
    }
}

/// Averages squares of `by` pixels into one, weighing each color by its alpha.
fn reduce(band: &Buffer, by: u32) -> Vec<u8> {
    if by == 1 {
        return band.to_rgba8().pixels;
    }
    let by = by as usize;
    let (width, height) = (band.rect.width() as usize, band.rect.height() as usize);
    let mut out = Vec::with_capacity(width.div_ceil(by) * height.div_ceil(by) * 4);
    for rows in band.px.chunks(width * by) {
        for left in (0..width).step_by(by) {
            let right = (left + by).min(width);
            let (mut color, mut alpha, mut count) = ([0.0f32; 3], 0.0f32, 0.0f32);
            for [r, g, b, a] in rows.chunks_exact(width).filter_map(|row| row.get(left..right)).flatten() {
                color = [color[0] + r * a, color[1] + g * a, color[2] + b * a];
                alpha += a;
                count += 1.0;
            }
            let color = if alpha > 0.0 { color.map(|sum| sum / alpha) } else { [0.0; 3] };
            out.extend(color.into_iter().chain([alpha / count]).map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8));
        }
    }
    out
}

fn drop_embedded_files(layers: &mut [Layer]) {
    for layer in layers {
        if let LayerContent::Smart(object) = &mut layer.content {
            object.source = SmartSource::Linked { path: String::new() };
            object.vector_preview = None;
        }
        if let Some(children) = layer.children_mut() {
            drop_embedded_files(children);
        }
    }
}

fn describe(index: u32, layer: &Layer) -> Option<SmartObjectLayer> {
    let LayerContent::Smart(object) = &layer.content else { return None };
    let placed = object.psd_raw.as_ref()?;
    let name = layer.name.clone();
    // The block before Photoshop CS3 is laid out differently, and has no size.
    if placed.starts_with(b"plcL") {
        let contents = craft_psd::smart::SmartObject::from_placed_layer(placed).ok()?.uuid;
        return Some(SmartObjectLayer { layer: index, contents, name, width: None, height: None });
    }
    let placed = photocraft_io::smart_map::parse_sold(placed)?;
    let size = |side: &str| match placed.descriptor.get("Sz  ") {
        Some(Value::Descriptor(size)) => size.get(side)?.as_number().filter(|size| size.is_finite() && *size > 0.0),
        _ => None,
    };
    Some(SmartObjectLayer { layer: index, width: size("Wdth"), height: size("Hght"), contents: placed.idnt, name })
}

fn contains(layer: &Layer, id: LayerId) -> bool {
    layer.id == id || layer.children().is_some_and(|children| children.iter().any(|child| contains(child, id)))
}

fn smart(layer: Option<&Layer>) -> Result<&SmartObject, JsError> {
    match layer.map(|l| &l.content) {
        Some(LayerContent::Smart(sm)) => Ok(sm),
        _ => Err(err("the layer is not a smart object")),
    }
}

fn join(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() { a } else { a.union(&b) }
}

fn whole_tiles(r: Rect) -> Rect {
    let down = |v: i32| v.div_euclid(TILE) * TILE;
    let up = |v: i32| (v + TILE - 1).div_euclid(TILE) * TILE;
    Rect::new(down(r.x0), down(r.y0), up(r.x1), up(r.y1))
}

fn place(sm: &SmartObject, contents: &Surface, bounds: Rect) -> Result<Surface, JsError> {
    match sm.perspective {
        Some(p) => place_source_projective_sampled(contents, bounds, &Homography(p), sm.warp.as_ref(), sm.sampling()),
        None => place_source_sampled(contents, bounds, &sm.transform, sm.warp.as_ref(), sm.sampling()),
    }
    .map_err(err)
}
