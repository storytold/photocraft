//! An OpenEXR save of an RGB 32-bit document, written a band of rows at a time: the composite
//! (or the single layer), or with [`crate::ExrOptions::layers`] each layer, is read one band at a
//! time, converted to linear light as [`super::prepare_flat`] converts the whole image, and handed
//! to the writer row by row, or tile by tile when [`crate::ExrOptions::tiles`] is set. No
//! full-size float composite, converted copy or channel plane is held; the encoded file is.
//!
//! With the default [`crate::ExrOptions`] the pixels are the ones [`super::export_flat`] writes
//! through the whole-image encoder, with one difference: a composite whose bottom layer isn't an
//! opaque pixel layer keeps its alpha even when every pixel turns out opaque (that is only known
//! once the last row is written).

use std::borrow::Cow;
use std::collections::HashSet;

use craft_exr::decode::{Error as ExrError, SampleType as ExrSample, Window, f16};
use craft_exr::write::{Channel, Metadata, Part, RowSamples, TilePart, write_scanlines_with_metadata, write_tiles};
use photocraft_codecs::{self as codecs, ChannelLayout, Format, Image, SampleType as CSample};
use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, Layer, LayerContent};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Interrupt;

use super::{BAND_BYTES, FlatSource, compact_alpha, opaque_bottom, opaque_surface, prepare_flat};
use crate::{ExportOptions, ExportResult, IoError};

const NAMES: [&str; 4] = ["R", "G", "B", "A"];

/// The CIE xy of the red, green, blue and white of linear sRGB, the primaries an OpenEXR is
/// stored in (Rec. 709, D65).
pub(super) const LINEAR_SRGB_CHROMATICITIES: [[f32; 2]; 4] = [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06], [0.3127, 0.3290]];

/// The largest finite half float; larger values are stored as it rather than as infinity.
const HALF_MAX: f32 = 65504.0;

/// Whether an OpenEXR export of `doc` is written in bands: RGB documents at 32 bits per channel,
/// the documents Save As and Save a Copy offer OpenEXR for.
pub(super) fn streams(doc: &Document) -> bool {
    doc.mode == ColorMode::Rgb && doc.depth == SampleType::F32
}

/// What a channel group of the file holds.
enum Pixels<'a> {
    /// The composite (or the single layer), with or without its alpha.
    Composite { alpha: bool },
    /// One layer drawn alone, always with alpha.
    Layer(Cow<'a, Layer>),
}

/// A channel group: its name (empty for the bare `R`, `G`, `B`, `A`) and pixels.
struct Source<'a> {
    name: String,
    pixels: Pixels<'a>,
}

impl Source<'_> {
    fn channels(&self, src: &FlatSource<'_>) -> usize {
        match self.pixels {
            Pixels::Composite { alpha } => src.layout(alpha).channels(),
            Pixels::Layer(_) => 4,
        }
    }
}

/// `doc` as a single-part OpenEXR, in bands of `rows` rows (0: sized to the document).
pub(super) fn export(doc: &Document, opts: &ExportOptions, ctl: &Interrupt, rows: i32) -> Result<ExportResult, IoError> {
    let mut warnings = Vec::new();
    if opts.exr.layers {
        // Each layer is written, so nothing is flattened.
        let src = FlatSource::new(doc, &mut Vec::new(), false, false)?;
        let layers = layer_sources(doc);
        if !layers.is_empty() {
            return write(doc, &src, &layers, opts, ctl, rows, &mut warnings)?
                .ok_or_else(|| IoError::Unsupported("OpenEXR export lost its alpha channel".into()));
        }
    }
    let src = FlatSource::new(doc, &mut warnings, false, false)?;
    // The single layer keeps its alpha only when it isn't opaque, as the whole-image export
    // decides. A composite starts without alpha over an opaque bottom layer and is written again
    // with alpha when a translucent pixel shows up.
    let alpha = match src.native {
        Some(s) => !opaque_surface(s, doc.bounds()),
        None => !opaque_bottom(doc),
    };
    let composite = |alpha| [Source { name: String::new(), pixels: Pixels::Composite { alpha } }];
    if let Some(r) = write(doc, &src, &composite(alpha), opts, ctl, rows, &mut warnings)? {
        return Ok(r);
    }
    write(doc, &src, &composite(true), opts, ctl, rows, &mut warnings)?.ok_or_else(|| IoError::Unsupported("OpenEXR export lost its alpha channel".into()))
}

/// The layers with pixels of their own, each named after itself under its groups' names
/// (`G1.Inner`). Adjustment layers have no pixels and groups are only names. A name another layer
/// already has gets a number (`Layer 1 2`), as channel names must differ; characters an OpenEXR
/// name can't hold (beyond Latin-1) become `_`. A hidden layer is written as it would show.
fn layer_sources(doc: &Document) -> Vec<Source<'_>> {
    let label = |name: &str| -> String {
        let label: String = name.chars().map(|c| if c != '\0' && u32::from(c) <= 0xFF { c } else { '_' }).collect();
        if label.is_empty() { "Layer".into() } else { label }
    };
    let mut taken = HashSet::new();
    let mut sources = Vec::new();
    for (path, _, layer) in doc.walk() {
        if matches!(layer.content, LayerContent::Group(_) | LayerContent::Adjustment(_)) {
            continue;
        }
        let groups = (1..path.len()).filter_map(|n| doc.layer_at(&path[..n]));
        let name = groups.map(|g| label(&g.name)).chain([label(&layer.name)]).collect::<Vec<_>>().join(".");
        let mut unique = name.clone();
        let mut n = 2;
        while !taken.insert(unique.clone()) {
            unique = format!("{name} {n}");
            n += 1;
        }
        let layer = if layer.visible {
            Cow::Borrowed(layer)
        } else {
            let mut shown = layer.clone();
            shown.visible = true;
            Cow::Owned(shown)
        };
        sources.push(Source { name: unique, pixels: Pixels::Layer(layer) });
    }
    sources
}

/// One pass of [`export`]; `None` when a translucent composite pixel showed up without alpha.
fn write(
    doc: &Document,
    src: &FlatSource<'_>,
    sources: &[Source<'_>],
    opts: &ExportOptions,
    ctl: &Interrupt,
    rows: i32,
    warnings: &mut Vec<String>,
) -> Result<Option<ExportResult>, IoError> {
    let (w, h) = (doc.size.width, doc.size.height);
    let sample = if opts.exr.half { ExrSample::F16 } else { ExrSample::F32 };
    // Every channel of the file: its name, and the source, component and source channel count
    // it comes from.
    let mut names = Vec::new();
    let mut map = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        let n = source.channels(src);
        for (c, name) in NAMES.iter().take(n).enumerate() {
            names.push(if source.name.is_empty() { (*name).to_owned() } else { format!("{}.{name}", source.name) });
            map.push((i, c, n));
        }
    }
    let descriptors: Vec<Channel<'_>> = names.iter().map(|name| Channel { name, sample }).collect();
    let window = Window { x: 0, y: 0, width: w, height: h };
    let part = Part { name: None, data_window: window, channels: &descriptors, compression: opts.exr.compression };
    let chromaticities = if opts.exr.chromaticities { Some(LINEAR_SRGB_CHROMATICITIES) } else { opts.encode.exr_chromaticities };
    let metadata = Metadata { chromaticities, text_attributes: &[] };
    // Whole tiles of rows, so the compositor's bands and every OpenEXR block (at most 256 rows,
    // or one tile) line up with ours. Tile edges and the compositor's tile are powers of two.
    let edge = opts.exr.tile_size.max(1) as usize;
    let unit = (TILE_SIZE as usize).max(edge);
    let row_bytes = w as usize * 16 * sources.len();
    let band_rows = if rows > 0 { (rows as usize).next_multiple_of(edge) } else { (BAND_BYTES / row_bytes.max(1) / unit).max(1) * unit };
    let mut bands = Bands { doc, src, sources, opts, ctl, band_rows, band: Band { y0: 0, y1: 0, samples: Vec::new() }, fidelity: Vec::new(), restart: false };
    let mut failure = None;
    let mut fail = |e: IoError| {
        failure = Some(e);
        ExrError::Encode("PhotoCraft could not produce OpenEXR pixels".into())
    };
    let w = w as usize;
    let mut out = std::io::Cursor::new(Vec::new());
    let written = if opts.exr.tiles {
        let parts = [TilePart { part, tile_width: opts.exr.tile_size, tile_height: opts.exr.tile_size }];
        write_tiles(&mut out, window, &parts, &metadata, |_, at, tile| {
            let (x0, y0, tw, th) = (at.x as usize, at.y as usize, at.width as usize, at.height as usize);
            let band = bands.at(y0).map_err(&mut fail)?;
            if y0 + th > band.y1 {
                return Err(fail(IoError::Unsupported("OpenEXR tile outside the rendered band".into())));
            }
            for (channel, &(s, c, n)) in map.iter().enumerate() {
                let samples = band.samples.get(s).map(Vec::as_slice).unwrap_or_default();
                tile.fill_channel(channel, |out| {
                    let values = (y0..y0 + th).flat_map(|y| {
                        let start = ((y - band.y0) * w + x0) * n;
                        samples.get(start..start + tw * n).unwrap_or_default().iter().skip(c).step_by(n).copied()
                    });
                    Ok(put(out, values))
                })?;
            }
            Ok(())
        })
    } else {
        write_scanlines_with_metadata(&mut out, window, &[part], &metadata, |_, row, channel, out| {
            let band = bands.at(row).map_err(&mut fail)?;
            let &(s, c, n) = map.get(channel).ok_or_else(|| fail(IoError::Unsupported("OpenEXR channel outside the file".into())))?;
            let start = (row - band.y0) * w * n;
            let values = band
                .samples
                .get(s)
                .and_then(|samples| samples.get(start..start + w * n))
                .ok_or_else(|| fail(IoError::Unsupported("OpenEXR row outside the rendered band".into())))?;
            Ok(put(out, values.iter().skip(c).step_by(n).copied()))
        })
    };
    if bands.restart {
        // A translucent pixel without alpha: start again with it.
        return Ok(None);
    }
    if let Some(e) = failure {
        return Err(e);
    }
    written.map_err(|e| IoError::Unsupported(e.to_string()))?;
    warnings.extend(bands.fidelity);
    Ok(Some(ExportResult { bytes: out.into_inner(), warnings: std::mem::take(warnings) }))
}

/// Writes `values` into the writer's buffer in its stored type; the number written.
fn put(samples: RowSamples<'_>, values: impl Iterator<Item = f32>) -> usize {
    match samples {
        RowSamples::F32(dst) => dst.iter_mut().zip(values).map(|(d, v)| *d = v).count(),
        RowSamples::F16(dst) => dst.iter_mut().zip(values).map(|(d, v)| *d = f16::from_f32(v.clamp(-HALF_MAX, HALF_MAX))).count(),
        RowSamples::U32(_) => 0,
    }
}

/// The band the writer reads from, rendered again when it asks for a row outside it.
struct Bands<'a, 'b, 'c> {
    doc: &'a Document,
    src: &'a FlatSource<'b>,
    sources: &'a [Source<'c>],
    opts: &'a ExportOptions,
    ctl: &'a Interrupt<'b>,
    band_rows: usize,
    band: Band,
    fidelity: Vec<String>,
    /// A translucent pixel showed up without alpha.
    restart: bool,
}

impl Bands<'_, '_, '_> {
    /// The band holding `row`.
    fn at(&mut self, row: usize) -> Result<&Band, IoError> {
        if !(self.band.y0..self.band.y1).contains(&row) {
            self.ctl.check().map_err(|_| IoError::Cancelled)?;
            let h = self.doc.size.height as usize;
            let y0 = row - row % self.band_rows;
            let y1 = (y0 + self.band_rows).min(h);
            let mut samples = Vec::with_capacity(self.sources.len());
            for source in self.sources {
                let Some(next) = render(self.doc, self.src, &source.pixels, y0, y1, &mut self.fidelity, self.opts)? else {
                    self.restart = true;
                    return Err(IoError::Cancelled);
                };
                samples.push(next);
            }
            self.band = Band { y0, y1, samples };
            self.ctl.progress(0.99 * self.band.y1 as f32 / h.max(1) as f32);
        }
        Ok(&self.band)
    }
}

/// Rows `y0..y1` of the file: each source's interleaved linear-light samples.
struct Band {
    y0: usize,
    y1: usize,
    samples: Vec<Vec<f32>>,
}

/// Rows `y0..y1` of `pixels`, converted for OpenEXR. `None` when a composite pixel isn't opaque
/// but its alpha is off.
fn render(
    doc: &Document,
    src: &FlatSource<'_>,
    pixels: &Pixels<'_>,
    y0: usize,
    y1: usize,
    fidelity: &mut Vec<String>,
    opts: &ExportOptions,
) -> Result<Option<Vec<f32>>, IoError> {
    let w = doc.size.width;
    let rect = Rect::new(0, y0 as i32, w as i32, y1 as i32);
    let (layout, data) = match pixels {
        Pixels::Layer(layer) => {
            // The layer alone, as it shows (its opacity, mask and effects), over transparency.
            let buffer = photocraft_compose::render_layer_in(doc, layer, rect);
            if buffer.px.len() != rect.width() as usize * rect.height() as usize {
                return Err(IoError::Unsupported("a layer could not be rendered for OpenEXR".into()));
            }
            let mut data = Vec::with_capacity(buffer.px.len() * 16);
            for v in buffer.px.as_flattened() {
                data.extend_from_slice(&(if v.is_nan() { 0.0 } else { *v }).to_ne_bytes());
            }
            (ChannelLayout::Rgba, data)
        }
        Pixels::Composite { alpha } => {
            let alpha = *alpha;
            let layout = src.layout(alpha);
            let mut data = Vec::new();
            if let Some(s) = src.native {
                // The layer's own RGBA float samples; the alpha is dropped when the layer is opaque.
                data = s.to_interleaved(rect);
                if !alpha {
                    compact_alpha(&mut data, 12, 4);
                }
            } else {
                let mut translucent = false;
                let channels = layout.channels();
                photocraft_compose::render_bands(doc, rect, rect.height() as i32, |band| -> Result<(), IoError> {
                    let px = band.into_px();
                    translucent |= px.iter().any(|p| p[3] < 1.0 || p[3].is_nan());
                    let parts = crate::pixels::par_map(crate::pixels::bands(px.len()), |range| {
                        let mut out = Vec::with_capacity(range.len() * channels * 4);
                        for p in px.get(range).unwrap_or_default() {
                            for v in &p[..channels] {
                                // As the whole-image composite stores it.
                                out.extend_from_slice(&(if v.is_nan() { 0.0 } else { *v }).to_ne_bytes());
                            }
                        }
                        out
                    });
                    data.reserve(parts.iter().map(Vec::len).sum());
                    for part in parts {
                        data.extend_from_slice(&part);
                    }
                    Ok(())
                })?;
                if translucent && !alpha {
                    return Ok(None);
                }
            }
            (layout, data)
        }
    };
    let mut band_warnings = Vec::new();
    let img = Image::from_raw(w, (y1 - y0) as u32, layout, CSample::F32, data)?.with_icc(src.icc.clone());
    let img = prepare_flat(img, Format::OpenExr, &mut band_warnings)?;
    for f in codecs::fidelity_warnings_with(&img, Format::OpenExr, &opts.encode) {
        if f.is_fatal() {
            return Err(IoError::Unsupported(f.to_string()));
        }
        let f = f.to_string();
        if !fidelity.contains(&f) {
            fidelity.push(f);
        }
    }
    let mut samples = img.to_f32_samples().ok_or_else(|| IoError::Unsupported("OpenEXR rows are not float samples".into()))?;
    if opts.exr.premultiplied && img.layout().channels() == 4 {
        // Associated alpha, from the linear-light colour.
        for px in samples.as_chunks_mut::<4>().0 {
            let a = px[3];
            for v in &mut px[..3] {
                *v *= a;
            }
        }
    }
    Ok(Some(samples))
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::PixelFormat;
    use photocraft_doc::Layer;
    use photocraft_geom::Size;

    fn layer(fills: &[(Rect, [f32; 4])]) -> Layer {
        let mut layer = Layer::raster("Layer", PixelFormat::RGBA32F);
        for (rect, px) in fills {
            layer.surface_mut().unwrap().fill_rect(*rect, px);
        }
        layer
    }

    /// The image the whole-image OpenEXR export encodes for `doc`.
    fn whole_image(doc: &Document) -> Image {
        let mut warnings = Vec::new();
        let img = super::super::document_to_image_for_with_renderer(doc, &mut warnings, false, false, &Interrupt::NONE, None).unwrap();
        prepare_flat(img, Format::OpenExr, &mut warnings).unwrap()
    }

    #[test]
    fn banded_exr_holds_the_whole_image_pixels_and_reopens_as_one_flat_layer() {
        let (top, bottom) = (Rect::from_xywh(0, 0, 3, 300), Rect::from_xywh(0, 300, 3, 290));
        // Signed and HDR values, part coverage and an untouched transparent strip.
        let translucent = layer(&[(top, [-0.5, -0.025, 1.5, 0.4]), (bottom, [0.8, 0.4, 0.2, 1.0])]);
        let opaque = layer(&[(Rect::from_xywh(0, 0, 3, 600), [0.2, 0.3, 0.45, 1.0])]);
        let detail = layer(&[(Rect::from_xywh(1, 100, 2, 400), [2.0, 0.5, -0.1, 0.25])]);
        // The single layer, a composite over an opaque bottom layer, and a translucent composite.
        for layers in [vec![translucent.clone()], vec![opaque, detail.clone()], vec![translucent, detail]] {
            let mut doc = Document::new("Flat", Size::new(3, 600), ColorMode::Rgb, SampleType::F32);
            let count = layers.len();
            doc.layers = layers.into();
            let streamed = export(&doc, &ExportOptions::default(), &Interrupt::NONE, 256).unwrap();
            let decoded = codecs::decode(&streamed.bytes).unwrap();
            let whole = whole_image(&doc);
            assert_eq!(decoded.layout(), whole.layout(), "{count} layer(s)");
            assert_eq!(decoded.to_f32_samples(), whole.to_f32_samples(), "{count} layer(s)");
            // The default options keep the whole-image encoder's file layout: scanlines, its
            // compression and float samples.
            let whole_file = codecs::encode(&whole, Format::OpenExr, &codecs::EncodeOptions::default()).unwrap();
            let header = |bytes: &[u8]| {
                let part = craft_exr::decode::parts(bytes, &Default::default()).unwrap().remove(0);
                (part.tiled, part.compression, part.channels.iter().map(|c| c.sample).collect::<Vec<_>>())
            };
            assert_eq!(header(&streamed.bytes), header(&whole_file), "{count} layer(s)");

            // The bytes reader, and File > Open's block-by-block reader of a path.
            let mut reopened = vec![crate::import("flat.exr", &streamed.bytes).unwrap().document];
            #[cfg(any(unix, windows))]
            reopened.push(crate::exr_native::import(std::io::Cursor::new(&streamed.bytes), &Interrupt::NONE).unwrap().expect("streamed open").document);
            let samples = decoded.to_f32_samples().unwrap();
            let channels = decoded.layout().channels();
            for doc in reopened {
                assert_eq!(doc.layers.len(), 1, "{count} layer(s)");
                let surface = doc.layers[0].surface().unwrap();
                for (x, y) in [(0, 0), (2, 150), (1, 299), (2, 300), (0, 450), (2, 595)] {
                    let i = (y * 3 + x) * channels;
                    let file = samples.get(i..i + channels).unwrap();
                    let px = surface.rgba(x as i32, y as i32);
                    assert_eq!(&px[..channels], file, "{count} layer(s) at ({x}, {y})");
                }
            }
        }
    }

    /// A translucent document wider and taller than a few OpenEXR tiles, with partial edge tiles.
    fn translucent_doc() -> Document {
        let mut doc = Document::new("Options", Size::new(150, 200), ColorMode::Rgb, SampleType::F32);
        let base = layer(&[(Rect::from_xywh(0, 0, 150, 120), [0.8, 0.4, 0.2, 0.5])]);
        let detail = layer(&[(Rect::from_xywh(70, 30, 80, 170), [2.0, 0.5, -0.1, 0.25])]);
        doc.layers = vec![base, detail].into();
        doc
    }

    fn save(doc: &Document, exr: crate::ExrOptions) -> Vec<u8> {
        export(doc, &ExportOptions { exr, ..Default::default() }, &Interrupt::NONE, 64).unwrap().bytes
    }

    /// The R, G, B and A samples as stored in the file.
    fn stored(bytes: &[u8]) -> [Vec<f32>; 4] {
        let part = craft_exr::decode::decode_part(bytes, 0, &|_| true, &Default::default()).unwrap();
        ["R", "G", "B", "A"].map(|name| part.channel(name).unwrap().samples.to_f32())
    }

    #[test]
    fn tiles_and_half_keep_the_scanline_pixels() {
        let doc = translucent_doc();
        let scanlines = save(&doc, Default::default());
        // Tiles taller than the asked-for bands of 64 rows, and the default 64.
        let tiles = save(&doc, crate::ExrOptions { tiles: true, tile_size: 128, ..Default::default() });
        let half = save(&doc, crate::ExrOptions { tiles: true, half: true, ..Default::default() });
        let part = |bytes: &[u8]| craft_exr::decode::parts(bytes, &Default::default()).unwrap().remove(0);
        assert!(!part(&scanlines).tiled && part(&tiles).tiled && part(&half).tiled);
        assert_eq!(crate::import("tiles.exr", &tiles).unwrap().document.layers.len(), 1);
        assert!(part(&half).channels.iter().all(|c| c.sample == ExrSample::F16));
        let expected = stored(&scanlines);
        assert_eq!(stored(&tiles), expected);
        assert_eq!(stored(&half), expected.map(|c| c.iter().map(|&v| f16::from_f32(v).to_f32()).collect::<Vec<_>>()));
    }

    #[test]
    fn premultiplied_alpha_is_stored_multiplied_and_straight_is_not() {
        let doc = translucent_doc();
        let straight = stored(&save(&doc, Default::default()));
        let premultiplied = stored(&save(&doc, crate::ExrOptions { premultiplied: true, ..Default::default() }));
        assert_eq!(premultiplied[3], straight[3]);
        let alpha = &straight[3];
        assert!(alpha.iter().any(|&a| a > 0.0 && a < 1.0));
        for c in 0..3 {
            let multiplied: Vec<f32> = straight[c].iter().zip(alpha).map(|(v, a)| v * a).collect();
            assert_eq!(premultiplied[c], multiplied, "channel {c}");
            assert_ne!(straight[c], multiplied, "channel {c}");
        }
    }

    /// With Layers every layer with pixels is a channel group named after it under its groups'
    /// names, without composite channels; a name taken twice gets a number. Without Layers the
    /// composite is the bare R, G, B and A. The chosen compression and the chromaticities reach
    /// the header.
    #[test]
    fn layers_are_written_as_named_channel_groups_without_the_composite() {
        let named = |name: &str, px: [f32; 4]| {
            let mut layer = layer(&[(Rect::from_xywh(0, 0, 40, 30), px)]);
            layer.name = name.into();
            layer
        };
        let inner = named("Inner", [0.2, 0.4, 0.6, 1.0]);
        let mut doc = Document::new("Layers", Size::new(40, 30), ColorMode::Rgb, SampleType::F32);
        doc.layers =
            vec![named("Layer 1", [0.8, 0.4, 0.2, 0.5]), Layer::group("G1", vec![inner.clone()]), named("Top", [1.0, 0.0, 0.0, 0.25]), named("Top", [0.0, 1.0, 0.0, 1.0])]
                .into();
        let header = |bytes: &[u8]| {
            let part = craft_exr::decode::parts(bytes, &Default::default()).unwrap().remove(0);
            let names: Vec<String> = part.channels.iter().map(|c| c.name.clone()).collect();
            (names, part.compression, bytes.windows(14).any(|w| w == b"chromaticities"))
        };
        let layered = crate::ExrOptions { layers: true, compression: crate::ExrCompression::Pxr24, chromaticities: true, ..Default::default() };
        let (names, compression, chromaticities) = header(&save(&doc, layered));
        // In the file's (byte) order: "Top 2" sorts before "Top.".
        let groups = ["G1.Inner", "Layer 1", "Top 2", "Top"];
        let expected: Vec<String> = groups.iter().flat_map(|g| ["A", "B", "G", "R"].map(|c| format!("{g}.{c}"))).collect();
        assert_eq!(names, expected);
        assert_eq!((compression.as_str(), chromaticities), ("PXR24", true));
        let (names, _, chromaticities) = header(&save(&doc, Default::default()));
        assert_eq!((names, chromaticities), (vec!["A".to_owned(), "B".into(), "G".into(), "R".into()], false));

        // A layer's group holds its own pixels, in linear light as a flat save of it alone.
        let bytes = save(&doc, crate::ExrOptions { layers: true, ..Default::default() });
        let part = craft_exr::decode::decode_part(&bytes, 0, &|_| true, &Default::default()).unwrap();
        let mut alone = Document::new("Inner", Size::new(40, 30), ColorMode::Rgb, SampleType::F32);
        alone.layers = vec![inner].into();
        let alone = save(&alone, Default::default());
        let flat = craft_exr::decode::decode_part(&alone, 0, &|_| true, &Default::default()).unwrap();
        for name in ["R", "G", "B"] {
            let group = part.channel(&format!("G1.Inner.{name}")).unwrap().samples.to_f32();
            let flat = flat.channel(name).unwrap().samples.to_f32();
            assert_eq!(group.len(), flat.len());
            assert!(group.iter().zip(&flat).all(|(a, b)| (a - b).abs() < 1e-5), "{name}");
        }
    }
}
