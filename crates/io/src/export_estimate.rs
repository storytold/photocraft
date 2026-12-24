//! A rough upper bound of the memory an export needs, so a caller can refuse a save that cannot
//! fit before starting it (#10024): on the web a failed allocation aborts the module and the
//! document is lost.

use std::collections::HashSet;

use photocraft_doc::{Document, LayerContent, SmartSource};
use photocraft_geom::TILE_SIZE;

/// Bytes per pixel of the compositor's working buffer (`RGBA`, `f32`), filled when a flat format
/// is written.
const COMPOSITE_BYTES_PER_PX: u64 = 16;

/// Formats that keep the layers: their model is built from the layer pixels, not a composite.
fn keeps_layers(ext: &str) -> bool {
    matches!(ext, "psd" | "psb" | "pcraft" | "ora" | "kra" | "xcf")
}

/// Formats whose writer fills a composite of the canvas: every flat format, and OpenRaster for
/// its `mergedimage.png`.
fn fills_composite(ext: &str) -> bool {
    !keeps_layers(ext) || ext == "ora"
}

/// The extension of `name_or_ext` (a file name, path or bare extension), lowercase.
fn extension(name_or_ext: &str) -> String {
    let file = name_or_ext.rsplit(['/', '\\']).next().unwrap_or(name_or_ext);
    file.rsplit_once('.').map_or(file, |(_, ext)| ext).to_ascii_lowercase()
}

/// The bytes exporting `doc` to `name_or_ext` may need before anything it allocates can fail
/// cleanly: the output model, about one copy of every layer's and mask's pixel tiles plus the
/// embedded smart-object files (each distinct one counted once); a flat format and OpenRaster
/// also fill a composite of the canvas, and PSD/PSB their merged image ([`merged_image_bytes`])
/// and the generative layers' variations ([`generative_bytes`]).
/// The encoded file is not counted: its buffer is reserved fallibly (`PsdFile::to_bytes`), so if
/// it doesn't fit the save fails with an error rather than trapping, and counting it would refuse
/// saves that fit. A TIFF is charged as if it keeps its layers ([`estimate_export_bytes_with`]
/// takes that save option). Saturates; never panics.
pub fn estimate_export_bytes(doc: &Document, name_or_ext: &str) -> u64 {
    estimate_export_bytes_with(doc, name_or_ext, true)
}

/// [`estimate_export_bytes`] with the TIFF save option `tiff_layers`
/// (`ExportOptions::tiff_layers`): a TIFF that keeps its layers writes them as a PSD does.
pub fn estimate_export_bytes_with(doc: &Document, name_or_ext: &str, tiff_layers: bool) -> u64 {
    let tile_bytes = (TILE_SIZE as u64) * (TILE_SIZE as u64) * doc.pixel_format().bytes_per_pixel().max(1) as u64;
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for (_, _, layer) in doc.walk() {
        let tiles = layer.surface().map_or(0, |s| s.tile_count()) + layer.mask.as_ref().map_or(0, |m| m.surface.tile_count());
        total = total.saturating_add((tiles as u64).saturating_mul(tile_bytes));
        if let LayerContent::Smart(so) = &layer.content
            && let SmartSource::Embedded { bytes, .. } = &so.source
            && seen.insert(so.contents_id)
        {
            total = total.saturating_add(bytes.len() as u64);
        }
    }
    let mut need = total;
    let ext = extension(name_or_ext);
    if fills_composite(&ext) {
        need = need.saturating_add(canvas_px(doc).saturating_mul(COMPOSITE_BYTES_PER_PX));
    }
    if matches!(ext.as_str(), "psd" | "psb") {
        need = need.saturating_add(merged_image_bytes(doc)).saturating_add(generative_bytes(doc));
    } else if matches!(ext.as_str(), "tif" | "tiff") && tiff_layers && crate::tiff_layers::writes_layers(doc) {
        // A TIFF with layers writes them as a PSD does, variations included. One saved flat (the
        // option off, or a document a layered TIFF can't hold, such as Lab) writes none.
        need = need.saturating_add(generative_bytes(doc));
    }
    need
}

/// A PSD keeps every variation of a generative layer in its `pcGn` block (#17243). The writer
/// reserves each block whole ([`crate::generative_map::block_bytes`], what its variations take
/// if they don't compress) and the blocks are kept until the file is written; one variation at a
/// time is interleaved whole (and first converted, when it is in another format than the file's).
/// A layer showing a colour outside its pixels is written out over the canvas and its pixels
/// ([`default_bytes`]).
fn generative_bytes(doc: &Document) -> u64 {
    let fmt = doc.pixel_format();
    let bpp = fmt.bytes_per_pixel().max(1) as u64;
    let tile_bytes = (TILE_SIZE as u64) * (TILE_SIZE as u64) * bpp;
    let (mut blocks, mut largest) = (0u64, 0u64);
    for (_, _, layer) in doc.walk() {
        let Some(g) = &layer.generative else { continue };
        blocks = blocks.saturating_add(crate::generative_map::block_bytes(g, fmt));
        if let Some(s) = layer.surface().filter(|s| crate::psd_export::shows_default(s, fmt)) {
            largest = largest.max(default_bytes(doc, s));
        }
        for v in &g.variations {
            let r = v.content_bounds();
            let mut held = u64::from(r.width()).saturating_mul(u64::from(r.height())).saturating_mul(bpp);
            if v.format() != fmt {
                held = held.saturating_add((v.tile_count() as u64).saturating_mul(tile_bytes));
            }
            largest = largest.max(held);
        }
    }
    blocks.saturating_add(largest)
}

/// A generative layer showing a colour outside its pixels is written out over the union of the
/// canvas and its pixels (`Ex::default_written`), in the file's layer format: its pixels converted
/// to that format first when they are in another, then that rect gathered and written to a
/// surface of its own (whole tiles), which is kept while it is encoded, gathered once more and
/// split into planes. An upper bound of what is held at once; saturates.
fn default_bytes(doc: &Document, s: &photocraft_raster::Surface) -> u64 {
    let fmt = doc.pixel_format();
    let bpp = fmt.bytes_per_pixel().max(1) as u64;
    let tile_bytes = (TILE_SIZE as u64) * (TILE_SIZE as u64) * bpp;
    let r = doc.bounds().union(&s.content_bounds());
    let samples = u64::from(r.width()).saturating_mul(u64::from(r.height())).saturating_mul(bpp);
    let tiles = |a: i32, b: i32| u64::from((b.div_euclid(TILE_SIZE) - a.div_euclid(TILE_SIZE)).unsigned_abs()) + 1;
    let stored = if r.is_empty() { 0 } else { tiles(r.x0, r.x1 - 1).saturating_mul(tiles(r.y0, r.y1 - 1)).saturating_mul(tile_bytes) };
    let converted = if s.format() == fmt { 0 } else { (s.tile_count() as u64).saturating_mul(tile_bytes) };
    converted.saturating_add(stored).saturating_add(samples.saturating_mul(2))
}

fn canvas_px(doc: &Document) -> u64 {
    u64::from(doc.size.width).saturating_mul(u64::from(doc.size.height))
}

/// PSD and PSB always write a canvas-sized merged image: the real composite with maximum
/// compatibility, a white placeholder without it. Its planes (colour channels plus alpha, in the
/// document's sample size) and their encoded copy are held together while the file is built.
fn merged_image_bytes(doc: &Document) -> u64 {
    let fmt = doc.pixel_format();
    let per_px = (fmt.mode.color_channels() as u64 + 1).saturating_mul(fmt.sample.bytes() as u64);
    canvas_px(doc).saturating_mul(per_px).saturating_mul(2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Layer, SmartObject};
    use photocraft_geom::Affine;
    use std::sync::Arc;

    fn doc_with_smart_object(len: usize) -> Document {
        let mut doc = Document::new("t", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
        let source = SmartSource::Embedded { file_name: "a.png".into(), bytes: Arc::new(vec![0; len]) };
        doc.layers.push(Layer::new("so", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None))));
        doc
    }

    #[test]
    fn counts_embedded_files_once_and_adds_a_composite_for_flat_formats() {
        let doc = doc_with_smart_object(10 << 20);
        // RGB 8-bit: three colour planes and alpha, held raw and encoded.
        let merged = 64 * 64 * 4 * 2;
        assert_eq!(estimate_export_bytes(&doc, "x.psd"), (10 << 20) + merged);
        assert_eq!(estimate_export_bytes(&doc, "/a/b/x.PSD"), (10 << 20) + merged);
        assert_eq!(estimate_export_bytes(&doc, "x.pcraft"), 10 << 20);
        assert_eq!(estimate_export_bytes(&doc, "png"), (10 << 20) + 64 * 64 * 16);
        // OpenRaster keeps the layers but also writes a merged image, flattened first.
        assert_eq!(estimate_export_bytes(&doc, "x.ora"), (10 << 20) + 64 * 64 * 16);
    }

    #[test]
    fn a_shared_source_is_counted_once() {
        let mut doc = doc_with_smart_object(1 << 20);
        let dup = doc.layers[0].clone();
        doc.layers.push(dup);
        assert_eq!(estimate_export_bytes(&doc, "psd"), (1 << 20) + 64 * 64 * 4 * 2);
    }

    /// #17243: a PSD writes every variation of a generative layer, whichever one it shows, so two
    /// layers showing the same pixels cost more to save with more variations.
    #[test]
    fn a_psd_counts_generative_variations() {
        let mut doc = Document::new("t", photocraft_geom::Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
        let fmt = doc.pixel_format();
        let mut v = photocraft_raster::Surface::new(fmt);
        v.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[1.0, 0.0, 0.0, 1.0]);
        let mut layer = Layer::raster("g", fmt);
        *layer.surface_mut().unwrap() = v.clone();
        doc.layers.push(layer);
        let shown_only = (estimate_export_bytes(&doc, "x.psd"), estimate_export_bytes(&doc, "png"));
        doc.layers[0].generative = Some(Arc::new(photocraft_doc::Generative::new("g", vec![v.clone(), v.clone(), v])));
        let three = estimate_export_bytes(&doc, "x.psd");
        // Three variations of 64 × 64 RGBA8 pixels: at least their samples.
        assert!(three >= shown_only.0 + 3 * 64 * 64 * 4, "{three} vs {shown_only:?}");
        assert_eq!(estimate_export_bytes(&doc, "png"), shown_only.1, "a flat file doesn't write them");
    }

    /// #17243: a TIFF writes a generative layer's variations only when it keeps its layers: one
    /// saved flat (layers off, or a Lab document, which a layered TIFF can't hold) is not charged
    /// for them.
    #[test]
    fn a_flat_tiff_does_not_count_generative_variations() {
        for mode in [ColorMode::Rgb, ColorMode::Lab] {
            let mut doc = Document::new("t", photocraft_geom::Size::new(64, 64), mode, SampleType::U8);
            let fmt = doc.pixel_format();
            let mut v = photocraft_raster::Surface::new(fmt);
            v.fill_rect(photocraft_geom::Rect::new(0, 0, 64, 64), &[1.0, 0.0, 0.0, 1.0]);
            let mut layer = Layer::raster("g", fmt);
            *layer.surface_mut().unwrap() = v.clone();
            doc.layers.push(layer);
            let mut generative = doc.clone();
            generative.layers[0].generative = Some(Arc::new(photocraft_doc::Generative::new("g", vec![v; 8])));
            let flat = (estimate_export_bytes_with(&doc, "x.tif", false), estimate_export_bytes_with(&generative, "x.tif", false));
            assert_eq!(flat.0, flat.1, "{mode:?}: layers off");
            let layered = (estimate_export_bytes_with(&doc, "x.tif", true), estimate_export_bytes_with(&generative, "x.tif", true));
            if mode == ColorMode::Lab {
                assert_eq!(layered.0, layered.1, "a Lab TIFF is saved flat");
            } else {
                assert!(layered.1 >= layered.0 + 8 * 64 * 64 * 4, "{mode:?}: {layered:?}");
            }
        }
    }

    /// #17243: while a variation is written, its interleaved samples and the block holding every
    /// variation packed coexist. Pixels that don't compress (noise) pack to more than their
    /// samples, and the estimate still covers both.
    #[test]
    fn a_psd_counts_a_block_that_does_not_compress() {
        let mut doc = Document::new("t", photocraft_geom::Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
        let fmt = doc.pixel_format();
        // Whole tiles, so a count of tile copies has no room to spare.
        let (w, h) = (2 * TILE_SIZE as u32, TILE_SIZE as u32);
        let mut seed = 0x2545_f491_u32;
        let noise: Vec<u8> = (0..w * h * 4)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed.to_le_bytes()[0]
            })
            .collect();
        let mut hidden = photocraft_raster::Surface::new(fmt);
        hidden.write_interleaved(photocraft_geom::Rect::new(0, 0, w as i32, h as i32), &noise);
        let shown = photocraft_raster::Surface::new(fmt);
        let mut layer = Layer::raster("g", fmt);
        *layer.surface_mut().unwrap() = shown.clone();
        doc.layers.push(layer);
        let before = estimate_export_bytes(&doc, "x.psd");
        let g = photocraft_doc::Generative::new("g", vec![shown, hidden]);
        let block = crate::generative_map::write(&g, fmt, &photocraft_raster::Interrupt::NONE).unwrap_or_else(|_| panic!("the block is written"));
        doc.layers[0].generative = Some(Arc::new(g));
        let after = estimate_export_bytes(&doc, "x.psd");
        let samples = u64::from(w * h * 4);
        assert!(block.len() as u64 > samples, "the noise compressed");
        assert!(after - before >= samples + block.len() as u64, "{} < {} + {}", after - before, samples, block.len());
    }

    /// #17243: a layer showing a colour outside its pixels is written out over the canvas and its
    /// pixels, however far off the canvas they are: one pixel far away makes that a large rect,
    /// which the estimate covers.
    #[test]
    fn a_psd_counts_the_whole_rect_a_default_is_written_over() {
        let mut doc = Document::new("t", photocraft_geom::Size::new(16, 16), ColorMode::Rgb, SampleType::U8);
        let fmt = doc.pixel_format();
        let mut shown = photocraft_raster::Surface::with_default(fmt, &[0.0, 0.0, 1.0, 1.0]);
        shown.fill_rect(photocraft_geom::Rect::new(8191, 8191, 8192, 8192), &[1.0, 0.0, 0.0, 1.0]);
        let mut layer = Layer::raster("g", fmt);
        *layer.surface_mut().unwrap() = shown.clone();
        layer.generative = Some(Arc::new(photocraft_doc::Generative::new("g", vec![shown])));
        doc.layers.push(layer);
        // The canvas and that pixel span 8192 × 8192 px, gathered as RGBA8 samples.
        let gathered = 8192 * 8192 * 4;
        for name in ["x.psd", "x.tif"] {
            let need = estimate_export_bytes(&doc, name);
            assert!(need >= gathered, "{name}: {need} < {gathered}");
        }
    }

    #[test]
    fn an_empty_document_needs_next_to_nothing() {
        let doc = Document::new("t", photocraft_geom::Size::new(10, 10), ColorMode::Rgb, SampleType::U8);
        assert_eq!(estimate_export_bytes(&doc, "psd"), 10 * 10 * 4 * 2, "only the merged image");
        assert_eq!(estimate_export_bytes(&doc, "pcraft"), 0);
    }
}
