use super::optimizer::{optimize, web_document};
use super::settings::{WebFormat, WebMetadata, WebSettings};
use super::{Dither, DocId, Document, EngineError, LayerContent, LayerId, Result, Session, Value, is_windows_device_name, join, json, other, stem, write_file};

// ---------- Generate › Image Assets ----------

/// One asset requested by a layer name.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetSpec {
    /// Relative output path (folders allowed), extension included.
    pub file: String,
    /// png8 | png24 | png32 | jpg | gif | webp | svg
    pub format: String,
    /// JPEG quality 1..=100.
    pub quality: Option<u8>,
    /// Uniform scale (1.0 = 100 %).
    pub scale: Option<f64>,
    /// Target width / height in px (`?` = keep aspect).
    pub width: Option<f64>,
    pub height: Option<f64>,
}

/// A `default` layer variant: size plus a folder (`low/`) or name suffix (`@2x`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssetDefault {
    pub scale: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub folder: String,
    pub suffix: String,
}

fn unit_px(tok: &str, dpi: f64) -> Option<Option<f64>> {
    if tok == "?" {
        return Some(None);
    }
    let (num, k) = if let Some(n) = tok.strip_suffix("px") {
        (n, 1.0)
    } else if let Some(n) = tok.strip_suffix("in") {
        (n, dpi)
    } else if let Some(n) = tok.strip_suffix("cm") {
        (n, dpi / 2.54)
    } else if let Some(n) = tok.strip_suffix("mm") {
        (n, dpi / 25.4)
    } else {
        (tok, 1.0)
    };
    num.trim().parse::<f64>().ok().filter(|v| *v > 0.0).map(|v| Some(v * k))
}

/// `200%` or `WxH` (units px/in/cm/mm, `?` wildcard) at the start of `item`; returns the size and
/// the rest.
fn parse_size(item: &str, dpi: f64) -> (Option<f64>, Option<f64>, Option<f64>, &str) {
    let item = item.trim();
    let (first, rest) = item.split_once(char::is_whitespace).map_or((item, ""), |(a, b)| (a, b.trim()));
    if let Some(pc) = first.strip_suffix('%').and_then(|n| n.parse::<f64>().ok()).filter(|v| *v > 0.0) {
        return (Some(pc / 100.0), None, None, rest);
    }
    // "100x50", "2in x 1in", "?x100"
    if let Some((w, h)) = first.split_once(['x', 'X']).filter(|(w, h)| !w.is_empty() && !h.is_empty())
        && let (Some(w), Some(h)) = (unit_px(w, dpi), unit_px(h, dpi))
    {
        return (None, w, h, rest);
    }
    // Spaced form "2in x 1in name.png": three tokens.
    let toks: Vec<&str> = item.split_whitespace().collect();
    if toks.len() >= 4
        && toks[1].eq_ignore_ascii_case("x")
        && let (Some(w), Some(h)) = (unit_px(toks[0], dpi), unit_px(toks[2], dpi))
    {
        // Skip exactly the three size tokens; searching for the name's first word could match inside the size.
        let mut rest = item;
        for _ in 0..3 {
            rest = rest.trim_start().trim_start_matches(|c: char| !c.is_whitespace());
        }
        return (None, w, h, rest.trim_start());
    }
    (None, None, None, item)
}

/// Parses a layer name into its asset specs (empty when it names no asset). One with an impossible quality or
/// scale is left out.
pub fn parse_asset_name(name: &str, dpi: f64) -> Vec<AssetSpec> {
    parse_assets(name, dpi).into_iter().filter_map(std::result::Result::ok).collect()
}

/// [`parse_asset_name`] with the reason why in place of an asset whose quality or scale is impossible (#29962).
fn parse_assets(name: &str, dpi: f64) -> Vec<std::result::Result<AssetSpec, String>> {
    let parse = |item: &str| {
        let zero = item.split_whitespace().next().filter(|first| first.strip_suffix('%').is_some_and(|n| n.parse() == Ok(0.0)));
        match zero.and_then(|scale| Some((scale, item.trim_start().strip_prefix(scale)?))) {
            Some((scale, rest)) if !parse_items(rest, dpi).is_empty() => vec![Err(format!("invalid scale: {scale}"))],
            // Without an asset after it, the 0 % is part of a name like any other text.
            _ => parse_items(item, dpi),
        }
    };
    name.split([',', '+']).flat_map(parse).collect()
}

/// [`parse_assets`] where a scale of 0 stays in the file name, as [`parse_size`] leaves it.
fn parse_items(name: &str, dpi: f64) -> Vec<std::result::Result<AssetSpec, String>> {
    let mut out = Vec::new();
    for item in name.split([',', '+']) {
        let (scale, width, height, rest) = parse_size(item, dpi);
        let file = rest.trim();
        let Some((stem_part, ext)) = file.rsplit_once('.') else { continue };
        if stem_part.is_empty() {
            continue;
        }
        let ext_l = ext.to_ascii_lowercase();
        // The file keeps the extension as typed, without the number behind it (#29967).
        let out_ext = ext.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
        let (format, quality) = if let Some(q) = ext_l.strip_prefix("jpeg").or_else(|| ext_l.strip_prefix("jpg")) {
            let q = q.trim();
            let quality = if q.is_empty() {
                None
            } else if let Some(pc) = q.strip_suffix('%') {
                pc.parse::<u32>().ok().map(|v| v.clamp(1, 100) as u8)
            } else {
                // 1–10 scale.
                let quality = q.parse::<u32>().ok().map(|v| v.saturating_mul(10));
                if let Some(quality) = quality.filter(|v| !(10..=100).contains(v)) {
                    out.push(Err(format!("invalid quality: {quality}")));
                    continue;
                }
                quality.map(|v| v as u8)
            };
            if !q.is_empty() && quality.is_none() {
                continue;
            }
            ("jpg".to_string(), quality)
        } else {
            match ext_l.as_str() {
                "png" | "png32" => ("png32".to_string(), None),
                "png24" => ("png24".to_string(), None),
                "png8" => ("png8".to_string(), None),
                "gif" => ("gif".to_string(), None),
                "webp" => ("webp".to_string(), None),
                "svg" => ("svg".to_string(), None),
                _ => continue,
            }
        };
        // A `?` that is no size belongs to the name, and not every system takes it in one (#29970).
        let stem_part = stem_part.replace('?', "_");
        out.push(Ok(AssetSpec { file: format!("{stem_part}.{out_ext}"), format, quality, scale, width, height }));
    }
    out
}

/// Parses a `default …` layer name into its variants.
pub fn parse_defaults(name: &str, dpi: f64) -> Option<Vec<AssetDefault>> {
    let rest = name.trim().strip_prefix("default")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let mut v = Vec::new();
    for item in rest.split([',', '+']) {
        let (scale, width, height, tail) = parse_size(item, dpi);
        let tail = tail.trim();
        let (folder, suffix) = match tail.rfind('/') {
            Some(i) => (tail[..=i].to_string(), tail[i + 1..].to_string()),
            None => (String::new(), tail.to_string()),
        };
        if scale.is_none() && width.is_none() && height.is_none() && folder.is_empty() && suffix.is_empty() {
            continue;
        }
        v.push(AssetDefault { scale, width, height, folder, suffix });
    }
    Some(v)
}

fn asset_settings(spec: &AssetSpec) -> WebSettings {
    let base = WebSettings { transparency: true, matte: None, metadata: WebMetadata::None, ..WebSettings::default() };
    match spec.format.as_str() {
        "jpg" => WebSettings { format: WebFormat::Jpeg, quality: spec.quality.unwrap_or(90), matte: Some([1.0, 1.0, 1.0]), ..base },
        "png8" => WebSettings { format: WebFormat::Png8, dither: Dither::None, ..base },
        "png24" => WebSettings { format: WebFormat::Png24, transparency: false, matte: Some([1.0, 1.0, 1.0]), ..base },
        "gif" => WebSettings { format: WebFormat::Gif, dither: Dither::None, ..base },
        _ => WebSettings { format: WebFormat::Png24, ..base },
    }
}

/// Layer names and `default` folders are document data, so reject unsafe output components.
pub(super) fn asset_path_components(relative: &str) -> Result<Vec<&str>> {
    // Split both separator styles even on Unix, where a backslash would otherwise be a legal
    // filename. This also catches Windows drive, rooted, and UNC paths on every platform.
    let mut parts = Vec::new();
    for part in relative.split(['/', '\\']) {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with('.')
            || part.ends_with(' ')
            || part.contains(':')
            || part.contains('\0')
            || is_windows_device_name(part)
        {
            return Err(other(format!("asset path {relative:?} has an unsafe component {part:?}")));
        }
        parts.push(part);
    }
    Ok(parts)
}

/// Resolve a generated asset below the selected output directory. The atomic writer follows an
/// existing file symlink, so reject it and directory symlinks before writing.
pub(super) fn asset_output_path(dir: &str, relative: &str) -> Result<(String, String)> {
    asset_output_path_with(dir, relative, || {
        let chosen_root: std::path::PathBuf = std::path::Path::new(dir).components().collect();
        std::fs::create_dir_all(&chosen_root).map_err(|e| other(format!("asset output directory {dir:?}: {e}")))?;
        // A caller-selected root may be a symlink to an existing directory.
        std::fs::canonicalize(&chosen_root).map_err(|e| other(format!("asset output directory {dir:?}: {e}")))
    })
}

fn asset_output_path_with(dir: &str, relative: &str, root: impl FnOnce() -> Result<std::path::PathBuf>) -> Result<(String, String)> {
    if dir.is_empty() {
        return Err(other("image assets need an output directory"));
    }
    let mut parts = asset_path_components(relative)?;
    // Keep the caller's spelling in the result (for example /var on macOS), while writes use
    // the canonical directory so a symlink in the selected root cannot move the destination.
    let mut reported = std::path::PathBuf::from(dir);
    for part in &parts {
        reported.push(part);
    }
    let file = parts.pop().ok_or_else(|| other(format!("asset path {relative:?} is empty")))?;
    let root = root()?;
    let mut parent = root.clone();
    for part in parts {
        parent.push(part);
        match std::fs::symlink_metadata(&parent) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(other(format!("asset path {relative:?} crosses a symlink at {}", parent.display())));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(other(format!("asset path {relative:?} has a non-directory at {}", parent.display())));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&parent).map_err(|e| other(format!("asset folder {}: {e}", parent.display())))?;
            }
            Err(e) => return Err(other(format!("asset folder {}: {e}", parent.display()))),
        }
        let actual = std::fs::canonicalize(&parent).map_err(|e| other(format!("asset folder {}: {e}", parent.display())))?;
        if !actual.starts_with(&root) {
            return Err(other(format!("asset path {relative:?} escapes output directory {dir:?}")));
        }
        parent = actual;
    }
    let parent = std::fs::canonicalize(&parent).map_err(|e| other(format!("asset folder {}: {e}", parent.display())))?;
    if !parent.starts_with(&root) {
        return Err(other(format!("asset path {relative:?} escapes output directory {dir:?}")));
    }
    let output = parent.join(file);
    match std::fs::symlink_metadata(&output) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(other(format!("asset path {relative:?} points to a symlink")));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(other(format!("asset path {relative:?} is not a file")));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(other(format!("asset path {relative:?}: {e}"))),
    }
    Ok((output.to_string_lossy().into_owned(), reported.to_string_lossy().into_owned()))
}

/// Most distinct asset files (names x default variants) one Image Assets run may produce.
const MAX_ASSET_FILES: usize = 4096;
/// Most names x default variants one run looks at: a repeated file name is reported without being
/// rendered, so it doesn't count towards [`MAX_ASSET_FILES`].
const MAX_ASSET_REQUESTS: usize = 16 * MAX_ASSET_FILES;

/// Exports every asset named by `doc`'s layers into `dir`. Returns (files, errors).
///
/// Each file is written once per run (#6614): when two layers name the same file, the one lower in the
/// Layers panel keeps it (#29971), of two default variants the first one, and the other is reported in `errors`.
/// Names are compared ignoring case, as `Logo.png` and `logo.png` are one file on Windows and
/// macOS.
///
/// A layer is trimmed to its visible pixels; an artboard keeps its whole board, transparent edges
/// included, as File › Export › Artboards to Files writes it (Photoshop's Generator exports an
/// artboard asset at the board's bounds).
///
/// An asset whose pixels could not be read from the scratch disk is reported in `errors` and not
/// written; the check is per asset, so one written before the failure stands.
pub fn generate_assets(doc: &Document, dir: &str) -> (Vec<String>, Vec<Value>) {
    generate_assets_with(doc, |relative| asset_output_path(dir, relative))
}

fn generate_assets_with(doc: &Document, output_path: impl Fn(&str) -> Result<(String, String)>) -> (Vec<String>, Vec<Value>) {
    let dpi = f64::from(doc.resolution_dpi.max(1.0));
    let mut defaults: Option<Vec<AssetDefault>> = None;
    let mut by_layer: Vec<Vec<(LayerId, AssetSpec)>> = Vec::new();
    let mut errors = Vec::new();
    for (_, _, l) in doc.walk() {
        if let Some(d) = parse_defaults(&l.name, dpi) {
            defaults = Some(d);
            continue;
        }
        if matches!(l.content, LayerContent::Adjustment(_)) {
            continue;
        }
        let (mut specs, mut reasons, mut seen) = (Vec::new(), Vec::new(), std::collections::HashSet::new());
        for asset in parse_assets(&l.name, dpi) {
            match asset {
                Ok(spec) => specs.push((l.id, spec)),
                Err(why) => {
                    if seen.insert(why.clone()) {
                        reasons.push(why);
                    }
                }
            }
        }
        by_layer.push(specs);
        // The name can be long and full of them, so it is there once.
        errors.push((!reasons.is_empty()).then(|| json!({"asset": l.name, "error": reasons.join(", ")})));
    }
    // One entry per layer, however many sets a `default` layer adds.
    let mut errors: Vec<Value> = errors.into_iter().flatten().collect();
    // Bottom layer first, as `walk` goes: the first one that asks for a file keeps it.
    let jobs: Vec<(LayerId, AssetSpec)> = by_layer.into_iter().flatten().collect();
    let variants: Vec<AssetDefault> = match defaults {
        Some(d) if !d.is_empty() => d,
        _ => vec![AssetDefault::default()],
    };
    let relative = |spec: &AssetSpec, v: &AssetDefault| {
        let (name_stem, ext) = spec.file.rsplit_once('.').unwrap_or((spec.file.as_str(), "png"));
        format!("{}{}{}.{ext}", v.folder, name_stem, v.suffix)
    };
    let file_key = |rel: &str| Ok::<_, EngineError>(asset_path_components(rel)?.join("/").to_lowercase());
    // Layer names multiply by the default variants into renders, encodes and writes.
    let too_many = |max: usize, what: &str, errors: Vec<Value>| {
        let limit = json!({"error": format!("the layer names ask for more than {max} {what} in one run")});
        (Vec::new(), std::iter::once(limit).chain(errors).collect())
    };
    if jobs.len().saturating_mul(variants.len()) > MAX_ASSET_REQUESTS {
        return too_many(MAX_ASSET_REQUESTS, "asset names", errors);
    }
    let mut named = std::collections::HashSet::new();
    for (_, spec) in &jobs {
        named.extend(variants.iter().filter_map(|v| file_key(&relative(spec, v)).ok()));
        if named.len() > MAX_ASSET_FILES {
            return too_many(MAX_ASSET_FILES, "asset files", errors);
        }
    }
    let mut files = Vec::new();
    let mut written = std::collections::HashSet::new();
    // A file name whose render failed is tried again for the next layer that asks for it.
    let mut renders = 0usize;
    for (id, spec) in &jobs {
        for v in &variants {
            let r = (|| -> Result<Option<String>> {
                let rel = relative(spec, v);
                let key = file_key(&rel)?;
                if written.contains(&key) {
                    return Err(other(format!("{rel}: another layer already writes this file; rename one of the layers")));
                }
                renders += 1;
                if renders > MAX_ASSET_FILES {
                    return Err(other(format!("{rel}: not tried, as this run already tried {MAX_ASSET_FILES} asset files")));
                }
                // A tile that fails to read gives placeholder pixels, and the asset is built from a copy of the
                // document, so neither the edit nor the export guard sees it (#15259): check before each write.
                let scratch = crate::artboard_cmds::ScratchGuard::new(doc)?;
                let built = match crate::artboard_cmds::artboard_document(doc, *id) {
                    // Like Photoshop's Generator, a board with nothing on it is refused rather
                    // than written as a blank file.
                    Ok(Some(board)) if !has_pixels(&board) => Err(other("the layer is empty")),
                    Ok(Some(board)) => Ok(board),
                    Ok(None) => crate::layer_menu_cmds::layer_document(doc, *id),
                    Err(e) => Err(e),
                };
                // Unreadable tiles build as transparent placeholders, which can leave nothing visible: the
                // failed read is the reason then, not an empty layer.
                let mut one = match built {
                    Ok(one) => one,
                    Err(e) => {
                        // A pixel layer without pixels asks for nothing that could fail (#29972). With effects it was not
                        // measured and is still reported.
                        let nothing = doc.layer(*id).is_some_and(|l| {
                            matches!(&l.content, LayerContent::Raster(s) if s.content_bounds().is_empty()) && !photocraft_compose::effects::has_effects(l)
                        });
                        // After the last read of the layer: unreadable tiles look empty too.
                        scratch.check()?;
                        return if nothing && crate::layer_menu_cmds::is_empty_layer(&e) { Ok(None) } else { Err(e) };
                    }
                };
                one.metadata = Default::default();
                let (w0, h0) = (f64::from(one.size.width), f64::from(one.size.height));
                // The layer's own size wins over the scale of a set (#29966). A set with a width or height was not
                // measured and still sets that.
                let mut k = spec.scale.unwrap_or(1.0);
                let (mut tw, mut th) = (w0 * k, h0 * k);
                match (spec.width, spec.height) {
                    (Some(w), Some(h)) => (tw, th) = (w, h),
                    (Some(w), None) => (tw, th) = (w, h0 * w / w0),
                    (None, Some(h)) => (tw, th) = (w0 * h / h0, h),
                    _ => {}
                }
                let own_size = spec.scale.is_some() || spec.width.is_some() || spec.height.is_some();
                k = v.scale.filter(|_| !own_size).unwrap_or(1.0);
                tw *= k;
                th *= k;
                match (v.width, v.height) {
                    (Some(w), Some(h)) => (tw, th) = (w, h),
                    (Some(w), None) => (tw, th) = (w, th * w / tw),
                    (None, Some(h)) => (tw, th) = (tw * h / th, h),
                    _ => {}
                }
                let st = asset_settings(spec);
                let p = json!({"width": tw.round().max(1.0), "height": th.round().max(1.0)});
                let (wdoc, _, _) = web_document(&one, &p, &WebSettings { convert_to_srgb: true, ..st.clone() })?;
                if spec.format == "webp" {
                    // Encoding reads only `wdoc`, which the export pipeline checks itself.
                    scratch.check()?;
                    let (out, reported) = output_path(&rel)?;
                    crate::file_cmds::save_doc(&wdoc, &out, None)?;
                    written.insert(key);
                    return Ok(Some(reported));
                }
                if spec.format == "svg" {
                    check_svg_pixels(&rel, wdoc.size.width, wdoc.size.height)?;
                }
                let buf = photocraft_compose::flatten(&wdoc);
                let o = optimize(&buf.px, wdoc.size.width as usize, wdoc.bounds(), &st, None, None, None, wdoc.resolution_dpi, false)?;
                scratch.check()?;
                let (out, reported) = output_path(&rel)?;
                if spec.format == "svg" {
                    let id = rel.rsplit(['/', '\\']).next().unwrap_or(&rel);
                    write_file(&out, &svg_from_png(id, wdoc.size.width, wdoc.size.height, &o.bytes))?;
                } else {
                    write_file(&out, &o.bytes)?;
                }
                written.insert(key);
                Ok(Some(reported))
            })();
            match r {
                Ok(file) => files.extend(file),
                Err(e) => errors.push(json!({"asset": spec.file, "error": e.to_string()})),
            }
        }
    }
    (files, errors)
}

/// PhotoCraft leaves an embedded image out of an SVG when it has more than
/// [`photocraft_io::svg::MAX_RASTER_PIXELS`] pixels, and scales an SVG down on opening when either side is over
/// [`photocraft_io::svg::MAX_SIDE`], so the file would reopen without its pixels or at another size: an SVG asset
/// like that is refused rather than reported as written. Exactly either limit is still fine.
pub(crate) fn check_svg_pixels(rel: &str, width: u32, height: u32) -> Result<()> {
    let side_limit = photocraft_io::svg::MAX_SIDE;
    if width > side_limit || height > side_limit {
        return Err(other(format!("{rel}: {width}x{height} px has a side over the {side_limit} px PhotoCraft opens an SVG at; use a smaller size")));
    }
    let limit = photocraft_io::svg::MAX_RASTER_PIXELS;
    if u64::from(width) * u64::from(height) > limit {
        return Err(other(format!("{rel}: {width}x{height} px is over the {limit} pixels PhotoCraft opens in an SVG image; use a smaller size")));
    }
    Ok(())
}

/// Wraps a PNG image in a standalone SVG of `width` x `height` px with one `<image>` element.
/// Characters forbidden by XML 1.0 are omitted from the image ID.
fn svg_from_png(id: &str, width: u32, height: u32, png: &[u8]) -> Vec<u8> {
    let mut escaped = String::with_capacity(id.len());
    for c in id.chars().filter(|&c| craft_xml::is_xml_char(c)) {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(c),
        }
    }
    let data = photocraft_paint::tile::b64_encode(png);
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">\n  <image id=\"{escaped}\" width=\"{width}\" height=\"{height}\" href=\"data:image/png;base64,{data}\"/>\n</svg>\n"
    )
    .into_bytes()
}

/// Whether any pixel of `doc` is not fully transparent.
fn has_pixels(doc: &Document) -> bool {
    photocraft_compose::render(doc, doc.bounds()).px.iter().any(|q| q[3] > 0.0)
}

/// `<document folder>/<document name>-assets`.
pub fn assets_dir(doc_path: &str) -> String {
    let p = std::path::Path::new(doc_path);
    let dir = p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    join(&dir, &format!("{}-assets", stem(doc_path)))
}

/// Sets the Image Assets setting of document `id` (whose current state is `before`) to `on`, in the open document and in
/// every history state, snapshot and action step that holds it.
fn set_image_assets(s: &mut Session, id: DocId, before: &std::sync::Arc<Document>, on: bool) -> Result<()> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    // States that share a document go on sharing it, so Undo/Redo and snapshots keep the setting.
    let mut switched: std::collections::HashMap<*const Document, std::sync::Arc<Document>> = std::collections::HashMap::new();
    let held = st.history.documents().chain(st.type_steps.documents()).chain(st.snapshots().iter().map(|snap| &snap.doc));
    for doc in held.chain(crate::action_history::documents(s, id)).chain([before]) {
        if doc.image_assets != on {
            switched.entry(std::sync::Arc::as_ptr(doc)).or_insert_with(|| {
                let mut new = Document::clone(doc);
                new.image_assets = on;
                std::sync::Arc::new(new)
            });
        }
    }
    // A request for the value the document already has changes nothing, whatever older states hold (a Revert keeps
    // the unsaved ones): `document_mut` would move the revision.
    if before.image_assets != on && !switched.is_empty() {
        let replacement = |doc: &std::sync::Arc<Document>| switched.get(&std::sync::Arc::as_ptr(doc)).cloned();
        let st = s.document_mut(id).ok_or(EngineError::NoDocument)?;
        if let Some(new) = replacement(before) {
            *st.doc_mut() = new;
        }
        st.history.replace_documents(replacement);
        st.type_steps.replace_documents(replacement);
        for snap in st.snapshots_mut() {
            if let Some(new) = replacement(&snap.doc) {
                snap.doc = new;
            }
        }
        // A floating selection goes on floating: only the setting changed under it.
        let floats = crate::float_cmds::floating(st).is_some();
        st.bump_view_revision(false);
        let revision = st.revision;
        if let Some(piece) = st.floating.as_mut().filter(|_| floats) {
            piece.revision = revision;
        }
        crate::action_history::replace_documents(s, id, replacement);
    }
    Ok(())
}

/// File › Generate › Image Assets: toggles generation for the active document (or sets it with
/// `on`) and, when it is on and the output folder is known, writes the assets now.
/// A generated Desktop directory must have a UTF-8 path and must not be one another open document uses.
/// A Desktop where no folder can be made counts as no Desktop: the assets are written at the save.
pub(super) fn image_assets(s: &mut Session, p: &Value) -> Result<Value> {
    image_assets_with(s, p, || {
        #[cfg(not(any(test, target_arch = "wasm32")))]
        {
            dirs::desktop_dir()
        }
        // Never consult the real Desktop from an engine test.
        #[cfg(any(test, target_arch = "wasm32"))]
        {
            None
        }
    })
}

fn image_assets_with(s: &mut Session, p: &Value, desktop: impl FnOnce() -> Option<std::path::PathBuf>) -> Result<Value> {
    image_assets_with_lookup(s, p, |document| {
        cfg!(any(unix, windows))
            .then(desktop)
            .flatten()
            .filter(|root| root.is_absolute() && root.is_dir())
            .map(|root| desktop_asset_target(&root, document, std::path::Path::canonicalize, std::path::Path::to_str))
            .transpose()
    })
}

fn image_assets_with_lookup(s: &mut Session, p: &Value, desktop: impl FnOnce(&str) -> Result<Option<(String, std::path::PathBuf)>>) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (id, before) = (st.doc.id, st.doc.clone());
    if !p.get("on").and_then(Value::as_bool).unwrap_or(!before.image_assets) {
        set_image_assets(s, id, &before, false)?;
        return Ok(json!({"enabled": false}));
    }
    let dir = p.get("dir").and_then(Value::as_str).map(str::to_owned).or_else(|| st.path.as_deref().map(assets_dir));
    if let Some(dir) = &dir {
        ensure_not_reserved(s, id, dir)?;
    }
    let desktop = if dir.is_none() { desktop(&before.name)? } else { None };
    #[cfg(any(unix, windows))]
    let desktop = desktop
        .map(|(dir, path)| Ok::<_, EngineError>(DesktopAssetDir::claim(&path, s, id)?.map(|claim| (dir, path, claim))))
        .transpose()?
        // A Desktop where no folder can be made is no usable Desktop: the export waits for the save.
        .flatten();
    #[cfg(any(unix, windows))]
    let has_desktop = desktop.is_some();
    #[cfg(not(any(unix, windows)))]
    let has_desktop = {
        let _ = desktop;
        false
    };
    let generates = (dir.is_some() || has_desktop) && !cfg!(target_arch = "wasm32");
    // A floating piece stays floating (`keeps_floating`), so the assets are made from the document as the canvas shows it,
    // the piece in place. It is placed before anything changes: a piece that cannot be placed refuses the command
    // instead of exporting the pixels it left.
    // Placing reads the piece's tiles, and one that fails to read gives placeholder pixels without an error, as in an
    // edit (`Session::edit` checks the same): a read that failed since before the placement refuses the command.
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let shown = match crate::float_cmds::floating(st) {
        Some(_) if generates => {
            photocraft_compose::discard_unreadable_pixel_caches();
            let generation = photocraft_raster::spill::read_error_generation();
            let placed = crate::float_cmds::displayed(st, (0, 0))
                .ok_or_else(|| EngineError::Other("the floating selection could not be placed to generate the assets".into()))?;
            photocraft_raster::spill::check_since(generation)
                .and_then(|()| st.doc.scratch_health())
                .and_then(|()| placed.scratch_health())
                .map_err(EngineError::Other)?;
            Some(std::sync::Arc::new(placed))
        }
        _ => None,
    };
    set_image_assets(s, id, &before, true)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc: &Document = shown.as_deref().unwrap_or(&st.doc);
    #[cfg(any(unix, windows))]
    if let Some((dir, path, claim)) = desktop {
        let (files, errors) = generate_assets_with(doc, |relative| asset_output_path_with(&dir, relative, || claim.resolve(&path)));
        s.desktop_asset_dirs.insert(id, claim);
        return Ok(json!({"enabled": true, "dir": dir, "files": files, "errors": errors}));
    }
    match dir {
        Some(dir) if !cfg!(target_arch = "wasm32") => {
            let (files, errors) = generate_assets(doc, &dir);
            Ok(json!({"enabled": true, "dir": dir, "files": files, "errors": errors}))
        }
        _ => Ok(json!({"enabled": true, "dir": null, "files": [], "note": "assets are written when the document is saved"})),
    }
}

/// An open handle keeps the claimed directory's identity valid even if the name is replaced.
#[cfg(any(unix, windows))]
#[derive(Debug)]
pub(crate) struct DesktopAssetDir {
    #[cfg(unix)]
    handle: std::fs::File,
    #[cfg(windows)]
    handle: same_file::Handle,
}

#[cfg(any(unix, windows))]
impl DesktopAssetDir {
    fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let ty = std::fs::symlink_metadata(path)?.file_type();
        if ty.is_symlink() {
            return Err(std::io::Error::other("is a symbolic link"));
        }
        if !ty.is_dir() {
            return Err(std::io::Error::other("is not a directory"));
        }
        #[cfg(unix)]
        let handle = {
            use rustix::fs::{Mode, OFlags};
            rustix::fs::open(path, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()).map(std::fs::File::from)?
        };
        #[cfg(windows)]
        let handle = same_file::Handle::from_path(path)?;
        Ok(Self { handle })
    }

    fn is_same(&self, other: &Self) -> std::io::Result<bool> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let (a, b) = (self.handle.metadata()?, other.handle.metadata()?);
            Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
        }
        #[cfg(windows)]
        {
            Ok(self.handle == other.handle)
        }
    }

    /// The directory at `path` with every link in it resolved.
    fn open_resolved(path: &std::path::Path) -> std::io::Result<Self> {
        Self::open(&std::fs::canonicalize(path)?)
    }

    /// Whether another open document than `id` has this directory: as its reserved Desktop folder
    /// and, when `saved_too`, as the Image Assets folder beside its saved file.
    fn is_held_by_other(&self, s: &Session, id: DocId, saved_too: bool) -> std::io::Result<bool> {
        for d in s.documents() {
            let other = d.doc.id;
            if other == id {
                continue;
            }
            if let Some(claim) = s.desktop_asset_dirs.get(&other)
                && self.is_same(claim)?
            {
                return Ok(true);
            }
            if saved_too
                && d.doc.image_assets
                && let Some(saved) = d.path.as_deref()
                // A folder that cannot be opened is not this one.
                && let Ok(folder) = Self::open_resolved(std::path::Path::new(&assets_dir(saved)))
                && self.is_same(&folder)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Reserves the folder `path` for document `id`. An existing ordinary folder is reused, but not
    /// one another open document holds, nor one that replaced the folder `id` claimed before.
    /// `None` when the Desktop refuses a new folder (no permission, or a read-only file system):
    /// there is no usable Desktop then.
    fn claim(path: &std::path::Path, s: &Session, id: DocId) -> Result<Option<Self>> {
        use std::io::ErrorKind;
        let failed = |e| other(format!("asset output directory {path:?}: {e}"));
        let created = match std::fs::create_dir(path) {
            Ok(()) => true,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
            Err(e) if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) => return Ok(None),
            Err(e) => return Err(failed(e)),
        };
        // Whatever is at the name now is what is checked, so a folder swapped in after the
        // creation is judged like any other existing one.
        let claim = Self::open(path).map_err(failed)?;
        if claim.is_held_by_other(s, id, true).map_err(failed)? {
            return Err(reserved_error(&path.to_string_lossy()));
        }
        if !created
            && let Some(previous) = s.desktop_asset_dirs.get(&id)
            && !previous.is_same(&claim).map_err(failed)?
        {
            return Err(other(format!(
                "asset output directory {path:?} is not the folder this document claimed. Choose an explicit output directory or a different document name"
            )));
        }
        claim.resolve(path)?;
        Ok(Some(claim))
    }

    fn resolve(&self, path: &std::path::Path) -> Result<std::path::PathBuf> {
        let failed = |e| other(format!("asset output directory {path:?}: {e}"));
        let current = Self::open(path).map_err(failed)?;
        let root = std::fs::canonicalize(path).map_err(failed)?;
        desktop_asset_path(&root, std::path::Path::to_str)?;
        if !self.is_same(&current).map_err(failed)? || (root != path && !self.is_same(&Self::open(&root).map_err(failed)?).map_err(failed)?) {
            return Err(other(format!("asset output directory {path:?} changed")));
        }
        Ok(root)
    }
}

fn reserved_error(dir: &str) -> EngineError {
    other(format!("asset output directory {dir:?} is already used by another open document. Choose an explicit output directory or a different document name"))
}

/// Refuses an output folder that another open document reserves or writes its assets to, so two
/// documents never overwrite each other's files.
pub(super) fn ensure_not_reserved(s: &Session, id: DocId, dir: &str) -> Result<()> {
    #[cfg(any(unix, windows))]
    {
        let path = std::path::Path::new(dir);
        // A folder that does not exist yet (or is no folder) cannot belong to another document.
        if !path.is_dir() {
            return Ok(());
        }
        let failed = |e| other(format!("asset output directory {dir:?}: {e}"));
        let target = DesktopAssetDir::open_resolved(path).map_err(failed)?;
        // Another document's saved-file folder is not reserved: two copies of one file share it.
        if target.is_held_by_other(s, id, false).map_err(failed)? {
            return Err(reserved_error(dir));
        }
    }
    #[cfg(not(any(unix, windows)))]
    let _ = (s, id, dir);
    Ok(())
}

fn desktop_asset_target(
    root: &std::path::Path,
    document: &str,
    canonicalize: impl FnOnce(&std::path::Path) -> std::io::Result<std::path::PathBuf>,
    to_str: impl for<'a> Fn(&'a std::path::Path) -> Option<&'a str>,
) -> Result<(String, std::path::PathBuf)> {
    const SUFFIX: &str = "-assets";
    // Leave room for the suffix within the 255-byte component limit used by common filesystems.
    let stem = crate::file_cmds::sanitize(document);
    let stem = &stem[..stem.floor_char_boundary(255 - SUFFIX.len())];
    let name = format!("{stem}{SUFFIX}");
    let dir = desktop_asset_path(&root.join(&name), &to_str)?.to_owned();
    let root = canonicalize(root).map_err(|e| other(format!("Desktop directory {root:?}: {e}")))?;
    let path = root.join(name);
    desktop_asset_path(&path, to_str)?;
    Ok((dir, path))
}

fn desktop_asset_path(path: &std::path::Path, to_str: impl FnOnce(&std::path::Path) -> Option<&str>) -> Result<&str> {
    to_str(path).ok_or_else(|| other(format!("asset output directory {path:?} is not valid UTF-8")))
}

#[cfg(test)]
#[path = "../../image_assets_unsaved_tests.rs"]
mod image_assets_unsaved_tests;
