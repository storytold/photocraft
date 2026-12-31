use std::sync::PoisonError;

use craft_cms::{Profile, Transform};
use photocraft_geom::{Interpolation, TILE_SIZE};

use super::{
    Arc, ColorMode, Document, Layer, LayerContent, LayerId, Metadata, Mutex, PixelFormat, Rect, Result, SampleType, Session, SmartObject, SmartSource, Surface,
    base_name, decode_source, json, other,
};

/// A linked file's bytes; `None` when it is missing or its path is not followed
/// ([`crate::doc_path::resolve`]).
///
/// The path is document data, not a request parameter, so every read rechecks it with the gate
/// of the session the work is done for: a filter, transform or refresh re-renders from here,
/// not only the contents commands that judge it up front. A refused path is handled like a
/// missing file: the layer keeps its last rendering.
fn read_file(path: &str) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    photocraft_format::read_file(&allowed_file(path)?).ok()
}

/// The file `path` stands for, when the session the work is done for may read it.
fn allowed_file(path: &str) -> Option<std::path::PathBuf> {
    // The gate judges the file that would be opened: a relative path means the folder of the
    // document being worked on (or of the file an Edit Contents document was embedded from).
    let file = crate::doc_path::resolve(path).ok()?;
    crate::jobs::authorize_render_command("layer.smartObjects.updateModifiedContent", &json!({"path": file.to_string_lossy()})).ok()?;
    Some(file)
}

/// Whether the session the work is done for may see `src`'s contents: pixels kept from an earlier render of a linked file
/// need the same permission as reading it.
pub(super) fn may_show(meta: &Metadata, src: &SmartSource) -> bool {
    match src {
        SmartSource::Embedded { .. } => true,
        SmartSource::Linked { path } => is_embedded(meta, src) || (!path.is_empty() && allowed_file(path).is_some()),
    }
}

/// The source file of a smart object: embedded bytes, the PSD's embedded linked-layer data (PSD
/// import keeps the placed layer's uuid as the path), or a linked file on disk.
pub fn source_bytes(meta: &Metadata, src: &SmartSource) -> Option<(String, Arc<Vec<u8>>)> {
    embedded_source_bytes(meta, src).or_else(|| match src {
        SmartSource::Linked { path } => read_file(path).map(|b| (base_name(path), Arc::new(b))),
        SmartSource::Embedded { .. } => None,
    })
}

/// Memory-only resolution also covers Photoshop's embedded files addressed by a `Linked` UUID.
pub(super) fn embedded_source_bytes(meta: &Metadata, src: &SmartSource) -> Option<(String, Arc<Vec<u8>>)> {
    match src {
        SmartSource::Embedded { file_name, bytes } => Some((file_name.clone(), bytes.clone())),
        SmartSource::Linked { path } => photocraft_io::linked::find_linked_file(meta, path).map(|f| (f.file_name, Arc::new(f.bytes))),
    }
}

/// Whether `src`'s contents are kept in the document ([`embedded_source_bytes`]), without copying them.
pub(super) fn is_embedded(meta: &Metadata, src: &SmartSource) -> bool {
    match src {
        SmartSource::Embedded { .. } => true,
        SmartSource::Linked { path } => photocraft_io::linked::embedded_payload(meta, path).is_some(),
    }
}

/// The actual path is stored in the document, not in the command's params. Recheck it before
/// reading, reusing embedded PSD bytes rather than parsing their global blocks a second time.
pub(super) fn authorized_source_bytes(s: &Session, cmd: &str, meta: &Metadata, src: &SmartSource) -> Result<Option<(String, Arc<Vec<u8>>)>> {
    if let Some(source) = embedded_source_bytes(meta, src) {
        return Ok(Some(source));
    }
    let SmartSource::Linked { path } = src else { return Ok(None) };
    if let Some(gate) = s.authorize {
        gate(cmd, &json!({"path": path}))?;
    }
    Ok(read_file(path).map(|b| (base_name(path), Arc::new(b))))
}

/// Recheck a source's actual path before an untrusted command reads it: the path lives in the
/// document, not in the command's params. Embedded PSD UUIDs never reach the filesystem.
pub(crate) fn authorize_source(s: &Session, cmd: &str, doc: &Document, src: &SmartSource) -> Result<()> {
    if let (Some(gate), SmartSource::Linked { path }) = (s.authorize, src)
        && embedded_source_bytes(&doc.metadata, src).is_none()
    {
        gate(cmd, &json!({"path": path}))?;
    }
    Ok(())
}

/// A decoded, composited source in its own pixel space (`bounds` starts at the origin).
#[derive(Clone, Debug)]
pub struct SourceImage {
    pub surface: Arc<Surface>,
    pub bounds: Rect,
}

pub(super) type CacheKey = ([u8; 32], PixelFormat, Option<[u8; 32]>);

struct CacheEntry {
    key: CacheKey,
    image: SourceImage,
    decodes: u32,
    /// The surface's real tile bytes, counted once when it is cached.
    bytes: usize,
}

/// Decoded source composites by content hash, most recent last. Re-filtering or re-transforming
/// a smart object never decodes its contents again.
static SOURCE_CACHE: Mutex<Vec<CacheEntry>> = Mutex::new(Vec::new());

#[cfg(not(target_arch = "wasm32"))]
const CACHE_ENTRIES: usize = 32;
#[cfg(target_arch = "wasm32")]
const CACHE_ENTRIES: usize = 4;

/// Accounted tile bytes; a source larger than this on its own isn't kept.
#[cfg(not(target_arch = "wasm32"))]
const CACHE_BYTES: usize = 1 << 30;
#[cfg(target_arch = "wasm32")]
const CACHE_BYTES: usize = 384 << 20;

fn cache() -> std::sync::MutexGuard<'static, Vec<CacheEntry>> {
    SOURCE_CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn cache_key(bytes: &[u8], fmt: PixelFormat) -> CacheKey {
    (*blake3::hash(bytes).as_bytes(), fmt, None)
}

/// Keep automatic recognition and caller-supplied classifications separate. The filename
/// also selects extension-sensitive importers. Neither decision may be bypassed by a hit.
pub(super) fn source_cache_key(file_name: &str, bytes: &[u8], fmt: PixelFormat, svg: Option<bool>) -> CacheKey {
    let mut key = cache_key(bytes, fmt);
    let mut context = blake3::Hasher::new();
    context.update(b"source-decode-context-v1\0");
    context.update(&[match svg {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }]);
    context.update(file_name.as_bytes());
    key.2 = Some(*context.finalize().as_bytes());
    key
}

/// A decoded source may be shared between documents only when its output encoding agrees.
/// Keep the byte hash intact for source_decode_count and the import context for classification.
pub(super) fn in_profile(mut key: CacheKey, profile: &Profile) -> CacheKey {
    let mut context = blake3::Hasher::new();
    context.update(b"raster-icc\0");
    if let Some(decode) = key.2 {
        context.update(&decode);
    }
    context.update(&profile.to_bytes());
    key.2 = Some(*context.finalize().as_bytes());
    key
}

pub(super) fn cache_get(key: &CacheKey) -> Option<SourceImage> {
    let mut c = cache();
    let i = c.iter().position(|e| e.key == *key)?;
    let e = c.remove(i);
    let img = e.image.clone();
    c.push(e);
    Some(img)
}

pub(super) fn cache_put(key: CacheKey, image: SourceImage) {
    cache_put_within(key, image, CACHE_BYTES);
}

/// [`cache_put`] with `limit` as the byte budget.
fn cache_put_within(key: CacheKey, image: SourceImage, limit: usize) {
    let bytes = super::stack_cache::surface_bytes(&image.surface);
    let mut c = cache();
    let decodes = match c.iter().position(|e| e.key == key) {
        Some(i) => c.remove(i).decodes + 1,
        None => 1,
    };
    if bytes > limit {
        return;
    }
    c.push(CacheEntry { key, image, decodes, bytes });
    while c.len() > CACHE_ENTRIES || c.iter().map(|e| e.bytes).sum::<usize>() > limit {
        c.remove(0);
    }
}

/// How many times these contents were decoded at this pixel format (0 = never / evicted).
pub fn source_decode_count(bytes: &[u8], fmt: PixelFormat) -> u32 {
    let key = cache_key(bytes, fmt);
    cache().iter().filter(|e| e.key.0 == key.0 && e.key.1 == fmt).fold(0u32, |total, e| total.saturating_add(e.decodes))
}

/// Bytes held by cached source composites.
pub fn source_cache_bytes() -> usize {
    cache().iter().map(|e| e.bytes).sum()
}

/// Simulate eviction without disturbing other tests using the shared cache.
#[cfg(test)]
pub(super) fn evict_source(bytes: &[u8], fmt: PixelFormat) {
    let digest = cache_key(bytes, fmt).0;
    cache().retain(|entry| entry.key.0 != digest || entry.key.1 != fmt);
}

/// Drop every cached source composite (Edit › Purge › All, closing a document with smart
/// objects). Returns the bytes released.
pub fn purge_source_cache() -> usize {
    let mut c = cache();
    let freed = c.iter().map(|e| e.bytes).sum();
    c.clear();
    freed
}

pub(crate) fn take_caches(layers: &mut [Layer]) -> Vec<(LayerId, Surface)> {
    let mut out = Vec::new();
    for l in layers {
        match &mut l.content {
            LayerContent::Smart(sm) => out.extend(sm.cache.take().map(|c| (l.id, c))),
            LayerContent::Group(g) => out.extend(take_caches(&mut g.children)),
            _ => {}
        }
    }
    out
}

pub(crate) fn restore_unrendered<E>(
    doc: &mut Document,
    taken: Vec<(LayerId, Surface)>,
    mut fallback: impl FnMut(&Surface, Interpolation) -> std::result::Result<Surface, E>,
) -> std::result::Result<(), E> {
    for (id, cache) in taken {
        if let Some(LayerContent::Smart(sm)) = doc.layer_mut(id).map(|l| &mut l.content)
            && sm.cache.is_none()
        {
            // The copies of a tiled object already fill the canvas: moved along, they would only leave a gap, and bent they
            // would show what no object does. An edit that leaves it like that is refused (`tiling::follow_edit`).
            sm.cache = Some(match sm.tiling {
                Some(_) => cache,
                None => fallback(&cache, photocraft_algo::warp::placement_interp(sm.sampling(), cache.format()))?,
            });
        }
    }
    Ok(())
}

pub(super) fn buffer_to_surface(buf: &photocraft_compose::Buffer, fmt: PixelFormat) -> Surface {
    let n = fmt.channels();
    let mut data = vec![0.0f32; buf.px.len() * n];
    for (p, out) in buf.px.iter().zip(data.chunks_exact_mut(n)) {
        photocraft_raster::from_rgba_into(&fmt, *p, out);
    }
    let mut s = Surface::new(fmt);
    if !buf.rect.is_empty() {
        s.write_region(buf.rect, &data);
    }
    s.prune();
    s
}

/// Untagged float RGB and gray sources, like documents widened by Image › Mode, hold linear light.
pub(crate) fn raster_profile(doc: &Document) -> Arc<Profile> {
    crate::color_cmds::embedded_profile(doc).unwrap_or_else(|| match (doc.pixel_format().mode, doc.depth) {
        (ColorMode::Rgb, SampleType::F32) => Arc::new(craft_cms::Builtin::LinearSrgb.profile().clone()),
        (ColorMode::Grayscale, SampleType::F32) => Arc::new(craft_cms::builtin::linear_gray().clone()),
        _ => crate::color_cmds::working_profile(doc.mode),
    })
}

/// Convert the composite before resampling, using the same transform for every band of a
/// File › Place job and every block of a later refresh. Matching profiles need no round trip.
pub(crate) struct RasterConversion {
    input: PixelFormat,
    output: PixelFormat,
    transform: Transform,
}

impl RasterConversion {
    pub(crate) fn new(src: &Document, output: PixelFormat, destination: &Profile) -> Result<Option<Self>> {
        Self::from_profile(src.pixel_format(), &raster_profile(src), output, destination)
    }

    pub(super) fn from_profile(mut input: PixelFormat, source: &Profile, output: PixelFormat, destination: &Profile) -> Result<Option<Self>> {
        if source.same_bytes(destination) {
            return Ok(None);
        }
        let transform = Transform::new(source, destination, craft_cms::Intent::RelativeColorimetric, true)
            .map_err(|e| other(format!("can't convert the smart object's colours: {e}")))?;
        // convert_surface keeps its input precision. Widen first, but narrow only after the transform.
        if output.sample.bits() > input.sample.bits() {
            input.sample = output.sample;
        }
        Ok(Some(Self { input, output, transform }))
    }

    pub(crate) fn flatten(&self, src: &Document) -> Surface {
        composite_in_blocks(src, self.output, Some(self))
    }

    pub(crate) fn composite(&self, src: &Document, rect: Rect) -> Surface {
        self.convert(&photocraft_compose::composite_to_surface(src, rect, self.input, None))
    }

    fn convert(&self, surface: &Surface) -> Surface {
        let converted = crate::color_cmds::convert_surface(surface, self.input.mode, self.output, &self.transform);
        let converted = if converted.format() == self.output { converted } else { converted.convert(self.output) };
        zero_transparent_pixels(converted)
    }

    pub(super) fn stack(&self, buf: &photocraft_compose::Buffer) -> Surface {
        self.convert(&buffer_to_surface(buf, self.input))
    }
}

/// A source's pixels in `fmt` from a flattened `buf` (the stack-mode combine, which has no
/// document to composite).
pub(super) fn source_surface_from_buffer(src: &Document, buf: &photocraft_compose::Buffer, fmt: PixelFormat) -> Result<Surface> {
    let raster = |f| buffer_to_surface(buf, f);
    convert_source(src, fmt, raster)
}

/// Composite in blocks unless matching CMYK or Lab needs the same full-size RGBA
/// buffer as the original Smart Object conversion.
pub(super) fn flattened_source(src: &Document, fmt: PixelFormat, destination: Option<&Profile>) -> Result<Surface> {
    let b = src.bounds();
    if u64::from(b.width()) * u64::from(b.height()) > photocraft_compose::MAX_RENDER_PIXELS {
        return Err(other(format!("the smart object's {}×{} contents are too large to render", b.width(), b.height())));
    }
    let conversion = destination.map(|profile| RasterConversion::new(src, fmt, profile)).transpose()?.flatten();
    // The banded compositor composites CMYK in inks and Lab in L, a and b: not the same pixels as
    // the RGBA buffer, so a mode change keeps the buffer path. A CMYK (or Lab) source going into
    // the same mode composites natively, as Photoshop composites it: through the RGBA buffer its
    // inks come back through the plain RGB → CMYK formula and lose black. Without a profile change
    // only: a conversion composites in blocks and converts them.
    let native = |m| matches!(m, ColorMode::Cmyk | ColorMode::Lab);
    if conversion.is_none() && native(src.mode) && src.mode == fmt.mode {
        return convert_source(src, fmt, |f| composite_in_blocks(src, f, None));
    }
    if conversion.is_none() && (native(src.mode) || native(fmt.mode)) {
        return source_surface_from_buffer(src, &photocraft_compose::flatten(src), fmt);
    }
    if destination.is_some() {
        return Ok(composite_in_blocks(src, fmt, conversion.as_ref()));
    }
    convert_source(src, fmt, |f| composite_in_blocks(src, f, None))
}

/// Pixels per block of [`composite_in_blocks`]: the compositor's own bands are 8 Mpx, which for
/// most sources is the whole image again (a band and its f32 conversion are 32 bytes a pixel).
const BLOCK_PIXELS: u64 = 1 << 20;

/// [`photocraft_compose::flatten_to_surface`] of `src`, composited a block at a time so the float
/// composite and its conversion never cover more than [`BLOCK_PIXELS`]. Blocks are whole tiles,
/// so each block's tiles move into the result as they are: nothing is allocated outside the
/// block, and nothing is copied.
fn composite_in_blocks(src: &Document, fmt: PixelFormat, conversion: Option<&RasterConversion>) -> Surface {
    let b = src.bounds();
    let (bw, bh) = block_size(b.width());
    let mut out = Surface::new(fmt);
    // On the tile grid even if the bounds aren't, so no tile is shared by two blocks.
    let mut y = b.y0 - b.y0.rem_euclid(TILE_SIZE);
    while y < b.y1 {
        let y1 = y.saturating_add(bh);
        let mut x = b.x0 - b.x0.rem_euclid(TILE_SIZE);
        while x < b.x1 {
            let x1 = x.saturating_add(bw);
            let block = Rect::new(x, y, x1, y1).intersect(&b);
            if !block.is_empty() {
                let mut part = match conversion {
                    Some(c) => c.composite(src, block),
                    None => photocraft_compose::composite_to_surface(src, block, fmt, None),
                };
                out.put_tiles(part.take_tiles(block));
            }
            x = x1;
        }
        y = y1;
    }
    out.prune();
    out
}

/// Keep the compositor convention where clear pixels (alpha 0) are all zeros and an alpha
/// surface's clear default pixel is all zeros. ICC conversion turns transparent RGB black into
/// non-zero CMYK/Lab channels with alpha 0, which inflates tile bounds and breaks smart filters.
fn zero_transparent_pixels(surface: Surface) -> Surface {
    let fmt = surface.format();
    if !fmt.alpha {
        return surface;
    }
    let bpp = fmt.bytes_per_pixel();
    if bpp < fmt.sample.bytes() {
        return surface;
    }
    let dp = surface.default_pixel();
    let default_clear = dp.last().copied().is_some_and(|a| a <= 0.0 || a.is_nan());
    let mut out = if default_clear { Surface::new(fmt) } else { Surface::with_default(fmt, &dp) };
    let mut seen: std::collections::HashMap<*const photocraft_raster::Tile, Arc<photocraft_raster::Tile>> = std::collections::HashMap::new();
    let zero_coord = photocraft_geom::TileCoord::new(0, 0);
    // A tile whose scratch copy cannot be read stays as it is (its failure state with it), and
    // pruning would read it as zeros and could drop it.
    let mut unreadable = false;
    for (&coord, tile) in surface.tiles() {
        let cleaned = seen
            .entry(Arc::as_ptr(tile))
            .or_insert_with(|| {
                let Ok(src) = tile.try_bytes() else {
                    unreadable = true;
                    return Arc::clone(tile);
                };
                if !src.chunks_exact(bpp).any(|px| !is_clear_zeroed(px, fmt.sample, bpp)) {
                    return Arc::clone(tile);
                }
                let mut scratch = Surface::new(fmt);
                {
                    let mut dst = scratch.tile_mut(zero_coord).bytes_mut();
                    if dst.len() != src.len() {
                        return Arc::clone(tile);
                    }
                    dst.copy_from_slice(&src);
                    zero_clear_bytes(&mut dst, fmt.sample, bpp);
                }
                scratch.tile(zero_coord).cloned().unwrap_or_else(|| Arc::clone(tile))
            })
            .clone();
        out.put_tiles([(coord, cleaned)]);
    }
    if !unreadable {
        out.prune();
    }
    out
}

/// Whether the pixel `px` has zero alpha: the pixels [`zero_clear_bytes`] zeroes.
fn is_clear(px: &[u8], sample: SampleType, bpp: usize) -> bool {
    match sample {
        SampleType::U8 => px[bpp - 1] == 0,
        SampleType::U16 => px[bpp - 2] == 0 && px[bpp - 1] == 0,
        SampleType::F32 => {
            let a = bpp - 4;
            let alpha = f32::from_ne_bytes([px[a], px[a + 1], px[a + 2], px[a + 3]]);
            alpha <= 0.0 || alpha.is_nan()
        }
    }
}

/// Whether `px` needs no zeroing: it is not clear, or all of its bytes are already zero.
fn is_clear_zeroed(px: &[u8], sample: SampleType, bpp: usize) -> bool {
    !is_clear(px, sample, bpp) || px.iter().all(|&b| b == 0)
}

fn zero_clear_bytes(bytes: &mut [u8], sample: SampleType, bpp: usize) {
    for px in bytes.chunks_exact_mut(bpp) {
        if is_clear(px, sample, bpp) {
            px.fill(0);
        }
    }
}

/// Width and height of a block of [`composite_in_blocks`] for a `width`-pixel source: whole tiles,
/// the full width (up to [`BLOCK_PIXELS`] over one row of tiles) and as many rows of tiles as fit.
fn block_size(width: u32) -> (i32, i32) {
    let tile = TILE_SIZE.unsigned_abs() as u64;
    let across = u64::from(width.max(1)).div_ceil(tile) * tile;
    let bw = across.min((BLOCK_PIXELS / tile / tile).max(1) * tile);
    let bh = (BLOCK_PIXELS / bw / tile).max(1) * tile;
    (i32::try_from(bw).unwrap_or(TILE_SIZE), i32::try_from(bh).unwrap_or(TILE_SIZE))
}

/// Runs the gray and 32-bit conversions a source needs to reach `fmt`; `raster` yields the
/// source's composite at a pixel format.
fn convert_source(src: &Document, fmt: PixelFormat, raster: impl FnOnce(PixelFormat) -> Surface) -> Result<Surface> {
    let gray = fmt.mode == ColorMode::Grayscale && src.pixel_format().mode != ColorMode::Grayscale;
    let linear = fmt.sample == SampleType::F32 && src.depth != SampleType::F32;
    if !gray && !linear {
        return Ok(raster(fmt));
    }
    let mut doc = Document::new(src.name.clone(), src.size, src.mode, src.depth);
    doc.icc_profile = src.icc_profile.clone();
    doc.layers = vec![Layer::new("source", LayerContent::Raster(raster(src.pixel_format())))].into();
    if gray {
        let gray_profile = crate::color_cmds::working_profile(ColorMode::Grayscale);
        crate::color_cmds::convert_document(&mut doc, &gray_profile, craft_cms::Intent::RelativeColorimetric, true)?;
    }
    if linear {
        crate::image_cmds::change_depth(&mut doc, SampleType::F32);
    }
    let surface = doc.layers.pop().and_then(|l| match l.content {
        LayerContent::Raster(s) => Some(s),
        _ => None,
    });
    let surface = surface.ok_or_else(|| other("the smart object's source could not be converted"))?;
    Ok(if surface.format() == fmt { surface } else { surface.convert(fmt) })
}

/// An SVG source rendered at `scale` times its own size (cached per scale), so a vector smart
/// object stays sharp however it is placed.
pub fn svg_source_image(bytes: &[u8], fmt: PixelFormat, scale: f64) -> Result<SourceImage> {
    let mut h = blake3::Hasher::new();
    h.update(bytes);
    h.update(&scale.to_bits().to_le_bytes());
    let key = (*h.finalize().as_bytes(), fmt, None);
    if let Some(img) = cache_get(&key) {
        return Ok(img);
    }
    let buf = photocraft_io::svg::rasterize_bounded(bytes, scale as f32, 24_000_000).map_err(|e| other(format!("can't render the SVG smart object: {e}")))?;
    let img = SourceImage { surface: Arc::new(buffer_to_surface(&buf, fmt)), bounds: buf.rect };
    cache_put(key, img.clone());
    Ok(img)
}

/// Render SVG's sRGB colours into the destination profile before placement. The profile is
/// part of the source cache key, so assigning a different profile cannot reuse old colours.
pub(super) fn svg_source_image_in(bytes: &[u8], doc: &Document, scale: f64) -> Result<SourceImage> {
    use photocraft_color::{ColorMode, SampleType};

    let fmt = doc.pixel_format();
    let profile = crate::color_cmds::document_profile(doc);
    // An exact built-in sRGB destination needs no CMS conversion. Keep the direct render
    // path (and its depth-specific cache) without approximating custom profile equality.
    if doc.mode == ColorMode::Rgb && profile.to_bytes().as_ref() == craft_cms::Builtin::Srgb.profile().to_bytes().as_ref() {
        return svg_source_image(bytes, fmt, scale);
    }
    let mut h = blake3::Hasher::new();
    h.update(b"svg-icc\0");
    h.update(bytes);
    h.update(&scale.to_bits().to_le_bytes());
    h.update(&profile.to_bytes());
    let key = (*h.finalize().as_bytes(), fmt, None);
    if let Some(image) = cache_get(&key) {
        return Ok(image);
    }
    let source = svg_source_image(bytes, PixelFormat::new(ColorMode::Rgb, SampleType::F32, true), scale)?;
    let image = convert_svg_source(source, doc)?;
    cache_put(key, image.clone());
    Ok(image)
}

/// An SVG source rendered at about `scale` times its own size to be repeated ([`photocraft_io::svg::rasterize_tile`]), in the
/// document's colours, and how many of its pixels make up a unit of the source along each axis. With `omitted` it renders a
/// drawing whose images can't all be read, tells so there and keeps nothing.
pub(super) fn svg_tile_image_in(bytes: &[u8], doc: &Document, scale: f64, omitted: Option<&mut Vec<String>>) -> Result<(SourceImage, [f64; 2])> {
    /// The sizes of the drawings in the source cache, by its keys.
    static SIZES: Mutex<Vec<(CacheKey, [f64; 2])>> = Mutex::new(Vec::new());
    let sizes = || SIZES.lock().unwrap_or_else(PoisonError::into_inner);
    let per_unit = |image: &SourceImage, [w, h]: [f64; 2]| [f64::from(image.bounds.width()) / w, f64::from(image.bounds.height()) / h];
    let (fmt, strict) = (doc.pixel_format(), omitted.is_none());
    let mut h = blake3::Hasher::new();
    h.update(b"svg-tile\0");
    h.update(bytes);
    h.update(&scale.to_bits().to_le_bytes());
    h.update(&crate::color_cmds::document_profile(doc).to_bytes());
    let key = (*h.finalize().as_bytes(), fmt, None);
    if strict
        && let Some(size) = sizes().iter().find(|(k, _)| *k == key).map(|(_, size)| *size)
        && let Some(image) = cache_get(&key)
    {
        let per = per_unit(&image, size);
        return Ok((image, per));
    }
    let tile =
        photocraft_io::svg::rasterize_tile(bytes, scale as f32, 24_000_000, strict).map_err(|e| other(format!("can't render the SVG smart object: {e}")))?;
    let rgb = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    let image = convert_svg_source(SourceImage { surface: Arc::new(buffer_to_surface(&tile.pixels, rgb)), bounds: tile.pixels.rect }, doc)?;
    match omitted {
        Some(omitted) => omitted.extend(tile.warnings),
        None => {
            let mut sizes = sizes();
            if sizes.len() >= 256 {
                sizes.remove(0);
            }
            sizes.push((key, tile.size));
            cache_put(key, image.clone());
        }
    }
    let per = per_unit(&image, tile.size);
    Ok((image, per))
}

/// Convert an sRGB SVG rendering into the document's profile and pixel format (relative
/// colorimetric, black-point compensation), keeping its bounds.
pub(super) fn convert_svg_source(source: SourceImage, doc: &Document) -> Result<SourceImage> {
    use craft_cms::{Builtin, Intent};
    let fmt = doc.pixel_format();
    let profile = crate::color_cmds::document_profile(doc);
    let transform = Transform::new(Builtin::Srgb.profile(), &profile, Intent::RelativeColorimetric, true)
        .map_err(|e| other(format!("can't convert the SVG smart object's colours: {e}")))?;
    let surface = crate::color_cmds::convert_surface(&source.surface, photocraft_color::ColorMode::Rgb, fmt, &transform).convert(fmt);
    Ok(SourceImage { surface: Arc::new(surface), bounds: source.bounds })
}

/// The scale a vector source is rasterised at for its placement: the larger axis scale of the
/// transform in 1/16 steps (so nudges reuse the cache), between 1/16 and 64.
pub fn vector_scale(sm: &SmartObject) -> f64 {
    let [a, b, c, d, ..] = sm.transform.m;
    let k = (a * a + b * b).sqrt().max((c * c + d * d).sqrt());
    if !k.is_finite() {
        return 1.0;
    }
    ((k * 16.0).ceil() / 16.0).clamp(1.0 / 16.0, 64.0)
}

/// The composited source image of `bytes` in pixel format `fmt` (decoded once, then cached).
pub fn source_image(file_name: &str, bytes: &[u8], fmt: PixelFormat) -> Result<SourceImage> {
    source_image_inner(file_name, bytes, fmt, None, None)
}

pub(super) fn source_image_classified(file_name: &str, bytes: &[u8], fmt: PixelFormat, svg: bool, destination: &Profile) -> Result<SourceImage> {
    source_image_inner(file_name, bytes, fmt, Some(svg), Some(destination))
}

fn source_image_inner(file_name: &str, bytes: &[u8], fmt: PixelFormat, svg: Option<bool>, destination: Option<&Profile>) -> Result<SourceImage> {
    let mut key = source_cache_key(file_name, bytes, fmt, svg);
    if let Some(profile) = destination {
        key = in_profile(key, profile);
    }
    if let Some(img) = cache_get(&key) {
        return Ok(img);
    }
    crate::memory_gate::ensure(&format!("render the smart object \u{201c}{file_name}\u{201d}"), crate::memory_gate::smart_render_need(bytes))?;
    let doc = match svg {
        Some(svg) => super::decode_source_classified(file_name, bytes, svg)?,
        None => decode_source(file_name, bytes)?,
    };
    let img = SourceImage { surface: Arc::new(flattened_source(&doc, fmt, destination)?), bounds: doc.bounds() };
    cache_put(key, img.clone());
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_cache_keys_preserve_filename_and_classification() {
        let bytes = b"source context regression";
        let fmt = PixelFormat::RGBA8;
        let keys = [
            source_cache_key("source.png", bytes, fmt, None),
            source_cache_key("source.dat", bytes, fmt, None),
            source_cache_key("source.png", bytes, fmt, Some(false)),
            source_cache_key("source.png", bytes, fmt, Some(true)),
            cache_key(bytes, fmt),
        ];
        for (i, key) in keys.iter().enumerate() {
            for other in &keys[i + 1..] {
                assert_ne!(key, other);
            }
        }
        assert_eq!(keys[0], source_cache_key("source.png", bytes, fmt, None));
        assert_ne!(keys[0], source_cache_key("source.png", bytes, PixelFormat::RGBA32F, None));
    }

    #[test]
    fn warm_raster_source_cannot_bypass_svg_classification() {
        let raster = photocraft_codecs::Image::from_u8(1, 1, photocraft_codecs::ChannelLayout::Rgb, vec![13, 47, 91]).unwrap();
        let png = photocraft_codecs::encode(&raster, photocraft_codecs::Format::Png, &Default::default()).unwrap();
        let name = "source-classification-regression.png";
        let first = source_image_classified(name, &png, PixelFormat::RGBA8, false, craft_cms::Builtin::Srgb.profile()).unwrap();
        assert_eq!(first.bounds, Rect::new(0, 0, 1, 1));
        assert!(
            source_image_classified(name, &png, PixelFormat::RGBA8, true, craft_cms::Builtin::Srgb.profile()).is_err(),
            "a warm raster hit must not skip strict SVG decoding"
        );
        assert!(source_image(name, &png, PixelFormat::RGBA8).is_ok());
    }
    fn image(side: i32) -> SourceImage {
        let mut s = Surface::new(PixelFormat::RGBA8);
        s.fill_rect(Rect::new(0, 0, side, side), &[0.2, 0.4, 0.6, 1.0]);
        SourceImage { surface: Arc::new(s), bounds: Rect::new(0, 0, side, side) }
    }

    #[test]
    fn a_source_larger_than_the_limit_is_returned_but_not_cached() {
        let key = cache_key(b"oversize", PixelFormat::RGBA8);
        let img = image(256);
        let bytes = super::super::stack_cache::surface_bytes(&img.surface);
        cache_put_within(key, img.clone(), bytes - 1);
        assert!(cache_get(&key).is_none(), "{bytes} bytes against a limit of {}", bytes - 1);
        cache_put_within(key, img, bytes);
        assert!(cache_get(&key).is_some());
    }

    #[test]
    fn blocks_are_whole_tiles_within_their_pixel_budget_however_wide_the_source() {
        for width in [1u32, 255, 4096, 5000, 300_000, u32::MAX] {
            let (bw, bh) = block_size(width);
            assert!(bw > 0 && bh > 0 && bw % TILE_SIZE == 0 && bh % TILE_SIZE == 0, "{width}: {bw}×{bh}");
            assert!(u64::from(bw.unsigned_abs()) * u64::from(bh.unsigned_abs()) <= BLOCK_PIXELS, "{width}: {bw}×{bh}");
        }
        assert_eq!(block_size(4096), (4096, 256));
        assert_eq!(block_size(1000), (1024, 1024));
        assert_eq!(block_size(300_000), (4096, 256));
    }

    #[test]
    fn accounting_counts_the_real_tile_bytes() {
        let img = image(256);
        let bytes = super::super::stack_cache::surface_bytes(&img.surface);
        // 8-bit RGBA is 4 bytes a pixel (plus the default pixel), not the 16 of an f32 estimate.
        assert!((256 * 256 * 4..256 * 256 * 5).contains(&bytes), "{bytes}");
    }
}
