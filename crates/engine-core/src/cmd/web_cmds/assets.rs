use super::optimizer::{optimize, web_document};
use super::settings::{WebFormat, WebMetadata, WebSettings};
use super::{Dither, Document, EngineError, LayerContent, LayerId, Result, Session, Value, is_windows_device_name, join, json, other, stem, write_file};

// ---------- Generate › Image Assets ----------

/// One asset requested by a layer name.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetSpec {
    /// Relative output path (folders allowed), extension included.
    pub file: String,
    /// png8 | png24 | png32 | jpg | gif | webp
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
    let chosen_root: std::path::PathBuf = std::path::Path::new(dir).components().collect();
    std::fs::create_dir_all(&chosen_root).map_err(|e| other(format!("asset output directory {dir:?}: {e}")))?;
    // The caller chose this root, so a symlink to an existing directory is intentional. All
    // document-derived components below it are checked against its canonical target.
    let root = std::fs::canonicalize(&chosen_root).map_err(|e| other(format!("asset output directory {dir:?}: {e}")))?;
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
                    let (out, reported) = asset_output_path(dir, &rel)?;
                    crate::file_cmds::save_doc(&wdoc, &out, None)?;
                    written.insert(key);
                    return Ok(Some(reported));
                }
                let buf = photocraft_compose::flatten(&wdoc);
                let o = optimize(&buf.px, wdoc.size.width as usize, wdoc.bounds(), &st, None, None, None, wdoc.resolution_dpi, false)?;
                scratch.check()?;
                let (out, reported) = asset_output_path(dir, &rel)?;
                write_file(&out, &o.bytes)?;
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

/// File › Generate › Image Assets: toggles generation for the active document (or sets it with
/// `on`) and, when it is on and the output folder is known, writes the assets now.
pub(super) fn image_assets(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (id, before) = (st.doc.id, st.doc.clone());
    let on = p.get("on").and_then(Value::as_bool).unwrap_or(!before.image_assets);
    let dir = p.get("dir").and_then(Value::as_str).map(str::to_string).or_else(|| st.path.as_deref().map(assets_dir));
    let generates = on && dir.is_some() && !cfg!(target_arch = "wasm32");
    // A floating piece stays floating (`keeps_floating`), so the assets are made from the document as the canvas shows it,
    // the piece in place. It is placed before anything changes: a piece that cannot be placed refuses the command
    // instead of exporting the pixels it left.
    // Placing reads the piece's tiles, and one that fails to read gives placeholder pixels without an error, as in an
    // edit (`Session::edit` checks the same): a read that failed since before the placement refuses the command.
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
    // States that share a document go on sharing it, so Undo/Redo and snapshots keep the setting.
    let mut switched: std::collections::HashMap<*const Document, std::sync::Arc<Document>> = std::collections::HashMap::new();
    let held = st.history.documents().chain(st.type_steps.documents()).chain(st.snapshots().iter().map(|snap| &snap.doc));
    for doc in held.chain(crate::action_history::documents(s, id)).chain([&before]) {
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
        if let Some(new) = replacement(&before) {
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
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if !on {
        return Ok(json!({"enabled": false}));
    }
    match dir {
        Some(dir) if !cfg!(target_arch = "wasm32") => {
            let (files, errors) = generate_assets(shown.as_deref().unwrap_or(&st.doc), &dir);
            Ok(json!({"enabled": true, "dir": dir, "files": files, "errors": errors}))
        }
        _ => Ok(json!({"enabled": true, "dir": null, "files": [], "note": "assets are written when the document is saved"})),
    }
}
