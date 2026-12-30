use super::optimizer::{WebOutput, optimize_for_output, quick_export_xmp, web_document, web_exif, web_warnings};
use super::settings::WebSettings;
use super::{EngineError, Result, Session, Value, bad, json, other, write_file};

// ---------- Export Preferences / Quick Export ----------

/// File › Export › Export Preferences…: sets the given `export.*` preferences through `prefs.set`
/// (validated like any other preference) and returns the whole section.
pub(super) fn export_preferences(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.exportPreferences";
    let mut values = serde_json::Map::new();
    for (k, key) in [
        ("quickExportFormat", "export.quickExportFormat"),
        ("pngTransparency", "export.pngTransparency"),
        ("quickExportLocation", "export.quickExportLocation"),
        ("jpegQuality", "export.jpegQuality"),
        ("webpLossless", "export.webpLossless"),
        ("webpQuality", "export.webpQuality"),
        ("metadata", "export.metadata"),
        ("convertToSrgb", "export.convertToSrgb"),
        ("pngSmallerFile", "export.pngSmallerFile"),
    ] {
        if let Some(v) = p.get(k) {
            // Scripts written for the earlier Metadata › All get Copyright and Contact Info (#13788).
            let v = if k == "metadata" && v == "all" { json!("copyright") } else { v.clone() };
            values.insert(key.into(), v);
        }
    }
    if !values.is_empty() {
        s.execute("prefs.set", json!({"values": values})).map_err(|e| bad(cmd, e.to_string()))?;
    }
    Ok(json!({"section": "export", "values": s.prefs().get("export").unwrap_or(Value::Null)}))
}

/// The Quick Export format's extension (Export Preferences › Format).
fn quick_export_ext(s: &Session) -> String {
    serde_json::to_value(s.prefs().export.quick_export_format).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_else(|| "png".into())
}

/// Where Quick Export writes the active document with no `path` given, when Export Preferences ›
/// Location is "Export files to an assets folder next to the current document" (stored as
/// `sameFolder`): see [`assets_target`]. `None` with "Ask where to export each time".
pub fn quick_export_target(s: &Session) -> Option<String> {
    quick_export_target_with(s, || {
        // The engine's own tests never write into the real home folder.
        #[cfg(test)]
        {
            Some(std::env::temp_dir().join(format!("pc-quick-home-{}", std::process::id())).join("Documents"))
        }
        #[cfg(not(test))]
        documents_dir()
    })
}

/// [`quick_export_target`] with the Documents folder lookup supplied, for an unsaved document. The tests
/// pass their own, a redirected location included, through the same code the platform lookup feeds.
fn quick_export_target_with(s: &Session, documents: impl FnOnce() -> Option<std::path::PathBuf>) -> Option<String> {
    let assets = s.prefs().export.quick_export_location == crate::prefs::ExportLocation::SameFolder;
    let d = s.active().filter(|_| assets)?;
    let documents = if d.path.is_none() { documents() } else { None };
    assets_target(d.path.as_deref(), &d.doc.name, &quick_export_ext(s), documents.as_deref())
}

/// The user's Documents folder as the platform names it: a Windows known folder that was moved off the
/// profile, the XDG documents directory, `~/Documents` on macOS. Nothing on the web.
#[cfg(not(test))]
fn documents_dir() -> Option<std::path::PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    let platform = dirs::document_dir();
    #[cfg(target_arch = "wasm32")]
    let platform = None;
    documents_from(platform, std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from))
}

/// `platform`'s Documents folder, else `<home>/Documents` when only a home folder is known.
fn documents_from(platform: Option<std::path::PathBuf>, home: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    platform.or_else(|| home.map(|h| h.join("Documents")))
}

/// A path's file name without its last extension, by the host's own path rules: on Unix only `/`
/// separates components and a backslash is part of a name.
fn host_stem(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The assets-folder target, as measured in the reference application (#13794): a saved
/// `dir/photo.psd` writes `dir/photo-assets/photo.<ext>`; an unsaved document writes into an
/// `-assets` folder named after the user's Documents folder, beside it
/// (`~/Documents-assets/<name>.<ext>`). `None` for an unsaved document without a home folder.
pub fn assets_target(doc_path: Option<&str>, doc_name: &str, ext: &str, documents: Option<&std::path::Path>) -> Option<String> {
    let (folder, name) = match doc_path {
        Some(dp) => {
            let dir = std::path::Path::new(dp).parent().map(std::path::Path::to_path_buf).unwrap_or_default();
            (dir.join(format!("{}-assets", host_stem(dp))), host_stem(dp))
        }
        None => {
            let documents = documents?;
            let folder = documents.with_file_name(format!("{}-assets", documents.file_name()?.to_string_lossy()));
            // The whole name, cleaned for a file: an unsaved document has no extension to cut, so a dot in "Poster v1.5"
            // must not turn it into "Poster v1" and make "Poster v1.6" replace its export.
            (folder, crate::file_cmds::sanitize(doc_name))
        }
    };
    Some(folder.join(format!("{name}.{ext}")).to_string_lossy().into_owned())
}

#[cfg(test)]
#[path = "quick_assets_folder_tests.rs"]
mod quick_assets_folder_tests;

/// Whether [`quick_export_target`] is the active document's own file (a document opened from
/// `photo.png` and exported as PNG), which Quick Export must not replace without asking (#6599).
pub fn quick_export_target_is_own_file(s: &Session) -> bool {
    let own = s.active().and_then(|d| d.path.as_deref());
    quick_export_target(s).zip(own).is_some_and(|(target, own)| crate::file_cmds::same_file(&target, own))
}

/// Why a Quick Export with no `path` has no target (CodeRabbit on #15082): "ask" always needs one, but with the
/// assets-folder location an unsaved document may have no Documents or home folder to name the folder after.
fn no_target_reason(s: &Session) -> &'static str {
    if s.prefs().export.quick_export_location == crate::prefs::ExportLocation::SameFolder {
        "missing `path` (Export Preferences › Location is \"sameFolder\", but no assets folder can be named for this document)"
    } else {
        "missing `path` (Export Preferences › Location is \"ask\")"
    }
}

/// File › Export › Quick Export as <format>: the format, quality, metadata, colour space and
/// location from Export Preferences. `path` overrides the location ("ask" needs one).
pub(super) fn quick_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.quickExport";
    let prefs = s.prefs().export.clone();
    let fmt = quick_export_ext(s);
    let path = match p.get("path").and_then(Value::as_str).filter(|v| !v.is_empty()) {
        Some(v) => v.to_string(),
        None => {
            let Some(target) = quick_export_target(s) else {
                return Err(bad(cmd, no_target_reason(s)));
            };
            // The document's own file is never replaced by an export the user didn't name (#6599).
            if quick_export_target_is_own_file(s) {
                return Err(bad(cmd, format!("the export would replace the document's own file {target}; give a `path`")));
            }
            // The assets folder is made on demand; one that can't be is an error, not a crash.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(folder) = std::path::Path::new(&target).parent() {
                std::fs::create_dir_all(folder).map_err(|e| other(format!("cannot create the assets folder {}: {e}", folder.display())))?;
            }
            target
        }
    };
    // The name typed in the save dialog wins over Export Preferences' format: Quick Export as PNG
    // renamed to `photo.jpeg` must write a JPEG, not PNG bytes upload checks refuse (#8519).
    let fmt = match crate::file_cmds::extension(&path).as_deref() {
        None => fmt,
        Some("jpg" | "jpeg") => "jpg".into(),
        Some(e @ ("png" | "gif" | "webp" | "exr")) => e.into(),
        Some(e) => return Err(bad(cmd, format!("Quick Export writes PNG, JPEG, GIF, WebP or EXR, not .{e}; use Export As"))),
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let doc = d.doc.clone();
    if fmt == "exr" {
        // EXR keeps floating-point scene values. The ordinary exporter converts to linear
        // light; the web/sRGB pipeline would instead clamp HDR and negative values.
        let opts = photocraft_io::ExportOptions { xmp: photocraft_io::XmpEmbed::None, ..Default::default() };
        let out = photocraft_io::export(&doc, "exr", &opts).map_err(other)?;
        write_file(&path, &out.bytes).inspect_err(|_| s.file_replaced(&path))?;
        s.exported_to(&doc, &path);
        crate::automate_cmds::fire_event(s, "export");
        return Ok(json!({"path": path, "format": fmt, "bytes": out.bytes.len(), "warnings": out.warnings}));
    }
    // None writes no XMP and no EXIF; Copyright and Contact Info writes its own packet (#13788)
    // and, as Copyright did, no EXIF.
    let contact = prefs.metadata == crate::prefs::ExportMetadata::Copyright;
    let mut o = serde_json::Map::new();
    o.insert("metadata".into(), json!(if contact { "copyright" } else { "none" }));
    o.insert("convertToSrgb".into(), json!(prefs.convert_to_srgb));
    // PNG › Transparency off writes an opaque PNG over the white matte; JPG and GIF keep theirs.
    o.insert("transparency".into(), json!(fmt != "png" || prefs.png_transparency));
    o.insert("matte".into(), json!("#ffffff"));
    match fmt.as_str() {
        "jpg" => {
            o.insert("format".into(), json!("jpeg"));
            o.insert("quality".into(), json!(prefs.jpeg_quality.min(100)));
            // Quick Export JPGs are progressive (SOF2) at every quality, as the reference
            // application writes them; Save for Web keeps its own checkbox (#13787).
            o.insert("progressive".into(), json!(true));
        }
        "gif" => {
            o.insert("format".into(), json!("gif"));
        }
        "webp" => {
            // WebP uses the regular exporter. Its optional quality is in the Photoshop-style
            // 0–12 save scale: invert that mapping so the codec receives the chosen 1–100.
            // Keeping quality absent preserves the historical lossless Quick Export behavior.
            let st = WebSettings::from_params(&Value::Object(o.clone()), cmd)?;
            let (mut wdoc, _, _) = web_document(&doc, &json!({}), &st)?;
            if !st.convert_to_srgb && doc.icc_profile.is_none() && doc.mode == photocraft_doc::ColorMode::Rgb {
                // The regular WebP writer embeds ICC by default; do not let it guess sRGB.
                wdoc.icc_profile = Some(crate::color_cmds::export_working_profile(s, doc.mode)?.to_bytes());
            }
            // The regular exporter embeds the document's XMP and EXIF as they are: give it only
            // what the metadata choice keeps, as the Save for Web formats get.
            wdoc.metadata.xmp = quick_export_xmp(&doc, contact).map(std::sync::Arc::from);
            wdoc.metadata.exif = web_exif(&doc, st.metadata).map(|e| std::sync::Arc::new(e.to_vec()));
            let quality = if prefs.webp_lossless { None } else { Some((f64::from(prefs.webp_quality.clamp(1, 100)) - 1.0) * 12.0 / 99.0) };
            let warnings = crate::file_cmds::save_doc(&wdoc, &path, quality).inspect_err(|_| s.file_replaced(&path))?;
            s.exported_to(&doc, &path);
            crate::automate_cmds::fire_event(s, "export");
            return Ok(json!({"path": path, "format": fmt, "warnings": warnings}));
        }
        // Smaller File (8-bit): a palette PNG with binary transparency: clear stays clear and a
        // partly transparent pixel is opaque in its own colour, no matte (#13785). The palette,
        // its size and the dither keep the web exporter's PNG-8 defaults.
        _ if prefs.png_smaller_file => {
            o.insert("format".into(), json!("png8"));
            o.insert("matte".into(), json!("none"));
        }
        _ => {
            o.insert("format".into(), json!("png24"));
        }
    }
    let q = Value::Object(o);
    let st = WebSettings::from_params(&q, cmd)?;
    let (wdoc, _, _) = web_document(&doc, &json!({}), &st)?;
    let mut buf = photocraft_compose::flatten(&wdoc);
    // Tagged documents use web_document's ICC conversion. For untagged linear RGB,
    // PNG encodes straight channels and JPEG applies its matte before encoding.
    let encode_linear_rgb =
        st.convert_to_srgb && doc.mode == photocraft_color::ColorMode::Rgb && doc.depth == photocraft_color::SampleType::F32 && doc.icc_profile.is_none();
    if fmt == "png" && encode_linear_rgb {
        // An opaque PNG blends over the matte in linear light, then takes the sRGB transfer, as the
        // JPG branch does; blending after the transfer would darken translucent pixels.
        let matte = (!st.transparency).then(|| st.matte.unwrap_or([1.0, 1.0, 1.0]));
        for [r, g, b, a] in &mut buf.px {
            if let Some(m) = matte {
                let a0 = *a;
                *r = *r * a0 + m[0] * (1.0 - a0);
                *g = *g * a0 + m[1] * (1.0 - a0);
                *b = *b * a0 + m[2] * (1.0 - a0);
                *a = 1.0;
            }
            *r = photocraft_color::convert::linear_to_srgb(*r);
            *g = photocraft_color::convert::linear_to_srgb(*g);
            *b = photocraft_color::convert::linear_to_srgb(*b);
        }
    }
    let xmp = quick_export_xmp(&doc, contact);
    let exif = web_exif(&doc, st.metadata);
    let opt = optimize_for_output(
        &buf.px,
        wdoc.size.width as usize,
        wdoc.bounds(),
        &st,
        wdoc.icc_profile.as_deref().map(|v| v.as_slice()),
        exif,
        xmp.as_deref(),
        wdoc.resolution_dpi,
        false,
        WebOutput::QuickExport { linear_jpeg_input: encode_linear_rgb },
    )?;
    // The web exporter's PNG-8 carries no XMP (Save for Web keeps that), so Quick Export adds its packet
    // to the palette PNG itself, as an `iTXt` chunk like the PNG-24 one.
    let bytes = match (st.format, xmp.as_deref()) {
        (crate::web_cmds::WebFormat::Png8, Some(packet)) => png_with_xmp(opt.bytes, packet),
        _ => opt.bytes,
    };
    write_file(&path, &bytes).inspect_err(|_| s.file_replaced(&path))?;
    s.exported_to(&doc, &path);
    crate::automate_cmds::fire_event(s, "export");
    Ok(json!({"path": path, "format": fmt, "bytes": bytes.len(), "warnings": web_warnings(&st, exif, wdoc.resolution_dpi)}))
}

/// `png` with an `iTXt` chunk `XML:com.adobe.xmp` holding `packet`, placed before the first `IDAT`.
/// A PNG that does not parse is returned as it was.
pub(super) fn png_with_xmp(png: Vec<u8>, packet: &str) -> Vec<u8> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let chunk = |kind: &[u8; 4], data: &[u8]| -> Vec<u8> {
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(data);
        let mut c = Vec::with_capacity(data.len() + 12);
        c.extend_from_slice(&(data.len() as u32).to_be_bytes());
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        c.extend_from_slice(&crc.sum().to_be_bytes());
        c
    };
    if !png.starts_with(SIGNATURE) {
        return png;
    }
    let mut at = SIGNATURE.len();
    while at + 8 <= png.len() {
        let len = u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]) as usize;
        if &png[at + 4..at + 8] == b"IDAT" {
            // keyword, NUL, not compressed, method 0, no language tag, no translated keyword, the text.
            let mut data = b"XML:com.adobe.xmp\0\0\0\0\0".to_vec();
            data.extend_from_slice(packet.as_bytes());
            let mut out = png[..at].to_vec();
            out.extend(chunk(b"iTXt", &data));
            out.extend_from_slice(&png[at..]);
            return out;
        }
        at = match at.checked_add(len).and_then(|v| v.checked_add(12)) {
            Some(next) => next,
            None => break,
        };
    }
    png
}

#[cfg(test)]
#[path = "quick_export_32bit_tests.rs"]
mod quick_export_32bit_tests;

#[cfg(test)]
#[path = "quick_png_phys_tests.rs"]
mod quick_png_phys_tests;

#[cfg(test)]
#[path = "quick_png_transparency_tests.rs"]
mod quick_png_transparency_tests;

#[cfg(test)]
#[path = "quick_png8_tests.rs"]
mod quick_png8_tests;

#[cfg(test)]
#[path = "quick_metadata_choice_tests.rs"]
mod quick_metadata_choice_tests;
