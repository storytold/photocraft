//! Save for Web's preview encode: export dimensions, the proxy resample rule, the generated palette
//! and the indexed encode a palette edit recolours without re-quantizing.
use std::sync::Arc;

use photocraft_engine::web_cmds::{self, Optimized, WebFormat, WebSettings};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// Export dimensions, using the same percent/width/height precedence as web_document.
pub fn dimensions(doc: &photocraft_doc::Document, p: &Value) -> Result<(f64, f64), String> {
    let (w0, h0) = (f64::from(doc.size.width).max(1.0), f64::from(doc.size.height).max(1.0));
    let positive = |k: &str| p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
    let (w, h) = match (positive("percent"), positive("width"), positive("height")) {
        (Some(pct), _, _) => (w0 * pct / 100.0, h0 * pct / 100.0),
        (_, Some(w), Some(h)) => (w, h),
        (_, Some(w), None) => (w, h0 * w / w0),
        (_, None, Some(h)) => (w0 * h / h0, h),
        _ => (w0, h0),
    };
    if !w.is_finite() || !h.is_finite() || w > 300_000.0 || h > 300_000.0 {
        return Err("export dimensions exceed the 300,000 px per-side limit".into());
    }
    Ok((w.round().max(1.0), h.round().max(1.0)))
}

/// The method a preview proxy is resampled with: the export's own when the proxy is at full
/// size, so the preview, palette and size estimate show it; bilinear for a reduced proxy.
pub fn proxy_resample(p: &Value, scale: f64) -> &str {
    if scale >= 1.0 { p.get("resample").and_then(Value::as_str).unwrap_or("bicubic") } else { "bilinear" }
}

/// Adds the generated `colorTable` to the export parameters `p` of an indexed format that has none, so the file
/// holds the palette the preview showed. Only palette-affecting options shape it; the table is built from a
/// proxy of at most 2048 px.
pub fn prepare_table(app: &PhotocraftApp, p: &mut Value) -> Result<(), String> {
    if !matches!(p.get("format").and_then(Value::as_str).unwrap_or("jpeg"), "gif" | "png8") || p.get("colorTable").is_some() {
        return Ok(());
    }
    let st = app.session.active().ok_or("no document")?;
    let mut source = p.clone();
    let Some(m) = source.as_object_mut() else { return Err("invalid web settings".into()) };
    m.retain(|k, _| {
        matches!(
            k.as_str(),
            "preset" | "format" | "palette" | "colors" | "transparency" | "matte" | "webSnap" | "convertToSrgb" | "width" | "height" | "percent" | "resample"
        )
    });
    let settings = WebSettings::from_params(&source, "preview").map_err(|e| e.to_string())?;
    let (w, h) = dimensions(&st.doc, &source)?;
    let scale = (2048.0 / w.max(h)).min(1.0);
    let mut proxy = source.clone();
    if let Some(m) = proxy.as_object_mut() {
        m.remove("percent");
        m.insert("width".into(), json!((w * scale).round().max(1.0)));
        m.insert("height".into(), json!((h * scale).round().max(1.0)));
        m.insert("resample".into(), json!(proxy_resample(&source, scale)));
    }
    let (doc, _, _) = web_cmds::web_document(&st.doc, &proxy, &settings).map_err(|e| e.to_string())?;
    let buf = photocraft_compose::flatten(&doc);
    let mut optimized = web_cmds::optimize(&buf.px, doc.size.width as usize, doc.bounds(), &settings, None, None, None, doc.resolution_dpi, false)
        .map_err(|e| e.to_string())?;
    // Tiny transparent features may disappear in the proxy; keep room for their index.
    if settings.transparency {
        optimized.color_table.truncate(255);
    }
    p["colorTable"] = json!(optimized.color_table.iter().map(|c| web_cmds::rgb_hex(*c)).collect::<Vec<_>>());
    Ok(())
}

/// One pane's encode: the recoloured preview pixels (RGBA of the proxy), the file's size, the palette the encode
/// chose (without the user's edits) and the proxy's size.
pub struct EncodedPreview {
    /// The proxy's pixels with the palette edits applied.
    pub rgba: Vec<u8>,
    /// The encoded size of the proxy in bytes.
    pub bytes: usize,
    /// The palette size of an indexed format.
    pub colors: Option<usize>,
    /// The palette the encode chose, as red, green and blue.
    pub palette: Vec<[u8; 3]>,
    /// The proxy's width in pixels.
    pub width: u32,
    /// The proxy's height in pixels.
    pub height: u32,
}

/// Encodes the proxy `source` makes with `p`, each colour of `shifted` replaced by the colour it shifts to. Palette
/// replacements reuse the cached index buffer (kept under `key` while `signature` and the other options are
/// unchanged): picker drags do not re-quantize or re-encode the proxy, and `source` does not run then. The GIF payload
/// length is unchanged by RGB table replacements. The shifts edit the palette the encode chose, unless `p` fixes a
/// `colorTable` of its own.
pub fn optimized(
    ctx: &egui::Context,
    key: egui::Id,
    signature: &str,
    p: &Value,
    shifted: &[([u8; 3], [u8; 3])],
    source: impl FnOnce(&WebSettings) -> Result<(Vec<[f32; 4]>, u32, u32), String>,
) -> Result<EncodedPreview, String> {
    let base = p.clone();
    let signature = format!("{signature}|{base}");
    let key = key.with("indexed-source");
    let cached: Option<(String, Arc<Optimized>, usize)> = ctx.data(|d| d.get_temp(key));
    let (encoded, bytes) = if let Some((_, encoded, bytes)) = cached.filter(|(sig, ..)| sig == &signature) {
        (encoded, bytes)
    } else {
        let settings = WebSettings::from_params(&base, "preview").map_err(|e| e.to_string())?;
        let (px, w, h) = source(&settings)?;
        let (encoded, bytes) = if settings.format == WebFormat::Avif {
            avif_estimate(&px, w, h, &settings)?
        } else {
            let encoded = web_cmds::optimize(&px, w as usize, rect(w, h), &settings, None, None, None, 72.0, true).map_err(|e| e.to_string())?;
            let bytes = encoded.bytes.len();
            (encoded, bytes)
        };
        let encoded = Arc::new(encoded);
        ctx.data_mut(|d| d.insert_temp(key, (signature, encoded.clone(), bytes)));
        (encoded, bytes)
    };
    let mut full = base;
    let fixed: Option<Vec<[u8; 3]>> =
        full.get("colorTable").and_then(Value::as_array).map(|table| table.iter().filter_map(|c| c.as_str().and_then(super::web::parse_hex)).collect());
    let palette = fixed.unwrap_or_else(|| encoded.color_table.clone());
    // A format without a palette has nothing to edit.
    let edits = super::web::shift_edits(&palette, shifted);
    if !edits.is_empty() {
        if full.get("colorTable").is_none() {
            full["colorTable"] = json!(encoded.color_table.iter().map(|c| web_cmds::rgb_hex(*c)).collect::<Vec<_>>());
        }
        full["colorTableEdits"] = Value::Object(edits);
    }
    let settings = WebSettings::from_params(&full, "preview").map_err(|e| e.to_string())?;
    let rgba = if settings.color_table_edits.is_empty() || !settings.format.indexed() {
        encoded.preview.clone()
    } else {
        encoded
            .indices
            .iter()
            .flat_map(|index| {
                let index = usize::from(*index);
                let color = settings.color_table_edits.get(&index).copied().or_else(|| encoded.color_table.get(index).copied()).unwrap_or([0; 3]);
                [color[0], color[1], color[2], if Some(index) == encoded.transparent_index { 0 } else { 255 }]
            })
            .collect()
    };
    Ok(EncodedPreview { rgba, bytes, colors: encoded.colors, palette: encoded.color_table.clone(), width: encoded.width, height: encoded.height })
}

fn rect(w: u32, h: u32) -> photocraft_geom::Rect {
    photocraft_geom::Rect::new(0, 0, w as i32, h as i32)
}

/// AVIF's preview size is estimated from a mosaic of `AVIF_TILES`² tiles, `AVIF_TILE` px square,
/// taken at full resolution from an even grid over the image.
const AVIF_TILES: u32 = 4;
const AVIF_TILE: u32 = 128;

/// The mosaic [`avif_estimate`] encodes, or the image itself when it is no bigger.
fn avif_sample(px: &[[f32; 4]], w: u32, h: u32) -> (u32, u32, Vec<[f32; 4]>) {
    let side = AVIF_TILES * AVIF_TILE;
    if w <= side && h <= side {
        return (w, h, px.to_vec());
    }
    let (tw, th) = (AVIF_TILE.min(w / AVIF_TILES).max(1), AVIF_TILE.min(h / AVIF_TILES).max(1));
    let (sw, sh) = (tw * AVIF_TILES, th * AVIF_TILES);
    // Tile (i, j) starts at the centre of grid cell (i, j), less half a tile.
    let origin = |i: u32, size: u32, tile: u32| ((2 * i + 1) * size / (2 * AVIF_TILES)).saturating_sub(tile / 2).min(size - tile);
    let sample = (0..sh)
        .flat_map(|y| {
            let sy = origin(y / th, h, th) + y % th;
            (0..sw).map(move |x| px[(sy * w + origin(x / tw, w, tw) + x % tw) as usize])
        })
        .collect();
    (sw, sh, sample)
}

/// AVIF encodes at about a megapixel a second, too slow to redo on every change of a full
/// proxy, and PhotoCraft can't decode it to show the artefacts anyway. So the pane shows the
/// image before compression (PNG-24's look, matte included) and the size comes from encoding a
/// mosaic of tiles from across it ([`avif_sample`]), scaled up by area.
fn avif_estimate(px: &[[f32; 4]], w: u32, h: u32, st: &WebSettings) -> Result<(Optimized, usize), String> {
    let (sw, sh, small) = avif_sample(px, w, h);
    let estimate = web_cmds::optimize(&small, sw as usize, rect(sw, sh), st, None, None, None, 72.0, false).map_err(|e| e.to_string())?;
    let bytes = (estimate.bytes.len() as f64 * f64::from(w) * f64::from(h) / (f64::from(sw) * f64::from(sh))).round() as usize;
    // As the file has it: translucent pixels keep their alpha, or everything goes over the matte.
    let alpha = st.transparency && px.iter().any(|p| p[3] < 1.0);
    let m = st.matte.unwrap_or([1.0, 1.0, 1.0]);
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let preview = px
        .iter()
        .flat_map(|p| {
            let over = |i: usize| to8(p[i] * p[3] + m[i] * (1.0 - p[3]));
            if alpha { p.map(to8) } else { [over(0), over(1), over(2), 255] }
        })
        .collect();
    Ok((Optimized { bytes: Vec::new(), width: w, height: h, preview, ..estimate }, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_picker_reuses_indices_and_updates_preview_pixels() {
        let ctx = egui::Context::default();
        let key = egui::Id::unique("test-web-preview");
        let px = vec![[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
        let p = json!({"format": "gif", "colorTable": ["#ff0000", "#0000ff"], "dither": "none"});
        let run = |shifted: &[([u8; 3], [u8; 3])]| optimized(&ctx, key, "fixture", &p, shifted, |_| Ok((px.clone(), 2, 1))).unwrap().rgba;
        let cached = || ctx.data(|d| d.get_temp::<(String, Arc<Optimized>, usize)>(key.with("indexed-source"))).unwrap().1;
        assert_eq!(run(&[]), [255, 0, 0, 255, 0, 0, 255, 255]);
        let before = cached();
        assert_eq!(run(&[([255, 0, 0], [0, 255, 0])]), [0, 255, 0, 255, 0, 0, 255, 255], "red shifted to green");
        assert!(Arc::ptr_eq(&before, &cached()), "picker drag must not re-encode");
    }

    #[test]
    fn absurd_dimensions_are_refused() {
        let doc =
            photocraft_doc::Document::new("fixture", photocraft_geom::Size::new(100, 50), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
        assert!(dimensions(&doc, &json!({"percent": 1e308})).is_err());
        assert!(dimensions(&doc, &json!({"width": 1e300})).is_err());
    }
}

#[cfg(test)]
mod avif_estimate_tests {
    use super::*;

    /// The mosaic takes full-resolution tiles from an even grid; small images are used whole.
    #[test]
    fn avif_sample_tiles_the_image_at_full_resolution() {
        let (w, h) = (2048u32, 1024u32);
        let px: Vec<[f32; 4]> = (0..w * h).map(|i| [(i % w) as f32, (i / w) as f32, 0.0, 1.0]).collect();
        let (sw, sh, sample) = avif_sample(&px, w, h);
        assert_eq!((sw, sh, sample.len()), (512, 512, 512 * 512));
        // Tile (0, 0) centres on grid cell (0, 0): x 256 ± 64, y 128 ± 64; neighbours stay 1:1.
        assert_eq!((sample[0][0], sample[0][1]), (192.0, 64.0));
        assert_eq!((sample[1][0], sample[512][1]), (193.0, 65.0));
        // The last tile ends inside the image.
        assert_eq!((sample[512 * 512 - 1][0], sample[512 * 512 - 1][1]), (1855.0, 959.0));
        let small: Vec<[f32; 4]> = vec![[0.5; 4]; 300 * 200];
        assert_eq!(avif_sample(&small, 300, 200).2.len(), 300 * 200);
    }

    /// `PHOTOCRAFT_AVIF_SAMPLES=a.jpg:b.jpg cargo test … -- --ignored` prints the estimate next to
    /// a real encode of each image's 2048 px proxy.
    #[test]
    #[ignore = "measures real photos"]
    fn avif_estimate_against_real_sizes() {
        let paths = std::env::var("PHOTOCRAFT_AVIF_SAMPLES").unwrap_or_default();
        for path in paths.split(':').filter(|p| !p.is_empty()) {
            let mut s = photocraft_engine::Session::new();
            photocraft_engine::file_cmds::open_bytes_as(&mut s, "p.jpg", &std::fs::read(path).unwrap(), None, None).unwrap();
            let st = WebSettings::from_params(&json!({"format": "avif"}), "t").unwrap();
            let (wd, _, _) = web_cmds::web_document(s.active().unwrap().doc.as_ref(), &json!({"width": 2048, "resample": "bilinear"}), &st).unwrap();
            let buf = photocraft_compose::flatten(&wd);
            let (w, h) = (wd.size.width, wd.size.height);
            for q in [30, 60, 90] {
                let st = WebSettings { quality: q, ..st.clone() };
                let real = web_cmds::optimize(&buf.px, w as usize, rect(w, h), &st, None, None, None, 72.0, false).unwrap().bytes.len() as f64;
                let t = std::time::Instant::now();
                let est = avif_estimate(&buf.px, w, h, &st).unwrap().1 as f64;
                println!("{path} q{q}: real {real:.0} estimate {est:.0} ({:+.0}%) in {:.0} ms", (est / real - 1.0) * 100.0, t.elapsed().as_secs_f64() * 1000.0);
            }
        }
    }
}
