use super::settings::{WebFormat, WebMetadata, WebSettings};
use super::{Dither, Document, EngineError, Forced, PaletteKind, Rect, Result, Session, Value, json, other, quantize};

// ---------- the image ----------

/// The document as Save for Web sees it: RGB, converted to sRGB unless told otherwise and resized
/// by the requested dimensions. At the original size, the measured wide-gamut case composites
/// before conversion. Resized exports keep converting the layers before resampling (#13796).
/// Returns the document and the scale factors.
pub fn web_document(doc: &Document, p: &Value, st: &WebSettings) -> Result<(Document, f64, f64)> {
    let mut tmp = Session::new();
    tmp.add_document(doc.clone(), None);
    let mode = doc.mode;
    if mode != photocraft_color::ColorMode::Rgb {
        tmp.execute("image.mode.rgb", json!({}))?;
    }
    let (w0, h0) = (f64::from(doc.size.width), f64::from(doc.size.height));
    let pct = p.get("percent").and_then(Value::as_f64).filter(|v| *v > 0.0);
    let w = p.get("width").and_then(Value::as_f64).filter(|v| *v > 0.0);
    let h = p.get("height").and_then(Value::as_f64).filter(|v| *v > 0.0);
    let (nw, nh) = match (pct, w, h) {
        (Some(pc), _, _) => (w0 * pc / 100.0, h0 * pc / 100.0),
        (_, Some(w), Some(h)) => (w, h),
        (_, Some(w), None) => (w, h0 * w / w0),
        (_, None, Some(h)) => (w0 * h / h0, h),
        _ => (w0, h0),
    };
    let (nw, nh) = (nw.round().max(1.0), nh.round().max(1.0));
    let resized = (nw - w0).abs() >= 1.0 || (nh - h0).abs() >= 1.0;
    if st.convert_to_srgb && doc.icc_profile.is_some() {
        if !resized && flattens_before_srgb(doc) {
            // Blend in the source space. The export flatten uses no matte, so alpha survives.
            tmp.edit("Flatten for export", |d, active| {
                let format = d.pixel_format();
                let surface = crate::file_cmds::flattened_checked(d, format, "file.export.saveForWebLegacy")?;
                let mut flat = photocraft_doc::Layer::raster("Background", format);
                *crate::pixels_mut(&mut flat)? = surface;
                *active = Some(flat.id);
                d.layers = vec![flat].into();
                Ok(())
            })?;
        }
        // Untagged documents are already treated as sRGB. Other tagged documents retain
        // the original per-layer conversion, before any resize.
        tmp.execute("edit.convertToProfile", json!({"profile": "srgb", "intent": "perceptual"}))?;
    }
    if resized {
        let resample = p.get("resample").and_then(Value::as_str).unwrap_or("bicubic");
        tmp.execute("image.imageSize", json!({"width": nw, "height": nh, "resample": resample}))?;
    }
    let out = (*tmp.active().ok_or(EngineError::NoDocument)?.doc).clone();
    Ok((out, nw / w0, nh / h0))
}

/// Whether Convert to sRGB blends first and converts the flattened image (#13796). Only the
/// measured original-size case: an 8-bit RGB document tagged with an Adobe RGB (1998)-compatible profile whose
/// visible layers are plain (see [`plain_layers`]). Documents without a profile are sRGB already;
/// every other document keeps the per-layer conversion until it is measured too.
pub(super) fn flattens_before_srgb(doc: &Document) -> bool {
    if doc.mode != photocraft_color::ColorMode::Rgb || doc.depth != photocraft_color::SampleType::U8 {
        return false;
    }
    // The layer check first: it is cheap, and the profile comparison samples a colour grid.
    if !plain_layers(&doc.layers, 0) {
        return false;
    }
    let Some(profile) = doc.icc_profile.as_deref().and_then(|b| craft_cms::Profile::parse(b).ok()) else {
        return false;
    };
    profile.same_colors(craft_cms::Builtin::AdobeRgbCompat.profile())
}

/// Whether every visible layer (hidden ones and the contents of hidden groups do not render) is
/// a pixel layer or a group that blends Normal (a group may pass through) with no active effects,
/// no active Blend If, no excluded channels and default Advanced Blending. Adjustment, fill,
/// text, shape and smart object layers (with their smart filters), artboards, frames (Frame Tool
/// frames and imported frames with a frame stroke) and video layers were not measured, so they
/// keep the per-layer conversion.
fn plain_layers(layers: &[photocraft_doc::Layer], depth: usize) -> bool {
    use photocraft_doc::{BlendMode, LayerContent};
    if depth > photocraft_doc::MAX_GROUP_DEPTH {
        return false;
    }
    layers.iter().filter(|l| l.visible).all(|l| {
        let blend_ok = match l.children() {
            Some(_) => matches!(l.blend, BlendMode::Normal | BlendMode::PassThrough),
            None => l.blend == BlendMode::Normal,
        };
        blend_ok
            && match &l.content {
                LayerContent::Raster(_) => true,
                // An artboard paints its own background and clips; an imported frame draws its stroke.
                LayerContent::Group(g) => g.artboard.is_none() && g.frame_stroke.is_none(),
                _ => false,
            }
            && l.frame.is_none()
            && l.video.is_none()
            && !photocraft_compose::effects::has_effects(l)
            && !photocraft_compose::blend_if_active(l, photocraft_color::ColorMode::Rgb)
            && l.excluded_channels == 0
            && l.advanced.is_default()
            && l.children().is_none_or(|kids| plain_layers(kids, depth + 1))
    })
}

/// An optimised image.
#[derive(Clone, Debug)]
pub struct Optimized {
    pub bytes: Vec<u8>,
    pub ext: &'static str,
    pub width: u32,
    pub height: u32,
    /// Colours in the palette (indexed formats).
    pub colors: Option<usize>,
    /// Opaque source palette before replacements (empty for non-indexed formats).
    pub color_table: Vec<[u8; 3]>,
    pub transparent_index: Option<usize>,
    /// Indexed pixels for previews; empty for non-indexed formats or when preview is disabled.
    pub indices: Vec<u8>,
    /// What the optimised file looks like, straight RGBA8 (for the dialog's previews).
    pub preview: Vec<u8>,
}

pub(super) fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// XMP to embed for the metadata choice.
pub fn web_xmp(doc: &Document, m: WebMetadata) -> Option<String> {
    let xmp = doc.metadata.xmp.as_deref()?;
    match m {
        WebMetadata::None => None,
        WebMetadata::All | WebMetadata::AllExceptCameraInfo => Some(xmp.to_string()),
        WebMetadata::Copyright | WebMetadata::CopyrightAndContact => {
            let info = crate::file_cmds::read_file_info(Some(xmp));
            let mut keep = serde_json::Map::new();
            let mut keys = vec!["copyright", "copyrightStatus", "copyrightUrl"];
            if m == WebMetadata::CopyrightAndContact {
                keys.extend(["author", "authorTitle"]);
            }
            for k in keys {
                if let Some(v) = info.get(k).filter(|v| v.as_str().is_some_and(|s| !s.is_empty()) || v.is_array()) {
                    keep.insert(k.into(), v.clone());
                }
            }
            (!keep.is_empty()).then(|| crate::file_cmds::write_file_info(None, &Value::Object(keep)))
        }
    }
}

/// Quick Export's XMP (#13788): with Copyright and Contact Info (`contact`) one packet holding the
/// document's author, copyright notice, title, copyrighted flag and copyright URL, plus an empty
/// usage-terms entry, as the reference application writes it; keywords and the description stay
/// out. None writes no packet. Save for Web keeps [`web_xmp`].
pub fn quick_export_xmp(doc: &Document, contact: bool) -> Option<String> {
    let xmp = doc.metadata.xmp.as_deref().filter(|_| contact)?;
    let info = crate::file_cmds::read_file_info(Some(xmp));
    let mut keep = serde_json::Map::new();
    for k in ["author", "copyright", "title", "copyrightStatus", "copyrightUrl"] {
        // `unknown` is only the copyrighted flag's "not set" (`read_file_info`): the same word in an
        // author, a title or a notice is text the user wrote.
        if let Some(v) = info.get(k).filter(|v| v.as_str().is_some_and(|s| !s.is_empty() && !(k == "copyrightStatus" && s == "unknown"))) {
            keep.insert(k.into(), v.clone());
        }
    }
    let packet = crate::file_cmds::write_file_info(None, &Value::Object(keep));
    let terms = "   <xmpRights:UsageTerms><rdf:Alt><rdf:li xml:lang=\"x-default\"/></rdf:Alt></xmpRights:UsageTerms>\n";
    Some(match packet.rfind("  </rdf:Description>") {
        Some(at) => format!("{}{terms}{}", &packet[..at], &packet[at..]),
        // Nothing to keep: the packet with the usage terms alone.
        None => packet.replacen(
            " </rdf:RDF>",
            &format!("  <rdf:Description rdf:about=\"\" xmlns:xmpRights=\"http://ns.adobe.com/xap/1.0/rights/\">\n{terms}  </rdf:Description>\n </rdf:RDF>"),
            1,
        ),
    })
}

/// The photo's EXIF to embed for the metadata choice: only "All" carries it (#7436).
pub fn web_exif(doc: &Document, m: WebMetadata) -> Option<&[u8]> {
    doc.metadata.exif.as_deref().map(Vec::as_slice).filter(|_| m == WebMetadata::All)
}

/// The response's warnings: EXIF that a JPEG couldn't hold (one segment, about 64 KB).
pub(super) fn web_warnings(st: &WebSettings, exif: Option<&[u8]>, dpi: f32) -> Vec<String> {
    exif.filter(|x| st.format == WebFormat::Jpeg && !photocraft_codecs::web::jpeg_exif_fits(x, Some(dpi)))
        .map(|x| photocraft_codecs::FidelityWarning::MetadataTooLarge { what: "EXIF", bytes: x.len() }.to_string())
        .into_iter()
        .collect()
}

pub(super) enum WebOutput {
    Standard,
    QuickExport { linear_jpeg_input: bool },
}

/// Optimises `rect` of `px` (straight RGBA, `bw` wide) with `st`. `preview` also returns what
/// the file looks like (the dialog's panes); exports skip it.
#[allow(clippy::too_many_arguments)]
pub fn optimize(
    px: &[[f32; 4]],
    bw: usize,
    rect: Rect,
    st: &WebSettings,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    xmp: Option<&str>,
    dpi: f32,
    preview: bool,
) -> Result<Optimized> {
    optimize_for_output(px, bw, rect, st, icc, exif, xmp, dpi, preview, WebOutput::Standard)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn optimize_for_output(
    px: &[[f32; 4]],
    bw: usize,
    rect: Rect,
    st: &WebSettings,
    icc: Option<&[u8]>,
    exif: Option<&[u8]>,
    xmp: Option<&str>,
    dpi: f32,
    preview: bool,
    output: WebOutput,
) -> Result<Optimized> {
    if bw == 0 || rect.x0 < 0 || rect.y0 < 0 || rect.is_empty() || rect.x1 as usize > bw || (rect.y1 as usize).checked_mul(bw).is_none_or(|end| end > px.len())
    {
        return Err(other("slice is outside the pixel buffer"));
    }
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let row = |y: i32| {
        let o = y as usize * bw;
        px.get(o + rect.x0 as usize..o + rect.x1 as usize).unwrap_or(&[])
    };
    let region = || (rect.y0..rect.y1).flat_map(row);
    let matte = st.matte.unwrap_or([1.0, 1.0, 1.0]);
    let over = |p: &[f32; 4]| -> [f32; 4] {
        [p[0] * p[3] + matte[0] * (1.0 - p[3]), p[1] * p[3] + matte[1] * (1.0 - p[3]), p[2] * p[3] + matte[2] * (1.0 - p[3]), 1.0]
    };
    let (ww, hh) = (w as u32, h as u32);
    let e = |e: photocraft_codecs::CodecError| other(e);
    let mut look: Vec<u8> = Vec::new();
    let mut color_table = Vec::new();
    let mut transparent_index = None;
    let mut indices = Vec::new();
    // True colour (PNG-24, WebP): straight RGBA when transparency is on and a pixel is
    // translucent, else RGB over the matte.
    let true_color = || {
        let alpha = st.transparency && region().any(|p| p[3] < 1.0);
        let k = if alpha { 4 } else { 3 };
        let mut data = Vec::with_capacity(w * h * k);
        for p in region() {
            let q = if alpha { *p } else { over(p) };
            data.extend_from_slice(&[to8(q[0]), to8(q[1]), to8(q[2]), to8(q[3])][..k]);
        }
        let layout = if alpha { photocraft_codecs::ChannelLayout::Rgba } else { photocraft_codecs::ChannelLayout::Rgb };
        (data, layout)
    };
    let rgba = |data: &[u8], layout: photocraft_codecs::ChannelLayout| -> Vec<u8> {
        if layout == photocraft_codecs::ChannelLayout::Rgba {
            data.to_vec()
        } else {
            data.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect()
        }
    };
    let meta = || photocraft_codecs::Metadata { dpi: Some((dpi, dpi)), xmp: xmp.map(str::to_string), ..Default::default() };
    // PNG-24 embeds metadata only with XMP, or always for Quick Export, which keeps the document's
    // resolution (the metadata choice has already filtered XMP, and this branch supplies no other
    // descriptive metadata). The PNG encoder writes `pHYs` whenever `dpi` is set, so `dpi` follows
    // the same condition: Save for Web writes the resolution only with metadata, as it always has.
    let png_embeds = matches!(output, WebOutput::QuickExport { .. }) || xmp.is_some();
    let png_meta = || photocraft_codecs::Metadata { dpi: png_embeds.then_some((dpi, dpi)), ..meta() };
    let (bytes, colors) = match st.format {
        WebFormat::Png24 => {
            let (data, layout) = true_color();
            if preview {
                look = rgba(&data, layout);
            }
            // The profile only with Embed Color Profile on, as the WebP and JPEG branches do: Quick
            // Export, which never sets it, writes no iCCP chunk (#13798).
            let icc = icc.filter(|_| st.embed_icc);
            let img = photocraft_codecs::Image::from_u8(ww, hh, layout, data).map_err(e)?.with_icc(icc.map(<[u8]>::to_vec)).with_meta(png_meta());
            let opts =
                photocraft_codecs::EncodeOptions { png_interlaced: st.interlaced, embed_icc: icc.is_some(), embed_metadata: png_embeds, ..Default::default() };
            (photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &opts).map_err(e)?, None)
        }
        WebFormat::Webp => {
            let (data, layout) = true_color();
            let icc = icc.filter(|_| st.embed_icc);
            // WebP holds EXIF (the metadata choice's "All" passes it in), so it rides along with the XMP.
            let webp_meta = photocraft_codecs::Metadata { exif: exif.map(<[u8]>::to_vec), ..meta() };
            let img = photocraft_codecs::Image::from_u8(ww, hh, layout, data).map_err(e)?.with_icc(icc.map(<[u8]>::to_vec)).with_meta(webp_meta);
            let opts = photocraft_codecs::EncodeOptions {
                webp_lossless: st.lossless,
                webp_quality: st.quality.min(100),
                embed_icc: icc.is_some(),
                embed_metadata: exif.is_some() || xmp.is_some(),
                ..Default::default()
            };
            let bytes = photocraft_codecs::encode(&img, photocraft_codecs::Format::WebP, &opts).map_err(e)?;
            if preview {
                // Lossless shows the source; lossy shows the compression artefacts.
                look = match (!st.lossless).then(|| photocraft_codecs::decode(&bytes).ok()).flatten() {
                    Some(img) => img.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8).data().to_vec(),
                    None => rgba(img.data(), layout),
                };
            }
            (bytes, None)
        }
        WebFormat::Jpeg => {
            let mut rgb = Vec::with_capacity(w * h * 3);
            for p in region() {
                let [r, g, b, _] = over(p);
                let mut channels = [r, g, b];
                if matches!(output, WebOutput::QuickExport { linear_jpeg_input: true }) {
                    channels = channels.map(photocraft_color::convert::linear_to_srgb);
                }
                rgb.extend_from_slice(&channels.map(to8));
            }
            // Save for Web's 0–100 quality → encoder 1–100.
            let q = st.quality.max(1);
            let bytes =
                photocraft_codecs::web::encode_jpeg_rgb8(ww, hh, &rgb, q, st.progressive, st.optimized, icc.filter(|_| st.embed_icc), Some(dpi), exif, xmp)
                    .map_err(e)?;
            if preview {
                // The preview shows the compression artefacts.
                look = match photocraft_codecs::decode(&bytes) {
                    Ok(img) => img.convert(photocraft_codecs::ChannelLayout::Rgba, photocraft_codecs::SampleType::U8).data().to_vec(),
                    Err(_) => rgb.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
                };
            }
            (bytes, None)
        }
        WebFormat::Wbmp => {
            let mut gray: Vec<f32> = region()
                .map(|p| {
                    let q = over(p);
                    0.299 * q[0] + 0.587 * q[1] + 0.114 * q[2]
                })
                .collect();
            let method = match st.dither {
                Dither::None => quantize::BitmapMethod::Threshold,
                Dither::Pattern => quantize::BitmapMethod::Pattern,
                _ => quantize::BitmapMethod::Diffusion,
            };
            quantize::to_bitmap(&mut gray, w, method);
            let white: Vec<bool> = gray.iter().map(|v| *v > 0.5).collect();
            if preview {
                look = white.iter().flat_map(|b| if *b { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
            }
            (photocraft_codecs::web::encode_wbmp(ww, hh, &white).map_err(e)?, Some(2))
        }
        WebFormat::Gif | WebFormat::Png8 => {
            // The pixels that become transparent: under half opacity, or as the transparency dither decides.
            let clear = if st.transparency { transparency_mask(region(), w, st.transparency_dither, st.transparency_dither_amount) } else { Vec::new() };
            let transparent = clear.contains(&true);
            // Partially transparent edges blend with the matte; with transparency off everything does.
            let mut work: Vec<[f32; 4]> = region()
                .zip(clear.iter().copied().chain(std::iter::repeat(false)))
                .map(|(p, clear)| {
                    if clear {
                        [0.0, 0.0, 0.0, 0.0]
                    } else if st.transparency && st.matte.is_none() {
                        [p[0], p[1], p[2], 1.0]
                    } else {
                        over(p)
                    }
                })
                .collect();
            let room = if transparent { st.colors.saturating_sub(1).max(2) } else { st.colors };
            let mut pal = if let Some(table) = &st.color_table {
                if table.is_empty() || table.len() > if transparent { 255 } else { 256 } {
                    return Err(other("colorTable has too many entries for this image's transparency"));
                }
                table.clone()
            } else {
                // Large images: build adaptive palettes from an even ~1 MP sample (Exact needs all).
                let n_opaque = work.iter().filter(|p| p[3] >= 0.5).count();
                let step = if n_opaque > 1 << 20 && st.palette != PaletteKind::Exact { n_opaque / (1 << 20) + 1 } else { 1 };
                let mut src: Vec<[f32; 4]> = work.iter().filter(|p| p[3] >= 0.5).step_by(step).copied().collect();
                if src.is_empty() {
                    src = work.clone();
                }
                quantize::build_palette(&src, st.palette, room, Forced::None).map_err(other)?
            };
            if st.web_snap > 0.0 && st.color_table.is_none() {
                let tol = (st.web_snap * 255.0) as u8;
                for c in &mut pal {
                    let snap = c.map(|x| ((f32::from(x) / 51.0).round() * 51.0) as u8);
                    if c.iter().zip(snap).all(|(a, b)| a.abs_diff(b) <= tol) {
                        *c = snap;
                    }
                }
            }
            if transparent {
                pal.truncate(255);
            }
            let first = pal.first().copied().ok_or_else(|| other("empty colour table"))?;
            color_table = pal.clone();
            let t = transparent.then(|| {
                pal.push(first);
                pal.len() - 1
            });
            transparent_index = t;
            let (thresholds, passes) = colour_dither_inputs(region(), &clear, w, st);
            let colour = ColourDither { method: st.dither, amount: st.dither_amount, thresholds: &thresholds, passes: &passes };
            let mut idx = quantize_rows(&mut work, w, &pal, colour, t);
            // Before the table edits: Lossy joins runs by the colours the encode chose, so an edit only recolours.
            if st.format == WebFormat::Gif {
                lossy_runs(&mut idx, w, &pal, t, st.lossy);
            }
            for (index, color) in &st.color_table_edits {
                let slot = pal.get_mut(*index).filter(|_| Some(*index) != t).ok_or_else(|| other("colour edit is outside the opaque palette"))?;
                *slot = *color;
            }
            if preview {
                look = idx
                    .iter()
                    .flat_map(|k| {
                        let c = pal.get(*k as usize).copied().unwrap_or(first);
                        [c[0], c[1], c[2], if Some(*k as usize) == t { 0 } else { 255 }]
                    })
                    .collect();
            }
            let tt = t.map(|v| v as u8);
            let bytes = if st.format == WebFormat::Gif {
                photocraft_codecs::web::encode_gif_indexed(ww, hh, &idx, &pal, tt, st.interlaced).map_err(e)?
            } else {
                photocraft_codecs::encode_png_indexed_with_icc((ww, hh), &idx, &pal, tt, None, None, icc.filter(|_| st.embed_icc)).map_err(e)?
            };
            if preview {
                indices = idx;
            }
            (bytes, Some(pal.len()))
        }
    };
    Ok(Optimized { bytes, ext: st.format.ext(), width: ww, height: hh, colors, color_table, transparent_index, indices, preview: look })
}

/// Nearest palette entry through a lazily filled 6-bit-per-channel inverse colour map: each
/// 4×4×4 cell is resolved once (by its centre), so large images cost a table lookup per pixel
/// instead of a palette scan. `t` (the transparent index) is never returned.
struct InverseMap<'a> {
    pal: &'a [[u8; 3]],
    t: Option<usize>,
    lut: Vec<u16>,
}

impl<'a> InverseMap<'a> {
    fn new(pal: &'a [[u8; 3]], t: Option<usize>) -> Self {
        InverseMap { pal, t, lut: vec![u16::MAX; 1 << 18] }
    }
    #[inline]
    fn get(&mut self, c: [f32; 3]) -> usize {
        let q = c.map(|v| ((v.clamp(0.0, 1.0) * 255.0).round() as usize) >> 2);
        let key = q[0] << 12 | q[1] << 6 | q[2];
        let v = self.lut[key];
        if v != u16::MAX {
            return usize::from(v);
        }
        let center = q.map(|v| (v * 4 + 2) as f32);
        let mut best = (f32::MAX, 0usize);
        for (i, e) in self.pal.iter().enumerate() {
            if Some(i) == self.t {
                continue;
            }
            let d: f32 = (0..3).map(|k| (center[k] - f32::from(e[k])).powi(2)).sum();
            if d < best.0 {
                best = (d, i);
            }
        }
        self.lut[key] = best.1 as u16;
        best.1
    }
}

/// Which pixels of a GIF or PNG-8 with transparency become transparent, for `pixels`, a region `w` wide row by row.
/// Without a dither, those under half opacity. A dither decides each partly transparent pixel so that an area keeps
/// about its opacity as its share of opaque pixels: Diffusion carries each pixel's error to the pixels right of and
/// below it, scaled by `amount` (0 cuts at half opacity, as no dither); Pattern compares the opacity with an 8×8
/// ordered threshold; Noise with a fixed pseudo-random one. Fully transparent and fully opaque pixels keep their state,
/// and in Diffusion pass on the error they receive, so thin soft edges between them are dithered too.
fn transparency_mask<'a>(pixels: impl Iterator<Item = &'a [f32; 4]>, w: usize, dither: Dither, amount: f32) -> Vec<bool> {
    let alpha: Vec<f32> = pixels.map(|p| p[3]).collect();
    let w = w.max(1);
    let at = |i: usize| (i % w, i / w);
    match dither {
        Dither::None => alpha.iter().map(|a| *a < 0.5).collect(),
        Dither::Pattern => alpha
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let (x, y) = at(i);
                if partly_transparent(*a) { *a < 0.5 + quantize::bayer8(x, y) } else { *a < 0.5 }
            })
            .collect(),
        Dither::Noise => alpha
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let (x, y) = at(i);
                if partly_transparent(*a) { *a < hash01(x, y, NOISE_MASK_SEED) } else { *a < 0.5 }
            })
            .collect(),
        Dither::Diffusion => {
            let amount = amount.clamp(0.0, 1.0);
            let mut carried = vec![0.0f32; alpha.len()];
            let mut clear = Vec::with_capacity(alpha.len());
            for (i, a) in alpha.iter().copied().enumerate() {
                let error = if partly_transparent(a) {
                    let wanted = a + carried[i];
                    let opaque = wanted >= 0.5;
                    clear.push(!opaque);
                    (wanted - if opaque { 1.0 } else { 0.0 }) * amount
                } else {
                    clear.push(a < 0.5);
                    carried[i]
                };
                let (x, y) = at(i);
                // Floyd–Steinberg: right, below left, below, below right.
                for (dx, dy, share) in [(1isize, 0usize, 7.0f32), (-1, 1, 3.0), (0, 1, 5.0), (1, 1, 1.0)] {
                    let Some(nx) = x.checked_add_signed(dx).filter(|nx| *nx < w) else { continue };
                    if let Some(slot) = carried.get_mut((y + dy) * w + nx) {
                        *slot += error * share / 16.0;
                    }
                }
            }
            clear
        }
    }
}

fn partly_transparent(a: f32) -> bool {
    a > 0.0 && a < 1.0
}

/// What the transparency dither asks of the colour dither, so that the pixels it keeps opaque still mix their colours;
/// `clear` is the [`transparency_mask`] of `pixels`. Gives [`ColourDither::thresholds`] and [`ColourDither::passes`],
/// each empty when nothing is asked (always without a transparency dither, or with Diffusion at amount 0).
///
/// A `Pattern` colour dither cannot take the Bayer value at a kept partly transparent pixel's position after a `Pattern`
/// or `Diffusion` mask, which keep pixels where that value leans one way. After `Pattern`, the values that passed the
/// mask are spread over the whole range again by the pixel's opacity. After `Diffusion`, whose checkerboards and rows
/// line up with the matrix, the kept pixels take an evenly spread sequence in the order they come. A `Noise` mask has
/// its own seed, so it asks nothing.
fn colour_dither_inputs<'a>(pixels: impl Iterator<Item = &'a [f32; 4]>, clear: &[bool], w: usize, st: &WebSettings) -> (Vec<f32>, Vec<bool>) {
    let dithered = match st.transparency_dither {
        Dither::None => false,
        Dither::Diffusion => st.transparency_dither_amount > 0.0,
        Dither::Pattern | Dither::Noise => true,
    };
    if !st.transparency || !dithered {
        return Default::default();
    }
    let w = w.max(1);
    let pixels = pixels.map(|p| p[3]).zip(clear.iter().copied());
    match st.dither {
        Dither::Diffusion => (Vec::new(), pixels.map(|(a, clear)| clear && partly_transparent(a)).collect()),
        Dither::Pattern if st.transparency_dither != Dither::Noise => {
            // The golden-ratio sequence in fixed point, starting at the middle of the range.
            let mut sequence = 0x8000_0000u32;
            let thresholds = pixels
                .enumerate()
                .map(|(i, (a, clear))| {
                    let bayer = quantize::bayer8(i % w, i / w);
                    if clear || !partly_transparent(a) {
                        bayer
                    } else if st.transparency_dither == Dither::Pattern {
                        (0.5 + bayer) / a - 0.5
                    } else {
                        let value = (sequence >> 16) as f32 / 65536.0 - 0.5;
                        sequence = sequence.wrapping_add(0x9e37_79b9);
                        value
                    }
                })
                .collect();
            (thresholds, Vec::new())
        }
        _ => Default::default(),
    }
}

/// The Noise transparency dither's seed: its thresholds are independent of the Noise colour dither's (seed 0).
const NOISE_MASK_SEED: u32 = 0x9e37_79b9;

fn hash01(x: usize, y: usize, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ 0x2545_f491 ^ seed;
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

/// The colour dither of an indexed image: its method and strength, and what the transparency dither asks of it
/// (see [`colour_dither_inputs`]).
#[derive(Clone, Copy)]
struct ColourDither<'a> {
    method: Dither,
    amount: f32,
    /// `Pattern`: each pixel's threshold in place of the Bayer value at its position. Empty: the Bayer values.
    thresholds: &'a [f32],
    /// `Diffusion`: the pixels the transparency dither cleared, which pass on the error they receive. Empty: none.
    passes: &'a [bool],
}

/// Floyd–Steinberg: adds the error `d` of the pixel at `x` to the pixels right, below left, below and below right.
fn diffuse(cur: &mut [[f32; 3]], next: &mut [[f32; 3]], x: usize, d: [f32; 3]) {
    for q in 0..3 {
        cur[x + 2][q] += d[q] * 7.0 / 16.0;
        next[x][q] += d[q] * 3.0 / 16.0;
        next[x + 1][q] += d[q] * 5.0 / 16.0;
        next[x + 2][q] += d[q] / 16.0;
    }
}

/// Palette mapping with dithering (Floyd–Steinberg diffusion, 8×8 Bayer pattern, noise), like
/// `algo::quantize::quantize` but through [`InverseMap`]. `y0` keeps patterns continuous across
/// bands; `colour`'s slices start at the band's first pixel. Pixels with alpha < ½ take index `t`.
fn quantize_band(px: &mut [[f32; 4]], w: usize, y0: usize, pal: &[[u8; 3]], colour: ColourDither, t: Option<usize>) -> Vec<u8> {
    let ColourDither { method: dither, amount, thresholds, passes } = colour;
    let h = px.len() / w.max(1);
    let mut map = InverseMap::new(pal, t);
    let mut idx = vec![0u8; px.len()];
    let opaque_n = pal.len() - usize::from(t.is_some());
    let spread = (1.0 / (opaque_n as f32).cbrt().max(1.0)).min(0.5) * amount.clamp(0.0, 1.0);
    let a = amount.clamp(0.0, 1.0);
    let mut cur = vec![[0.0f32; 3]; if dither == Dither::Diffusion { w + 2 } else { 0 }];
    let mut next = cur.clone();
    for y in 0..h {
        if dither == Dither::Diffusion {
            std::mem::swap(&mut cur, &mut next);
            next.iter_mut().for_each(|e| *e = [0.0; 3]);
        }
        for x in 0..w {
            let i = y * w + x;
            let p = px[i];
            if p[3] < 0.5
                && let Some(t) = t
            {
                idx[i] = t as u8;
                if dither == Dither::Diffusion && passes.get(i) == Some(&true) {
                    let carried = cur[x + 1];
                    diffuse(&mut cur, &mut next, x, carried);
                }
                continue;
            }
            let mut c = [p[0], p[1], p[2]];
            match dither {
                Dither::None => {}
                Dither::Diffusion => (0..3).for_each(|k| c[k] += cur[x + 1][k]),
                Dither::Pattern => {
                    let d = thresholds.get(i).copied().unwrap_or_else(|| quantize::bayer8(x, y0 + y)) * spread;
                    c = c.map(|v| v + d);
                }
                Dither::Noise => {
                    let d = (hash01(x, y0 + y, 0) - 0.5) * spread;
                    c = c.map(|v| v + d);
                }
            }
            let c = c.map(|v| v.clamp(0.0, 1.0));
            let k = map.get(c);
            idx[i] = k as u8;
            if dither == Dither::Diffusion {
                let e = pal[k].map(|v| f32::from(v) / 255.0);
                let d: [f32; 3] = std::array::from_fn(|q| (c[q] - e[q]) * a);
                diffuse(&mut cur, &mut next, x, d);
            }
        }
    }
    idx
}

/// [`quantize_band`] over the whole image, in parallel bands of 64 rows when the dither is
/// position-independent. Error diffusion carries error down the image, so it stays sequential.
fn quantize_rows(px: &mut [[f32; 4]], w: usize, pal: &[[u8; 3]], colour: ColourDither, t: Option<usize>) -> Vec<u8> {
    let h = px.len() / w.max(1);
    if colour.method == Dither::Diffusion || h < 128 || cfg!(target_arch = "wasm32") {
        return quantize_band(px, w, 0, pal, colour, t);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        let band = w * 64;
        let mut idx = vec![0u8; px.len()];
        px.par_chunks_mut(band).zip(idx.par_chunks_mut(band)).enumerate().for_each(|(i, (p, out))| {
            // Only Diffusion, which never runs in bands, has pixels that pass error on.
            let thresholds = colour.thresholds.get(i * band..).unwrap_or_default();
            out.copy_from_slice(&quantize_band(p, w, i * 64, pal, ColourDither { thresholds, ..colour }, t));
        });
        idx
    }
    // Single-threaded on wasm (the early return above always takes this path there).
    #[cfg(target_arch = "wasm32")]
    quantize_band(px, w, 0, pal, colour, t)
}

/// GIF Lossy (#26483): along each row, a pixel whose palette colour lies within `lossy` (0..=100, a distance in 8-bit
/// RGB) of the colour of the run before it takes that run's index, so the GIF's LZW coder finds longer repeats. Each
/// pixel is compared with the run's own colour, so the change never adds up along a row. The transparent index `t`
/// neither starts nor joins a run, and 0 leaves the indices as they are.
fn lossy_runs(idx: &mut [u8], w: usize, pal: &[[u8; 3]], t: Option<usize>, lossy: u8) {
    if lossy == 0 || w == 0 {
        return;
    }
    let limit = u32::from(lossy) * u32::from(lossy);
    let close = |a: u8, b: u8| pal.get(usize::from(a)).zip(pal.get(usize::from(b))).is_some_and(|(a, b)| distance2(*a, *b) <= limit);
    for row in idx.chunks_mut(w) {
        let mut run: Option<u8> = None;
        for k in row.iter_mut() {
            if Some(usize::from(*k)) == t {
                run = None;
                continue;
            }
            match run {
                Some(r) if r != *k && close(r, *k) => *k = r,
                _ => run = Some(*k),
            }
        }
    }
}

/// The squared distance between two 8-bit RGB colours.
fn distance2(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(y)).pow(2)).sum()
}

#[cfg(test)]
#[path = "png_embed_icc_tests.rs"]
mod png_embed_icc_tests;
